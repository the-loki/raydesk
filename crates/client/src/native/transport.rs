use super::{
    crypto::{CryptoSession, EphemeralKey, MAGIC_DIRECT, Role},
    path::{ActivePath, PathAction, PathState, RelayMode},
    relay::{
        TcpRelayHandle, connect_tcp_relay, decode_stun_binding_response,
        encode_stun_binding_request, resolve_relay_addr,
    },
    socket::{ReceiveErrors, bind_udp_socket, discover_local_candidates, receive},
    wire::Frame,
};
use crate::signal::{Signal, StartNative};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bytes::Bytes;
use rand::{RngCore, rngs::OsRng};
use raydesk_shared::{relay::RelayFrame, signal::SignalMessage};
use std::{
    collections::VecDeque,
    net::SocketAddr,
    time::{Duration, Instant},
};
use tokio::{net::UdpSocket, time::timeout};
use tokio_util::task::AbortOnDropHandle;

const PROTOCOL_VERSION: u8 = 1;
const EARLY_CANDIDATE_LIMIT: usize = 32;
const TCP_FALLBACK_DELAY: Duration = Duration::from_millis(350);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RTT_US: u32 = 10_000_000;

fn decode_pubkey(encoded: &str) -> Result<[u8; 32]> {
    let raw = URL_SAFE_NO_PAD
        .decode(encoded)
        .context(t!("error.session.key_encoding"))?;
    raw.try_into()
        .map_err(|_| anyhow::anyhow!(t!("error.session.key_length")))
}

fn parse_candidates(list: &[String]) -> Vec<SocketAddr> {
    list.iter()
        .filter_map(|s| s.parse::<SocketAddr>().ok())
        .take(EARLY_CANDIDATE_LIMIT)
        .collect()
}

/// Exchange public keys and candidates over signaling.
async fn handshake(
    signal: &mut Signal,
    role: Role,
    public_key: String,
    candidates: Vec<String>,
) -> Result<([u8; 32], Vec<SocketAddr>)> {
    let version = PROTOCOL_VERSION;
    match role {
        Role::Viewer => {
            signal
                .send(SignalMessage::NativeOffer {
                    public_key,
                    version,
                    candidates,
                })
                .await?;
            timeout(HANDSHAKE_TIMEOUT, receive_hello(signal, role))
                .await
                .context(t!("error.session.remote_timeout"))?
        }
        Role::Host => {
            let hello = timeout(HANDSHAKE_TIMEOUT, receive_hello(signal, role))
                .await
                .context(t!("error.session.controller_timeout"))??;
            signal
                .send(SignalMessage::NativeAnswer {
                    public_key,
                    version,
                    candidates,
                })
                .await?;
            Ok(hello)
        }
    }
}

async fn receive_hello(signal: &mut Signal, role: Role) -> Result<([u8; 32], Vec<SocketAddr>)> {
    let mut early = Vec::new();
    loop {
        match (
            role,
            signal
                .recv()
                .await
                .context(t!("error.session.signaling_lost"))?,
        ) {
            (_, SignalMessage::NativeCandidate { addr }) => {
                if let Ok(addr) = addr.parse::<SocketAddr>()
                    && early.len() < EARLY_CANDIDATE_LIMIT
                {
                    early.push(addr);
                }
            }
            (
                Role::Viewer,
                SignalMessage::NativeAnswer {
                    public_key,
                    version,
                    candidates,
                },
            )
            | (
                Role::Host,
                SignalMessage::NativeOffer {
                    public_key,
                    version,
                    candidates,
                },
            ) => {
                ensure!(version == PROTOCOL_VERSION, t!("error.session.version"));
                early.extend(parse_candidates(&candidates));
                return Ok((decode_pubkey(&public_key)?, early));
            }
            _ => bail!(t!("error.session.protocol")),
        }
    }
}

enum TcpFallback {
    Idle,
    Connecting(AbortOnDropHandle<Result<TcpRelayHandle>>),
    Open(TcpRelayHandle),
}

impl TcpFallback {
    async fn recv(&mut self) -> Incoming {
        match self {
            Self::Idle => std::future::pending().await,
            Self::Connecting(connecting) => {
                let result = connecting.await;
                *self = Self::Idle;
                Incoming::RelayConnected(result.unwrap_or_else(|err| Err(err.into())))
            }
            Self::Open(relay) => Incoming::Relayed(relay.rx.recv().await),
        }
    }
}

