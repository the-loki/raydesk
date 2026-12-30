use crate::Clock;
use anyhow::Result;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bytes::{BufMut, Bytes, BytesMut};
use hmac::{Hmac, Mac};
use md5::{Digest as _, Md5};
use rand::{RngCore, rngs::OsRng};
use raydesk_shared::signal::IceServer;
use sha1::Sha1;
use sha2::Sha256;
use socket2::{Domain, Protocol, Socket, Type};
use std::{
    collections::HashMap,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, UdpSocket},
    sync::{
        Semaphore,
        mpsc::{self, error::TrySendError},
        watch,
    },
    time::{Instant, interval, timeout, timeout_at},
};

pub const NATIVE_MAGIC: u8 = 0xD2;
pub const NATIVE_OP_REGISTER: u8 = 0x01;
pub const NATIVE_OP_REG_ACK: u8 = 0x02;
pub const NATIVE_OP_FORWARD: u8 = 0x03;
pub const NATIVE_OP_KEEPALIVE: u8 = 0x04;

const REALM: &str = "raydesk";
const MAGIC_COOKIE: u32 = 0x2112_A442;
const FINGERPRINT_XOR: u32 = 0x5354_554E;

const BINDING_REQUEST: u16 = 0x0001;
const BINDING_SUCCESS: u16 = 0x0101;
const ALLOCATE_REQUEST: u16 = 0x0003;
const ALLOCATE_SUCCESS: u16 = 0x0103;
const ALLOCATE_ERROR: u16 = 0x0113;
const REFRESH_REQUEST: u16 = 0x0004;
const REFRESH_SUCCESS: u16 = 0x0104;
const REFRESH_ERROR: u16 = 0x0114;
const CREATE_PERM_REQUEST: u16 = 0x0008;
const CREATE_PERM_SUCCESS: u16 = 0x0108;
const CREATE_PERM_ERROR: u16 = 0x0118;
const CHANNEL_BIND_REQUEST: u16 = 0x0009;
const CHANNEL_BIND_SUCCESS: u16 = 0x0109;
const CHANNEL_BIND_ERROR: u16 = 0x0119;
const SEND_INDICATION: u16 = 0x0016;
const DATA_INDICATION: u16 = 0x0017;

const ATTR_USERNAME: u16 = 0x0006;
const ATTR_MESSAGE_INTEGRITY: u16 = 0x0008;
const ATTR_ERROR_CODE: u16 = 0x0009;
const ATTR_UNKNOWN_ATTRIBUTES: u16 = 0x000A;
const ATTR_CHANNEL_NUMBER: u16 = 0x000C;
const ATTR_LIFETIME: u16 = 0x000D;
const ATTR_XOR_PEER_ADDRESS: u16 = 0x0012;
const ATTR_DATA: u16 = 0x0013;
const ATTR_REALM: u16 = 0x0014;
const ATTR_NONCE: u16 = 0x0015;
const ATTR_XOR_RELAYED_ADDRESS: u16 = 0x0016;
const ATTR_REQUESTED_ADDRESS_FAMILY: u16 = 0x0017;
const ATTR_EVEN_PORT: u16 = 0x0018;
const ATTR_REQUESTED_TRANSPORT: u16 = 0x0019;
const ATTR_DONT_FRAGMENT: u16 = 0x001A;
const ATTR_XOR_MAPPED_ADDRESS: u16 = 0x0020;
const ATTR_RESERVATION_TOKEN: u16 = 0x0022;
const ATTR_PRIORITY: u16 = 0x0024;
const ATTR_USE_CANDIDATE: u16 = 0x0025;
const ATTR_FINGERPRINT: u16 = 0x8028;

const HANDSHAKE_TTL_SECS: i64 = 30;
const NONCE_TTL_SECS: u64 = 300;
const MAX_ALLOC_LIFETIME_SECS: u32 = 600;
const PERMISSION_TTL_SECS: i64 = 300;
const CHANNEL_TTL_SECS: i64 = 600;
const VPORT_START: u16 = 49152;
const VPORT_END: u16 = 65535;
const MAX_TOTAL_ALLOCATIONS: usize = 256;
const MAX_TCP_CONNS: usize = 256;
const TCP_OUTBOUND_CAP: usize = 256;
/// From accept until Allocate or Register succeeds, whatever the client sends in between.
const TCP_AUTH_TIMEOUT: Duration = Duration::from_secs(10);
/// For the rest of a packet once an authenticated client has started it.
const TCP_BODY_TIMEOUT: Duration = Duration::from_secs(10);
/// Lets connections close when accepting fails because no file descriptor is free.
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);
const MAX_TCP_MSG_LEN: usize = 16_384;
const MAX_NATIVE_BODY_LEN: usize = 1320;
const UDP_SOCKET_BUFFER: usize = 4 * 1024 * 1024;
const SWEEP_INTERVAL: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RelayRole {
    Host = 0,
    Viewer = 1,
}

impl RelayRole {
    pub fn opposite(self) -> Self {
        match self {
            Self::Host => Self::Viewer,
            Self::Viewer => Self::Host,
        }
    }

    fn index(self) -> usize {
        self as usize
    }

    fn from_byte(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Host),
            1 => Some(Self::Viewer),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum TransportKind {
    Udp = 0,
    Tcp = 1,
}

impl TransportKind {
    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Debug)]
pub struct TurnCredential {
    pub username: String,
    pub password: String,
}

pub struct WebRtcTicket {
    pub guard: RelaySessionGuard,
    pub host: TurnCredential,
    pub viewer: TurnCredential,
}

pub struct NativeTicket {
    pub guard: RelaySessionGuard,
    pub session_id: [u8; 16],
    pub host_token: [u8; 32],
    pub viewer_token: [u8; 32],
}

enum SessionKind {
    Turn,
    Native,
}

pub struct RelaySessionGuard {
    state: Arc<RelayState>,
    session_id: [u8; 16],
    kind: SessionKind,
}

impl Drop for RelaySessionGuard {
    fn drop(&mut self) {
        let mut inner = self.state.inner.lock().unwrap();
        match self.kind {
            SessionKind::Turn => inner.revoke_turn_session(self.session_id),
            SessionKind::Native => inner.revoke_native_session(self.session_id),
        }
    }
}

struct ShutdownOnDrop(watch::Sender<bool>);

impl Drop for ShutdownOnDrop {
    fn drop(&mut self) {
        let _ = self.0.send(true);
    }
}

#[derive(Clone)]
pub struct RelayHub {
    state: Arc<RelayState>,
    _shutdown: Arc<ShutdownOnDrop>,
}

struct RelayState {
    bound_addr: SocketAddr,
    public_host: String,
    relayed_ip: Ipv4Addr,
    clock: Arc<dyn Clock>,
    nonce_key: [u8; 32],
    udp: Arc<UdpSocket>,
    tcp_limit: Arc<Semaphore>,
    inner: Mutex<HubInner>,
}

struct HubInner {
    next_vport: u16,
    turn_sessions: HashMap<[u8; 16], TurnSession>,
    turn_users: HashMap<String, ([u8; 16], RelayRole)>,
    turn_clients: HashMap<(TransportKind, SocketAddr), ([u8; 16], RelayRole)>,
    relayed_index: HashMap<u16, ([u8; 16], RelayRole, TransportKind)>,
    native_sessions: HashMap<[u8; 16], NativeSession>,
    native_tcp_peers: HashMap<SocketAddr, ([u8; 16], RelayRole)>,
}

#[derive(Default)]
struct NativeEndpoint {
    udp: Option<SocketAddr>,
    tcp: Option<(SocketAddr, mpsc::Sender<Bytes>)>,
    active: Option<TransportKind>,
    last_seen: i64,
}

impl NativeEndpoint {
    fn matches(&self, transport: TransportKind, addr: SocketAddr) -> bool {
        match transport {
            TransportKind::Udp => self.udp == Some(addr),
            TransportKind::Tcp => self.tcp.as_ref().is_some_and(|(a, _)| *a == addr),
        }
    }

    fn delivery(&self, packet: Bytes) -> Option<RelayDelivery> {
        let try_udp = || {
            self.udp.map(|to| RelayDelivery::Udp {
                to,
                packet: packet.clone(),
            })
        };
        let try_tcp = || {
            self.tcp.as_ref().map(|(_, tx)| RelayDelivery::Tcp {
                tx: tx.clone(),
                packet: packet.clone(),
            })
        };
        match self.active {
            Some(TransportKind::Tcp) => try_tcp().or_else(try_udp),
            Some(TransportKind::Udp) | None => try_udp().or_else(try_tcp),
        }
    }
}

struct NativeSession {
    tokens: [[u8; 32]; 2],
    ticket_expires_at: i64,
    peers: [NativeEndpoint; 2],
    revoked: watch::Sender<bool>,
}

struct TurnUserState {
    username: String,
    ha1: [u8; 16],
}

struct TurnSession {
    creds: [TurnUserState; 2],
    ticket_expires_at: i64,
    allocs: [[Option<TurnAlloc>; 2]; 2],
    revoked: watch::Sender<bool>,
}

struct TurnAlloc {
    client_addr: SocketAddr,
    tx_id: [u8; 12],
    vport: u16,
    relayed_addr: SocketAddrV4,
    lifetime: u32,
    expires_at: i64,
    permissions: HashMap<Ipv4Addr, i64>,
    channels_by_num: HashMap<u16, (SocketAddrV4, i64)>,
    channels_by_peer: HashMap<SocketAddrV4, (u16, i64)>,
    tcp_tx: Option<mpsc::Sender<Bytes>>,
}

impl TurnAlloc {
    fn has_permission(&self, ip: Ipv4Addr, now: i64) -> bool {
        self.permissions.get(&ip).is_some_and(|exp| now <= *exp)
    }

    fn channel_for_peer(&self, peer: SocketAddrV4, now: i64) -> Option<u16> {
        self.channels_by_peer
            .get(&peer)
            .filter(|(_, exp)| now <= *exp)
            .map(|(ch, _)| *ch)
    }

    fn peer_for_channel(&self, channel: u16, now: i64) -> Option<SocketAddrV4> {
        self.channels_by_num
            .get(&channel)
            .filter(|(_, exp)| now <= *exp)
            .map(|(peer, _)| *peer)
    }

    fn prune_expired(&mut self, now: i64) {
        self.permissions.retain(|_, exp| now <= *exp);
        self.channels_by_num.retain(|_, (_, exp)| now <= *exp);
        self.channels_by_peer.retain(|_, (_, exp)| now <= *exp);
    }
}

