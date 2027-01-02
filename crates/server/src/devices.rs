//! The machines that the server knows, with or without an organization.
use super::*;
use crate::orgs::{DENIED, consume, owner};
use axum::extract::Path;
use rand::Rng;
use raydesk_shared::{Enrollment, Named, PairRequest, validate_label};

const REGISTRATIONS_PER_MINUTE: u32 = 60;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/api/host", post(register).delete(unpair))
        .route("/api/pair", post(enroll))
        .route("/api/devices/{id}", post(rename).delete(forget))
}

/// The secret of the machine that calls.
pub(super) fn machine_key(headers: &HeaderMap) -> Result<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .filter(|s| !s.is_empty())
        .ok_or(AUTH)
}

/// Notes that a machine is here. Returns its number, its organization and the account that
/// enrolled it.
pub(super) fn arrives(db: &Connection, key: &str, now: i64) -> Result<(i64, String, String)> {
    db.query_row(
        "UPDATE devices SET seen=? WHERE token=? RETURNING id,
        coalesce((SELECT name FROM orgs WHERE id=org),''),
        coalesce((SELECT name FROM accounts WHERE id=account),'')",
        params![now, digest(key)],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .optional()?
    .ok_or(Error(StatusCode::UNAUTHORIZED, "error.device.unknown"))
}

/// Stores a machine under a number that is hard to guess and easy to type.
fn add_device(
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

/// Gives a machine a number without asking for an account.
async fn register(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Named>,
) -> Result<Json<Enrollment>> {
    let now = app.now();
    let name = validate_label(&input.name).map_err(bad_request)?;
    let db = app.db()?;
    if account(&db, &headers, now).is_err() {
        app.check_pass(&headers)?;
    }
    {
        let mut registered = app.registered.lock().map_err(|_| INTERNAL)?;
        if registered.0 != now / 60 {
            *registered = (now / 60, 0);
        }
        if registered.1 == REGISTRATIONS_PER_MINUTE {
            return Err(Error(
                StatusCode::TOO_MANY_REQUESTS,
                "error.server.attempts",
            ));
        }
        registered.1 += 1;
    }
    db.execute(
        "DELETE FROM devices WHERE org IS NULL AND seen<?",
        [now - 365 * DAY],
    )?;
    let (id, token) = add_device(&db, None, name, None, now)?;
    Ok(Json(Enrollment {
        id,
        token,
        organization: String::new(),
        account: String::new(),
    }))
}

async fn unpair(State(app): State<App>, headers: HeaderMap) -> Result<StatusCode> {
    let token = digest(machine_key(&headers)?);
    let deleted: Option<i64> = app
        .db()?
        .query_row(
            "DELETE FROM devices WHERE token=? RETURNING id",
            [token],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(device) = deleted {
        app.hosts.evict(device);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Enrolls a machine for the account that is signed in on it. A code alone speaks for its issuer,
/// who owns the organization. A machine that the server knows keeps its number.
async fn enroll(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<PairRequest>,
) -> Result<Json<Enrollment>> {
    let now = app.now();
    let mut db = app.db()?;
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
    let (id, token) = match machine_key(&headers) {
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
    let db = app.db()?;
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
        let db = app.db()?;
        device_owner(&db, &headers, device, now)?;
        db.execute("DELETE FROM devices WHERE id=?", [device])?;
    }
    app.hosts.evict(device);
    Ok(StatusCode::NO_CONTENT)
}
