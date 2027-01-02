#[macro_use]
extern crate rust_i18n;

mod attempts;
mod devices;
mod language;
mod orgs;
pub mod relay;
mod signal;
mod web;

use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use axum::{
    Extension, Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use language::{ErrorKey, requested_locale, translate_error};
use rand::{RngCore, rngs::OsRng};
use raydesk_shared::{
    CreatedEntity, Credentials, Device, Guest, Member, Org, PasswordChange, Profile, Role,
    validate_account_name, validate_password,
};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::{
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicI64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

i18n!("../../locales", fallback = "en");

pub trait Clock: Send + Sync + 'static {
    fn unix_seconds(&self) -> i64;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn unix_seconds(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64
    }
}

#[derive(Clone)]
pub struct ManualClock {
    now: Arc<AtomicI64>,
}

impl ManualClock {
    pub fn new(unix_seconds: i64) -> Self {
        Self {
            now: Arc::new(AtomicI64::new(unix_seconds)),
        }
    }

    pub fn advance(&self, seconds: i64) {
        self.now.fetch_add(seconds, Ordering::SeqCst);
    }

    pub fn set(&self, unix_seconds: i64) {
        self.now.store(unix_seconds, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn unix_seconds(&self) -> i64 {
        self.now.load(Ordering::SeqCst)
    }
}

pub struct Config {
    pub db: PathBuf,
    pub origin: Option<String>,
    pub relay_listen: Option<SocketAddr>,
    pub public_ip: Option<String>,
    pub relay_only: bool,
    pub server_key: Option<String>,
    pub clock: Arc<dyn Clock>,
}

impl Config {
    pub fn local(db: &Path) -> Self {
        Self {
            db: db.into(),
            origin: None,
            relay_listen: None,
            public_ip: None,
            relay_only: false,
            server_key: None,
            clock: Arc::new(SystemClock),
        }
    }

    pub fn with_clock(mut self, clock: impl Clock) -> Self {
        self.clock = Arc::new(clock);
        self
    }
}

#[derive(Clone)]
struct App {
    db: Arc<Mutex<Connection>>,
    hosts: signal::HostRegistry,
    relay: Option<relay::RelayHub>,
    auth_changed: Arc<tokio::sync::watch::Sender<u64>>,
    config: Arc<Config>,
    attempts: Arc<Mutex<attempts::Attempts>>,
    /// The minute in which machines were registered last, and how many.
    registered: Arc<Mutex<(i64, u32)>>,
    hashing: Arc<tokio::sync::Semaphore>,
}

pub fn router(config: Config) -> anyhow::Result<Router> {
    if let Some(origin) = &config.origin {
        let value: axum::http::Uri = origin.parse()?;
        anyhow::ensure!(
            matches!(value.scheme_str(), Some("http" | "https"))
                && origin.split("://").nth(1) == value.authority().map(|v| v.as_str())
                && !origin.contains('@'),
            "RAYDESK_ORIGIN must be http://host[:port] or https://host[:port] without a trailing slash"
        );
    }
    if let Some(public_ip) = &config.public_ip {
        relay::validate_public_ip(public_ip)?;
    }
    anyhow::ensure!(
        !config.relay_only || config.relay_listen.is_some(),
        "relay-only mode requires RAYDESK_RELAY_LISTEN"
    );
    anyhow::ensure!(
        !(config
            .relay_listen
            .is_some_and(|addr| addr.ip().is_unspecified())
            && config.origin.is_some()
            && config.public_ip.is_none()),
        "RAYDESK_PUBLIC_IP is required when RAYDESK_RELAY_LISTEN is unspecified with RAYDESK_ORIGIN"
    );
    let relay = match config.relay_listen {
        Some(listen) => Some(relay::RelayHub::start(
            listen,
            config.public_ip.as_deref(),
            Arc::clone(&config.clock),
        )?),
        None => None,
    };
    let db = open_database(&config.db)?;
    number_devices(&db)?;
    db.execute_batch(include_str!("schema.sql"))?;
    let origin = config.origin.clone();
    let (auth_changed, _) = tokio::sync::watch::channel(0u64);
    let app = App {
        attempts: Default::default(),
        registered: Default::default(),
        hashing: Arc::new(tokio::sync::Semaphore::new(4)),
        config: Arc::new(config),
        db: Arc::new(Mutex::new(db)),
        hosts: Default::default(),
        relay,
        auth_changed: Arc::new(auth_changed),
    };
    Ok(Router::new()
        .route("/api/guest", post(guest))
        .route("/api/register", post(register))
        .route("/api/login", post(login))
        .route("/api/password", post(change_password))
        .route("/api/logout", post(logout))
        .route("/api/me", get(me))
        .route("/api/session", get(current_session))
        .merge(web::routes())
        .merge(language::routes())
        .merge(orgs::routes())
        .merge(devices::routes())
        .merge(signal::routes())
        .layer(axum::extract::DefaultBodyLimit::max(8192))
        .layer(axum::middleware::from_fn_with_state(origin, boundary))
        .layer(axum::middleware::from_fn(translate_error))
        .with_state(app))
}

/// Creates a missing database for its owner alone. SQLite gives its journals the same mode.
fn open_database(path: &Path) -> anyhow::Result<Connection> {
    #[cfg(unix)]
    if path != Path::new(":memory:") {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(path)?;
    }
    Ok(Connection::open(path)?)
}

/// In databases of earlier versions machines have small numbers and always an organization.
fn number_devices(db: &Connection) -> rusqlite::Result<()> {
    let has = |column| db.prepare(&format!("SELECT {column} FROM devices")).is_ok();
    if !has("id") || has("seen") {
        return Ok(());
    }
    db.execute_batch("BEGIN")?;
    if !has("account") {
        // Nothing says who enrolled a machine. In an organization of one person it counts as
        // theirs. Elsewhere nobody gets access without the secret of the machine.
        db.execute_batch(
            "ALTER TABLE devices ADD COLUMN account INTEGER REFERENCES accounts;
            UPDATE devices SET account=(SELECT account FROM members WHERE org=devices.org)
            WHERE (SELECT count(*) FROM members WHERE org=devices.org)=1;",
        )?;
    }
    db.execute_batch(
        "ALTER TABLE devices RENAME TO old_devices;
        DROP INDEX device_organization;",
    )?;
    db.execute_batch(include_str!("schema.sql"))?;
    db.execute_batch(
        "INSERT INTO devices SELECT 100000000+abs(random()%900000000),org,name,token,account,0
        FROM old_devices;
        DROP TABLE old_devices;
        COMMIT;",
    )
}

/// A refusal, with the key of the text that explains it.
struct Error(StatusCode, &'static str);
type Result<T> = std::result::Result<T, Error>;
const KEY: Error = Error(StatusCode::FORBIDDEN, "error.server.key");
const AUTH: Error = Error(StatusCode::UNAUTHORIZED, "error.account.signed_out");
const DAY: i64 = 86400;
const INTERNAL: Error = Error(StatusCode::INTERNAL_SERVER_ERROR, "error.server.internal");

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Extension(ErrorKey(self.1))).into_response()
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        eprintln!("database error: {error}");
        INTERNAL
    }
}

fn bad_request(message: &'static str) -> Error {
    Error(StatusCode::BAD_REQUEST, message)
}

fn parse_role(raw: String) -> rusqlite::Result<Role> {
    raw.parse().map_err(|err: &'static str| {
        rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, err.into())
    })
}

