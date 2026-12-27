use super::*;
use axum::extract::{
    Path, WebSocketUpgrade,
    ws::{Message, WebSocket},
};
use serde_json::Value;
use std::collections::{HashMap, hash_map::Entry};
use tokio::{
    sync::oneshot,
    time::{Duration, Instant, interval, timeout},
};

pub(super) type Hosts = Arc<Mutex<HashMap<i64, Option<oneshot::Sender<Call>>>>>;
pub(super) struct Call {
    socket: WebSocket,
    session: [u8; 32],
    name: String,
}

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/api/host", get(host).delete(unpair))
        .route("/api/control/{device}", get(control))
}

fn upgrade(ws: WebSocketUpgrade) -> WebSocketUpgrade {
    ws.max_message_size(65536).max_frame_size(65536)
}

fn host_key(headers: &HeaderMap) -> Result<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .filter(|s| !s.is_empty())
        .ok_or(AUTH)
}

async fn unpair(State(app): State<App>, headers: HeaderMap) -> Result<StatusCode> {
    let token = digest(host_key(&headers)?);
    app.db
        .lock()
        .map_err(|_| INTERNAL)?
        .execute("DELETE FROM devices WHERE token=?", [token])?;
    Ok(StatusCode::NO_CONTENT)
}

async fn host(
    State(app): State<App>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    let key = host_key(&headers)?;
    let device = app
        .db
        .lock()
        .map_err(|_| INTERNAL)?
        .query_row("SELECT id FROM devices WHERE token=?", [digest(key)], |r| {
            r.get(0)
        })
        .optional()?
        .ok_or(AUTH)?;
    Ok(upgrade(ws).on_upgrade(move |mut socket| async move {
        let (tx, rx) = oneshot::channel();
        match app.hosts.lock().unwrap().entry(device) {
            Entry::Occupied(_) => return,
            Entry::Vacant(entry) => {
                entry.insert(Some(tx));
            }
        }
        app.host_ready.notify_waiters();
        let guard = Host { app, device };
        if send(&mut socket, json!({"type":"ready"})).await.is_some()
            && let Some(mut call) = guard.wait_for_viewer(&mut socket, rx).await
        {
            guard.connect(&mut socket, &mut call).await;
            drop(guard);
            let _ = timeout(
                Duration::from_secs(1),
                call.socket.send(Message::Close(None)),
            )
            .await;
        }
        let _ = timeout(Duration::from_secs(1), socket.send(Message::Close(None))).await;
    }))
}

struct Host {
    app: App,
    device: i64,
}

impl Drop for Host {
    fn drop(&mut self) {
        self.app.hosts.lock().unwrap().remove(&self.device);
    }
}

