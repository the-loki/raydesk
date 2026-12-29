use super::*;
use axum::extract::{
    Path, WebSocketUpgrade,
    ws::{Message, WebSocket},
};
use raydesk_shared::signal::{IceServer, SignalMessage};
use std::collections::{HashMap, hash_map::Entry};
use tokio::{
    sync::{Notify, oneshot},
    time::{Duration, Instant, interval, timeout},
};

const RECONNECT_WAIT: Duration = Duration::from_secs(1);
const IDLE_POLL_INTERVAL: Duration = Duration::from_secs(2);
const ACTIVE_CHECK_INTERVAL: Duration = Duration::from_secs(1);
const CONSENT_TIMEOUT: Duration = Duration::from_secs(60);
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_RELAY_MESSAGES: usize = 256;

pub(super) struct Call {
    socket: WebSocket,
    session: [u8; 32],
    name: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct HostStatus {
    pub online: bool,
    pub busy: bool,
}

#[derive(Clone, Default)]
pub(super) struct HostRegistry {
    inner: Arc<Mutex<RegistryInner>>,
    ready: Arc<Notify>,
}

#[derive(Default)]
struct RegistryInner {
    next_generation: u64,
    entries: HashMap<i64, HostEntry>,
}

struct HostEntry {
    generation: u64,
    slot: Option<oneshot::Sender<Call>>,
    evict: Option<oneshot::Sender<()>>,
}

pub(super) struct RegisteredHost {
    calls: oneshot::Receiver<Call>,
    evicted: oneshot::Receiver<()>,
    _guard: RegistrationGuard,
}

struct RegistrationGuard {
    registry: HostRegistry,
    device: i64,
    generation: u64,
}

impl Drop for RegistrationGuard {
    fn drop(&mut self) {
        let mut inner = self.registry.inner.lock().unwrap();
        if inner
            .entries
            .get(&self.device)
            .is_some_and(|entry| entry.generation == self.generation)
        {
            inner.entries.remove(&self.device);
        }
    }
}

impl HostRegistry {
    pub(super) fn register(&self, device: i64) -> Option<RegisteredHost> {
        let (call_tx, calls) = oneshot::channel();
        let (evict_tx, evicted) = oneshot::channel();
        let generation = {
            let mut inner = self.inner.lock().unwrap();
            let next_gen = inner.next_generation.wrapping_add(1);
            match inner.entries.entry(device) {
                Entry::Occupied(_) => return None,
                Entry::Vacant(entry) => {
                    entry.insert(HostEntry {
                        generation: next_gen,
                        slot: Some(call_tx),
                        evict: Some(evict_tx),
                    });
                }
            }
            inner.next_generation = next_gen;
            next_gen
        };
        self.ready.notify_waiters();
        Some(RegisteredHost {
            calls,
            evicted,
            _guard: RegistrationGuard {
                registry: self.clone(),
                device,
                generation,
            },
        })
    }

    pub(super) fn snapshot(&self, ids: impl IntoIterator<Item = i64>) -> HashMap<i64, HostStatus> {
        let inner = self.inner.lock().unwrap();
        ids.into_iter()
            .filter_map(|id| {
                let entry = inner.entries.get(&id)?;
                Some((
                    id,
                    HostStatus {
                        online: true,
                        busy: entry.slot.is_none(),
                    },
                ))
            })
            .collect()
    }

    pub(super) async fn claim(
        &self,
        device: i64,
        wait: Duration,
    ) -> std::result::Result<oneshot::Sender<Call>, Error> {
        // Each connection consumes a registration. Allow a brief gap while the
        // host releases the previous desktop and opens a new signaling socket.
        timeout(wait, async {
            loop {
                let notified = self.ready.notified();
                if let Some(entry) = self.inner.lock().unwrap().entries.get_mut(&device) {
                    return entry
                        .slot
                        .take()
                        .ok_or(Error(StatusCode::CONFLICT, "已有成员正在使用这台设备"));
                }
                notified.await;
            }
        })
        .await
        .map_err(|_| Error(StatusCode::NOT_FOUND, "设备离线"))?
    }

