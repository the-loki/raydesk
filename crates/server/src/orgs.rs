use super::*;
use axum::{extract::Path, routing::delete};
use serde_json::Value;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/api/orgs", post(create))
        .route("/api/orgs/{org}/invites", post(invite))
        .route("/api/join", post(join))
        .route("/api/orgs/{org}/pairings", post(pairing))
        .route("/api/pair", post(pair))
        .route("/api/devices/{id}", post(rename).delete(forget))
        .route("/api/orgs/{org}/members/{user}", delete(remove))
}

const DENIED: Error = Error(StatusCode::FORBIDDEN, "仅组织所有者可执行此操作");

#[derive(Deserialize)]
struct Named {
    name: String,
}

fn label(name: &str) -> Result<&str> {
    let name = name.trim();
    if !(1..=64).contains(&name.chars().count()) || name.chars().any(char::is_control) {
        return Err(Error(
            StatusCode::BAD_REQUEST,
            "名称需要 1 到 64 个可见字符",
        ));
    }
    Ok(name)
}

fn owner(db: &Connection, headers: &HeaderMap, org: i64) -> Result<()> {
    let user = account(db, headers)?;
    db.query_row(
        "SELECT 1 FROM members WHERE org=? AND account=? AND role='owner'",
        [org, user],
        |_| Ok(()),
    )
    .optional()?
    .ok_or(DENIED)
}

async fn create(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Named>,
) -> Result<Json<Value>> {
    let mut db = app.db.lock().map_err(|_| INTERNAL)?;
    let user = account(&db, &headers)?;
    let tx = db.transaction()?;
    tx.execute("INSERT INTO orgs(name) VALUES (?)", [label(&input.name)?])?;
    let id = tx.last_insert_rowid();
    tx.execute("INSERT INTO members VALUES (?,?,'owner')", [id, user])?;
    tx.commit()?;
    Ok(Json(json!({"id":id})))
}

fn issue(db: &Connection, headers: &HeaderMap, org: i64, kind: &str) -> Result<Json<Value>> {
    owner(db, headers, org)?;
    let code = token();
    let expires = now() + 600;
    db.execute("DELETE FROM codes WHERE expires<=?", [now()])?;
    db.execute(
        "INSERT INTO codes VALUES (?,?,?,?)",
        params![digest(&code), kind, org, expires],
    )?;
    Ok(Json(json!({"code":code, "expires":expires})))
}

async fn invite(
    State(app): State<App>,
    Path(org): Path<i64>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let db = app.db.lock().map_err(|_| INTERNAL)?;
    issue(&db, &headers, org, "invite")
}

#[derive(Deserialize)]
struct Code {
    code: String,
}

fn consume(db: &Connection, code: &str, kind: &str) -> Result<i64> {
    db.query_row(
        "DELETE FROM codes WHERE token=? AND kind=? AND expires>? RETURNING org",
        params![digest(code.trim()), kind, now()],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(Error(StatusCode::BAD_REQUEST, "代码无效、已用或已过期"))
}

async fn join(
    State(app): State<App>,
    headers: HeaderMap,
    Json(code): Json<Code>,
) -> Result<Json<Value>> {
    let mut db = app.db.lock().map_err(|_| INTERNAL)?;
    let user = account(&db, &headers)?;
    let tx = db.transaction()?;
    let org = consume(&tx, &code.code, "invite")?;
    if tx.execute(
        "INSERT OR IGNORE INTO members VALUES (?,?,'member')",
        [org, user],
    )? == 0
    {
        return Err(Error(StatusCode::CONFLICT, "你已加入该组织"));
    }
    tx.commit()?;
    Ok(Json(json!({"id":org})))
}

async fn remove(
    State(app): State<App>,
    Path((org, user)): Path<(i64, i64)>,
    headers: HeaderMap,
) -> Result<StatusCode> {
    let db = app.db.lock().map_err(|_| INTERNAL)?;
    owner(&db, &headers, org)?;
    if db.execute(
        "DELETE FROM members WHERE org=? AND account=? AND role='member'",
        [org, user],
    )? == 0
    {
        return Err(Error(StatusCode::NOT_FOUND, "找不到可移除的成员"));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn pairing(
    State(app): State<App>,
    Path(org): Path<i64>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let db = app.db.lock().map_err(|_| INTERNAL)?;
    issue(&db, &headers, org, "pair")
}

#[derive(Deserialize)]
struct Pair {
    name: String,
    code: String,
}

async fn pair(
    State(app): State<App>,
    Json(input): Json<Pair>,
) -> Result<Json<raydesk_shared::Enrollment>> {
    let mut db = app.db.lock().map_err(|_| INTERNAL)?;
    let tx = db.transaction()?;
    let org = consume(&tx, &input.code, "pair")?;
    let name = label(&input.name)?;
    let secret = token();
    let organization = tx.query_row("SELECT name FROM orgs WHERE id=?", [org], |r| r.get(0))?;
    tx.execute(
        "INSERT INTO devices(org,name,token) VALUES(?,?,?)",
        params![org, name, digest(&secret)],
    )?;
    let id = tx.last_insert_rowid();
    tx.commit()?;
    Ok(Json(raydesk_shared::Enrollment {
        id,
        token: secret,
        organization,
    }))
}

fn device_owner(db: &Connection, headers: &HeaderMap, device: i64) -> Result<()> {
    let org = db
        .query_row("SELECT org FROM devices WHERE id=?", [device], |r| r.get(0))
        .optional()?
        .ok_or(DENIED)?;
    owner(db, headers, org)
}

async fn rename(
    State(app): State<App>,
    Path(device): Path<i64>,
    headers: HeaderMap,
    Json(input): Json<Named>,
) -> Result<StatusCode> {
    let db = app.db.lock().map_err(|_| INTERNAL)?;
    device_owner(&db, &headers, device)?;
    db.execute(
        "UPDATE devices SET name=? WHERE id=?",
        params![label(&input.name)?, device],
    )?;
    Ok(StatusCode::NO_CONTENT)
}

async fn forget(
    State(app): State<App>,
    Path(device): Path<i64>,
    headers: HeaderMap,
) -> Result<StatusCode> {
    let db = app.db.lock().map_err(|_| INTERNAL)?;
    device_owner(&db, &headers, device)?;
    db.execute("DELETE FROM devices WHERE id=?", [device])?;
    Ok(StatusCode::NO_CONTENT)
}
