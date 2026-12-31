use super::*;
use axum::extract::{
    Path, Query, WebSocketUpgrade,
    ws::{Message, WebSocket},
};
use raydesk_shared::{
    Enrollment, Named,
    signal::{SignalMessage, TransportMode},
    validate_label,
};
use serde::Deserialize;
use std::collections::{HashMap, hash_map::Entry};
use tokio::{
    sync::{Notify, oneshot},
    time::{Duration, Instant, interval, timeout},
};

/// Covers a machine that turns a caller away and returns.
const RECONNECT_WAIT: Duration = Duration::from_secs(2);
const OWNER_LEAD: Duration = Duration::from_millis(100);
const SECRET_WAIT: Duration = Duration::from_secs(10);
const REGISTRATIONS_PER_MINUTE: u32 = 60;
const IDLE_POLL_INTERVAL: Duration = Duration::from_secs(2);
const ACTIVE_CHECK_INTERVAL: Duration = Duration::from_secs(1);
const CONSENT_TIMEOUT: Duration = Duration::from_secs(60);
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_RELAY_MESSAGES: usize = 256;

pub(super) struct Call {
    socket: WebSocket,
    session: Option<[u8; 32]>,
    caller: Caller,
    secret: Option<String>,
    transport: TransportMode,
}

#[derive(Clone, PartialEq)]
struct Caller {
    name: String,
    /// Belongs to the organization of the machine.
    member: bool,
    /// Enrolled the machine.
    own: bool,
}

#[derive(Deserialize)]
struct HostQuery {
    #[serde(default)]
    guests: bool,
}

#[derive(Deserialize)]
struct ControlQuery {
    transport: Option<String>,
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
    /// When the machines whose call is over left. They register again in a moment.
    returning: HashMap<i64, Instant>,
}

struct HostEntry {
    generation: u64,
    slot: Option<oneshot::Sender<Call>>,
    /// Whether it takes callers from outside its organization. Earlier versions do not expect them.
    guests: bool,
    controlled: bool,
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
            let called = inner
                .entries
                .remove(&self.device)
                .is_some_and(|entry| entry.slot.is_none());
            inner
                .returning
                .retain(|_, left| left.elapsed() < RECONNECT_WAIT);
            if called {
                inner.returning.insert(self.device, Instant::now());
            }
        }
    }
}

impl HostRegistry {
    pub(super) fn register(&self, device: i64, guests: bool) -> Option<RegisteredHost> {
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
                        guests,
                        controlled: false,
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
                let busy = match inner.entries.get(&id) {
                    Some(entry) => entry.controlled,
                    None if inner.returning.get(&id)?.elapsed() < RECONNECT_WAIT => false,
                    None => return None,
                };
                Some((id, HostStatus { online: true, busy }))
            })
            .collect()
    }

    /// Waits for a machine that nobody controls. Each connection consumes a registration, so there
    /// is a brief gap while the host releases the desktop or turns someone away.
    async fn reach<T>(
        &self,
        device: i64,
        caller: &Caller,
        take: impl Fn(&mut HostEntry) -> Option<T>,
    ) -> Result<T> {
        const BUSY: Error = Error(StatusCode::CONFLICT, "error.device.busy");
        let attempt = async {
            loop {
                let notified = self.ready.notified();
                if let Some(entry) = self.inner.lock().unwrap().entries.get_mut(&device) {
                    if !entry.guests && !caller.member {
                        return Err(OFFLINE);
                    }
                    if entry.controlled {
                        return Err(BUSY);
                    }
                    if let Some(taken) = take(entry) {
                        return Ok(taken);
                    }
                }
                notified.await;
                if !caller.own {
                    // Whoever keeps trying secrets must not keep the owner out.
                    tokio::time::sleep(OWNER_LEAD).await;
                }
            }
        };
        match timeout(RECONNECT_WAIT, attempt).await {
            Ok(result) => result,
            Err(_) if self.inner.lock().unwrap().entries.contains_key(&device) => Err(BUSY),
            Err(_) => Err(OFFLINE),
        }
    }

    async fn claim(&self, device: i64, caller: &Caller) -> Result<oneshot::Sender<Call>> {
        self.reach(device, caller, |entry| entry.slot.take()).await
    }

    fn mark_controlled(&self, device: i64) {
        if let Some(entry) = self.inner.lock().unwrap().entries.get_mut(&device) {
            entry.controlled = true;
        }
        self.ready.notify_waiters();
    }

    pub(super) fn evict(&self, device: i64) -> bool {
        let removed = {
            let mut inner = self.inner.lock().unwrap();
            inner.returning.remove(&device);
            inner.entries.remove(&device)
        };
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
    transport: TransportMode,
    accepted: bool,
    offer_seen: bool,
    answer_seen: bool,
    terminated: bool,
    relayed: usize,
}