/// Input for `TransportIo::process`.
pub(super) enum Incoming {
    Datagram { len: usize, from: SocketAddr },
    Relayed(Option<Bytes>),
    RelayConnected(Result<TcpRelayHandle>),
    Signal(Option<SignalMessage>),
}

pub(super) enum TransportEvent {
    Idle,
    /// Media can flow, or moved to another path.
    Ready {
        relay: bool,
        rtt: Duration,
    },
    /// A new round trip measured on the active path.
    Rtt(Duration),
    Frame(Frame),
    /// The other side or the server ended the session.
    Closed,
}

/// An encrypted channel to the peer that picks and changes its path by itself:
/// direct UDP, the UDP relay, or the TCP relay when UDP does not get through.
///
/// Drive it by passing everything `recv` returns to `process`, and by calling
/// `poll` once `deadline` has passed.
pub(super) struct TransportIo {
    role: Role,
    session_id: [u8; 16],
    relay_addr: Option<SocketAddr>,
    registration: Option<(SocketAddr, [u8; 32])>,
    relay_only: bool,
    udp: UdpSocket,
    datagram: Vec<u8>,
    receive_errors: ReceiveErrors,
    tcp: TcpFallback,
    register_retries: VecDeque<Instant>,
    tcp_fallback_at: Option<Instant>,
    stun_tx_id: Option<[u8; 12]>,
    stun_retries: VecDeque<Instant>,
    local_candidates: Vec<SocketAddr>,
    crypto: CryptoSession,
    path: PathState,
    epoch: Instant,
    signal: Signal,
}

impl TransportIo {
    pub(super) async fn establish(
        role: Role,
        mut signal: Signal,
        start: StartNative,
    ) -> Result<Self> {
        let udp = bind_udp_socket()?;
        let local_port = udp.local_addr()?.port();
        let relay_addr = match &start.relay_addr {
            Some(addr) => Some(resolve_relay_addr(addr).await?),
            None => None,
        };
        let local_candidates = if start.relay {
            Vec::new()
        } else {
            discover_local_candidates(local_port, relay_addr, start.signaling_is_loopback)
        };

        // Relay registration and the STUN request travel while signaling shakes hands.
        let registration = relay_addr.zip(start.relay_token);
        if let Some((addr, token)) = registration {
            let register = RelayFrame::Register {
                session_id: start.session_id,
                role,
                token,
            };
            let _ = udp.send_to(&register.encode(), addr).await;
        }
        let mut stun_tx_id = None;
        if !start.relay
            && let Some(addr) = relay_addr
        {
            let mut tx = [0u8; 12];
            OsRng.fill_bytes(&mut tx);
            let _ = udp.send_to(&encode_stun_binding_request(tx), addr).await;
            stun_tx_id = Some(tx);
        }

        let key = EphemeralKey::generate();
        let (peer_key, remote_candidates) = handshake(
            &mut signal,
            role,
            URL_SAFE_NO_PAD.encode(key.public_bytes()),
            local_candidates.iter().map(ToString::to_string).collect(),
        )
        .await?;

        let crypto = key.derive(peer_key, start.session_id, role)?;
        let established = Instant::now();
        // Replies that came in during the handshake have not been read yet, so retries
        // and the TCP fallback count from here.
        let after = |ms| established + Duration::from_millis(ms);
        let mut path = PathState::new(established, start.relay);
        for candidate in remote_candidates {
            path.add_candidate(candidate, established);
        }

        Ok(Self {
            role,
            session_id: start.session_id,
            relay_addr,
            registration,
            relay_only: start.relay,
            udp,
            datagram: vec![0; 2048],
            receive_errors: ReceiveErrors::default(),
            tcp: TcpFallback::Idle,
            register_retries: registration
                .map_or_else(VecDeque::new, |_| [100, 250].map(after).into()),
            tcp_fallback_at: registration.map(|_| established + TCP_FALLBACK_DELAY),
            stun_tx_id,
            stun_retries: stun_tx_id.map_or_else(VecDeque::new, |_| [100, 300].map(after).into()),
            local_candidates,
            crypto,
            path,
            epoch: established,
            signal,
        })
    }

    pub(super) fn is_ready(&self) -> bool {
        self.path.is_ready()
    }

    /// Microseconds on this side's own clock, as carried in echoed timestamps.
    pub(super) fn is_far(&self) -> bool {
        self.path.is_far()
    }