impl HubInner {
    fn new() -> Self {
        Self {
            next_vport: VPORT_START,
            turn_sessions: HashMap::new(),
            turn_users: HashMap::new(),
            turn_clients: HashMap::new(),
            relayed_index: HashMap::new(),
            native_sessions: HashMap::new(),
            native_tcp_peers: HashMap::new(),
        }
    }

    fn allocate_vport(&mut self) -> Option<u16> {
        let range = usize::from(VPORT_END - VPORT_START) + 1;
        for _ in 0..range {
            let port = self.next_vport;
            self.next_vport = if port == VPORT_END {
                VPORT_START
            } else {
                port + 1
            };
            if !self.relayed_index.contains_key(&port) {
                return Some(port);
            }
        }
        None
    }

    fn remove_turn_alloc(
        &mut self,
        session_id: [u8; 16],
        role: RelayRole,
        transport: TransportKind,
    ) {
        if let Some(session) = self.turn_sessions.get_mut(&session_id)
            && let Some(alloc) = session.allocs[role.index()][transport.index()].take()
        {
            self.turn_clients.remove(&(transport, alloc.client_addr));
            self.relayed_index.remove(&alloc.vport);
        }
    }

    fn revoke_turn_session(&mut self, session_id: [u8; 16]) {
        if let Some(mut session) = self.turn_sessions.remove(&session_id) {
            for user in &session.creds {
                self.turn_users.remove(&user.username);
            }
            for role in [RelayRole::Host, RelayRole::Viewer] {
                for transport in [TransportKind::Udp, TransportKind::Tcp] {
                    if let Some(alloc) = session.allocs[role.index()][transport.index()].take() {
                        self.turn_clients.remove(&(transport, alloc.client_addr));
                        self.relayed_index.remove(&alloc.vport);
                    }
                }
            }
            let _ = session.revoked.send(true);
        }
    }

    fn revoke_native_session(&mut self, session_id: [u8; 16]) {
        if let Some(mut session) = self.native_sessions.remove(&session_id) {
            for peer in &mut session.peers {
                if let Some((addr, _)) = peer.tcp.take() {
                    self.native_tcp_peers.remove(&addr);
                }
                peer.udp = None;
                peer.active = None;
            }
            let _ = session.revoked.send(true);
        }
    }

    fn sweep_expired(&mut self, now: i64) {
        let mut expired = Vec::new();
        for (&session_id, session) in &mut self.turn_sessions {
            for role in [RelayRole::Host, RelayRole::Viewer] {
                for transport in [TransportKind::Udp, TransportKind::Tcp] {
                    if let Some(alloc) = &mut session.allocs[role.index()][transport.index()] {
                        if now > alloc.expires_at {
                            expired.push((session_id, role, transport));
                        } else {
                            alloc.prune_expired(now);
                        }
                    }
                }
            }
        }
        for (session_id, role, transport) in expired {
            self.remove_turn_alloc(session_id, role, transport);
        }
    }
}

pub fn validate_public_ip(host: &str) -> Result<()> {
    anyhow::ensure!(
        !host.is_empty()
            && !host.chars().any(|c| {
                c.is_whitespace() || c.is_control() || matches!(c, '/' | '@' | ':' | '?' | '#')
            }),
        "RAYDESK_PUBLIC_IP must be a bare IPv4 address or hostname without scheme or port"
    );
    Ok(())
}

fn resolve_relayed_ip(public_ip: Option<&str>, bound: SocketAddr) -> Result<Ipv4Addr> {
    if let Some(host) = public_ip {
        if let Ok(ip) = host.parse::<Ipv4Addr>() {
            return Ok(ip);
        }
        let mut fallback = None;
        for addr in (host, 0).to_socket_addrs()? {
            if let IpAddr::V4(ip) = addr.ip() {
                if !ip.is_loopback() && !ip.is_unspecified() {
                    return Ok(ip);
                }
                fallback.get_or_insert(ip);
            }
        }
        return fallback.ok_or_else(|| anyhow::anyhow!("cannot resolve IPv4 for {host}"));
    }
    match bound.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() => Ok(ip),
        _ => Ok(Ipv4Addr::LOCALHOST),
    }
}

fn bind_tcp_socket(addr: SocketAddr) -> io::Result<std::net::TcpListener> {
    let sock = Socket::new(Domain::for_address(addr), Type::STREAM, Some(Protocol::TCP))?;
    sock.set_reuse_address(true)?;
    sock.set_nonblocking(true)?;
    sock.bind(&addr.into())?;
    sock.listen(128)?;
    Ok(sock.into())
}