impl SignalRelay {
    fn new(now: Instant, transport: TransportMode) -> Self {
        Self {
            start: now,
            last_seen: [now; 2],
            transport,
            accepted: false,
            offer_seen: false,
            answer_seen: false,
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
            return match (from, message) {
                (PeerSide::Host, SignalMessage::Accept) => {
                    self.accepted = true;
                    Some(RelayStep::Approved)
                }
                (PeerSide::Host, SignalMessage::Refused) => {
                    self.terminated = true;
                    Some(RelayStep::Forward(PeerSide::Viewer, SignalMessage::Refused))
                }
                _ => {
                    self.terminated = true;
                    None
                }
            };
        }
        self.relayed += 1;
        if self.relayed > MAX_RELAY_MESSAGES {
            self.terminated = true;
            return None;
        }
        match (self.transport, from, message) {
            (TransportMode::WebRtc, PeerSide::Viewer, msg @ SignalMessage::Offer { .. })
                if !self.offer_seen =>
            {
                self.offer_seen = true;
                Some(RelayStep::Forward(PeerSide::Host, msg))
            }
            (TransportMode::WebRtc, PeerSide::Host, msg @ SignalMessage::Answer { .. })
                if !self.answer_seen =>
            {
                self.answer_seen = true;
                Some(RelayStep::Forward(PeerSide::Viewer, msg))
            }
            (TransportMode::WebRtc, PeerSide::Viewer, msg @ SignalMessage::Candidate { .. }) => {
                Some(RelayStep::Forward(PeerSide::Host, msg))
            }
            (TransportMode::WebRtc, PeerSide::Host, msg @ SignalMessage::Candidate { .. }) => {
                Some(RelayStep::Forward(PeerSide::Viewer, msg))
            }
            (TransportMode::Native, PeerSide::Viewer, msg @ SignalMessage::NativeOffer { .. })
                if !self.offer_seen =>
            {
                self.offer_seen = true;
                Some(RelayStep::Forward(PeerSide::Host, msg))
            }
            (TransportMode::Native, PeerSide::Host, msg @ SignalMessage::NativeAnswer { .. })
                if !self.answer_seen =>
            {
                self.answer_seen = true;
                Some(RelayStep::Forward(PeerSide::Viewer, msg))
            }
            (
                TransportMode::Native,
                PeerSide::Viewer,
                msg @ SignalMessage::NativeCandidate { .. },
            ) => Some(RelayStep::Forward(PeerSide::Host, msg)),
            (
                TransportMode::Native,
                PeerSide::Host,
                msg @ SignalMessage::NativeCandidate { .. },
            ) => Some(RelayStep::Forward(PeerSide::Viewer, msg)),
            _ => {
                self.terminated = true;
                None
            }
        }
    }
}

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/api/host", get(host).post(register).delete(unpair))
        .route("/api/control/{device}", get(control))
}

fn upgrade(ws: WebSocketUpgrade) -> WebSocketUpgrade {
    ws.max_message_size(65536).max_frame_size(65536)
}

pub(super) fn host_key(headers: &HeaderMap) -> Result<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .filter(|s| !s.is_empty())
        .ok_or(AUTH)
}