    pub(super) fn now_us(&self, now: Instant) -> u64 {
        now.saturating_duration_since(self.epoch).as_micros() as u64
    }

    /// Send on the active path. Frames sent before the transport is ready are dropped.
    pub(super) async fn send(&mut self, frame: &Frame) -> Result<()> {
        match self.path.active() {
            ActivePath::Direct { peer, .. } => self.send_direct(peer, frame).await,
            ActivePath::Relay { .. } => self.send_relay(frame).await,
            ActivePath::Connecting => Ok(()),
        }
    }

    /// Wait for the network or signaling. Dropping the future loses nothing, so it can
    /// race other work in a `select!`. `process` awaits sends and has to run to the end.
    pub(super) async fn recv(&mut self) -> Incoming {
        tokio::select! {
            biased;
            (len, from) = receive(&self.udp, &mut self.datagram, &mut self.receive_errors) => {
                Incoming::Datagram { len, from }
            }
            incoming = self.tcp.recv() => incoming,
            message = self.signal.recv() => Incoming::Signal(message),
        }
    }

    pub(super) async fn process(
        &mut self,
        incoming: Incoming,
        now: Instant,
    ) -> Result<TransportEvent> {
        match incoming {
            Incoming::Datagram { len, from } => {
                let datagram = std::mem::take(&mut self.datagram);
                let event = self.on_datagram(&datagram[..len], from, now).await;
                self.datagram = datagram;
                event
            }
            Incoming::Relayed(Some(raw)) => self.on_relay_envelope(&raw, now).await,
            Incoming::Relayed(None) => {
                self.tcp = TcpFallback::Idle;
                if self.path.relay_mode() == RelayMode::Tcp {
                    self.path.set_relay_mode(RelayMode::None, now);
                    if matches!(self.path.active(), ActivePath::Relay { .. }) {
                        bail!(t!("error.relay.lost"));
                    }
                }
                Ok(TransportEvent::Idle)
            }
            Incoming::RelayConnected(Ok(relay)) => {
                self.tcp = TcpFallback::Open(relay);
                self.register_retries.clear();
                self.path.set_relay_mode(RelayMode::Tcp, now);
                Ok(TransportEvent::Idle)
            }
            Incoming::RelayConnected(Err(_)) => {
                if !self.path.relay_mode().is_ready() && !self.path.is_ready() {
                    self.tcp_fallback_at = Some(now + Duration::from_secs(1));
                }
                Ok(TransportEvent::Idle)
            }
            Incoming::Signal(Some(SignalMessage::NativeCandidate { addr })) => {
                if let Ok(addr) = addr.parse::<SocketAddr>() {
                    self.path.add_candidate(addr, now);
                }
                Ok(TransportEvent::Idle)
            }
            Incoming::Signal(Some(_)) => {
                bail!(t!("error.session.renegotiation"))
            }
            Incoming::Signal(None) => Ok(TransportEvent::Closed),
        }
    }

    pub(super) fn deadline(&self) -> Instant {
        [
            self.register_retries.front().copied(),
            self.tcp_fallback_at,
            self.stun_retries.front().copied(),
        ]
        .into_iter()
        .flatten()
        .fold(self.path.next_deadline(), Instant::min)
    }

    /// Send probes, retries and keepalives that are due.
    pub(super) async fn poll(&mut self, now: Instant) -> Result<TransportEvent> {
        while self.register_retries.front().is_some_and(|&due| now >= due) {
            self.register_retries.pop_front();
            if let Some((addr, token)) = self.registration {
                let register = RelayFrame::Register {
                    session_id: self.session_id,
                    role: self.role,
                    token,
                };
                let _ = self.udp.send_to(&register.encode(), addr).await;
            }
        }
        while self.stun_retries.front().is_some_and(|&due| now >= due) {
            self.stun_retries.pop_front();
            if let (Some(addr), Some(tx_id)) = (self.relay_addr, self.stun_tx_id) {
                let request = encode_stun_binding_request(tx_id);
                let _ = self.udp.send_to(&request, addr).await;
            }
        }
        if self.tcp_fallback_at.is_some_and(|due| now >= due) {
            self.tcp_fallback_at = None;
            if let Some((addr, token)) = self.registration {
                self.tcp = TcpFallback::Connecting(AbortOnDropHandle::new(tokio::spawn(
                    connect_tcp_relay(addr, self.session_id, self.role, token),
                )));
            }
        }

        let mut event = TransportEvent::Idle;
        for action in self.path.poll(now, self.now_us(now)) {
            match action {
                PathAction::SendDirect { to, frame } => self.send_direct(to, &frame).await?,
                PathAction::SendRelay { frame } => self.send_relay(&frame).await?,
                PathAction::SendRelayKeepalive => {
                    let keepalive = RelayFrame::Keepalive {
                        session_id: self.session_id,
                        role: self.role,
                    };
                    self.send_envelope(keepalive).await;
                }
                PathAction::Ready { relay } => event = self.ready(relay),
                PathAction::Failed(key) => bail!(t!(key)),
            }
        }
        Ok(event)
    }

