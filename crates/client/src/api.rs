use anyhow::{Context, Result, bail, ensure};
use raydesk_shared::{
    CreatedEntity, Credentials, Enrollment, IssuedCode, Named, PairRequest, PasswordChange,
    Profile, RedeemCode,
};
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode, header};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use url::Url;

#[derive(Clone)]
pub struct Server {
    pub(crate) origin: String,
    client: Client,
}

#[derive(Clone)]
pub struct User {
    pub(crate) server: Server,
    pub(crate) cookie: String,
}

#[derive(Serialize, Deserialize)]
pub struct Machine {
    pub server: String,
    pub enrollment: Enrollment,
}

pub(crate) fn config_file(name: &str) -> Result<PathBuf> {
    Ok(dirs::config_dir()
        .context(t!("error.config.directory"))?
        .join("raydesk")
        .join(name))
}

pub fn machine_path() -> Result<PathBuf> {
    config_file("machine.json")
}

pub fn default_inbox_dir() -> PathBuf {
    dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_default()
        .join("Raydesk")
}

impl Machine {
    pub async fn unpair(&self, path: &Path) -> Result<()> {
        let server = Server::new(&self.server)?;
        checked(
            server
                .request(Method::DELETE, "/api/host")
                .bearer_auth(&self.enrollment.token)
                .send()
                .await?,
        )
        .await?;
        self.clear_local(path)
    }

    pub fn clear_local(&self, path: &Path) -> Result<()> {
        ensure!(
            Machine::load(path)?.enrollment.token == self.enrollment.token,
            t!("error.config.pairing_changed")
        );
        fs::remove_file(path)?;
        #[cfg(target_os = "linux")]
        crate::platform::forget_grant(&self.enrollment.token)?;
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Self> {
        let m: Self = serde_json::from_slice(
            &fs::read(path).with_context(|| t!("error.config.device", path = path.display()))?,
        )?;
        Server::new(&m.server)?;
        Ok(m)
    }
}

/// The server only talks to clients that know its key, and this one did not send it.
#[derive(Debug)]
pub struct ServerKeyRefused(String);

impl std::fmt::Display for ServerKeyRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ServerKeyRefused {}

async fn checked(response: Response) -> Result<Response> {
    let status = response.status();
    if !status.is_success() {
        let msg = response.json::<Value>().await.unwrap_or_default();
        match msg["error"].as_str() {
            Some(text) => bail!("{text}"),
            None => bail!(t!("error.server.request")),
        }
    }
    Ok(response)
}

impl Server {
    pub fn new(origin: &str) -> Result<Self> {
        let url = Url::parse(origin.trim())?;
        ensure!(
            url.path() == "/"
                && url.query().is_none()
                && url.fragment().is_none()
                && url.username().is_empty()
                && url.password().is_none()
                && url.host().is_some()
                && matches!(url.scheme(), "http" | "https"),
            t!("error.server.address")
        );
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(15))
            .build()?;
        Ok(Self {
            origin: url.origin().ascii_serialization(),
            client,
        })
    }

    /// The server explains refusals in the language of this program.
    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.client
            .request(method, format!("{}{path}", self.origin))
            .header(header::ACCEPT_LANGUAGE, &*rust_i18n::locale())
    }

    pub async fn login(&self, name: &str, password: &str, key: &str) -> Result<User> {
        self.auth("login", name, password, key).await
    }

    pub async fn register(&self, name: &str, password: &str, key: &str) -> Result<User> {
        self.auth("register", name, password, key).await
    }

    async fn auth(&self, action: &str, name: &str, password: &str, key: &str) -> Result<User> {
        let payload = Credentials {
            name: name.to_owned(),
            password: password.to_owned(),
            server_key: Some(key.trim().to_owned()).filter(|k| !k.is_empty()),
        };
        let resp = self
            .request(Method::POST, &format!("/api/{action}"))
            .json(&payload)
            .send()
            .await?;
        let key_refused = resp.status() == StatusCode::FORBIDDEN;
        let resp = checked(resp).await.map_err(|e| {
            if key_refused {
                ServerKeyRefused(e.to_string()).into()
            } else {
                e
            }
        })?;
        let cookie = resp
            .headers()
            .get(header::SET_COOKIE)
            .context(t!("error.server.no_session"))?
            .to_str()?
            .split(';')
            .next()
            .context(t!("error.server.bad_session"))?
            .to_owned();
        ensure!(
            cookie.starts_with("raydesk="),
            t!("error.server.bad_session")
        );
        Ok(User {
            server: self.clone(),
            cookie,
        })
    }

    /// Enrolls this machine for the owner of the organization, who issued the code.
    pub async fn pair(&self, name: &str, code: &str, path: &Path) -> Result<Machine> {
        self.enroll(self.request(Method::POST, "/api/pair"), name, code, path)
            .await
    }

    async fn enroll(
        &self,
        request: RequestBuilder,
        name: &str,
        code: &str,
        path: &Path,
    ) -> Result<Machine> {
        ensure!(!path.try_exists()?, t!("error.config.already_paired"));
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        let payload = PairRequest {
            name: name.to_owned(),
            code: code.trim().to_owned(),
        };
        let response = checked(request.json(&payload).send().await?).await?;
        let m = Machine {
            server: self.origin.clone(),
            enrollment: response.json().await?,
        };
        serde_json::to_writer(&mut file, &m)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(path)?;
        Ok(m)
    }
}