/// Gives a machine a number without asking for an account.
async fn register(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Named>,
) -> Result<Json<Enrollment>> {
    let now = app.now();
    let name = validate_label(&input.name).map_err(bad_request)?;
    let db = app.db.lock().map_err(|_| INTERNAL)?;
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
    let (id, token) = orgs::add_device(&db, None, name, None, now)?;
    Ok(Json(Enrollment {
        id,
        token,
        organization: String::new(),
        account: String::new(),
    }))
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
    Query(query): Query<HostQuery>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    let key = host_key(&headers)?;
    let now = app.now();
    let (device, organization, account) = {
        let db = app.db.lock().map_err(|_| INTERNAL)?;
        let known = db
            .query_row(
                "UPDATE devices SET seen=? WHERE token=? RETURNING id,
                coalesce((SELECT name FROM orgs WHERE id=org),''),
                coalesce((SELECT name FROM accounts WHERE id=account),'')",
                params![now, digest(key)],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        known.ok_or(Error(StatusCode::UNAUTHORIZED, "error.device.unknown"))?
    };
    Ok(upgrade(ws).on_upgrade(move |mut socket| async move {
        let Some(mut registration) = app.hosts.register(device, query.guests) else {
            return;
        };
        let session = HostSession { app, device };
        let ready = SignalMessage::Ready {
            id: device,
            organization,
            account,
        };
        if send_signal(&mut socket, &ready).await.is_some()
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

const OFFLINE: Error = Error(StatusCode::NOT_FOUND, "error.device.offline");

/// How someone with this login stands to a machine. Without a login they are a stranger to it.
fn caller(
    db: &Connection,
    device: i64,
    session: Option<[u8; 32]>,
    now: i64,
) -> Result<Option<Caller>> {
    let Some(session) = session else {
        return Ok(Some(Caller {
            name: String::new(),
            member: false,
            own: false,
        }));
    };
    let caller = db
        .query_row(
            "SELECT a.name, m.account IS NOT NULL, m.account IS NOT NULL AND d.account IS a.id
            FROM sessions s JOIN accounts a ON a.id=s.account LEFT JOIN devices d ON d.id=?
            LEFT JOIN members m ON m.org=d.org AND m.account=a.id
            WHERE s.token=? AND s.expires>?",
            params![device, session, now],
            |r| {
                Ok(Caller {
                    name: r.get(0)?,
                    member: r.get(1)?,
                    own: r.get(2)?,
                })
            },
        )
        .optional()?;
    Ok(caller)
}

/// What a caller sends first to a machine that does not know them.
async fn secret(socket: &mut WebSocket) -> Option<String> {
    timeout(SECRET_WAIT, async {
        loop {
            match decode_frame(socket.recv().await)? {
                Some(SignalMessage::Unlock { secret }) => return Some(secret),
                Some(_) => return None,
                None => {}
            }
        }
    })
    .await
    .ok()?
}

async fn control(
    State(app): State<App>,
    Path(device): Path<i64>,
    Query(query): Query<ControlQuery>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    let transport = match query.transport.as_deref() {
        None | Some("webrtc") => TransportMode::WebRtc,
        Some("native") => TransportMode::Native,
        Some(_) => {
            return Err(bad_request("error.device.transport"));
        }
    };
    let (session, caller) = {
        let db = app.db.lock().map_err(|_| INTERNAL)?;
        let session = session(&headers).ok();
        match caller(&db, device, session, app.now())? {
            Some(caller) if session.is_some() => (session, caller),
            _ => {
                app.check_pass(&headers)?;
                (None, caller(&db, device, None, 0)?.ok_or(AUTH)?)
            }
        }
    };
    let call = move |socket, caller, secret| Call {
        socket,
        session,
        caller,
        secret,
        transport,
    };
    if caller.own {
        let host = app.hosts.claim(device, &caller).await?;
        return Ok(upgrade(ws).on_upgrade(async move |socket| {
            let _ = host.send(call(socket, caller, None));
        }));
    }
    app.hosts.reach(device, &caller, |_| Some(())).await?;
    Ok(upgrade(ws).on_upgrade(async move |mut socket| {
        // The machine is not kept waiting for callers who offer nothing.
        if let Some(secret) = secret(&mut socket).await
            && let Ok(host) = app.hosts.claim(device, &caller).await
        {
            let _ = host.send(call(socket, caller, Some(secret)));
        }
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
                    self.device_name()?;
                    if last.elapsed() > HEARTBEAT_TIMEOUT {
                        return None;
                    }
                    send_message(ws, Message::Ping(Default::default())).await?;
                }
            }
        }
    }

    fn device_name(&self) -> Option<String> {
        let db = self.app.db.lock().ok()?;
        db.query_row("SELECT name FROM devices WHERE id=?", [self.device], |r| {
            r.get(0)
        })
        .ok()
    }

    fn allowed(&self, call: &Call) -> Option<()> {
        let now = self.app.now();
        let db = self.app.db.lock().ok()?;
        let caller = caller(&db, self.device, call.session, now).ok()??;
        (caller == call.caller).then_some(())
    }

    async fn connect(
        &self,
        host: &mut WebSocket,
        call: &mut Call,
        evicted: &mut oneshot::Receiver<()>,
    ) -> Option<()> {
        let mut auth_changed = self.app.auth_changed.subscribe();
        self.allowed(call)?;
        send_signal(
            host,
            &SignalMessage::Request {
                user: call.caller.name.clone(),
                own: call.caller.own,
            },
        )
        .await?;
        if let Some(secret) = call.secret.take() {
            send_signal(host, &SignalMessage::Unlock { secret }).await?;
        }
        let mut ticks = interval(ACTIVE_CHECK_INTERVAL);
        let mut relay = SignalRelay::new(Instant::now(), call.transport);
        let mut _relay_guard: Option<relay::RelaySessionGuard> = None;
        loop {
            let (side, msg) = tokio::select! {
                _ = &mut *evicted => return None,
                _ = auth_changed.changed() => {
                    self.allowed(call)?;
                    continue;
                }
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
            if side == PeerSide::Viewer && matches!(signal, SignalMessage::Unlock { .. }) {
                // The machine opened by itself, or judges the first secret.
                continue;
            }
            match relay.handle(side, signal)? {
                RelayStep::Approved => {
                    self.allowed(call)?;
                    self.app.hosts.mark_controlled(self.device);
                    let name = self.device_name()?;
                    let (host_start, viewer_start, guard) =
                        self.open_transport(call.transport, name);
                    _relay_guard = guard;
                    send_signal(host, &host_start).await?;
                    send_signal(&mut call.socket, &viewer_start).await?;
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

    fn open_transport(
        &self,
        transport: TransportMode,
        name: String,
    ) -> (
        SignalMessage,
        SignalMessage,
        Option<relay::RelaySessionGuard>,
    ) {
        let relay_only = self.app.config.relay_only;
        match transport {
            TransportMode::WebRtc => {
                if let Some(hub) = &self.app.relay {
                    let ticket = hub.open_webrtc_session();
                    let host_ice = hub.ice_servers(&ticket.host, relay_only);
                    let viewer_ice = hub.ice_servers(&ticket.viewer, relay_only);
                    (
                        SignalMessage::Start {
                            ice_servers: host_ice,
                            relay: relay_only,
                        },
                        SignalMessage::Start {
                            ice_servers: viewer_ice,
                            relay: relay_only,
                        },
                        Some(ticket.guard),
                    )
                } else {
                    let msg = SignalMessage::Start {
                        ice_servers: Vec::new(),
                        relay: false,
                    };
                    (msg.clone(), msg, None)
                }
            }
            TransportMode::Native => {
                if let Some(hub) = &self.app.relay {
                    let ticket = hub.open_native_session();
                    let session_id = URL_SAFE_NO_PAD.encode(ticket.session_id);
                    let relay_addr = Some(hub.public_addr());
                    (
                        SignalMessage::StartNative {
                            name: String::new(),
                            session_id: session_id.clone(),
                            relay_addr: relay_addr.clone(),
                            relay_token: Some(URL_SAFE_NO_PAD.encode(ticket.host_token)),
                            relay: relay_only,
                        },
                        SignalMessage::StartNative {
                            name,
                            session_id,
                            relay_addr,
                            relay_token: Some(URL_SAFE_NO_PAD.encode(ticket.viewer_token)),
                            relay: relay_only,
                        },
                        Some(ticket.guard),
                    )
                } else {
                    let mut session_id = [0u8; 16];
                    OsRng.fill_bytes(&mut session_id);
                    let msg = SignalMessage::StartNative {
                        name,
                        session_id: URL_SAFE_NO_PAD.encode(session_id),
                        relay_addr: None,
                        relay_token: None,
                        relay: false,
                    };
                    (msg.clone(), msg, None)
                }
            }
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
        let mut relay = SignalRelay::new(t0, TransportMode::WebRtc);
        assert!(relay.alive(t0 + Duration::from_secs(15)));
        assert!(!relay.alive(t0 + Duration::from_secs(16)));

        for step in [15, 30, 45, 60] {
            let t = t0 + Duration::from_secs(step);
            relay.touch(PeerSide::Host, t);
            relay.touch(PeerSide::Viewer, t);
        }
        assert!(relay.alive(t0 + Duration::from_secs(60)));
        assert!(!relay.alive(t0 + Duration::from_secs(61)));

        let mut relay = SignalRelay::new(t0, TransportMode::WebRtc);
        assert_eq!(
            relay.handle(PeerSide::Host, SignalMessage::Accept),
            Some(RelayStep::Approved)
        );
        relay.touch(PeerSide::Host, t0 + Duration::from_secs(65));
        relay.touch(PeerSide::Viewer, t0 + Duration::from_secs(65));
        assert!(relay.alive(t0 + Duration::from_secs(70)));

        let offer = SignalMessage::Offer {
            sdp: "v=0".into(),
            capabilities: SessionCapabilities::default(),
        };
        let mut wrong_offer_sender = SignalRelay::new(t0, TransportMode::WebRtc);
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
        let mut wrong_answer_sender = SignalRelay::new(t0, TransportMode::WebRtc);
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

        // Native transport forwards only native variants and enforces single offer/answer.
        let mut native = SignalRelay::new(t0, TransportMode::Native);
        assert_eq!(
            native.handle(PeerSide::Host, SignalMessage::Accept),
            Some(RelayStep::Approved)
        );
        let n_offer = SignalMessage::NativeOffer {
            public_key: "v-pk".into(),
            version: 1,
            candidates: vec![],
        };
        assert_eq!(
            native.handle(PeerSide::Viewer, n_offer.clone()),
            Some(RelayStep::Forward(PeerSide::Host, n_offer.clone()))
        );
        let n_answer = SignalMessage::NativeAnswer {
            public_key: "h-pk".into(),
            version: 1,
            candidates: vec![],
        };
        assert_eq!(
            native.handle(PeerSide::Host, n_answer.clone()),
            Some(RelayStep::Forward(PeerSide::Viewer, n_answer))
        );
        let n_cand = SignalMessage::NativeCandidate {
            addr: "198.51.100.1:40000".into(),
        };
        assert_eq!(
            native.handle(PeerSide::Viewer, n_cand.clone()),
            Some(RelayStep::Forward(PeerSide::Host, n_cand.clone()))
        );
        assert_eq!(
            native.handle(PeerSide::Host, n_cand.clone()),
            Some(RelayStep::Forward(PeerSide::Viewer, n_cand))
        );
        assert!(native.handle(PeerSide::Viewer, n_offer).is_none());

        let mut cross = SignalRelay::new(t0, TransportMode::Native);
        assert_eq!(
            cross.handle(PeerSide::Host, SignalMessage::Accept),
            Some(RelayStep::Approved)
        );
        assert!(
            cross
                .handle(
                    PeerSide::Viewer,
                    SignalMessage::Offer {
                        sdp: "v=0".into(),
                        capabilities: SessionCapabilities::default(),
                    },
                )
                .is_none()
        );
    }

    #[tokio::test]
    async fn registry_eviction_does_not_clobber_a_subsequent_reregistration() {
        let registry = HostRegistry::default();
        let mut first = registry.register(7, true).expect("initial registration");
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
            .register(7, true)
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

    #[tokio::test]
    async fn a_machine_stays_online_while_it_returns_from_a_session() {
        let online = |registry: &HostRegistry| {
            registry
                .snapshot([7])
                .get(&7)
                .is_some_and(|status| !status.busy)
        };
        let registry = HostRegistry::default();
        drop(registry.register(7, true).unwrap());
        assert!(!online(&registry), "nobody called it, so it left");

        let host = registry.register(7, true).unwrap();
        let owner = Caller {
            name: "alice".into(),
            member: true,
            own: true,
        };
        assert!(registry.claim(7, &owner).await.is_ok());
        registry.mark_controlled(7);
        assert!(!online(&registry), "it is busy");
        drop(host);
        assert!(online(&registry));
        for at in registry.inner.lock().unwrap().returning.values_mut() {
            *at -= RECONNECT_WAIT;
        }
        assert!(!online(&registry), "it did not return");
    }
}