fn bind_udp_socket(addr: SocketAddr) -> io::Result<std::net::UdpSocket> {
    let sock = Socket::new(Domain::for_address(addr), Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_nonblocking(true)?;
    // Best-effort buffer sizing; container rmem_max/wmem_max may clamp lower.
    let _ = sock.set_recv_buffer_size(UDP_SOCKET_BUFFER);
    let _ = sock.set_send_buffer_size(UDP_SOCKET_BUFFER);
    sock.bind(&addr.into())?;
    Ok(sock.into())
}

fn bind_dual(addr: SocketAddr) -> Result<(std::net::TcpListener, std::net::UdpSocket)> {
    if addr.port() != 0 {
        let tcp = bind_tcp_socket(addr)?;
        let udp = bind_udp_socket(addr)?;
        return Ok((tcp, udp));
    }
    let mut last_err = None;
    for _ in 0..16 {
        let tcp = bind_tcp_socket(addr)?;
        let bound = tcp.local_addr()?;
        match bind_udp_socket(bound) {
            Ok(udp) => return Ok((tcp, udp)),
            Err(err) if err.kind() == io::ErrorKind::AddrInUse => {
                last_err = Some(err);
                continue;
            }
            Err(err) => return Err(err.into()),
        }
    }
    Err(last_err
        .map(anyhow::Error::from)
        .unwrap_or_else(|| anyhow::anyhow!("failed to bind shared UDP+TCP relay port")))
}

impl RelayHub {
    pub fn start(
        listen: SocketAddr,
        public_ip: Option<&str>,
        clock: Arc<dyn Clock>,
    ) -> Result<Self> {
        if let Some(host) = public_ip {
            validate_public_ip(host)?;
        }
        let (tcp_std, udp_std) = bind_dual(listen)?;
        let bound_addr = tcp_std.local_addr()?;
        let public_host = match public_ip {
            Some(host) => host.to_owned(),
            None if !bound_addr.ip().is_unspecified() => bound_addr.ip().to_string(),
            None => Ipv4Addr::LOCALHOST.to_string(),
        };
        let relayed_ip = resolve_relayed_ip(public_ip, bound_addr)?;
        let tcp = TcpListener::from_std(tcp_std)?;
        let udp = Arc::new(UdpSocket::from_std(udp_std)?);

        let mut nonce_key = [0u8; 32];
        OsRng.fill_bytes(&mut nonce_key);

        let state = Arc::new(RelayState {
            bound_addr,
            public_host,
            relayed_ip,
            clock,
            nonce_key,
            udp: Arc::clone(&udp),
            tcp_limit: Arc::new(Semaphore::new(MAX_TCP_CONNS)),
            inner: Mutex::new(HubInner::new()),
        });

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        tokio::spawn(udp_loop(Arc::clone(&state), udp, shutdown_rx.clone()));
        tokio::spawn(tcp_accept_loop(
            Arc::clone(&state),
            tcp,
            shutdown_rx.clone(),
        ));
        tokio::spawn(sweep_loop(Arc::clone(&state), shutdown_rx));

        Ok(Self {
            state,
            _shutdown: Arc::new(ShutdownOnDrop(shutdown_tx)),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.state.bound_addr
    }

    pub fn public_addr(&self) -> String {
        format!(
            "{}:{}",
            self.state.public_host,
            self.state.bound_addr.port()
        )
    }

    pub fn relayed_ip(&self) -> Ipv4Addr {
        self.state.relayed_ip
    }

    pub fn ice_servers(&self, cred: &TurnCredential, relay_only: bool) -> Vec<IceServer> {
        let addr = self.public_addr();
        let mut servers = Vec::with_capacity(2);
        if !relay_only {
            servers.push(IceServer {
                urls: vec![format!("stun:{addr}")],
                username: None,
                credential: None,
            });
        }
        servers.push(IceServer {
            urls: vec![
                format!("turn:{addr}?transport=udp"),
                format!("turn:{addr}?transport=tcp"),
            ],
            username: Some(cred.username.clone()),
            credential: Some(cred.password.clone()),
        });
        servers
    }

    pub fn open_webrtc_session(&self) -> WebRtcTicket {
        let mut session_id = [0u8; 16];
        OsRng.fill_bytes(&mut session_id);
        let host = random_turn_cred();
        let viewer = random_turn_cred();
        let now = self.state.now();
        let (revoked, _) = watch::channel(false);
        let session = TurnSession {
            creds: [
                TurnUserState {
                    username: host.username.clone(),
                    ha1: compute_ha1(&host.username, &host.password),
                },
                TurnUserState {
                    username: viewer.username.clone(),
                    ha1: compute_ha1(&viewer.username, &viewer.password),
                },
            ],
            ticket_expires_at: now + HANDSHAKE_TTL_SECS,
            allocs: [[None, None], [None, None]],
            revoked,
        };
        let mut inner = self.state.inner.lock().unwrap();
        inner
            .turn_users
            .insert(host.username.clone(), (session_id, RelayRole::Host));
        inner
            .turn_users
            .insert(viewer.username.clone(), (session_id, RelayRole::Viewer));
        inner.turn_sessions.insert(session_id, session);
        WebRtcTicket {
            guard: RelaySessionGuard {
                state: Arc::clone(&self.state),
                session_id,
                kind: SessionKind::Turn,
            },
            host,
            viewer,
        }
    }

    pub fn open_native_session(&self) -> NativeTicket {
        let mut session_id = [0u8; 16];
        let mut host_token = [0u8; 32];
        let mut viewer_token = [0u8; 32];
        OsRng.fill_bytes(&mut session_id);
        OsRng.fill_bytes(&mut host_token);
        OsRng.fill_bytes(&mut viewer_token);
        let now = self.state.now();
        let (revoked, _) = watch::channel(false);
        let session = NativeSession {
            tokens: [host_token, viewer_token],
            ticket_expires_at: now + HANDSHAKE_TTL_SECS,
            peers: [NativeEndpoint::default(), NativeEndpoint::default()],
            revoked,
        };
        self.state
            .inner
            .lock()
            .unwrap()
            .native_sessions
            .insert(session_id, session);
        NativeTicket {
            guard: RelaySessionGuard {
                state: Arc::clone(&self.state),
                session_id,
                kind: SessionKind::Native,
            },
            session_id,
            host_token,
            viewer_token,
        }
    }

    pub fn allocation_count(&self) -> usize {
        self.state.inner.lock().unwrap().turn_clients.len()
    }

    pub fn session_count(&self) -> usize {
        let inner = self.state.inner.lock().unwrap();
        inner.turn_sessions.len() + inner.native_sessions.len()
    }
}

fn random_turn_cred() -> TurnCredential {
    let mut user = [0u8; 16];
    let mut pass = [0u8; 24];
    OsRng.fill_bytes(&mut user);
    OsRng.fill_bytes(&mut pass);
    TurnCredential {
        username: URL_SAFE_NO_PAD.encode(user),
        password: URL_SAFE_NO_PAD.encode(pass),
    }
}

fn compute_ha1(username: &str, password: &str) -> [u8; 16] {
    Md5::digest(format!("{username}:{REALM}:{password}")).into()
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NonceStatus {
    Valid,
    Stale,
    Invalid,
}

enum RelayDelivery {
    Udp {
        to: SocketAddr,
        packet: Bytes,
    },
    Tcp {
        tx: mpsc::Sender<Bytes>,
        packet: Bytes,
    },
}

struct StunOutcome {
    reply: Option<Bytes>,
    forward: Option<RelayDelivery>,
    revoked: Option<watch::Receiver<bool>>,
}

impl StunOutcome {
    fn none() -> Self {
        Self {
            reply: None,
            forward: None,
            revoked: None,
        }
    }

    fn reply(packet: Bytes) -> Self {
        Self {
            reply: Some(packet),
            forward: None,
            revoked: None,
        }
    }
}

impl RelayState {
    fn now(&self) -> i64 {
        self.clock.unix_seconds()
    }

    fn now_u64(&self) -> u64 {
        self.clock.unix_seconds().max(0) as u64
    }

    fn make_nonce(&self, now_secs: u64, ip: IpAddr) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.nonce_key).unwrap();
        mac.update(&now_secs.to_be_bytes());
        match ip {
            IpAddr::V4(v4) => {
                mac.update(&[4]);
                mac.update(&v4.octets());
            }
            IpAddr::V6(v6) => {
                mac.update(&[6]);
                mac.update(&v6.octets());
            }
        }
        let tag = mac.finalize().into_bytes();
        let mut raw = [0u8; 20];
        raw[..8].copy_from_slice(&now_secs.to_be_bytes());
        raw[8..20].copy_from_slice(&tag[..12]);
        URL_SAFE_NO_PAD.encode(raw)
    }

    fn verify_nonce(&self, nonce: &str, ip: IpAddr, now_secs: u64) -> NonceStatus {
        let Ok(raw) = URL_SAFE_NO_PAD.decode(nonce) else {
            return NonceStatus::Invalid;
        };
        if raw.len() != 20 {
            return NonceStatus::Invalid;
        }
        let ts = u64::from_be_bytes(raw[..8].try_into().unwrap());
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.nonce_key).unwrap();
        mac.update(&ts.to_be_bytes());
        match ip {
            IpAddr::V4(v4) => {
                mac.update(&[4]);
                mac.update(&v4.octets());
            }
            IpAddr::V6(v6) => {
                mac.update(&[6]);
                mac.update(&v6.octets());
            }
        }
        let tag = mac.finalize().into_bytes();
        if !ct_eq(&tag[..12], &raw[8..20]) {
            return NonceStatus::Invalid;
        }
        if ts > now_secs.saturating_add(60) || now_secs.saturating_sub(ts) > NONCE_TTL_SECS {
            return NonceStatus::Stale;
        }
        NonceStatus::Valid
    }

    fn handle_stun_packet(
        &self,
        raw: &[u8],
        client_addr: SocketAddr,
        transport: TransportKind,
        tcp_tx: Option<&mpsc::Sender<Bytes>>,
    ) -> StunOutcome {
        let Some(pkt) = parse_stun(raw) else {
            return StunOutcome::none();
        };
        match pkt.msg_type {
            BINDING_REQUEST => {
                let mut b = StunBuilder::new(BINDING_SUCCESS, pkt.tx_id);
                b.xor_addr(ATTR_XOR_MAPPED_ADDRESS, client_addr, &pkt.tx_id);
                StunOutcome::reply(b.finish(None))
            }
            ALLOCATE_REQUEST => self.handle_allocate(raw, &pkt, client_addr, transport, tcp_tx),
            REFRESH_REQUEST => self.handle_refresh(raw, &pkt, client_addr, transport),
            CREATE_PERM_REQUEST => self.handle_create_permission(raw, &pkt, client_addr, transport),
            CHANNEL_BIND_REQUEST => self.handle_channel_bind(raw, &pkt, client_addr, transport),
            SEND_INDICATION => self.handle_send_indication(&pkt, client_addr, transport),
            _ => StunOutcome::none(),
        }
    }

    fn authenticate_request(
        &self,
        inner: &HubInner,
        raw: &[u8],
        pkt: &ParsedStun<'_>,
        client_addr: SocketAddr,
        error_type: u16,
    ) -> std::result::Result<([u8; 16], RelayRole, [u8; 16]), Bytes> {
        let now_u64 = self.now_u64();
        let challenge = |code: u16, reason: &str| {
            let mut b = StunBuilder::new(error_type, pkt.tx_id);
            b.error_code(code, reason);
            b.attr(ATTR_REALM, REALM.as_bytes());
            let nonce = self.make_nonce(now_u64, client_addr.ip());
            b.attr(ATTR_NONCE, nonce.as_bytes());
            b.finish(None)
        };

        let (Some(mi_offset), Some(mi_tag)) = (pkt.mi_offset, pkt.mi_tag) else {
            return Err(challenge(401, "Unauthorized"));
        };
        let (Some(username), Some(realm), Some(nonce)) = (pkt.username, pkt.realm, pkt.nonce)
        else {
            let mut b = StunBuilder::new(error_type, pkt.tx_id);
            b.error_code(400, "Bad Request");
            return Err(b.finish(None));
        };
        if realm != REALM {
            return Err(challenge(401, "Unauthorized"));
        }
        match self.verify_nonce(nonce, client_addr.ip(), now_u64) {
            NonceStatus::Invalid => return Err(challenge(401, "Unauthorized")),
            NonceStatus::Stale => return Err(challenge(438, "Stale Nonce")),
            NonceStatus::Valid => {}
        }
        let Some(&(session_id, role)) = inner.turn_users.get(username) else {
            return Err(challenge(401, "Unauthorized"));
        };
        let Some(session) = inner.turn_sessions.get(&session_id) else {
            return Err(challenge(401, "Unauthorized"));
        };
        let ha1 = session.creds[role.index()].ha1;
        if !verify_message_integrity(raw, mi_offset, &mi_tag, &ha1) {
            return Err(challenge(401, "Unauthorized"));
        }
        Ok((session_id, role, ha1))
    }

    fn handle_allocate(
        &self,
        raw: &[u8],
        pkt: &ParsedStun<'_>,
        client_addr: SocketAddr,
        transport: TransportKind,
        tcp_tx: Option<&mpsc::Sender<Bytes>>,
    ) -> StunOutcome {
        let now = self.now();
        let mut inner = self.inner.lock().unwrap();
        let (session_id, role, ha1) =
            match self.authenticate_request(&inner, raw, pkt, client_addr, ALLOCATE_ERROR) {
                Ok(v) => v,
                Err(resp) => return StunOutcome::reply(resp),
            };

        if !pkt.unknown_required.is_empty() {
            let mut b = StunBuilder::new(ALLOCATE_ERROR, pkt.tx_id);
            b.error_code(420, "Unknown Attribute");
            let mut unk = Vec::with_capacity(pkt.unknown_required.len() * 2);
            for attr in &pkt.unknown_required {
                unk.extend_from_slice(&attr.to_be_bytes());
            }
            b.attr(ATTR_UNKNOWN_ATTRIBUTES, &unk);
            return StunOutcome::reply(b.finish(Some(&ha1)));
        }

        // Retransmit idempotency / existing 5-tuple check.
        if let Some(&(existing_sid, existing_role)) =
            inner.turn_clients.get(&(transport, client_addr))
        {
            if existing_sid == session_id
                && existing_role == role
                && let Some(session) = inner.turn_sessions.get(&session_id)
                && let Some(alloc) = &session.allocs[role.index()][transport.index()]
                && alloc.tx_id == pkt.tx_id
            {
                let mut b = StunBuilder::new(ALLOCATE_SUCCESS, pkt.tx_id);
                b.xor_addr(
                    ATTR_XOR_RELAYED_ADDRESS,
                    SocketAddr::V4(alloc.relayed_addr),
                    &pkt.tx_id,
                );
                b.attr(ATTR_LIFETIME, &alloc.lifetime.to_be_bytes());
                b.xor_addr(ATTR_XOR_MAPPED_ADDRESS, client_addr, &pkt.tx_id);
                return StunOutcome {
                    reply: Some(b.finish(Some(&ha1))),
                    forward: None,
                    revoked: Some(session.revoked.subscribe()),
                };
            }
            return StunOutcome::reply(signed_error(
                ALLOCATE_ERROR,
                pkt.tx_id,
                437,
                "Allocation Mismatch",
                &ha1,
            ));
        }

        if pkt.unsupported_even_port {
            return StunOutcome::reply(signed_error(
                ALLOCATE_ERROR,
                pkt.tx_id,
                508,
                "Insufficient Capacity",
                &ha1,
            ));
        }

        match pkt.requested_transport {
            None => {
                return StunOutcome::reply(signed_error(
                    ALLOCATE_ERROR,
                    pkt.tx_id,
                    400,
                    "Bad Request",
                    &ha1,
                ));
            }
            Some(17) => {}
            Some(_) => {
                return StunOutcome::reply(signed_error(
                    ALLOCATE_ERROR,
                    pkt.tx_id,
                    442,
                    "Unsupported Transport Protocol",
                    &ha1,
                ));
            }
        }

        if let Some(fam) = pkt.requested_addr_family
            && fam != 0x01
        {
            return StunOutcome::reply(signed_error(
                ALLOCATE_ERROR,
                pkt.tx_id,
                440,
                "Address Family not Supported",
                &ha1,
            ));
        }

        let Some(session) = inner.turn_sessions.get(&session_id) else {
            return StunOutcome::reply(self.unauthorized(
                ALLOCATE_ERROR,
                pkt.tx_id,
                client_addr.ip(),
            ));
        };
        if now > session.ticket_expires_at {
            return StunOutcome::reply(self.unauthorized(
                ALLOCATE_ERROR,
                pkt.tx_id,
                client_addr.ip(),
            ));
        }
        if session.allocs[role.index()][transport.index()].is_some()
            || inner.turn_clients.len() >= MAX_TOTAL_ALLOCATIONS
        {
            return StunOutcome::reply(signed_error(
                ALLOCATE_ERROR,
                pkt.tx_id,
                486,
                "Allocation Quota Reached",
                &ha1,
            ));
        }

        let Some(vport) = inner.allocate_vport() else {
            return StunOutcome::reply(signed_error(
                ALLOCATE_ERROR,
                pkt.tx_id,
                508,
                "Insufficient Capacity",
                &ha1,
            ));
        };
        let lifetime = pkt
            .lifetime
            .filter(|&v| v > 0)
            .unwrap_or(MAX_ALLOC_LIFETIME_SECS)
            .min(MAX_ALLOC_LIFETIME_SECS);
        let relayed_addr = SocketAddrV4::new(self.relayed_ip, vport);
        let alloc = TurnAlloc {
            client_addr,
            tx_id: pkt.tx_id,
            vport,
            relayed_addr,
            lifetime,
            expires_at: now + i64::from(lifetime),
            permissions: HashMap::new(),
            channels_by_num: HashMap::new(),
            channels_by_peer: HashMap::new(),
            tcp_tx: tcp_tx.cloned(),
        };
        let session = inner.turn_sessions.get_mut(&session_id).unwrap();
        let revoked_rx = session.revoked.subscribe();
        session.allocs[role.index()][transport.index()] = Some(alloc);
        inner
            .turn_clients
            .insert((transport, client_addr), (session_id, role));
        inner
            .relayed_index
            .insert(vport, (session_id, role, transport));

        let mut b = StunBuilder::new(ALLOCATE_SUCCESS, pkt.tx_id);
        b.xor_addr(
            ATTR_XOR_RELAYED_ADDRESS,
            SocketAddr::V4(relayed_addr),
            &pkt.tx_id,
        );
        b.attr(ATTR_LIFETIME, &lifetime.to_be_bytes());
        b.xor_addr(ATTR_XOR_MAPPED_ADDRESS, client_addr, &pkt.tx_id);
        StunOutcome {
            reply: Some(b.finish(Some(&ha1))),
            forward: None,
            revoked: Some(revoked_rx),
        }
    }

    fn handle_refresh(
        &self,
        raw: &[u8],
        pkt: &ParsedStun<'_>,
        client_addr: SocketAddr,
        transport: TransportKind,
    ) -> StunOutcome {
        let now = self.now();
        let mut inner = self.inner.lock().unwrap();
        let (session_id, role, ha1) =
            match self.authenticate_request(&inner, raw, pkt, client_addr, REFRESH_ERROR) {
                Ok(v) => v,
                Err(resp) => return StunOutcome::reply(resp),
            };
        if inner.turn_clients.get(&(transport, client_addr)) != Some(&(session_id, role)) {
            return StunOutcome::reply(signed_error(
                REFRESH_ERROR,
                pkt.tx_id,
                437,
                "Allocation Mismatch",
                &ha1,
            ));
        }
        let requested = pkt.lifetime.unwrap_or(MAX_ALLOC_LIFETIME_SECS);
        if requested == 0 {
            inner.remove_turn_alloc(session_id, role, transport);
            let mut b = StunBuilder::new(REFRESH_SUCCESS, pkt.tx_id);
            b.attr(ATTR_LIFETIME, &0u32.to_be_bytes());
            return StunOutcome::reply(b.finish(Some(&ha1)));
        }
        let lifetime = requested.min(MAX_ALLOC_LIFETIME_SECS);
        if let Some(session) = inner.turn_sessions.get_mut(&session_id)
            && let Some(alloc) = &mut session.allocs[role.index()][transport.index()]
        {
            if now > alloc.expires_at {
                inner.remove_turn_alloc(session_id, role, transport);
                return StunOutcome::reply(signed_error(
                    REFRESH_ERROR,
                    pkt.tx_id,
                    437,
                    "Allocation Mismatch",
                    &ha1,
                ));
            }
            alloc.lifetime = lifetime;
            alloc.expires_at = now + i64::from(lifetime);
            let mut b = StunBuilder::new(REFRESH_SUCCESS, pkt.tx_id);
            b.attr(ATTR_LIFETIME, &lifetime.to_be_bytes());
            return StunOutcome::reply(b.finish(Some(&ha1)));
        }
        StunOutcome::reply(signed_error(
            REFRESH_ERROR,
            pkt.tx_id,
            437,
            "Allocation Mismatch",
            &ha1,
        ))
    }

    fn handle_create_permission(
        &self,
        raw: &[u8],
        pkt: &ParsedStun<'_>,
        client_addr: SocketAddr,
        transport: TransportKind,
    ) -> StunOutcome {
        let now = self.now();
        let mut inner = self.inner.lock().unwrap();
        let (session_id, role, ha1) =
            match self.authenticate_request(&inner, raw, pkt, client_addr, CREATE_PERM_ERROR) {
                Ok(v) => v,
                Err(resp) => return StunOutcome::reply(resp),
            };
        if inner.turn_clients.get(&(transport, client_addr)) != Some(&(session_id, role)) {
            return StunOutcome::reply(signed_error(
                CREATE_PERM_ERROR,
                pkt.tx_id,
                437,
                "Allocation Mismatch",
                &ha1,
            ));
        }
        if pkt.peer_addrs.is_empty() {
            return StunOutcome::reply(signed_error(
                CREATE_PERM_ERROR,
                pkt.tx_id,
                400,
                "Bad Request",
                &ha1,
            ));
        }
        let Some(session) = inner.turn_sessions.get_mut(&session_id) else {
            return StunOutcome::reply(signed_error(
                CREATE_PERM_ERROR,
                pkt.tx_id,
                437,
                "Allocation Mismatch",
                &ha1,
            ));
        };
        if session.allocs[role.index()][transport.index()]
            .as_ref()
            .is_none_or(|a| now > a.expires_at)
        {
            inner.remove_turn_alloc(session_id, role, transport);
            return StunOutcome::reply(signed_error(
                CREATE_PERM_ERROR,
                pkt.tx_id,
                437,
                "Allocation Mismatch",
                &ha1,
            ));
        }

        // Strict session-pair check: every requested peer must match an active opposite-role
        // virtual relayed address inside the exact same session.
        let opp_idx = role.opposite().index();
        let opp_addrs: Vec<SocketAddrV4> = session.allocs[opp_idx]
            .iter()
            .flatten()
            .filter(|a| now <= a.expires_at)
            .map(|a| a.relayed_addr)
            .collect();

        let mut allowed_ips = Vec::with_capacity(pkt.peer_addrs.len());
        for &peer in &pkt.peer_addrs {
            let SocketAddr::V4(v4) = peer else {
                return StunOutcome::reply(signed_error(
                    CREATE_PERM_ERROR,
                    pkt.tx_id,
                    403,
                    "Forbidden",
                    &ha1,
                ));
            };
            let matched = opp_addrs
                .iter()
                .any(|opp| opp.ip() == v4.ip() && (v4.port() == 0 || opp.port() == v4.port()));
            if !matched {
                return StunOutcome::reply(signed_error(
                    CREATE_PERM_ERROR,
                    pkt.tx_id,
                    403,
                    "Forbidden",
                    &ha1,
                ));
            }
            allowed_ips.push(*v4.ip());
        }

        let alloc = session.allocs[role.index()][transport.index()]
            .as_mut()
            .unwrap();
        for ip in allowed_ips {
            alloc.permissions.insert(ip, now + PERMISSION_TTL_SECS);
        }
        let b = StunBuilder::new(CREATE_PERM_SUCCESS, pkt.tx_id);
        StunOutcome::reply(b.finish(Some(&ha1)))
    }

    fn handle_channel_bind(
        &self,
        raw: &[u8],
        pkt: &ParsedStun<'_>,
        client_addr: SocketAddr,
        transport: TransportKind,
    ) -> StunOutcome {
        let now = self.now();
        let mut inner = self.inner.lock().unwrap();
        let (session_id, role, ha1) =
            match self.authenticate_request(&inner, raw, pkt, client_addr, CHANNEL_BIND_ERROR) {
                Ok(v) => v,
                Err(resp) => return StunOutcome::reply(resp),
            };
        if inner.turn_clients.get(&(transport, client_addr)) != Some(&(session_id, role)) {
            return StunOutcome::reply(signed_error(
                CHANNEL_BIND_ERROR,
                pkt.tx_id,
                437,
                "Allocation Mismatch",
                &ha1,
            ));
        }
        let Some(channel) = pkt
            .channel_number
            .filter(|&c| (0x4000..=0x7FFF).contains(&c))
        else {
            return StunOutcome::reply(signed_error(
                CHANNEL_BIND_ERROR,
                pkt.tx_id,
                400,
                "Bad Request",
                &ha1,
            ));
        };
        let Some(&peer) = pkt.peer_addrs.first() else {
            return StunOutcome::reply(signed_error(
                CHANNEL_BIND_ERROR,
                pkt.tx_id,
                400,
                "Bad Request",
                &ha1,
            ));
        };
        let SocketAddr::V4(v4) = peer else {
            return StunOutcome::reply(signed_error(
                CHANNEL_BIND_ERROR,
                pkt.tx_id,
                403,
                "Forbidden",
                &ha1,
            ));
        };
        let Some(session) = inner.turn_sessions.get_mut(&session_id) else {
            return StunOutcome::reply(signed_error(
                CHANNEL_BIND_ERROR,
                pkt.tx_id,
                437,
                "Allocation Mismatch",
                &ha1,
            ));
        };
        if session.allocs[role.index()][transport.index()]
            .as_ref()
            .is_none_or(|a| now > a.expires_at)
        {
            inner.remove_turn_alloc(session_id, role, transport);
            return StunOutcome::reply(signed_error(
                CHANNEL_BIND_ERROR,
                pkt.tx_id,
                437,
                "Allocation Mismatch",
                &ha1,
            ));
        }

        let opp_idx = role.opposite().index();
        let matches_peer = session.allocs[opp_idx]
            .iter()
            .flatten()
            .any(|opp| now <= opp.expires_at && opp.relayed_addr == v4);
        if !matches_peer {
            return StunOutcome::reply(signed_error(
                CHANNEL_BIND_ERROR,
                pkt.tx_id,
                403,
                "Forbidden",
                &ha1,
            ));
        }

        let alloc = session.allocs[role.index()][transport.index()]
            .as_mut()
            .unwrap();
        alloc.prune_expired(now);
        if alloc
            .channels_by_num
            .get(&channel)
            .is_some_and(|(bound, _)| *bound != v4)
            || alloc
                .channels_by_peer
                .get(&v4)
                .is_some_and(|(bound_ch, _)| *bound_ch != channel)
        {
            return StunOutcome::reply(signed_error(
                CHANNEL_BIND_ERROR,
                pkt.tx_id,
                400,
                "Bad Request",
                &ha1,
            ));
        }
        alloc
            .channels_by_num
            .insert(channel, (v4, now + CHANNEL_TTL_SECS));
        alloc
            .channels_by_peer
            .insert(v4, (channel, now + CHANNEL_TTL_SECS));
        alloc
            .permissions
            .insert(*v4.ip(), now + PERMISSION_TTL_SECS);
        let b = StunBuilder::new(CHANNEL_BIND_SUCCESS, pkt.tx_id);
        StunOutcome::reply(b.finish(Some(&ha1)))
    }

    fn handle_send_indication(
        &self,
        pkt: &ParsedStun<'_>,
        client_addr: SocketAddr,
        transport: TransportKind,
    ) -> StunOutcome {
        let Some(&SocketAddr::V4(target)) = pkt.peer_addrs.first() else {
            return StunOutcome::none();
        };
        let Some(payload) = pkt.data else {
            return StunOutcome::none();
        };
        let delivery = self.forward_turn_payload(client_addr, transport, target, payload, None);
        StunOutcome {
            reply: None,
            forward: delivery,
            revoked: None,
        }
    }

    fn handle_channel_data(
        &self,
        channel: u16,
        payload: &[u8],
        client_addr: SocketAddr,
        transport: TransportKind,
    ) -> Option<RelayDelivery> {
        self.forward_turn_payload(
            client_addr,
            transport,
            SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0),
            payload,
            Some(channel),
        )
    }

    fn forward_turn_payload(
        &self,
        client_addr: SocketAddr,
        transport: TransportKind,
        explicit_target: SocketAddrV4,
        payload: &[u8],
        via_channel: Option<u16>,
    ) -> Option<RelayDelivery> {
        let now = self.now();
        let inner = self.inner.lock().unwrap();
        let &(session_id, role) = inner.turn_clients.get(&(transport, client_addr))?;
        let session = inner.turn_sessions.get(&session_id)?;
        let sender = session.allocs[role.index()][transport.index()].as_ref()?;
        if now > sender.expires_at {
            return None;
        }
        let target = match via_channel {
            Some(ch) => sender.peer_for_channel(ch, now)?,
            None => {
                if !sender.has_permission(*explicit_target.ip(), now) {
                    return None;
                }
                explicit_target
            }
        };
        let &(dst_sid, dst_role, dst_transport) = inner.relayed_index.get(&target.port())?;
        if dst_sid != session_id || dst_role != role.opposite() {
            return None;
        }
        let receiver = session.allocs[dst_role.index()][dst_transport.index()].as_ref()?;
        if now > receiver.expires_at || receiver.relayed_addr != target {
            return None;
        }
        if !receiver.has_permission(*sender.relayed_addr.ip(), now) {
            return None;
        }

        let packet = if let Some(ch) = receiver.channel_for_peer(sender.relayed_addr, now) {
            encode_channel_data(ch, payload, dst_transport == TransportKind::Tcp)
        } else {
            encode_data_indication(sender.relayed_addr, payload)
        };

        match dst_transport {
            TransportKind::Udp => Some(RelayDelivery::Udp {
                to: receiver.client_addr,
                packet,
            }),
            TransportKind::Tcp => Some(RelayDelivery::Tcp {
                tx: receiver.tcp_tx.clone()?,
                packet,
            }),
        }
    }

    fn unauthorized(&self, error_type: u16, tx_id: [u8; 12], ip: IpAddr) -> Bytes {
        let mut b = StunBuilder::new(error_type, tx_id);
        b.error_code(401, "Unauthorized");
        b.attr(ATTR_REALM, REALM.as_bytes());
        let nonce = self.make_nonce(self.now_u64(), ip);
        b.attr(ATTR_NONCE, nonce.as_bytes());
        b.finish(None)
    }

    fn cleanup_tcp_peer(&self, peer_addr: SocketAddr) {
        let mut inner = self.inner.lock().unwrap();
        if let Some((session_id, role)) = inner
            .turn_clients
            .get(&(TransportKind::Tcp, peer_addr))
            .copied()
        {
            inner.remove_turn_alloc(session_id, role, TransportKind::Tcp);
        }
        if let Some((session_id, role)) = inner.native_tcp_peers.remove(&peer_addr)
            && let Some(session) = inner.native_sessions.get_mut(&session_id)
        {
            let ep = &mut session.peers[role.index()];
            if ep.tcp.as_ref().is_some_and(|(a, _)| *a == peer_addr) {
                ep.tcp = None;
                ep.active = ep.udp.map(|_| TransportKind::Udp);
            }
        }
    }

    fn handle_native_frame(
        &self,
        opcode: u8,
        body: &[u8],
        client_addr: SocketAddr,
        transport: TransportKind,
        tcp_tx: Option<&mpsc::Sender<Bytes>>,
    ) -> StunOutcome {
        let now = self.now();
        match opcode {
            NATIVE_OP_REGISTER => {
                if body.len() != 49 {
                    return StunOutcome::none();
                }
                let session_id: [u8; 16] = body[..16].try_into().unwrap();
                let Some(role) = RelayRole::from_byte(body[16]) else {
                    return StunOutcome::reply(encode_native_reg_ack(&session_id, 1));
                };
                let token = &body[17..49];
                let mut inner = self.inner.lock().unwrap();
                let Some(session) = inner.native_sessions.get_mut(&session_id) else {
                    return StunOutcome::reply(encode_native_reg_ack(&session_id, 1));
                };
                if !ct_eq(&session.tokens[role.index()], token) {
                    return StunOutcome::reply(encode_native_reg_ack(&session_id, 1));
                }
                let ep = &mut session.peers[role.index()];
                match transport {
                    TransportKind::Udp => {
                        if ep.udp == Some(client_addr) {
                            ep.last_seen = now;
                            ep.active = Some(TransportKind::Udp);
                            return StunOutcome::reply(encode_native_reg_ack(&session_id, 0));
                        }
                        if ep.udp.is_some()
                            || now > session.ticket_expires_at
                            || ep
                                .tcp
                                .as_ref()
                                .is_some_and(|(addr, _)| addr.ip() != client_addr.ip())
                        {
                            return StunOutcome::reply(encode_native_reg_ack(&session_id, 1));
                        }
                        ep.udp = Some(client_addr);
                        ep.active = Some(TransportKind::Udp);
                        ep.last_seen = now;
                        StunOutcome::reply(encode_native_reg_ack(&session_id, 0))
                    }
                    TransportKind::Tcp => {
                        let Some(tx) = tcp_tx else {
                            return StunOutcome::reply(encode_native_reg_ack(&session_id, 1));
                        };
                        if ep.tcp.as_ref().is_some_and(|(a, _)| *a == client_addr) {
                            ep.last_seen = now;
                            ep.active = Some(TransportKind::Tcp);
                            return StunOutcome {
                                reply: Some(encode_native_reg_ack(&session_id, 0)),
                                forward: None,
                                revoked: Some(session.revoked.subscribe()),
                            };
                        }
                        if ep.tcp.is_some()
                            || now > session.ticket_expires_at
                            || ep.udp.is_some_and(|addr| addr.ip() != client_addr.ip())
                        {
                            return StunOutcome::reply(encode_native_reg_ack(&session_id, 1));
                        }
                        let revoked = session.revoked.subscribe();
                        ep.tcp = Some((client_addr, tx.clone()));
                        ep.active = Some(TransportKind::Tcp);
                        ep.last_seen = now;
                        inner
                            .native_tcp_peers
                            .insert(client_addr, (session_id, role));
                        StunOutcome {
                            reply: Some(encode_native_reg_ack(&session_id, 0)),
                            forward: None,
                            revoked: Some(revoked),
                        }
                    }
                }
            }
            NATIVE_OP_FORWARD => {
                if !(18..=MAX_NATIVE_BODY_LEN).contains(&body.len()) {
                    return StunOutcome::none();
                }
                let session_id: [u8; 16] = body[..16].try_into().unwrap();
                let Some(role) = RelayRole::from_byte(body[16]) else {
                    return StunOutcome::none();
                };
                let mut inner = self.inner.lock().unwrap();
                let Some(session) = inner.native_sessions.get_mut(&session_id) else {
                    return StunOutcome::none();
                };
                if !session.peers[role.index()].matches(transport, client_addr) {
                    return StunOutcome::none();
                }
                session.peers[role.index()].last_seen = now;
                session.peers[role.index()].active = Some(transport);
                let frame = encode_native_frame(NATIVE_OP_FORWARD, body);
                let forward = session.peers[role.opposite().index()].delivery(frame);
                StunOutcome {
                    reply: None,
                    forward,
                    revoked: None,
                }
            }
            NATIVE_OP_KEEPALIVE => {
                if body.len() != 17 {
                    return StunOutcome::none();
                }
                let session_id: [u8; 16] = body[..16].try_into().unwrap();
                let Some(role) = RelayRole::from_byte(body[16]) else {
                    return StunOutcome::none();
                };
                let mut inner = self.inner.lock().unwrap();
                let Some(session) = inner.native_sessions.get_mut(&session_id) else {
                    return StunOutcome::none();
                };
                if !session.peers[role.index()].matches(transport, client_addr) {
                    return StunOutcome::none();
                }
                session.peers[role.index()].last_seen = now;
                session.peers[role.index()].active = Some(transport);
                StunOutcome::reply(encode_native_frame(NATIVE_OP_KEEPALIVE, body))
            }
            _ => StunOutcome::none(),
        }
    }
}