impl User {
    /// The server that this account signed in to.
    pub fn server(&self) -> &Server {
        &self.server
    }

    /// Enrolls this machine for this account.
    pub async fn pair(&self, name: &str, code: &str, path: &Path) -> Result<Machine> {
        let request = self
            .server
            .request(Method::POST, "/api/pair")
            .header(header::COOKIE, &self.cookie);
        self.server.enroll(request, name, code, path).await
    }

    pub async fn profile(&self) -> Result<Profile> {
        self.current_profile()
            .await?
            .context(t!("error.account.signed_out"))
    }

    pub async fn current_profile(&self) -> Result<Option<Profile>> {
        let res = self
            .server
            .request(Method::GET, "/api/session")
            .header(header::COOKIE, &self.cookie)
            .send()
            .await?;
        if res.status() == 204 {
            return Ok(None);
        }
        Ok(Some(checked(res).await?.json().await?))
    }

    pub async fn change_password(&self, current_password: &str, new_password: &str) -> Result<()> {
        self.post_empty(
            "/api/password",
            &PasswordChange {
                current_password: current_password.to_owned(),
                new_password: new_password.to_owned(),
            },
        )
        .await
    }

    pub async fn create_org(&self, name: &str) -> Result<CreatedEntity> {
        self.post_json(
            "/api/orgs",
            &Named {
                name: name.to_owned(),
            },
        )
        .await
    }

    pub async fn issue_invite(&self, org: i64) -> Result<IssuedCode> {
        self.post_json(&format!("/api/orgs/{org}/invites"), &Empty {})
            .await
    }

    pub async fn join_org(&self, code: &str) -> Result<CreatedEntity> {
        self.post_json(
            "/api/join",
            &RedeemCode {
                code: code.to_owned(),
            },
        )
        .await
    }

    pub async fn remove_member(&self, org: i64, member: i64) -> Result<()> {
        self.delete_empty(&format!("/api/orgs/{org}/members/{member}"))
            .await
    }

    pub async fn issue_pairing(&self, org: i64) -> Result<IssuedCode> {
        self.post_json(&format!("/api/orgs/{org}/pairings"), &Empty {})
            .await
    }

    pub async fn rename_device(&self, device: i64, name: &str) -> Result<()> {
        self.post_empty(
            &format!("/api/devices/{device}"),
            &Named {
                name: name.to_owned(),
            },
        )
        .await
    }

    pub async fn forget_device(&self, device: i64) -> Result<()> {
        self.delete_empty(&format!("/api/devices/{device}")).await
    }

    pub async fn logout(&self) -> Result<()> {
        self.post_empty("/api/logout", &Empty {}).await
    }

    async fn post_json<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<R> {
        let res = self.send_post(path, body).await?;
        Ok(res.json().await?)
    }

    async fn post_empty<B: Serialize>(&self, path: &str, body: &B) -> Result<()> {
        self.send_post(path, body).await?;
        Ok(())
    }

    async fn send_post<B: Serialize>(&self, path: &str, body: &B) -> Result<Response> {
        checked(
            self.server
                .request(Method::POST, path)
                .header(header::COOKIE, &self.cookie)
                .json(body)
                .send()
                .await?,
        )
        .await
    }

    async fn delete_empty(&self, path: &str) -> Result<()> {
        checked(
            self.server
                .request(Method::DELETE, path)
                .header(header::COOKIE, &self.cookie)
                .send()
                .await?,
        )
        .await?;
        Ok(())
    }
}

#[derive(Serialize)]
struct Empty {}
