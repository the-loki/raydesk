use super::*;
use axum::{extract::Path, routing::delete};
use rand::Rng;
use raydesk_shared::{Enrollment, IssuedCode, Named, PairRequest, RedeemCode, validate_label};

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

const DENIED: Error = Error(StatusCode::FORBIDDEN, "error.org.owners_only");

fn owner(db: &Connection, headers: &HeaderMap, org: i64, now: i64) -> Result<()> {
    let user = account(db, headers, now)?;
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
) -> Result<Json<CreatedEntity>> {
    let now = app.now();
    let name = validate_label(&input.name).map_err(bad_request)?;
    let mut db = app.db.lock().map_err(|_| INTERNAL)?;
    let user = account(&db, &headers, now)?;
    let tx = db.transaction()?;
    tx.execute("INSERT INTO orgs(name) VALUES (?)", [name])?;
    let id = tx.last_insert_rowid();
    tx.execute("INSERT INTO members VALUES (?,?,'owner')", [id, user])?;
    tx.commit()?;
    Ok(Json(CreatedEntity { id }))
}

fn issue(
    db: &Connection,
    headers: &HeaderMap,
    org: i64,
    kind: &str,
    now: i64,
) -> Result<Json<IssuedCode>> {
    owner(db, headers, org, now)?;
    let code = token();
    let expires = now + 600;
    db.execute("DELETE FROM codes WHERE expires<=?", [now])?;
    db.execute(
        "INSERT INTO codes VALUES (?,?,?,?)",
        params![digest(&code), kind, org, expires],
    )?;
    Ok(Json(IssuedCode { code, expires }))
}

async fn invite(
    State(app): State<App>,
    Path(org): Path<i64>,
    headers: HeaderMap,
) -> Result<Json<IssuedCode>> {
    let now = app.now();
    let db = app.db.lock().map_err(|_| INTERNAL)?;
    issue(&db, &headers, org, "invite", now)
}

