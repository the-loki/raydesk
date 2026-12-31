use anyhow::{Context, Result, anyhow, ensure};
use raydesk_shared::{
    CreatedEntity, Credentials, Enrollment, Guest, IssuedCode, Named, PairRequest, PasswordChange,
    Profile, RedeemCode, validate_label,
};
pub use reqwest::StatusCode;
use reqwest::{Client, Method, RequestBuilder, Response, header};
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

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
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

/// Whether two addresses lead to the same server.
pub fn is_same_server(one: &str, other: &str) -> bool {
    let origin = |address: &str| Url::parse(address.trim()).map(|url| url.origin());
    origin(one).is_ok_and(|one| origin(other).is_ok_and(|other| one == other))
}

impl Machine {
    /// Whether it belongs to nobody. Only its user changes that, so the record on this computer
    /// decides and not what a server says.
    pub fn is_free(&self) -> bool {
        self.enrollment.organization.is_empty()
    }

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

    pub fn store(&self, path: &Path) -> Result<()> {
        let parent = path.parent().context(t!("error.config.directory"))?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut file, self)?;
        file.persist(path)?;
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

/// The answer of a server that does not do what it was asked for, in its own words.
#[derive(Debug)]
pub struct Refused {
    pub status: StatusCode,
    text: String,
}

impl Refused {
    pub(crate) fn new(status: StatusCode, body: &[u8]) -> Self {
        let answer: Value = serde_json::from_slice(body).unwrap_or_default();
        let text = answer["error"].as_str().map(str::to_owned);
        Self {
            status,
            text: text.unwrap_or_else(|| t!("error.server.request").into()),
        }
    }

    /// Whether an error is this answer of a server.
    pub fn is(error: &anyhow::Error, status: StatusCode) -> bool {
        error
            .downcast_ref()
            .is_some_and(|e: &Self| e.status == status)
    }
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for Refused {}

async fn checked(response: Response) -> Result<Response> {
    let status = response.status();
    if !status.is_success() {
        let body = response.bytes().await.unwrap_or_default();
        return Err(Refused::new(status, &body).into());
    }
    Ok(response)
}

/// What this computer calls itself.
pub fn computer_name() -> String {
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").unwrap_or_default();
    #[cfg(not(windows))]
    let name = fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    match validate_label(&name) {
        Ok(name) => name.to_owned(),
        Err(_) => "Raydesk".into(),
    }
}

fn given(key: &str) -> Option<String> {
    Some(key.trim().to_owned()).filter(|k| !k.is_empty())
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
            server_key: given(key),
            remember: true,
        };
        self.enter(action, &payload).await
    }

    /// Lets this program reach machines by their number, without an account.
    pub async fn guest(&self, key: &str) -> Result<User> {
        let payload = Guest {
            server_key: given(key),
        };
        let guest = self.enter("guest", &payload).await;
        guest.map_err(|e| match Refused::is(&e, StatusCode::NOT_FOUND) {
            true => anyhow!(t!("error.server.old")),
            false => e,
        })
    }

    /// Lets this program call machines by their number, and gives this machine a number unless it
    /// has one.
    pub async fn join(&self, key: &str, path: &Path) -> Result<(User, Machine)> {
        let guest = self.guest(key).await?;
        if path.try_exists()? {
            let machine = Machine::load(path)?;
            // A machine leaves an organization elsewhere only when its user says so.
            if machine.server == self.origin || !machine.is_free() {
                return Ok((guest, machine));
            }
            if machine.unpair(path).await.is_err() {
                machine.clear_local(path)?;
            }
        }
        let machine = guest.register_machine(&computer_name(), path).await?;
        Ok((guest, machine))
    }

    /// Goes on with a login that `User::login` gave away.
    pub fn resume(&self, login: String) -> User {
        User {
            server: self.clone(),
            cookie: login,
        }
    }

    async fn enter(&self, action: &str, payload: &impl Serialize) -> Result<User> {
        let resp = self
            .request(Method::POST, &format!("/api/{action}"))
            .json(payload)
            .send()
            .await?;
        let resp = checked(resp).await?;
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
            cookie.starts_with("raydesk"),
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

    /// A machine that this server knows joins with its number.
    async fn enroll(
        &self,
        request: RequestBuilder,
        name: &str,
        code: &str,
        path: &Path,
    ) -> Result<Machine> {
        let payload = PairRequest {
            name: name.to_owned(),
            code: code.trim().to_owned(),
        };
        let request = request.json(&payload);
        if !path.try_exists()? {
            return self.keep(request, path, false).await;
        }
        let known = Machine::load(path)?;
        ensure!(
            known.server == self.origin,
            t!("error.config.already_paired")
        );
        self.keep(request.bearer_auth(known.enrollment.token), path, true)
            .await
    }

    /// Keeps the answer in a file that could be written before the server was asked.
    async fn keep(&self, request: RequestBuilder, path: &Path, replace: bool) -> Result<Machine> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        let response = checked(request.send().await?).await?;
        let m = Machine {
            server: self.origin.clone(),
            enrollment: response.json().await?,
        };
        serde_json::to_writer(&mut file, &m)?;
        file.as_file().sync_all()?;
        if replace {
            file.persist(path)?;
        } else {
            file.persist_noclobber(path)?;
        }
        Ok(m)
    }
}

impl User {
    /// The server that this account signed in to.
    pub fn server(&self) -> &Server {
        &self.server
    }

    /// What `Server::resume` needs to go on with this login.
    pub fn login(&self) -> String {
        self.cookie.clone()
    }

    /// Gets a number for this machine, which belongs to nobody.
    pub async fn register_machine(&self, name: &str, path: &Path) -> Result<Machine> {
        ensure!(!path.try_exists()?, t!("error.config.already_paired"));
        let body = Named {
            name: name.to_owned(),
        };
        let request = self
            .server
            .request(Method::POST, "/api/host")
            .header(header::COOKIE, &self.cookie)
            .json(&body);
        self.server.keep(request, path, false).await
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