    fn ready(&self, relay: bool) -> TransportEvent {
        let rtt = Duration::from_micros(self.path.rtt_us().unwrap_or(0).into());
        TransportEvent::Ready { relay, rtt }
    }

    async fn send_direct(&mut self, to: SocketAddr, frame: &Frame) -> Result<()> {
        let datagram = self.crypto.encrypt(&frame.encode()?)?;
        let _ = self.udp.send_to(&datagram, to).await;
        Ok(())
    }

    async fn send_relay(&mut self, frame: &Frame) -> Result<()> {
        let datagram = self.crypto.encrypt(&frame.encode()?)?;
        self.send_envelope(RelayFrame::Forward {
            session_id: self.session_id,
            role: self.role,
            datagram: &datagram,
        })
        .await;
        Ok(())
    }

    async fn send_envelope(&mut self, envelope: RelayFrame<'_>) {
        let envelope = envelope.encode();
        if let TcpFallback::Open(relay) = &self.tcp {
            let _ = relay.tx.try_send(envelope.into());
        } else if let Some(addr) = self.relay_addr {
            let _ = self.udp.send_to(&envelope, addr).await;
        }
    }

    async fn on_datagram(
        &mut self,
        raw: &[u8],
        from: SocketAddr,
        now: Instant,
    ) -> Result<TransportEvent> {
        match raw.first() {
            Some(0x00..=0x03) if self.relay_addr == Some(from) => {
                if let Some(tx_id) = self.stun_tx_id
                    && let Some(mapped) = decode_stun_binding_response(raw, &tx_id)
                {
                    self.stun_tx_id = None;
                    self.stun_retries.clear();
                    if !self.local_candidates.contains(&mapped) {
                        self.local_candidates.push(mapped);
                        let addr = mapped.to_string();
                        let _ = self
                            .signal
                            .send(SignalMessage::NativeCandidate { addr })
                            .await;
                    }
                }
                Ok(TransportEvent::Idle)
            }
            Some(&first) if RelayFrame::starts_with(first) && self.relay_addr == Some(from) => {
                self.on_relay_envelope(raw, now).await
            }
            Some(&MAGIC_DIRECT) if !self.relay_only => {
                let Some(frame) = self.open(raw) else {
                    return Ok(TransportEvent::Idle);
                };
                self.path.on_direct_recv(from, now);
                self.on_frame(frame, Some(from), now).await
            }
            _ => Ok(TransportEvent::Idle),
        }
    }

    async fn on_relay_envelope(&mut self, raw: &[u8], now: Instant) -> Result<TransportEvent> {
        match RelayFrame::decode(raw) {
            Some(RelayFrame::RegAck {
                session_id,
                accepted,
            }) => {
                if session_id == self.session_id && accepted {
                    self.register_retries.clear();
                    self.tcp_fallback_at = None;
                    // UDP works after all, so a TCP connection still in progress is not
                    // needed. One that is already in use stays.
                    if self.path.relay_mode() != RelayMode::Tcp {
                        self.tcp = TcpFallback::Idle;
                        self.path.set_relay_mode(RelayMode::Udp, now);
                    }
                }
                Ok(TransportEvent::Idle)
            }
            Some(RelayFrame::Forward {
                session_id,
                role,
                datagram,
            }) if session_id == self.session_id && role == self.role.opposite() => {
                let Some(frame) = self.open(datagram) else {
                    return Ok(TransportEvent::Idle);
                };
                self.path.on_relay_recv(now);
                self.on_frame(frame, None, now).await
            }
            _ => Ok(TransportEvent::Idle),
        }
    }

    fn open(&mut self, datagram: &[u8]) -> Option<Frame> {
        Frame::decode(self.crypto.decrypt(datagram).ok()?).ok()
    }