fn encode_native_frame(opcode: u8, body: &[u8]) -> Bytes {
    let mut buf = BytesMut::with_capacity(4 + body.len());
    buf.put_u8(NATIVE_MAGIC);
    buf.put_u8(opcode);
    buf.put_u16(body.len() as u16);
    buf.put_slice(body);
    buf.freeze()
}

fn encode_native_reg_ack(session_id: &[u8; 16], status: u8) -> Bytes {
    let mut body = [0u8; 17];
    body[..16].copy_from_slice(session_id);
    body[16] = status;
    encode_native_frame(NATIVE_OP_REG_ACK, &body)
}

async fn deliver(udp: &UdpSocket, item: RelayDelivery) {
    match item {
        RelayDelivery::Udp { to, packet } => {
            let _ = udp.send_to(&packet, to).await;
        }
        RelayDelivery::Tcp { tx, packet } => {
            let _ = tx.try_send(packet);
        }
    }
}

async fn udp_loop(
    state: Arc<RelayState>,
    udp: Arc<UdpSocket>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut buf = [0u8; 4096];
    loop {
        let recv = tokio::select! {
            _ = wait_true(&mut shutdown) => return,
            res = udp.recv_from(&mut buf) => res,
        };
        let Ok((n, peer)) = recv else {
            continue;
        };
        if n < 4 {
            continue;
        }
        let packet = &buf[..n];
        match packet[0] {
            0x00..=0x03 => {
                let outcome = state.handle_stun_packet(packet, peer, TransportKind::Udp, None);
                if let Some(reply) = outcome.reply {
                    let _ = udp.send_to(&reply, peer).await;
                }
                if let Some(fwd) = outcome.forward {
                    deliver(&udp, fwd).await;
                }
            }
            0x40..=0x7F => {
                let channel = u16::from_be_bytes([packet[0], packet[1]]);
                let data_len = u16::from_be_bytes([packet[2], packet[3]]) as usize;
                if 4 + data_len <= n
                    && let Some(fwd) = state.handle_channel_data(
                        channel,
                        &packet[4..4 + data_len],
                        peer,
                        TransportKind::Udp,
                    )
                {
                    deliver(&udp, fwd).await;
                }
            }
            NATIVE_MAGIC => {
                let opcode = packet[1];
                let body_len = u16::from_be_bytes([packet[2], packet[3]]) as usize;
                if body_len <= MAX_NATIVE_BODY_LEN && 4 + body_len == n {
                    let outcome = state.handle_native_frame(
                        opcode,
                        &packet[4..n],
                        peer,
                        TransportKind::Udp,
                        None,
                    );
                    if let Some(reply) = outcome.reply {
                        let _ = udp.send_to(&reply, peer).await;
                    }
                    if let Some(fwd) = outcome.forward {
                        deliver(&udp, fwd).await;
                    }
                }
            }
            _ => {}
        }
    }
}

