mod orgs;
mod signal;
mod web;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::{RngCore, rngs::OsRng};
use raydesk_shared::{Device, Member, Org, Profile};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

pub struct Config {
    pub db: PathBuf,
    pub origin: Option<String>,
    pub ice_urls: Vec<String>,
    pub turn_secret: Option<String>,
    pub relay_only: bool,
    pub signup_key: Option<String>,
}

impl Config {
    pub fn local(db: &Path) -> Self {
        Self {
            db: db.into(),
            origin: None,
            ice_urls: vec![],
            turn_secret: None,
            relay_only: false,
            signup_key: None,
        }
    }
}

#[derive(Clone)]
struct App {
    db: Arc<Mutex<Connection>>,
    hosts: signal::Hosts,
    host_ready: Arc<tokio::sync::Notify>,
    config: Arc<Config>,
    attempts: Arc<Mutex<std::collections::HashMap<String, (i64, u8)>>>,
    hashing: Arc<tokio::sync::Semaphore>,
}

pub fn router(config: Config) -> anyhow::Result<Router> {
    if let Some(origin) = &config.origin {
        let value: axum::http::Uri = origin.parse()?;
        anyhow::ensure!(
            value.scheme_str() == Some("https")
                && value.authority().is_some()
                && origin == &format!("https://{}", value.authority().unwrap())
                && !origin.contains('@'),
            "RAYDESK_ORIGIN must be https://host[:port] without a trailing slash"
        );
    }
    let mut has_turn = false;
    for url in &config.ice_urls {
        match url.split_once(':') {
            Some(("turn" | "turns", server)) if !server.is_empty() => has_turn = true,
            Some(("stun", server)) if !server.is_empty() => {}
            _ => anyhow::bail!("unsupported ICE server address"),
        }
    }
    anyhow::ensure!(
        !config.relay_only || has_turn,
        "relay-only mode requires a TURN server"
    );
    anyhow::ensure!(
        !has_turn || config.turn_secret.as_ref().is_some_and(|s| s.len() >= 32),
        "TURN secret must be at least 32 bytes"
    );
    let db = Connection::open(&config.db)?;
    db.execute_batch(include_str!("schema.sql"))?;
    let origin = config.origin.clone();
    let app = App {
        attempts: Default::default(),
        hashing: Arc::new(tokio::sync::Semaphore::new(4)),
        config: Arc::new(config),
        db: Arc::new(Mutex::new(db)),
        hosts: Default::default(),
        host_ready: Default::default(),
    };
    Ok(Router::new()
        .route("/api/register", post(register))
        .route("/api/login", post(login))
        .route("/api/password", post(change_password))
        .route("/api/logout", post(logout))
        .route("/api/me", get(me))
        .route("/api/session", get(current_session))
        .merge(web::routes())
        .merge(orgs::routes())
        .merge(signal::routes())
        .layer(axum::extract::DefaultBodyLimit::max(8192))
        .layer(axum::middleware::from_fn_with_state(origin, boundary))
        .with_state(app))
}