    pub(super) fn evict(&self, device: i64) -> bool {
        let removed = self.inner.lock().unwrap().entries.remove(&device);
        if let Some(mut entry) = removed {
            if let Some(evict) = entry.evict.take() {
                let _ = evict.send(());
            }
            true
        } else {
            false
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PeerSide {
    Host,
    Viewer,
}

impl PeerSide {
    fn index(self) -> usize {
        match self {
            Self::Host => 0,
            Self::Viewer => 1,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum RelayStep {
    Approved,
    Forward(PeerSide, SignalMessage),
}

struct SignalRelay {
    start: Instant,
    last_seen: [Instant; 2],
    accepted: bool,
    terminated: bool,
    relayed: usize,
}

impl SignalRelay {
    fn new(now: Instant) -> Self {
        Self {
            start: now,
            last_seen: [now; 2],
            accepted: false,
            terminated: false,
            relayed: 0,
        }
    }

    fn touch(&mut self, side: PeerSide, now: Instant) {
        self.last_seen[side.index()] = now;
    }

    fn alive(&self, now: Instant) -> bool {
        if self.terminated {
            return false;
        }
        let consent_ok =
            self.accepted || now.saturating_duration_since(self.start) <= CONSENT_TIMEOUT;
        let heartbeat_ok = self
            .last_seen
            .iter()
            .all(|seen| now.saturating_duration_since(*seen) <= HEARTBEAT_TIMEOUT);
        consent_ok && heartbeat_ok
    }

    fn handle(&mut self, from: PeerSide, message: SignalMessage) -> Option<RelayStep> {
        if self.terminated {
            return None;
        }
        if !self.accepted {
            if from != PeerSide::Host || message != SignalMessage::Accept {
                self.terminated = true;
                return None;
            }
            self.accepted = true;
            return Some(RelayStep::Approved);
        }
        self.relayed += 1;
        if self.relayed > MAX_RELAY_MESSAGES {
            self.terminated = true;
            return None;
        }
        match (from, message) {
            (
                PeerSide::Host,
                msg @ (SignalMessage::Answer { .. } | SignalMessage::Candidate { .. }),
            ) => Some(RelayStep::Forward(PeerSide::Viewer, msg)),
            (
                PeerSide::Viewer,
                msg @ (SignalMessage::Offer { .. } | SignalMessage::Candidate { .. }),
            ) => Some(RelayStep::Forward(PeerSide::Host, msg)),
            _ => {
                self.terminated = true;
                None
            }
        }
    }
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
    let deleted: Option<i64> = app
        .db
        .lock()
        .map_err(|_| INTERNAL)?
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
        let Some(mut registration) = app.hosts.register(device) else {
            return;
        };
        let session = HostSession { app, device };
        if send_signal(&mut socket, &SignalMessage::Ready)
            .await
            .is_some()
            && let Some(mut call) = session
                .wait_for_viewer(
                    &mut socket,
                    &mut registration.calls,
                    &mut registration.evicted,
                )
                .await
        {
            session
                .connect(&mut socket, &mut call, &mut registration.evicted)
                .await;
            drop(registration);
            let _ = timeout(
                Duration::from_secs(1),
                call.socket.send(Message::Close(None)),
            )
            .await;
        }
        let _ = timeout(Duration::from_secs(1), socket.send(Message::Close(None))).await;
    }))
}

struct HostSession {
    app: App,
    device: i64,
}

fn viewer(db: &Connection, device: i64, session: [u8; 32], now: i64) -> Result<String> {
    db.query_row(
        "SELECT a.name FROM devices d JOIN members m ON m.org=d.org
        JOIN sessions s ON s.account=m.account JOIN accounts a ON a.id=s.account
        WHERE d.id=? AND s.token=? AND s.expires>?",
        params![device, session, now],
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
    let now = app.now();
    let name = {
        let db = app.db.lock().map_err(|_| INTERNAL)?;
        viewer(&db, device, session, now)?
    };
    let tx = app.hosts.claim(device, RECONNECT_WAIT).await?;
    Ok(upgrade(ws).on_upgrade(move |socket| async move {
        let _ = tx.send(Call {
            socket,
            session,
            name,
        });
    }))
}

async fn send_signal(ws: &mut WebSocket, message: &SignalMessage) -> Option<()> {
    let payload = serde_json::to_string(message).ok()?;
    send_message(ws, Message::Text(payload.into())).await
}

async fn send_message(ws: &mut WebSocket, m: Message) -> Option<()> {
    timeout(Duration::from_secs(3), ws.send(m)).await.ok()?.ok()
}

fn decode_frame(
    msg: Option<std::result::Result<Message, axum::Error>>,
) -> Option<Option<SignalMessage>> {
    match msg?.ok()? {
        Message::Ping(_) | Message::Pong(_) => Some(None),
        Message::Text(text) => Some(Some(serde_json::from_str(&text).ok()?)),
        _ => None,
    }
}

impl HostSession {
    async fn wait_for_viewer(
        &self,
        ws: &mut WebSocket,
        rx: &mut oneshot::Receiver<Call>,
        evicted: &mut oneshot::Receiver<()>,
    ) -> Option<Call> {
        let mut ticks = interval(IDLE_POLL_INTERVAL);
        let mut last = Instant::now();
        loop {
            tokio::select! {
                _ = &mut *evicted => return None,
                result = &mut *rx => return result.ok(),
                msg = ws.recv() => {
                    match msg?.ok()? {
                        Message::Ping(_) | Message::Pong(_) => last = Instant::now(),
                        _ => return None,
                    }
                }
                _ = ticks.tick() => {
                    self.device_exists()?;
                    if last.elapsed() > HEARTBEAT_TIMEOUT {
                        return None;
                    }
                    send_message(ws, Message::Ping(Default::default())).await?;
                }
            }
        }
    }

    fn device_exists(&self) -> Option<()> {
        self.app
            .db
            .lock()
            .ok()?
            .query_row(
                "SELECT 1 FROM devices WHERE id=?",
                [self.device],
                |_| Ok(()),
            )
            .ok()
    }

    fn allowed(&self, call: &Call) -> Option<()> {
        let now = self.app.now();
        let db = self.app.db.lock().ok()?;
        viewer(&db, self.device, call.session, now).ok().map(|_| ())
    }

    async fn connect(
        &self,
        host: &mut WebSocket,
        call: &mut Call,
        evicted: &mut oneshot::Receiver<()>,
    ) -> Option<()> {
        self.allowed(call)?;
        send_signal(
            host,
            &SignalMessage::Request {
                user: call.name.clone(),
            },
        )
        .await?;
        let mut ticks = interval(ACTIVE_CHECK_INTERVAL);
        let mut relay = SignalRelay::new(Instant::now());
        loop {
            let (side, msg) = tokio::select! {
                _ = &mut *evicted => return None,
                msg = host.recv() => (PeerSide::Host, msg),
                msg = call.socket.recv() => (PeerSide::Viewer, msg),
                _ = ticks.tick() => {
                    self.allowed(call)?;
                    if !relay.alive(Instant::now()) {
                        return None;
                    }
                    for socket in [&mut *host, &mut call.socket] {
                        send_message(socket, Message::Ping(Default::default())).await?;
                    }
                    continue;
                }
            };
            relay.touch(side, Instant::now());
            let Some(signal) = decode_frame(msg)? else {
                continue;
            };
            match relay.handle(side, signal)? {
                RelayStep::Approved => {
                    self.allowed(call)?;
                    for socket in [&mut *host, &mut call.socket] {
                        send_signal(socket, &self.app.config.start_signal()).await?;
                    }
                }
                RelayStep::Forward(PeerSide::Host, outbound) => {
                    send_signal(host, &outbound).await?;
                }
                RelayStep::Forward(PeerSide::Viewer, outbound) => {
                    send_signal(&mut call.socket, &outbound).await?;
                }
            }
        }
    }
}

impl Config {
    fn start_signal(&self) -> SignalMessage {
        use hmac::{Hmac, Mac};
        let mut ice_servers = Vec::new();
        for url in &self.ice_urls {
            let (username, credential) = if url.starts_with("turn") {
                let user = format!("{}:{}", self.clock.unix_seconds() + 3600, token());
                let mut mac = Hmac::<sha1::Sha1>::new_from_slice(
                    self.turn_secret.as_ref().unwrap().as_bytes(),
                )
                .unwrap();
                mac.update(user.as_bytes());
                let cred =
                    base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
                (Some(user), Some(cred))
            } else {
                (None, None)
            };
            ice_servers.push(IceServer {
                urls: vec![url.clone()],
                username,
                credential,
            });
        }
        SignalMessage::Start {
            ice_servers,
            relay: self.relay_only,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raydesk_shared::signal::{IceCandidate, SessionCapabilities};

    #[test]
    fn relay_enforces_consent_timeout_heartbeat_direction_and_message_limit() {
        let t0 = Instant::now();
        let mut relay = SignalRelay::new(t0);
        assert!(relay.alive(t0 + Duration::from_secs(15)));
        assert!(!relay.alive(t0 + Duration::from_secs(16)));

        for step in [15, 30, 45, 60] {
            let t = t0 + Duration::from_secs(step);
            relay.touch(PeerSide::Host, t);
            relay.touch(PeerSide::Viewer, t);
        }
        assert!(relay.alive(t0 + Duration::from_secs(60)));
        assert!(!relay.alive(t0 + Duration::from_secs(61)));

        let mut relay = SignalRelay::new(t0);
        assert_eq!(
            relay.handle(PeerSide::Host, SignalMessage::Accept),
            Some(RelayStep::Approved)
        );
        relay.touch(PeerSide::Host, t0 + Duration::from_secs(65));
        relay.touch(PeerSide::Viewer, t0 + Duration::from_secs(65));
        assert!(relay.alive(t0 + Duration::from_secs(70)));

        let offer = SignalMessage::Offer {
            sdp: "v=0".into(),
            capabilities: SessionCapabilities::viewer_offer(),
        };
        let mut wrong_offer_sender = SignalRelay::new(t0);
        assert_eq!(
            wrong_offer_sender.handle(PeerSide::Host, SignalMessage::Accept),
            Some(RelayStep::Approved)
        );
        assert!(
            wrong_offer_sender
                .handle(PeerSide::Host, offer.clone())
                .is_none()
        );

        assert_eq!(
            relay.handle(PeerSide::Viewer, offer.clone()),
            Some(RelayStep::Forward(PeerSide::Host, offer))
        );

        let answer = SignalMessage::Answer {
            sdp: "v=0".into(),
            capabilities: SessionCapabilities::default(),
        };
        let mut wrong_answer_sender = SignalRelay::new(t0);
        assert_eq!(
            wrong_answer_sender.handle(PeerSide::Host, SignalMessage::Accept),
            Some(RelayStep::Approved)
        );
        assert!(
            wrong_answer_sender
                .handle(PeerSide::Viewer, answer.clone())
                .is_none()
        );

        assert_eq!(
            relay.handle(PeerSide::Host, answer.clone()),
            Some(RelayStep::Forward(PeerSide::Viewer, answer))
        );

        let candidate = SignalMessage::Candidate {
            candidate: IceCandidate {
                candidate: "c".into(),
                sdp_mid: None,
                sdp_mline_index: Some(0),
                username_fragment: None,
            },
        };
        for _ in 0..254 {
            assert!(relay.handle(PeerSide::Viewer, candidate.clone()).is_some());
        }
        assert!(relay.handle(PeerSide::Viewer, candidate).is_none());
    }

    #[tokio::test]
    async fn registry_eviction_does_not_clobber_a_subsequent_reregistration() {
        let registry = HostRegistry::default();
        let mut first = registry.register(7).expect("initial registration");
        assert_eq!(
            registry.snapshot([7, 9]).get(&7).copied(),
            Some(HostStatus {
                online: true,
                busy: false,
            })
        );
        assert!(registry.evict(7));
        assert!((&mut first.evicted).await.is_ok());
        assert!(registry.snapshot([7]).is_empty());

        let _second = registry
            .register(7)
            .expect("re-registration after eviction");
        drop(first);
        assert_eq!(
            registry.snapshot([7]).get(&7).copied(),
            Some(HostStatus {
                online: true,
                busy: false,
            })
        );
    }
}