async fn tcp_accept_loop(
    state: Arc<RelayState>,
    listener: TcpListener,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        let (stream, peer) = tokio::select! {
            _ = wait_true(&mut shutdown) => return,
            accepted = next_connection(|| listener.accept()) => accepted,
        };
        let Ok(permit) = state.tcp_limit.clone().try_acquire_owned() else {
            continue;
        };
        let authenticate_by = Instant::now() + TCP_AUTH_TIMEOUT;
        let _ = stream.set_nodelay(true);
        let (reader, writer) = stream.into_split();
        let state = Arc::clone(&state);
        let shutdown = shutdown.clone();
        tokio::spawn(async move {
            let _permit = permit;
            handle_tcp_conn(state, reader, writer, peer, authenticate_by, shutdown).await;
        });
    }
}

async fn next_connection<T, F>(accept: impl Fn() -> F) -> T
where
    F: Future<Output = io::Result<T>>,
{
    loop {
        if let Ok(connection) = accept().await {
            return connection;
        }
        tokio::time::sleep(ACCEPT_RETRY_DELAY).await;
    }
}

async fn handle_tcp_conn(
    state: Arc<RelayState>,
    mut reader: impl AsyncRead + Unpin,
    mut writer: impl AsyncWrite + Unpin + Send + 'static,
    peer: SocketAddr,
    authenticate_by: Instant,
    mut shutdown: watch::Receiver<bool>,
) {
    let (out_tx, mut out_rx) = mpsc::channel::<Bytes>(TCP_OUTBOUND_CAP);

    let mut write_shutdown = shutdown.clone();
    let mut writer_task = tokio::spawn(async move {
        loop {
            let item = tokio::select! {
                _ = wait_true(&mut write_shutdown) => break,
                msg = out_rx.recv() => msg,
            };
            let Some(bytes) = item else { break };
            if writer.write_all(&bytes).await.is_err() {
                break;
            }
        }
    });

    let mut head = [0u8; 4];
    let first = tokio::select! {
        _ = wait_true(&mut shutdown) => Err(()),
        res = timeout_at(authenticate_by, reader.read_exact(&mut head)) => {
            match res {
                Ok(Ok(_)) => Ok(()),
                _ => Err(()),
            }
        }
    };

    let flush = if first.is_ok() {
        match head[0] {
            0x00..=0x03 => {
                handle_tcp_turn(
                    state.as_ref(),
                    &mut reader,
                    &out_tx,
                    peer,
                    head,
                    authenticate_by,
                    &mut shutdown,
                )
                .await
            }
            NATIVE_MAGIC => {
                handle_tcp_native(
                    state.as_ref(),
                    &mut reader,
                    &out_tx,
                    peer,
                    head,
                    authenticate_by,
                    &mut shutdown,
                )
                .await
            }
            _ => false,
        }
    } else {
        false
    };

    state.cleanup_tcp_peer(peer);
    drop(out_tx);
    if flush {
        let _ = timeout(Duration::from_secs(1), &mut writer_task).await;
    }
    writer_task.abort();
}