struct Error(StatusCode, &'static str);
type Result<T> = std::result::Result<T, Error>;
const AUTH: Error = Error(StatusCode::UNAUTHORIZED, "请重新登录");
const INTERNAL: Error = Error(StatusCode::INTERNAL_SERVER_ERROR, "暂时无法处理请求");

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        eprintln!("database error: {error}");
        INTERNAL
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn token() -> String {
    let mut bytes = [0; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn digest(value: &str) -> [u8; 32] {
    Sha256::digest(value).into()
}

fn session(headers: &HeaderMap) -> Result<[u8; 32]> {
    let cookie = headers
        .get(header::COOKIE)
        .and_then(|h| h.to_str().ok())
        .ok_or(AUTH)?;
    cookie
        .split(';')
        .find_map(|pair| pair.trim().strip_prefix("raydesk=").map(digest))
        .ok_or(AUTH)
}

fn account(db: &Connection, headers: &HeaderMap) -> Result<i64> {
    db.query_row(
        "SELECT account FROM sessions WHERE token=? AND expires>?",
        params![session(headers)?, now()],
        |row| row.get(0),
    )
    .optional()?
    .ok_or(AUTH)
}

fn new_session(db: &Connection, id: i64) -> Result<Response> {
    let secret = token();
    db.execute("DELETE FROM sessions WHERE expires<=?", [now()])?;
    db.execute(
        "INSERT INTO sessions VALUES (?,?,?)",
        params![digest(&secret), id, now() + 86400],
    )?;
    let value = format!("raydesk={secret}; HttpOnly; Path=/; SameSite=Strict; Max-Age=86400");
    Ok(([(header::SET_COOKIE, value)], Json(json!({"id": id}))).into_response())
}

#[derive(Deserialize)]
struct Credentials {
    name: String,
    password: String,
    #[serde(rename = "signupKey")]
    signup_key: Option<String>,
}

fn validate_password(password: &str) -> Result<()> {
    if password.chars().count() < 12 || password.len() > 256 {
        return Err(Error(
            StatusCode::BAD_REQUEST,
            "密码至少需要 12 个字符，最多 256 字节",
        ));
    }
    Ok(())
}

fn hash_password(password: &str) -> Result<String> {
    Argon2::default()
        .hash_password(password.as_bytes(), &SaltString::generate(&mut OsRng))
        .map(|h| h.to_string())
        .map_err(|_| INTERNAL)
}

fn matches_password(password: &str, hash: &str) -> Result<bool> {
    let stored = PasswordHash::new(hash).map_err(|_| INTERNAL)?;
    Ok(Argon2::default()
        .verify_password(password.as_bytes(), &stored)
        .is_ok())
}

async fn password_task(
    permit: tokio::sync::OwnedSemaphorePermit,
    work: impl FnOnce() -> Result<String> + Send + 'static,
) -> Result<String> {
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let result = work();
        raydesk_shared::release_idle_memory();
        result
    })
    .await
    .map_err(|_| INTERNAL)?
}

async fn register(State(app): State<App>, Json(input): Json<Credentials>) -> Result<Response> {
    if app.config.signup_key.is_some() && app.config.signup_key != input.signup_key {
        return Err(Error(StatusCode::FORBIDDEN, "请向服务管理员索取注册码"));
    }
    let name = input.name.trim();
    if !(3..=32).contains(&name.chars().count())
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || "-_.".contains(c))
    {
        return Err(Error(
            StatusCode::BAD_REQUEST,
            "账号需要 3 到 32 个字母、数字、汉字或 ._-",
        ));
    }
    validate_password(&input.password)?;
    let hash = password_task(app.capacity(name)?, move || hash_password(&input.password)).await?;
    let mut db = app.db.lock().map_err(|_| INTERNAL)?;
    let tx = db.transaction()?;
    if tx.execute(
        "INSERT OR IGNORE INTO accounts(name,password) VALUES (?,?)",
        params![name, hash],
    )? == 0
    {
        return Err(Error(StatusCode::CONFLICT, "账号已存在"));
    }
    let id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO orgs(name) VALUES (?)",
        [format!("{name} 的设备")],
    )?;
    tx.execute(
        "INSERT INTO members VALUES (?,?,'owner')",
        [tx.last_insert_rowid(), id],
    )?;
    let response = new_session(&tx, id)?;
    tx.commit()?;
    Ok(response)
}

async fn current_session(app: State<App>, headers: HeaderMap) -> Result<Response> {
    match me(app, headers).await {
        Err(Error(StatusCode::UNAUTHORIZED, _)) => Ok(StatusCode::NO_CONTENT.into_response()),
        profile => Ok(profile?.into_response()),
    }
}

