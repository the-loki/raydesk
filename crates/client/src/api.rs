use anyhow::{Context, Result, bail, ensure};
use raydesk_shared::{Enrollment, Profile};
use reqwest::{Client, Response, header};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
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

pub fn machine_path() -> Result<PathBuf> {
    Ok(dirs::config_dir()
        .context("未找到配置目录")?
        .join("raydesk")
        .join("machine.json"))
}

impl Machine {
    pub async fn unpair(&self, path: &Path) -> Result<()> {
        let server = Server::new(&self.server)?;
        checked(
            server
                .client
                .delete(format!("{}/api/host", server.origin))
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
            "本机配置已更改，请重新打开本机共享"
        );
        fs::remove_file(path)?;
        #[cfg(target_os = "linux")]
        crate::platform::forget_grant(&self.enrollment.token)?;
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Self> {
        let m: Self = serde_json::from_slice(
            &fs::read(path).with_context(|| format!("无法读取设备配置 {}", path.display()))?,
        )?;
        Server::new(&m.server)?;
        Ok(m)
    }
}

async fn checked(response: Response) -> Result<Response> {
    let status = response.status();
    if !status.is_success() {
        let msg = response.json::<Value>().await.unwrap_or_default();
        bail!("{}", msg["error"].as_str().unwrap_or("服务请求失败"));
    }
    Ok(response)
}

impl Server {
    pub fn new(origin: &str) -> Result<Self> {
        let url = Url::parse(origin.trim())?;
        let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
        ensure!(
            url.path() == "/"
                && url.query().is_none()
                && url.fragment().is_none()
                && url.username().is_empty()
                && url.password().is_none()
                && url.host().is_some()
                && (url.scheme() == "https" || local && url.scheme() == "http"),
            "请输入 HTTPS 服务地址，HTTP 仅限本机"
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

    pub async fn auth(&self, name: &str, password: &str, signup: Option<&str>) -> Result<User> {
        let action = if signup.is_some() {
            "register"
        } else {
            "login"
        };
        let resp = checked(
            self.client
                .post(format!("{}/api/{action}", self.origin))
                .json(&json!({"name":name,"password":password,"signupKey":signup}))
                .send()
                .await?,
        )
        .await?;
        let cookie = resp
            .headers()
            .get(header::SET_COOKIE)
            .context("服务未返回登录凭据")?
            .to_str()?
            .split(';')
            .next()
            .context("登录凭据无效")?
            .to_owned();
        ensure!(cookie.starts_with("raydesk="), "登录凭据无效");
        Ok(User {
            server: self.clone(),
            cookie,
        })
    }

    pub async fn pair(&self, name: &str, code: &str, path: &Path) -> Result<Machine> {
        ensure!(!path.try_exists()?, "本机已经配对，请先解除配对");
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        let response = checked(
            self.client
                .post(format!("{}/api/pair", self.origin))
                .json(&json!({"name":name,"code":code.trim()}))
                .send()
                .await?,
        )
        .await?;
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
    pub async fn profile(&self) -> Result<Profile> {
        self.current_profile().await?.context("请重新登录")
    }

    pub async fn current_profile(&self) -> Result<Option<Profile>> {
        let res = self
            .server
            .client
            .get(format!("{}/api/session", self.server.origin))
            .header(header::COOKIE, &self.cookie)
            .send()
            .await?;
        if res.status() == 204 {
            return Ok(None);
        }
        Ok(Some(checked(res).await?.json().await?))
    }

    pub async fn post(&self, path: &str, body: Value) -> Result<Value> {
        ensure!(path.starts_with("/api/"), "无效的请求路径");
        let res = checked(
            self.server
                .client
                .post(format!("{}{path}", self.server.origin))
                .header(header::COOKIE, &self.cookie)
                .json(&body)
                .send()
                .await?,
        )
        .await?;
        if res.status() == 204 {
            return Ok(Value::Null);
        }
        Ok(res.json().await?)
    }

    pub async fn delete(&self, path: &str) -> Result<()> {
        ensure!(path.starts_with("/api/"), "无效的请求路径");
        checked(
            self.server
                .client
                .delete(format!("{}{path}", self.server.origin))
                .header(header::COOKIE, &self.cookie)
                .send()
                .await?,
        )
        .await?;
        Ok(())
    }

    pub async fn logout(&self) -> Result<()> {
        self.post("/api/logout", json!({})).await?;
        Ok(())
    }
}