fn token() -> String {
    let mut bytes = [0; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn digest(value: &str) -> [u8; 32] {
    Sha256::digest(value).into()
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let cookies = headers.get(header::COOKIE)?.to_str().ok()?;
    let mut pairs = cookies.split(';').filter_map(|c| c.trim().split_once('='));
    pairs.find_map(|(key, value)| (key == name).then_some(value))
}

fn session(headers: &HeaderMap) -> Result<[u8; 32]> {
    cookie(headers, "raydesk").map(digest).ok_or(AUTH)
}

fn account(db: &Connection, headers: &HeaderMap, now: i64) -> Result<i64> {
    db.query_row(
        "SELECT account FROM sessions WHERE token=? AND expires>?",
        params![session(headers)?, now],
        |row| row.get(0),
    )
    .optional()?
    .ok_or(AUTH)
}

fn new_session(db: &Connection, id: i64, now: i64, remember: bool) -> Result<Response> {
    let secret = token();
    let age = if remember { 30 } else { 1 } * DAY;
    db.execute("DELETE FROM sessions WHERE expires<=?", [now])?;
    db.execute(
        "INSERT INTO sessions VALUES (?,?,?)",
        params![digest(&secret), id, now + age],
    )?;
    let value = format!("raydesk={secret}; HttpOnly; Path=/; SameSite=Strict; Max-Age={age}");
    Ok(([(header::SET_COOKIE, value)], Json(CreatedEntity { id })).into_response())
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

async fn password_task<T: Send + 'static>(
    permit: tokio::sync::OwnedSemaphorePermit,
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let result = work();
        raydesk_shared::release_idle_memory();
        result
    })
    .await
    .map_err(|_| INTERNAL)?
}