    async fn on_frame(
        &mut self,
        frame: Frame,
        direct: Option<SocketAddr>,
        now: Instant,
    ) -> Result<TransportEvent> {
        match frame {
            Frame::Ping {
                probe_id,
                sent_ts_us,
                path_tag,
            } => {
                let pong = Frame::Pong {
                    probe_id,
                    echo_ts_us: sent_ts_us,
                    path_tag,
                };
                match direct {
                    Some(from) => self.send_direct(from, &pong).await?,
                    None => self.send_relay(&pong).await?,
                }
                Ok(TransportEvent::Idle)
            }
            Frame::Pong { echo_ts_us, .. } => {
                let elapsed = self.now_us(now).saturating_sub(echo_ts_us);
                let rtt_us = elapsed.min(u64::from(u32::MAX)) as u32;
                let action = match direct {
                    Some(from) => self.path.on_direct_pong(from, rtt_us, now),
                    None => self.path.on_relay_pong(rtt_us, now),
                };
                Ok(match action {
                    Some(PathAction::Ready { relay }) => self.ready(relay),
                    _ if rtt_us < MAX_RTT_US && self.path.uses(direct) => {
                        TransportEvent::Rtt(Duration::from_micros(rtt_us.into()))
                    }
                    _ => TransportEvent::Idle,
                })
            }
            other => Ok(TransportEvent::Frame(other)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raydesk_server::relay::RelayHub;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    const SESSION: [u8; 16] = [7; 16];
    const WAIT: Duration = Duration::from_secs(5);

    fn relay_only(relay: SocketAddr, session_id: [u8; 16], token: [u8; 32]) -> StartNative {
        StartNative {
            session_id,
            relay_addr: Some(relay.to_string()),
            relay_token: Some(token),
            relay: true,
            signaling_is_loopback: true,
        }
    }

    async fn step(transport: &mut TransportIo) -> Result<TransportEvent> {
        let wake = transport.deadline();
        tokio::select! {
            biased;
            incoming = transport.recv() => transport.process(incoming, Instant::now()).await,
            _ = tokio::time::sleep_until(wake.into()) => transport.poll(Instant::now()).await,
        }
    }

    async fn run_for(transport: &mut TransportIo, period: Duration) {
        let _ = timeout(period, async {
            loop {
                step(transport).await.unwrap();
            }
        })
        .await;
    }

    /// A relay with one viewer that confirms registrations after a delay
    /// and counts what arrives afterwards.
    struct SlowRelay {
        addr: SocketAddr,
        udp_frames: Arc<AtomicUsize>,
        tcp_connections: Arc<AtomicUsize>,
        tcp_bytes: Arc<AtomicUsize>,
        _tasks: [AbortOnDropHandle<()>; 2],
    }

    impl SlowRelay {
        async fn start(udp_delay: Duration, tcp_delay: Duration) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let udp = Arc::new(UdpSocket::bind(addr).await.unwrap());
            let mut confirmation = vec![0xD2, 2, 0, 17];
            confirmation.extend(SESSION);
            confirmation.push(0);
            let udp_frames = Arc::new(AtomicUsize::new(0));
            let tcp_connections = Arc::new(AtomicUsize::new(0));
            let tcp_bytes = Arc::new(AtomicUsize::new(0));

            let (frames, reply) = (udp_frames.clone(), confirmation.clone());
            let udp_task = tokio::spawn(async move {
                let mut buf = [0; 2048];
                while let Ok((len, from)) = udp.recv_from(&mut buf).await {
                    if len == 53 && buf[1] == 1 {
                        let (udp, reply) = (udp.clone(), reply.clone());
                        tokio::spawn(async move {
                            tokio::time::sleep(udp_delay).await;
                            let _ = udp.send_to(&reply, from).await;
                        });
                    } else {
                        frames.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
            let (connections, bytes) = (tcp_connections.clone(), tcp_bytes.clone());
            let tcp_task = tokio::spawn(async move {
                while let Ok((mut stream, _)) = listener.accept().await {
                    connections.fetch_add(1, Ordering::Relaxed);
                    let (bytes, reply) = (bytes.clone(), confirmation.clone());
                    tokio::spawn(async move {
                        let mut buf = [0; 2048];
                        let _ = stream.read_exact(&mut buf[..53]).await;
                        tokio::time::sleep(tcp_delay).await;
                        let _ = stream.write_all(&reply).await;
                        while let Ok(len @ 1..) = stream.read(&mut buf).await {
                            bytes.fetch_add(len, Ordering::Relaxed);
                        }
                    });
                }
            });
            Self {
                addr,
                udp_frames,
                tcp_connections,
                tcp_bytes,
                _tasks: [udp_task, tcp_task].map(AbortOnDropHandle::new),
            }
        }

        /// Connect a viewer whose peer takes a while to answer the offer.
        async fn viewer(&self, answer_after: Duration) -> (TransportIo, Signal) {
            let (mut host, viewer) = Signal::memory_pair();
            let start = relay_only(self.addr, SESSION, [0; 32]);
            let answer = async {
                let offer = host.recv().await.unwrap();
                assert!(matches!(offer, SignalMessage::NativeOffer { .. }));
                tokio::time::sleep(answer_after).await;
                let key = EphemeralKey::generate();
                host.send(SignalMessage::NativeAnswer {
                    public_key: URL_SAFE_NO_PAD.encode(key.public_bytes()),
                    version: PROTOCOL_VERSION,
                    candidates: Vec::new(),
                })
                .await
                .unwrap();
            };
            let (transport, ()) =
                tokio::join!(TransportIo::establish(Role::Viewer, viewer, start), answer);
            let mut transport = transport.unwrap();
            transport.poll(Instant::now()).await.unwrap();
            (transport, host)
        }
    }

    #[tokio::test]
    async fn slow_signaling_does_not_abandon_a_confirmed_udp_relay() {
        let relay = SlowRelay::start(Duration::ZERO, Duration::ZERO).await;
        let (mut viewer, _host) = relay.viewer(Duration::from_millis(600)).await;
        run_for(&mut viewer, Duration::from_millis(500)).await;
        assert!(relay.udp_frames.load(Ordering::Relaxed) > 0);
        assert_eq!(relay.tcp_connections.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn a_late_tcp_connection_does_not_replace_a_working_udp_relay() {
        let ms = Duration::from_millis;
        let relay = SlowRelay::start(ms(650), ms(600)).await;
        let (mut viewer, _host) = relay.viewer(Duration::ZERO).await;
        run_for(&mut viewer, ms(1_300)).await;
        assert_eq!(relay.tcp_connections.load(Ordering::Relaxed), 1);
        let before = relay.udp_frames.load(Ordering::Relaxed);
        assert!(before > 0);
        run_for(&mut viewer, ms(300)).await;
        assert!(relay.udp_frames.load(Ordering::Relaxed) > before);
        assert_eq!(relay.tcp_bytes.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn a_receive_error_costs_one_datagram_and_not_the_session() {
        let clock = Arc::new(raydesk_server::SystemClock);
        let hub =
            RelayHub::start("127.0.0.1:0".parse().unwrap(), Some("127.0.0.1"), clock).unwrap();
        let ticket = hub.open_native_session();
        let relay = hub.local_addr();
        let (host_signal, viewer_signal) = Signal::memory_pair();
        let start = |token| relay_only(relay, ticket.session_id, token);
        let (host, viewer) = tokio::join!(
            TransportIo::establish(Role::Host, host_signal, start(ticket.host_token)),
            TransportIo::establish(Role::Viewer, viewer_signal, start(ticket.viewer_token)),
        );
        let (mut host, mut viewer) = (host.unwrap(), viewer.unwrap());
        while !(host.is_ready() && viewer.is_ready()) {
            tokio::select! {
                event = step(&mut host) => event.map(drop).unwrap(),
                event = step(&mut viewer) => event.map(drop).unwrap(),
            }
        }

        // A closed port answers with an ICMP error, which the next receive reports.
        let closed = UdpSocket::bind("127.0.0.1:0").await.unwrap().local_addr();
        host.udp.connect(closed.unwrap()).await.unwrap();
        host.udp.send(b"anyone there?").await.unwrap();
        host.udp.connect(relay).await.unwrap();

        viewer
            .send(&Frame::VideoPli {
                last_good_frame_id: 9,
            })
            .await
            .unwrap();
        let received = timeout(WAIT, async {
            loop {
                if let TransportEvent::Frame(frame) = step(&mut host).await? {
                    return Ok::<_, anyhow::Error>(frame);
                }
            }
        });
        assert!(matches!(
            received.await.unwrap().unwrap(),
            Frame::VideoPli {
                last_good_frame_id: 9
            }
        ));
    }
}