/// Queues a reply, dropping it when the client reads too slowly. False once the writer is gone.
fn queue_reply(out_tx: &mpsc::Sender<Bytes>, reply: Bytes) -> bool {
    !matches!(out_tx.try_send(reply), Err(TrySendError::Closed(_)))
}

async fn handle_tcp_native(
    state: &RelayState,
    reader: &mut (impl AsyncRead + Unpin),
    out_tx: &mpsc::Sender<Bytes>,
    peer: SocketAddr,
    initial_head: [u8; 4],
    authenticate_by: Instant,
    shutdown: &mut watch::Receiver<bool>,
) -> bool {
    if initial_head[1] != NATIVE_OP_REGISTER {
        return false;
    }
    let init_len = u16::from_be_bytes([initial_head[2], initial_head[3]]) as usize;
    if init_len != 49 {
        return false;
    }
    let mut body = vec![0u8; 49];
    let ok = tokio::select! {
        _ = wait_true(shutdown) => false,
        res = timeout_at(authenticate_by, reader.read_exact(&mut body)) => matches!(res, Ok(Ok(_))),
    };
    if !ok {
        return false;
    }
    let outcome = state.handle_native_frame(
        NATIVE_OP_REGISTER,
        &body,
        peer,
        TransportKind::Tcp,
        Some(out_tx),
    );
    if let Some(reply) = outcome.reply
        && !queue_reply(out_tx, reply)
    {
        return false;
    }
    let Some(mut revoked) = outcome.revoked else {
        return true;
    };

    let mut head = [0u8; 4];
    loop {
        let read_res = tokio::select! {
            _ = wait_true(shutdown) => return false,
            _ = wait_true(&mut revoked) => return false,
            res = reader.read_exact(&mut head) => res,
        };
        if read_res.is_err() || head[0] != NATIVE_MAGIC {
            return true;
        }
        let opcode = head[1];
        let body_len = u16::from_be_bytes([head[2], head[3]]) as usize;
        if body_len > MAX_NATIVE_BODY_LEN {
            return false;
        }
        body.resize(body_len, 0);
        let body_res = tokio::select! {
            _ = wait_true(shutdown) => return false,
            _ = wait_true(&mut revoked) => return false,
            res = timeout(TCP_BODY_TIMEOUT, reader.read_exact(&mut body)) => res,
        };
        if !matches!(body_res, Ok(Ok(_))) {
            return false;
        }
        let outcome =
            state.handle_native_frame(opcode, &body, peer, TransportKind::Tcp, Some(out_tx));
        if let Some(reply) = outcome.reply
            && !queue_reply(out_tx, reply)
        {
            return false;
        }
        if let Some(fwd) = outcome.forward {
            deliver(&state.udp, fwd).await;
        }
    }
}

async fn handle_tcp_turn(
    state: &RelayState,
    reader: &mut (impl AsyncRead + Unpin),
    out_tx: &mpsc::Sender<Bytes>,
    peer: SocketAddr,
    initial_head: [u8; 4],
    authenticate_by: Instant,
    shutdown: &mut watch::Receiver<bool>,
) -> bool {
    let mut revoked: Option<watch::Receiver<bool>> = None;
    let mut pending_head = Some(initial_head);
    let mut buf = Vec::with_capacity(2048);

    loop {
        let head = match pending_head.take() {
            Some(h) => h,
            None => {
                let mut h = [0u8; 4];
                if revoked.is_some() {
                    tokio::select! {
                        _ = wait_true(shutdown) => return false,
                        _ = wait_revoked(&mut revoked) => return false,
                        res = reader.read_exact(&mut h) => {
                            if res.is_err() {
                                return true;
                            }
                        }
                    }
                } else {
                    tokio::select! {
                        _ = wait_true(shutdown) => return false,
                        res = timeout_at(authenticate_by, reader.read_exact(&mut h)) => {
                            if !matches!(res, Ok(Ok(_))) {
                                return true;
                            }
                        }
                    }
                }
                h
            }
        };

        match head[0] {
            0x00..=0x03 => {
                let msg_len = u16::from_be_bytes([head[2], head[3]]) as usize;
                if msg_len > MAX_TCP_MSG_LEN || (msg_len & 3) != 0 {
                    return false;
                }
                buf.resize(20 + msg_len, 0);
                buf[..4].copy_from_slice(&head);
                let deadline = match revoked {
                    Some(_) => Instant::now() + TCP_BODY_TIMEOUT,
                    None => authenticate_by,
                };
                let body_res = tokio::select! {
                    _ = wait_true(shutdown) => return false,
                    _ = wait_revoked(&mut revoked) => return false,
                    res = timeout_at(deadline, reader.read_exact(&mut buf[4..])) => res,
                };
                if !matches!(body_res, Ok(Ok(_))) {
                    return false;
                }
                let outcome =
                    state.handle_stun_packet(&buf, peer, TransportKind::Tcp, Some(out_tx));
                if let Some(rx) = outcome.revoked {
                    revoked = Some(rx);
                }
                if let Some(reply) = outcome.reply
                    && !queue_reply(out_tx, reply)
                {
                    return false;
                }
                if let Some(fwd) = outcome.forward {
                    deliver(&state.udp, fwd).await;
                }
            }
            0x40..=0x7F if revoked.is_some() => {
                let channel = u16::from_be_bytes([head[0], head[1]]);
                let data_len = u16::from_be_bytes([head[2], head[3]]) as usize;
                if data_len > MAX_TCP_MSG_LEN {
                    return false;
                }
                let padded_len = (data_len + 3) & !3;
                buf.resize(padded_len, 0);
                let body_res = tokio::select! {
                    _ = wait_true(shutdown) => return false,
                    _ = wait_revoked(&mut revoked) => return false,
                    res = timeout(TCP_BODY_TIMEOUT, reader.read_exact(&mut buf)) => res,
                };
                if !matches!(body_res, Ok(Ok(_))) {
                    return false;
                }
                if let Some(fwd) =
                    state.handle_channel_data(channel, &buf[..data_len], peer, TransportKind::Tcp)
                {
                    deliver(&state.udp, fwd).await;
                }
            }
            _ => return false,
        }
    }
}