fn viewer(db: &Connection, device: i64, session: [u8; 32]) -> Result<String> {
    db.query_row(
        "SELECT a.name FROM devices d JOIN members m ON m.org=d.org
        JOIN sessions s ON s.account=m.account JOIN accounts a ON a.id=s.account
        WHERE d.id=? AND s.token=? AND s.expires>?",
        params![device, session, now()],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(Error(StatusCode::FORBIDDEN, "没有这台设备的访问权限"))
}

async fn control(
    State(app): State<App>,
    Path(device): Path<i64>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    let session = session(&headers)?;
    let name = {
        let db = app.db.lock().map_err(|_| INTERNAL)?;
        viewer(&db, device, session)?
    };
    // Each connection consumes a registration. Allow a brief gap while the
    // host releases the previous desktop and opens a new signaling socket.
    let tx = timeout(Duration::from_secs(1), async {
        loop {
            let ready = app.host_ready.notified();
            if let Some(slot) = app.hosts.lock().unwrap().get_mut(&device) {
                return slot
                    .take()
                    .ok_or(Error(StatusCode::CONFLICT, "已有成员正在使用这台设备"));
            }
            ready.await;
        }
    })
    .await
    .map_err(|_| Error(StatusCode::NOT_FOUND, "设备离线"))??;
    Ok(upgrade(ws).on_upgrade(move |socket| async move {
        let _ = tx.send(Call {
            socket,
            session,
            name,
        });
    }))
}

async fn send(ws: &mut WebSocket, value: Value) -> Option<()> {
    send_message(ws, Message::Text(value.to_string().into())).await
}

async fn send_message(ws: &mut WebSocket, m: Message) -> Option<()> {
    timeout(Duration::from_secs(3), ws.send(m)).await.ok()?.ok()
}

fn text(msg: Option<std::result::Result<Message, axum::Error>>) -> Option<Option<Value>> {
    match msg?.ok()? {
        Message::Ping(_) | Message::Pong(_) => Some(None),
        Message::Text(s) => Some(Some(serde_json::from_str(&s).ok()?)),
        _ => None,
    }
}

impl Host {
    async fn wait_for_viewer(
        &self,
        ws: &mut WebSocket,
        mut rx: oneshot::Receiver<Call>,
    ) -> Option<Call> {
        let mut ticks = interval(Duration::from_secs(2));
        let mut last = Instant::now();
        loop {
            tokio::select! {
                result = &mut rx => return result.ok(),
                msg = ws.recv() => {
                    if text(msg)?.is_some() {return None}
                    last=Instant::now();
                }
                _ = ticks.tick() => {
                    self.app.db.lock().ok()?.query_row("SELECT 1 FROM devices WHERE id=?",[self.device],|_|Ok(())).ok()?;
                    if last.elapsed() > Duration::from_secs(15) {return None}
                    send_message(ws,Message::Ping(Default::default())).await?;
                }
            }
        }
    }

    fn allowed(&self, call: &Call) -> Option<()> {
        let db = self.app.db.lock().ok()?;
        viewer(&db, self.device, call.session).ok().map(|_| ())
    }

    async fn connect(&self, host: &mut WebSocket, call: &mut Call) -> Option<()> {
        self.allowed(call)?;
        send(host, json!({"type":"request","user":call.name})).await?;
        let mut ticks = interval(Duration::from_secs(1));
        let start = Instant::now();
        let mut last = [start; 2];
        let mut accepted = false;
        let mut signals = 0;
        loop {
            let (from, msg) = tokio::select! {
                msg = host.recv() => (0,msg),
                msg = call.socket.recv() => (1,msg),
                _ = ticks.tick() => {
                    self.allowed(call)?;
                    if (!accepted && start.elapsed()>Duration::from_secs(60))
                        || last.iter().any(|t|t.elapsed()>Duration::from_secs(15)) {return None}
                    for socket in [&mut *host,&mut call.socket] {
                        send_message(socket,Message::Ping(Default::default())).await?;
                    }
                    continue;
                }
            };
            last[from] = Instant::now();
            let Some(value) = text(msg)? else { continue };
            let kind = value.get("type")?.as_str()?;
            if !accepted {
                if from != 0 || kind != "accept" {
                    return None;
                }
                self.allowed(call)?;
                accepted = true;
                for socket in [&mut *host, &mut call.socket] {
                    send(socket, self.app.config.start()).await?;
                }
            } else {
                signals += 1;
                if signals > 256
                    || !matches!(
                        (from, kind),
                        (0, "answer") | (1, "offer") | (_, "candidate")
                    )
                {
                    return None;
                }
                if from == 0 {
                    send(&mut call.socket, value).await?
                } else {
                    send(host, value).await?
                }
            }
        }
    }
}

impl Config {
    fn start(&self) -> Value {
        use hmac::{Hmac, Mac};
        let mut servers = Vec::new();
        for url in &self.ice_urls {
            let mut server = json!({"urls":[url]});
            if url.starts_with("turn") {
                let username = format!("{}:{}", now() + 3600, token());
                let mut mac = Hmac::<sha1::Sha1>::new_from_slice(
                    self.turn_secret.as_ref().unwrap().as_bytes(),
                )
                .unwrap();
                mac.update(username.as_bytes());
                server["username"] = Value::String(username);
                server["credential"] = Value::String(
                    base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes()),
                );
            }
            servers.push(server);
        }
        json!({"type":"start","iceServers":servers,"relay":self.relay_only})
    }
}