/// Turns away callers without this server's key before they cost a password check or a try.
fn check_server_key(app: &App, given: Option<&str>) -> Result<()> {
    // Comparing digests keeps the time of a refusal from revealing how much of a guess was right.
    if let Some(key) = &app.config.server_key
        && given.map(digest) != Some(digest(key))
    {
        return Err(KEY);
    }
    Ok(())
}

/// Lets callers without an account in. The pass proves the key without containing it.
async fn guest(State(app): State<App>, Json(input): Json<Guest>) -> Result<Response> {
    check_server_key(&app, input.server_key.as_deref())?;
    let value = format!(
        "raydesk-key={}; HttpOnly; Path=/; SameSite=Strict; Max-Age={}",
        app.pass(),
        365 * DAY
    );
    Ok(([(header::SET_COOKIE, value)], StatusCode::NO_CONTENT).into_response())
}

async fn register(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Credentials>,
) -> Result<Response> {
    check_server_key(&app, input.server_key.as_deref())?;
    let name = validate_account_name(&input.name).map_err(bad_request)?;
    validate_password(&input.password).map_err(bad_request)?;
    let hash = password_task(app.capacity(name)?, move || hash_password(&input.password)).await?;
    let now = app.now();
    let mut db = app.db()?;
    let tx = db.transaction()?;
    if tx.execute(
        "INSERT OR IGNORE INTO accounts(name,password) VALUES (?,?)",
        params![name, hash],
    )? == 0
    {
        return Err(Error(StatusCode::CONFLICT, "error.account.taken"));
    }
    let id = tx.last_insert_rowid();
    let organization = t!(
        "org.first_name",
        locale = &requested_locale(&headers),
        account = name
    );
    tx.execute("INSERT INTO orgs(name) VALUES (?)", [organization])?;
    tx.execute(
        "INSERT INTO members VALUES (?,?,'owner')",
        [tx.last_insert_rowid(), id],
    )?;
    let response = new_session(&tx, id, now, input.remember)?;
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
    let now = app.now();
    let (id, name, mut orgs) = {
        let db = app.db()?;
        let id = account(&db, &headers, now)?;
        let name = db.query_row("SELECT name FROM accounts WHERE id=?", [id], |r| r.get(0))?;
        let mut stmt = db.prepare(
            "SELECT org,name,role FROM members JOIN orgs ON org=id WHERE account=? ORDER BY org",
        )?;
        let mut orgs = stmt
            .query_map([id], |row| {
                Ok(Org {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    role: parse_role(row.get(2)?)?,
                    devices: Vec::new(),
                    members: Vec::new(),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for org in &mut orgs {
            let mut devices = db.prepare_cached(
                "SELECT id,name,account IS ? FROM devices WHERE org=? ORDER BY name COLLATE NOCASE,id",
            )?;
            org.devices = devices
                .query_map([id, org.id], |r| {
                    Ok(Device {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        online: false,
                        busy: false,
                        own: r.get(2)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            if org.role.is_owner() {
                let mut members = db.prepare_cached(
                    "SELECT id,name,role FROM members JOIN accounts ON account=id WHERE org=? ORDER BY id",
                )?;
                org.members = members
                    .query_map([org.id], |r| {
                        Ok(Member {
                            id: r.get(0)?,
                            name: r.get(1)?,
                            role: parse_role(r.get(2)?)?,
                        })
                    })?
                    .collect::<rusqlite::Result<_>>()?;
            }
        }
        (id, name, orgs)
    };

    let statuses = app
        .hosts
        .snapshot(orgs.iter().flat_map(|org| org.devices.iter().map(|d| d.id)));
    for org in &mut orgs {
        for device in &mut org.devices {
            if let Some(status) = statuses.get(&device.id) {
                device.online = status.online;
                device.busy = status.busy;
            }
        }
    }
    Ok(Json(Profile { id, name, orgs }))
}

async fn login(State(app): State<App>, Json(input): Json<Credentials>) -> Result<Response> {
    check_server_key(&app, input.server_key.as_deref())?;
    let permit = app.capacity(&input.name)?;
    let account: Option<(i64, String)> = app
        .db()?
        .query_row(
            "SELECT id,password FROM accounts WHERE name=?",
            [input.name.trim()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (id, checked) = password_task(permit, move || match account {
        Some((id, hash)) if matches_password(&input.password, &hash)? => Ok((id, hash)),
        Some(_) => Err(AUTH),
        // A quick refusal would tell strangers which names have an account.
        None => hash_password(&input.password).and(Err(AUTH)),
    })
    .await?;
    let now = app.now();
    let db = app.db()?;
    // A concurrent password change can complete while verification runs.
    if !db.query_row(
        "SELECT password=? FROM accounts WHERE id=?",
        params![checked, id],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(AUTH);
    }
    app.forget_tries(&input.name)?;
    new_session(&db, id, now, input.remember)
}

async fn change_password(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<PasswordChange>,
) -> Result<Response> {
    let now = app.now();
    let (id, name, hash): (_, String, String) = {
        let db = app.db()?;
        let id = account(&db, &headers, now)?;
        db.query_row("SELECT name,password FROM accounts WHERE id=?", [id], |r| {
            Ok((id, r.get(0)?, r.get(1)?))
        })?
    };
    validate_password(&input.new_password).map_err(bad_request)?;
    if input.current_password == input.new_password {
        return Err(bad_request("error.account.same_password"));
    }
    let replacement = password_task(app.capacity(&name)?, move || {
        if !matches_password(&input.current_password, &hash)? {
            return Err(Error(
                StatusCode::FORBIDDEN,
                "error.account.current_password",
            ));
        }
        hash_password(&input.new_password)
    })
    .await?;
    let now = app.now();
    let mut db = app.db()?;
    let tx = db.transaction()?;
    if account(&tx, &headers, now)? != id {
        return Err(AUTH);
    }
    tx.execute(
        "UPDATE accounts SET password=? WHERE id=?",
        params![replacement, id],
    )?;
    tx.execute("DELETE FROM sessions WHERE account=?", [id])?;
    tx.commit()?;
    app.notify_auth_changed();
    app.forget_tries(&name)?;
    Ok(clear_cookie())
}

async fn logout(State(app): State<App>, headers: HeaderMap) -> Result<Response> {
    app.db()?
        .execute("DELETE FROM sessions WHERE token=?", [session(&headers)?])?;
    app.notify_auth_changed();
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
    let is_ip = |v: &str| v.trim_matches(['[', ']']).parse::<IpAddr>().is_ok();
    let blocked = Error(StatusCode::FORBIDDEN, "error.server.origin");
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<Authority>().ok())
        .ok_or(Error(StatusCode::FORBIDDEN, "error.server.host"))?;
    let expected = match &origin {
        Some(public) if public.split("://").nth(1) == Some(host.as_str()) => public.clone(),
        // Another site can point its own name at this server, but not an IP address.
        None if host.host() == "localhost" || is_ip(host.host()) => format!("http://{host}"),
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
    if expected.starts_with("https:")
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
    fn db(&self) -> Result<MutexGuard<'_, Connection>> {
        self.db.lock().map_err(|_| INTERNAL)
    }

    fn pass(&self) -> String {
        URL_SAFE_NO_PAD.encode(digest(self.config.server_key.as_deref().unwrap_or("")))
    }

    fn check_pass(&self, headers: &HeaderMap) -> Result<()> {
        let known = self.config.server_key.is_none()
            || cookie(headers, "raydesk-key").map(digest) == Some(digest(&self.pass()));
        known.then_some(()).ok_or(KEY)
    }

    fn now(&self) -> i64 {
        self.config.clock.unix_seconds()
    }

    fn notify_auth_changed(&self) {
        self.auth_changed.send_modify(|v| *v = v.wrapping_add(1));
    }

    fn capacity(&self, name: &str) -> Result<tokio::sync::OwnedSemaphorePermit> {
        const BUSY: Error = Error(StatusCode::TOO_MANY_REQUESTS, "error.server.attempts");
        if name.len() > 128 {
            return Err(BUSY);
        }
        // A counted try always pays for a hash, so names cannot be pushed out for free.
        let permit = self.hashing.clone().try_acquire_owned().map_err(|_| BUSY)?;
        let mut attempts = self.attempts.lock().map_err(|_| INTERNAL)?;
        if !attempts.admit(name, self.now()) {
            return Err(BUSY);
        }
        Ok(permit)
    }

    /// The password was right, so earlier tries do not count any more.
    fn forget_tries(&self, name: &str) -> Result<()> {
        self.attempts.lock().map_err(|_| INTERNAL)?.forget(name);
        Ok(())
    }
}