async fn sweep_loop(state: Arc<RelayState>, mut shutdown: watch::Receiver<bool>) {
    let mut ticks = interval(SWEEP_INTERVAL);
    ticks.tick().await;
    loop {
        tokio::select! {
            _ = wait_true(&mut shutdown) => return,
            _ = ticks.tick() => {
                let now = state.now();
                state.inner.lock().unwrap().sweep_expired(now);
            }
        }
    }
}

async fn wait_true(rx: &mut watch::Receiver<bool>) {
    while !*rx.borrow() {
        if rx.changed().await.is_err() {
            return;
        }
    }
}

async fn wait_revoked(revoked: &mut Option<watch::Receiver<bool>>) {
    match revoked {
        Some(rx) => wait_true(rx).await,
        None => std::future::pending().await,
    }
}

struct ParsedStun<'a> {
    msg_type: u16,
    tx_id: [u8; 12],
    username: Option<&'a str>,
    realm: Option<&'a str>,
    nonce: Option<&'a str>,
    mi_offset: Option<usize>,
    mi_tag: Option<[u8; 20]>,
    requested_transport: Option<u8>,
    requested_addr_family: Option<u8>,
    lifetime: Option<u32>,
    channel_number: Option<u16>,
    peer_addrs: Vec<SocketAddr>,
    data: Option<&'a [u8]>,
    unsupported_even_port: bool,
    unknown_required: Vec<u16>,
}

fn parse_stun(raw: &[u8]) -> Option<ParsedStun<'_>> {
    if raw.len() < 20 || (raw[0] & 0xC0) != 0 {
        return None;
    }
    let msg_type = u16::from_be_bytes([raw[0], raw[1]]);
    let msg_len = u16::from_be_bytes([raw[2], raw[3]]) as usize;
    if (msg_len & 3) != 0 || raw.len() != 20 + msg_len {
        return None;
    }
    if u32::from_be_bytes(raw[4..8].try_into().ok()?) != MAGIC_COOKIE {
        return None;
    }
    let tx_id: [u8; 12] = raw[8..20].try_into().ok()?;
    let mut parsed = ParsedStun {
        msg_type,
        tx_id,
        username: None,
        realm: None,
        nonce: None,
        mi_offset: None,
        mi_tag: None,
        requested_transport: None,
        requested_addr_family: None,
        lifetime: None,
        channel_number: None,
        peer_addrs: Vec::new(),
        data: None,
        unsupported_even_port: false,
        unknown_required: Vec::new(),
    };

    let mut off = 20usize;
    let mut saw_mi = false;
    while off < raw.len() {
        if off + 4 > raw.len() {
            return None;
        }
        let kind = u16::from_be_bytes([raw[off], raw[off + 1]]);
        let len = u16::from_be_bytes([raw[off + 2], raw[off + 3]]) as usize;
        let padded = (len + 3) & !3;
        if off + 4 + padded > raw.len() {
            return None;
        }
        let val = &raw[off + 4..off + 4 + len];
        if kind == ATTR_FINGERPRINT {
            if len != 4 {
                return None;
            }
            let expected = u32::from_be_bytes(val.try_into().ok()?);
            let actual = crc32fast::hash(&raw[..off]) ^ FINGERPRINT_XOR;
            if expected != actual {
                return None;
            }
        } else if !saw_mi {
            match kind {
                ATTR_USERNAME => parsed.username = std::str::from_utf8(val).ok(),
                ATTR_REALM => parsed.realm = std::str::from_utf8(val).ok(),
                ATTR_NONCE => parsed.nonce = std::str::from_utf8(val).ok(),
                ATTR_MESSAGE_INTEGRITY => {
                    if len != 20 {
                        return None;
                    }
                    parsed.mi_offset = Some(off);
                    parsed.mi_tag = Some(val.try_into().ok()?);
                    saw_mi = true;
                }
                ATTR_REQUESTED_TRANSPORT => {
                    if len != 4 {
                        return None;
                    }
                    parsed.requested_transport = Some(val[0]);
                }
                ATTR_REQUESTED_ADDRESS_FAMILY => {
                    if len != 4 {
                        return None;
                    }
                    parsed.requested_addr_family = Some(val[0]);
                }
                ATTR_LIFETIME => {
                    if len != 4 {
                        return None;
                    }
                    parsed.lifetime = Some(u32::from_be_bytes(val.try_into().ok()?));
                }
                ATTR_CHANNEL_NUMBER => {
                    if len != 4 || val[2] != 0 || val[3] != 0 {
                        return None;
                    }
                    parsed.channel_number = Some(u16::from_be_bytes([val[0], val[1]]));
                }
                ATTR_XOR_PEER_ADDRESS => {
                    parsed.peer_addrs.push(decode_xor_addr(val, &tx_id)?);
                }
                ATTR_DATA => parsed.data = Some(val),
                ATTR_EVEN_PORT | ATTR_RESERVATION_TOKEN => parsed.unsupported_even_port = true,
                ATTR_DONT_FRAGMENT | ATTR_PRIORITY | ATTR_USE_CANDIDATE => {}
                k if k < 0x8000 => parsed.unknown_required.push(k),
                _ => {}
            }
        }
        off += 4 + padded;
    }
    Some(parsed)
}

fn decode_xor_addr(val: &[u8], tx_id: &[u8; 12]) -> Option<SocketAddr> {
    if val.len() < 4 {
        return None;
    }
    let port = u16::from_be_bytes([val[2], val[3]]) ^ ((MAGIC_COOKIE >> 16) as u16);
    match val[1] {
        0x01 if val.len() == 8 => {
            let ip = u32::from_be_bytes(val[4..8].try_into().ok()?) ^ MAGIC_COOKIE;
            Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(ip)), port))
        }
        0x02 if val.len() == 20 => {
            let mut mask = [0u8; 16];
            mask[..4].copy_from_slice(&MAGIC_COOKIE.to_be_bytes());
            mask[4..16].copy_from_slice(tx_id);
            let mut octets = [0u8; 16];
            for i in 0..16 {
                octets[i] = val[4 + i] ^ mask[i];
            }
            Some(SocketAddr::new(IpAddr::V6(octets.into()), port))
        }
        _ => None,
    }
}

fn verify_message_integrity(raw: &[u8], mi_offset: usize, tag: &[u8; 20], ha1: &[u8; 16]) -> bool {
    let adj_len = ((mi_offset - 20) + 24) as u16;
    let mut mac = Hmac::<Sha1>::new_from_slice(ha1).unwrap();
    mac.update(&raw[..2]);
    mac.update(&adj_len.to_be_bytes());
    mac.update(&raw[4..mi_offset]);
    mac.verify_slice(tag).is_ok()
}

struct StunBuilder {
    buf: BytesMut,
}

impl StunBuilder {
    fn new(msg_type: u16, tx_id: [u8; 12]) -> Self {
        let mut buf = BytesMut::with_capacity(128);
        buf.put_u16(msg_type);
        buf.put_u16(0);
        buf.put_u32(MAGIC_COOKIE);
        buf.put_slice(&tx_id);
        Self { buf }
    }

    fn attr(&mut self, kind: u16, value: &[u8]) {
        self.buf.put_u16(kind);
        self.buf.put_u16(value.len() as u16);
        self.buf.put_slice(value);
        let pad = (4 - (value.len() & 3)) & 3;
        for _ in 0..pad {
            self.buf.put_u8(0);
        }
    }

    fn xor_addr(&mut self, kind: u16, addr: SocketAddr, tx_id: &[u8; 12]) {
        let xport = addr.port() ^ ((MAGIC_COOKIE >> 16) as u16);
        match addr.ip() {
            IpAddr::V4(v4) => {
                let mut val = [0u8; 8];
                val[1] = 0x01;
                val[2..4].copy_from_slice(&xport.to_be_bytes());
                val[4..8].copy_from_slice(&(u32::from(v4) ^ MAGIC_COOKIE).to_be_bytes());
                self.attr(kind, &val);
            }
            IpAddr::V6(v6) => {
                let mut mask = [0u8; 16];
                mask[..4].copy_from_slice(&MAGIC_COOKIE.to_be_bytes());
                mask[4..16].copy_from_slice(tx_id);
                let mut val = [0u8; 20];
                val[1] = 0x02;
                val[2..4].copy_from_slice(&xport.to_be_bytes());
                let octets = v6.octets();
                for i in 0..16 {
                    val[4 + i] = octets[i] ^ mask[i];
                }
                self.attr(kind, &val);
            }
        }
    }

    fn error_code(&mut self, code: u16, reason: &str) {
        let mut val = Vec::with_capacity(4 + reason.len());
        val.push(0);
        val.push(0);
        val.push((code / 100) as u8);
        val.push((code % 100) as u8);
        val.extend_from_slice(reason.as_bytes());
        self.attr(ATTR_ERROR_CODE, &val);
    }