fn consume(db: &Connection, code: &str, kind: &str, now: i64) -> Result<i64> {
    db.query_row(
        "DELETE FROM codes WHERE token=? AND kind=? AND expires>? RETURNING org",
        params![digest(code.trim()), kind, now],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(bad_request("error.org.code"))
}

async fn join(
    State(app): State<App>,
    headers: HeaderMap,
    Json(code): Json<RedeemCode>,
) -> Result<Json<CreatedEntity>> {
    let now = app.now();
    let mut db = app.db.lock().map_err(|_| INTERNAL)?;
    let user = account(&db, &headers, now)?;
    let tx = db.transaction()?;
    let org = consume(&tx, &code.code, "invite", now)?;
    if tx.execute(
        "INSERT OR IGNORE INTO members VALUES (?,?,'member')",
        [org, user],
    )? == 0
    {
        return Err(Error(StatusCode::CONFLICT, "error.org.already_member"));
    }
    tx.commit()?;
    Ok(Json(CreatedEntity { id: org }))
}

async fn remove(
    State(app): State<App>,
    Path((org, user)): Path<(i64, i64)>,
    headers: HeaderMap,
) -> Result<StatusCode> {
    let now = app.now();
    {
        let db = app.db.lock().map_err(|_| INTERNAL)?;
        owner(&db, &headers, org, now)?;
        if db.execute(
            "DELETE FROM members WHERE org=? AND account=? AND role='member'",
            [org, user],
        )? == 0
        {
            return Err(Error(StatusCode::NOT_FOUND, "error.org.no_member"));
        }
    }
    app.notify_auth_changed();
    Ok(StatusCode::NO_CONTENT)
}

async fn pairing(
    State(app): State<App>,
    Path(org): Path<i64>,
    headers: HeaderMap,
) -> Result<Json<IssuedCode>> {
    let now = app.now();
    let db = app.db.lock().map_err(|_| INTERNAL)?;
    issue(&db, &headers, org, "pair", now)
}

/// Stores a machine under a number that is hard to guess and easy to type.
pub(super) fn add_device(
    db: &Connection,
    org: Option<i64>,
    name: &str,
    account: Option<i64>,
    now: i64,
) -> Result<(i64, String)> {
    let secret = token();
    loop {
        let id = OsRng.gen_range(100_000_000..1_000_000_000);
        let added = db.execute(
            "INSERT INTO devices VALUES(?,?,?,?,?,?) ON CONFLICT(id) DO NOTHING",
            params![id, org, name, digest(&secret), account, now],
        )?;
        if added == 1 {
            return Ok((id, secret));
        }
    }
}

/// Enrolls a machine for the account that is signed in on it. A code alone speaks for its issuer,
/// who owns the organization. A machine that the server knows keeps its number.
async fn pair(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<PairRequest>,
) -> Result<Json<Enrollment>> {
    let now = app.now();
    let mut db = app.db.lock().map_err(|_| INTERNAL)?;
    let tx = db.transaction()?;
    let org = consume(&tx, &input.code, "pair", now)?;
    let name = validate_label(&input.name).map_err(bad_request)?;
    let user: i64 = if session(&headers).is_ok() {
        account(&tx, &headers, now)?
    } else {
        tx.query_row(
            "SELECT account FROM members WHERE org=? AND role='owner'",
            [org],
            |r| r.get(0),
        )?
    };
    let organization = tx.query_row("SELECT name FROM orgs WHERE id=?", [org], |r| r.get(0))?;
    let account = tx.query_row("SELECT name FROM accounts WHERE id=?", [user], |r| r.get(0))?;
    let (id, token) = match signal::host_key(&headers) {
        Ok(known) => {
            let token = digest(known);
            let taken = tx.query_row(
                "SELECT org IS NOT NULL FROM devices WHERE token=?",
                [token],
                |r| r.get(0),
            );
            // Whoever got hold of the secret must not take the machine in elsewhere.
            if taken.optional()?.ok_or(AUTH)? {
                return Err(Error(StatusCode::CONFLICT, "error.device.enrolled"));
            }
            let id = tx.query_row(
                "UPDATE devices SET org=?,name=?,account=? WHERE token=? RETURNING id",
                params![org, name, user, token],
                |r| r.get(0),
            )?;
            (id, known.to_owned())
        }
        Err(_) => add_device(&tx, Some(org), name, Some(user), now)?,
    };
    tx.commit()?;
    // It returns at once and learns where it belongs.
    app.hosts.evict(id);
    Ok(Json(Enrollment {
        id,
        token,
        organization,
        account,
    }))
}

fn device_owner(db: &Connection, headers: &HeaderMap, device: i64, now: i64) -> Result<()> {
    let org = db
        .query_row(
            "SELECT org FROM devices WHERE id=? AND org IS NOT NULL",
            [device],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(DENIED)?;
    owner(db, headers, org, now)
}

async fn rename(
    State(app): State<App>,
    Path(device): Path<i64>,
    headers: HeaderMap,
    Json(input): Json<Named>,
) -> Result<StatusCode> {
    let now = app.now();
    let name = validate_label(&input.name).map_err(bad_request)?;
    let db = app.db.lock().map_err(|_| INTERNAL)?;
    device_owner(&db, &headers, device, now)?;
    db.execute(
        "UPDATE devices SET name=? WHERE id=?",
        params![name, device],
    )?;
    Ok(StatusCode::NO_CONTENT)
}

async fn forget(
    State(app): State<App>,
    Path(device): Path<i64>,
    headers: HeaderMap,
) -> Result<StatusCode> {
    let now = app.now();
    {
        let db = app.db.lock().map_err(|_| INTERNAL)?;
        device_owner(&db, &headers, device, now)?;
        db.execute("DELETE FROM devices WHERE id=?", [device])?;
    }
    app.hosts.evict(device);
    Ok(StatusCode::NO_CONTENT)
}