async fn me(State(app): State<App>, headers: HeaderMap) -> Result<Json<Profile>> {
    let db = app.db.lock().map_err(|_| INTERNAL)?;
    let id = account(&db, &headers)?;
    let name = db.query_row("SELECT name FROM accounts WHERE id=?", [id], |r| r.get(0))?;
    let mut stmt = db.prepare(
        "SELECT org,name,role FROM members JOIN orgs ON org=id WHERE account=? ORDER BY org",
    )?;
    let mut orgs = stmt
        .query_map([id], |row| {
            Ok(Org {
                id: row.get(0)?,
                name: row.get(1)?,
                role: row.get(2)?,
                devices: Vec::new(),
                members: Vec::new(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for org in &mut orgs {
        let mut devices =
            db.prepare_cached("SELECT id,name FROM devices WHERE org=? ORDER BY id")?;
        org.devices = devices
            .query_map([org.id], |r| {
                let id = r.get(0)?;
                let busy = app.hosts.lock().unwrap().get(&id).map(Option::is_none);
                Ok(Device {
                    id,
                    name: r.get(1)?,
                    online: busy.is_some(),
                    busy: busy == Some(true),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        if org.role == "owner" {
            let mut members = db.prepare_cached("SELECT id,name,role FROM members JOIN accounts ON account=id WHERE org=? ORDER BY id")?;
            org.members = members
                .query_map([org.id], |r| {
                    Ok(Member {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        role: r.get(2)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
        }
    }
    Ok(Json(Profile { id, name, orgs }))
}

async fn login(State(app): State<App>, Json(input): Json<Credentials>) -> Result<Response> {
    let permit = app.capacity(&input.name)?;
    let (id, hash): (i64, String) = app
        .db
        .lock()
        .map_err(|_| INTERNAL)?
        .query_row(
            "SELECT id,password FROM accounts WHERE name=?",
            [input.name.trim()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or(AUTH)?;
    let checked = password_task(permit, move || {
        if !matches_password(&input.password, &hash)? {
            return Err(AUTH);
        }
        Ok(hash)
    })
    .await?;
    let db = app.db.lock().map_err(|_| INTERNAL)?;
    // A concurrent password change can complete while verification runs.
    if !db.query_row(
        "SELECT password=? FROM accounts WHERE id=?",
        params![checked, id],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(AUTH);
    }
    app.attempts
        .lock()
        .map_err(|_| INTERNAL)?
        .remove(&input.name.trim().to_ascii_lowercase());
    new_session(&db, id)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PasswordChange {
    current_password: String,
    new_password: String,
}

async fn change_password(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<PasswordChange>,
) -> Result<Response> {
    let (id, name, hash): (_, String, String) = {
        let db = app.db.lock().map_err(|_| INTERNAL)?;
        let id = account(&db, &headers)?;
        db.query_row("SELECT name,password FROM accounts WHERE id=?", [id], |r| {
            Ok((id, r.get(0)?, r.get(1)?))
        })?
    };
    validate_password(&input.new_password)?;
    if input.current_password == input.new_password {
        return Err(Error(StatusCode::BAD_REQUEST, "新密码应与当前密码不同"));
    }
    let replacement = password_task(app.capacity(&name)?, move || {
        if !matches_password(&input.current_password, &hash)? {
            return Err(Error(StatusCode::FORBIDDEN, "当前密码不正确"));
        }
        hash_password(&input.new_password)
    })
    .await?;
    let mut db = app.db.lock().map_err(|_| INTERNAL)?;
    let tx = db.transaction()?;
    if account(&tx, &headers)? != id {
        return Err(AUTH);
    }
    tx.execute(
        "UPDATE accounts SET password=? WHERE id=?",
        params![replacement, id],
    )?;
    tx.execute("DELETE FROM sessions WHERE account=?", [id])?;
    tx.commit()?;
    Ok(clear_cookie())
}

async fn logout(State(app): State<App>, headers: HeaderMap) -> Result<Response> {
    app.db
        .lock()
        .map_err(|_| INTERNAL)?
        .execute("DELETE FROM sessions WHERE token=?", [session(&headers)?])?;
    Ok(clear_cookie())
}

fn clear_cookie() -> Response {
    (
        [(
            header::SET_COOKIE,
            "raydesk=; HttpOnly; Path=/; SameSite=Strict; Max-Age=0",
        )],
        StatusCode::NO_CONTENT,
    )
        .into_response()
}

async fn boundary(
    State(origin): State<Option<String>>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Result<Response> {
    use axum::http::{HeaderValue, uri::Authority};
    let blocked = Error(StatusCode::FORBIDDEN, "请求来源无效");
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<Authority>().ok())
        .ok_or(Error(StatusCode::FORBIDDEN, "主机名无效"))?;
    let expected = match &origin {
        Some(public) if public == &format!("https://{host}") => public.clone(),
        None if matches!(host.host(), "127.0.0.1" | "[::1]" | "localhost") => {
            format!("http://{host}")
        }
        _ => return Err(blocked),
    };
    if req
        .headers()
        .get(header::ORIGIN)
        .is_some_and(|v| v != expected.as_str())
    {
        return Err(blocked);
    }
    let mut response = next.run(req).await;
    let headers = response.headers_mut();
    if origin.is_some()
        && let Some(cookie) = headers.get_mut(header::SET_COOKIE)
    {
        let secure = format!("{}; Secure", cookie.to_str().map_err(|_| INTERNAL)?);
        *cookie = HeaderValue::from_str(&secure).map_err(|_| INTERNAL)?;
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(
        "default-src 'self'; connect-src 'self'; img-src 'self' blob:; media-src 'self' blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'"
    ));
    Ok(response)
}

impl App {
    fn capacity(&self, name: &str) -> Result<tokio::sync::OwnedSemaphorePermit> {
        const BUSY: Error = Error(StatusCode::TOO_MANY_REQUESTS, "尝试次数过多，请稍后再试");
        let mut attempts = self.attempts.lock().map_err(|_| INTERNAL)?;
        let now = now();
        attempts.retain(|_, (start, _)| *start + 60 > now);
        if attempts.len() >= 1024 || name.len() > 128 {
            return Err(BUSY);
        }
        let entry = attempts
            .entry(name.trim().to_ascii_lowercase())
            .or_insert((now, 0));
        if entry.1 >= 8 {
            return Err(BUSY);
        }
        entry.1 += 1;
        self.hashing.clone().try_acquire_owned().map_err(|_| BUSY)
    }
}