    fn finish(mut self, ha1: Option<&[u8; 16]>) -> Bytes {
        if let Some(key) = ha1 {
            let adj_len = ((self.buf.len() - 20) + 24) as u16;
            self.buf[2..4].copy_from_slice(&adj_len.to_be_bytes());
            let mut mac = Hmac::<Sha1>::new_from_slice(key).unwrap();
            mac.update(&self.buf);
            let tag = mac.finalize().into_bytes();
            self.attr(ATTR_MESSAGE_INTEGRITY, &tag);
        }
        let fp_len = ((self.buf.len() - 20) + 8) as u16;
        self.buf[2..4].copy_from_slice(&fp_len.to_be_bytes());
        let crc = crc32fast::hash(&self.buf) ^ FINGERPRINT_XOR;
        self.attr(ATTR_FINGERPRINT, &crc.to_be_bytes());
        self.buf.freeze()
    }

    fn finish_indication(mut self) -> Bytes {
        let len = (self.buf.len() - 20) as u16;
        self.buf[2..4].copy_from_slice(&len.to_be_bytes());
        self.buf.freeze()
    }
}

fn signed_error(
    error_type: u16,
    tx_id: [u8; 12],
    code: u16,
    reason: &str,
    ha1: &[u8; 16],
) -> Bytes {
    let mut b = StunBuilder::new(error_type, tx_id);
    b.error_code(code, reason);
    b.finish(Some(ha1))
}

fn encode_channel_data(channel: u16, payload: &[u8], padded: bool) -> Bytes {
    let pad = if padded {
        (4 - (payload.len() & 3)) & 3
    } else {
        0
    };
    let mut buf = BytesMut::with_capacity(4 + payload.len() + pad);
    buf.put_u16(channel);
    buf.put_u16(payload.len() as u16);
    buf.put_slice(payload);
    for _ in 0..pad {
        buf.put_u8(0);
    }
    buf.freeze()
}

fn encode_data_indication(peer: SocketAddrV4, payload: &[u8]) -> Bytes {
    let mut tx_id = [0u8; 12];
    OsRng.fill_bytes(&mut tx_id);
    let mut b = StunBuilder::new(DATA_INDICATION, tx_id);
    b.xor_addr(ATTR_XOR_PEER_ADDRESS, SocketAddr::V4(peer), &tx_id);
    b.attr(ATTR_DATA, payload);
    b.finish_indication()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ManualClock;
    use tokio::io::{DuplexStream, ReadHalf, WriteHalf, duplex, split};

    const SOON: Duration = Duration::from_millis(300);
    const LATER: Duration = Duration::from_secs(60);

    struct Client {
        reader: ReadHalf<DuplexStream>,
        writer: WriteHalf<DuplexStream>,
        served: tokio::task::JoinHandle<()>,
    }

    impl Client {
        /// A client whose unread replies fill a 64-byte transport buffer.
        fn connect(hub: &RelayHub, authenticate_within: Duration) -> Self {
            let (client, server) = duplex(64);
            let (server_reader, server_writer) = split(server);
            let shutdown = hub._shutdown.0.subscribe();
            let state = Arc::clone(&hub.state);
            let served = tokio::spawn(handle_tcp_conn(
                state,
                server_reader,
                server_writer,
                "192.0.2.1:40000".parse().unwrap(),
                Instant::now() + authenticate_within,
                shutdown,
            ));
            let (reader, writer) = split(client);
            Self {
                reader,
                writer,
                served,
            }
        }

        async fn send(&mut self, packet: &[u8]) {
            self.writer.write_all(packet).await.unwrap();
        }

        async fn receive(&mut self) -> Vec<u8> {
            let mut packet = vec![0u8; 4];
            let body = async {
                self.reader.read_exact(&mut packet).await.unwrap();
                let len = usize::from(u16::from_be_bytes([packet[2], packet[3]]));
                packet.resize(if packet[0] == NATIVE_MAGIC { 4 } else { 20 } + len, 0);
                self.reader.read_exact(&mut packet[4..]).await.unwrap();
            };
            timeout(Duration::from_secs(5), body)
                .await
                .expect("the relay must answer");
            packet
        }

        /// Reads replies until the one that answers `tx_id`.
        async fn receive_reply_to(&mut self, tx_id: [u8; 12]) -> u16 {
            loop {
                let reply = self.receive().await;
                if reply[8..20] == tx_id {
                    return u16::from_be_bytes([reply[0], reply[1]]);
                }
            }
        }
    }

    fn hub() -> RelayHub {
        let clock = Arc::new(ManualClock::new(1_700_000_000));
        RelayHub::start("127.0.0.1:0".parse().unwrap(), None, clock).unwrap()
    }

    fn binding(tx_id: [u8; 12]) -> Bytes {
        StunBuilder::new(BINDING_REQUEST, tx_id).finish(None)
    }

    fn signed(hub: &RelayHub, msg_type: u16, tx_id: [u8; 12], cred: &TurnCredential) -> Bytes {
        let nonce = hub
            .state
            .make_nonce(1_700_000_000, "192.0.2.1".parse().unwrap());
        let mut b = StunBuilder::new(msg_type, tx_id);
        b.attr(ATTR_REQUESTED_TRANSPORT, &[17, 0, 0, 0]);
        b.attr(ATTR_USERNAME, cred.username.as_bytes());
        b.attr(ATTR_REALM, REALM.as_bytes());
        b.attr(ATTR_NONCE, nonce.as_bytes());
        b.finish(Some(&compute_ha1(&cred.username, &cred.password)))
    }

    fn native(ticket: &NativeTicket, opcode: u8, token: &[u8]) -> Bytes {
        let mut body = ticket.session_id.to_vec();
        body.push(RelayRole::Host as u8);
        body.extend_from_slice(token);
        encode_native_frame(opcode, &body)
    }

    #[tokio::test]
    async fn an_anonymous_tcp_client_is_closed_at_the_deadline_even_if_it_keeps_sending() {
        let hub = hub();
        let mut client = Client::connect(&hub, SOON);
        let chatter = async {
            loop {
                if client.writer.write_all(&binding([1; 12])).await.is_err() {
                    return;
                }
                let _ = client.reader.read(&mut [0u8; 256]).await;
                tokio::time::sleep(SOON / 6).await;
            }
        };
        timeout(SOON * 4, chatter)
            .await
            .expect("traffic must not extend the time allowed for authentication");
    }

    #[tokio::test]
    async fn an_authenticated_tcp_client_outlives_the_authentication_deadline() {
        let hub = hub();
        let ticket = hub.open_webrtc_session();
        let native_ticket = hub.open_native_session();
        let mut turn = Client::connect(&hub, SOON);
        let mut raw = Client::connect(&hub, SOON);
        turn.send(&signed(&hub, ALLOCATE_REQUEST, [1; 12], &ticket.host))
            .await;
        assert_eq!(turn.receive_reply_to([1; 12]).await, ALLOCATE_SUCCESS);
        raw.send(&native(
            &native_ticket,
            NATIVE_OP_REGISTER,
            &native_ticket.host_token,
        ))
        .await;
        assert_eq!(raw.receive().await[20], 0);

        tokio::time::sleep(SOON * 2).await;
        turn.send(&signed(&hub, REFRESH_REQUEST, [2; 12], &ticket.host))
            .await;
        assert_eq!(turn.receive_reply_to([2; 12]).await, REFRESH_SUCCESS);
        let keepalive = native(&native_ticket, NATIVE_OP_KEEPALIVE, &[]);
        raw.send(&keepalive).await;
        assert_eq!(raw.receive().await, keepalive);
    }

    #[tokio::test]
    async fn a_client_that_never_reads_cannot_hold_its_socket_after_the_connection_ends() {
        let hub = hub();
        let mut client = Client::connect(&hub, LATER);
        for _ in 0..50 {
            client.send(&binding([1; 12])).await;
        }
        client.writer.shutdown().await.unwrap();
        client.served.await.unwrap();
        let mut unread = Vec::new();
        client.reader.read_to_end(&mut unread).await.unwrap();
        assert!(unread.len() <= 64, "{} bytes arrived late", unread.len());
    }

    #[tokio::test]
    async fn a_turn_client_with_a_full_outbound_queue_loses_replies_but_keeps_its_allocation() {
        let hub = hub();
        let ticket = hub.open_webrtc_session();
        let mut client = Client::connect(&hub, LATER);
        client
            .send(&signed(&hub, ALLOCATE_REQUEST, [1; 12], &ticket.host))
            .await;
        assert_eq!(client.receive_reply_to([1; 12]).await, ALLOCATE_SUCCESS);

        let refresh = signed(&hub, REFRESH_REQUEST, [2; 12], &ticket.host);
        for _ in 0..TCP_OUTBOUND_CAP * 2 {
            client.send(&refresh).await;
        }
        assert_eq!(hub.allocation_count(), 1);
        for _ in 0..TCP_OUTBOUND_CAP {
            assert_eq!(client.receive_reply_to([2; 12]).await, REFRESH_SUCCESS);
        }
        client
            .send(&signed(&hub, REFRESH_REQUEST, [3; 12], &ticket.host))
            .await;
        assert_eq!(client.receive_reply_to([3; 12]).await, REFRESH_SUCCESS);
    }

    #[tokio::test]
    async fn a_native_client_with_a_full_outbound_queue_loses_replies_but_stays_registered() {
        let hub = hub();
        let ticket = hub.open_native_session();
        let mut client = Client::connect(&hub, LATER);
        client
            .send(&native(&ticket, NATIVE_OP_REGISTER, &ticket.host_token))
            .await;
        assert_eq!(client.receive().await[20], 0);

        let keepalive = native(&ticket, NATIVE_OP_KEEPALIVE, &[]);
        for _ in 0..TCP_OUTBOUND_CAP * 2 {
            client.send(&keepalive).await;
        }
        for _ in 0..TCP_OUTBOUND_CAP {
            assert_eq!(client.receive().await, keepalive);
        }
        client
            .send(&native(&ticket, NATIVE_OP_REGISTER, &ticket.host_token))
            .await;
        while client.receive().await[1] != NATIVE_OP_REG_ACK {}
    }

    #[tokio::test]
    async fn failing_accepts_are_retried_without_spinning() {
        let attempts = std::cell::Cell::new(0);
        let started = Instant::now();
        let accepted = next_connection(|| async {
            attempts.set(attempts.get() + 1);
            if attempts.get() < 4 {
                return Err(io::Error::other("too many open files"));
            }
            Ok(attempts.get())
        });
        assert_eq!(accepted.await, 4);
        assert!(started.elapsed() >= Duration::from_millis(100));
    }
}
