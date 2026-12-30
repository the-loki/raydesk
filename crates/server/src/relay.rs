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
    time::{Instant, interval, sleep_until, timeout, timeout_at},
};

pub const NATIVE_MAGIC: u8 = 0xD2;
pub const NATIVE_OP_REGISTER: u8 = 0x01;
pub const NATIVE_OP_REG_ACK: u8 = 0x02;
pub const NATIVE_OP_FORWARD: u8 = 0x03;
pub const NATIVE_OP_KEEPALIVE: u8 = 0x04;

/// The longest frame body the relay carries.
const MAX_NATIVE_BODY_LEN: usize = 1320;

/// How long a new session's credentials can be used for the first time.
const HANDSHAKE_TTL_SECS: i64 = 30;

type SessionId = [u8; 16];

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

    fn from_byte(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Host),
            1 => Some(Self::Viewer),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum Transport {
    #[default]
    Udp = 0,
    Tcp = 1,
}

/// Where a client's packets come from and where packets for it go.
#[derive(Clone)]
enum Endpoint {
    Udp(SocketAddr),
    /// A TCP connection and its bounded outbound queue.
    Tcp(SocketAddr, mpsc::Sender<Bytes>),
}

impl Endpoint {
    fn addr(&self) -> SocketAddr {
        match self {
            Self::Udp(addr) | Self::Tcp(addr, _) => *addr,
        }
    }

    fn transport(&self) -> Transport {
        match self {
            Self::Udp(_) => Transport::Udp,
            Self::Tcp(..) => Transport::Tcp,
        }
    }
}

struct Delivery {
    to: Endpoint,
    packet: Bytes,
}

/// What to do about one received packet.
#[derive(Default)]
struct Outcome {
    reply: Option<Bytes>,
    forward: Option<Delivery>,
    /// Present once the sender has joined a session. Turns true when that session is revoked.
    revoked: Option<watch::Receiver<bool>>,
}

/// Sessions, credentials and routes. Driven by whole packets and the clock, without any socket.
struct Relay {
    clock: Arc<dyn Clock>,
    turn: Mutex<TurnTable>,
    native: Mutex<NativeTable>,
}

impl Relay {
    fn new(clock: Arc<dyn Clock>, relayed_ip: Ipv4Addr) -> Self {
        Self {
            clock,
            turn: Mutex::new(TurnTable::new(relayed_ip)),
            native: Mutex::new(NativeTable::default()),
        }
    }

    /// Handles one whole packet. Its first byte tells the protocols on the shared port apart.
    fn handle(&self, packet: &[u8], from: &Endpoint) -> Outcome {
        let now = self.clock.unix_seconds();
        let &[kind, second, len_hi, len_lo, ref body @ ..] = packet else {
            return Outcome::default();
        };
        let len = usize::from(u16::from_be_bytes([len_hi, len_lo]));
        match kind {
            0x00..=0x03 => {
                let Some(request) = parse_stun(packet) else {
                    return Outcome::default();
                };
                if request.msg_type == BINDING_REQUEST {
                    let mut reply = request.success();
                    reply.xor_addr(ATTR_XOR_MAPPED_ADDRESS, from.addr());
                    return Outcome {
                        reply: Some(reply.finish(None)),
                        ..Default::default()
                    };
                }
                self.turn.lock().unwrap().handle(&request, from, now)
            }
            0x40..=0x7F => {
                let channel = u16::from_be_bytes([kind, second]);
                let forward = body.get(..len).and_then(|payload| {
                    let turn = self.turn.lock().unwrap();
                    turn.channel_data(channel, payload, from, now)
                });
                Outcome {
                    forward,
                    ..Default::default()
                }
            }
            NATIVE_MAGIC if len <= MAX_NATIVE_BODY_LEN && len == body.len() => {
                let mut native = self.native.lock().unwrap();
                native.handle(second, body, from, now)
            }
            _ => Outcome::default(),
        }
    }

    /// Forgets what a closed TCP connection had joined.
    fn disconnect(&self, peer: SocketAddr) {
        self.turn.lock().unwrap().disconnect(peer);
        self.native.lock().unwrap().disconnect(peer);
    }

    fn revoke(&self, session_id: SessionId) {
        self.turn.lock().unwrap().revoke(session_id);
        self.native.lock().unwrap().revoke(session_id);
    }

    fn sweep(&self) {
        let now = self.clock.unix_seconds();
        self.turn.lock().unwrap().sweep(now);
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

/// Keeps one session's credentials, allocations and connections alive until it is dropped.
pub struct RelaySessionGuard {
    relay: Arc<Relay>,
    session_id: SessionId,
}

impl Drop for RelaySessionGuard {
    fn drop(&mut self) {
        self.relay.revoke(self.session_id);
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
    relay: Arc<Relay>,
    bound_addr: SocketAddr,
    public_addr: Arc<str>,
    _shutdown: Arc<ShutdownOnDrop>,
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

impl RelayHub {
    pub fn start(
        listen: SocketAddr,
        public_ip: Option<&str>,
        clock: Arc<dyn Clock>,
    ) -> Result<Self> {
        if let Some(host) = public_ip {
            validate_public_ip(host)?;
        }
        let (tcp, udp) = bind_dual(listen)?;
        let bound_addr = tcp.local_addr()?;
        let public_host = match public_ip {
            Some(host) => host.to_owned(),
            None if !bound_addr.ip().is_unspecified() => bound_addr.ip().to_string(),
            None => Ipv4Addr::LOCALHOST.to_string(),
        };
        let relay = Arc::new(Relay::new(
            clock,
            resolve_relayed_ip(public_ip, bound_addr)?,
        ));
        let shutdown = spawn_loops(&relay, tcp, udp)?;
        Ok(Self {
            relay,
            bound_addr,
            public_addr: format!("{public_host}:{}", bound_addr.port()).into(),
            _shutdown: Arc::new(ShutdownOnDrop(shutdown)),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.bound_addr
    }

    pub fn public_addr(&self) -> String {
        self.public_addr.to_string()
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
        let now = self.relay.clock.unix_seconds();
        let (session_id, host, viewer) = self.relay.turn.lock().unwrap().open(now);
        WebRtcTicket {
            guard: self.guard(session_id),
            host,
            viewer,
        }
    }

    pub fn open_native_session(&self) -> NativeTicket {
        let now = self.relay.clock.unix_seconds();
        let (session_id, host_token, viewer_token) = self.relay.native.lock().unwrap().open(now);
        NativeTicket {
            guard: self.guard(session_id),
            session_id,
            host_token,
            viewer_token,
        }
    }

    fn guard(&self, session_id: SessionId) -> RelaySessionGuard {
        RelaySessionGuard {
            relay: Arc::clone(&self.relay),
            session_id,
        }
    }

    pub fn allocation_count(&self) -> usize {
        self.relay.turn.lock().unwrap().allocation_count()
    }

    pub fn session_count(&self) -> usize {
        let turn = self.relay.turn.lock().unwrap().session_count();
        turn + self.relay.native.lock().unwrap().session_count()
    }
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

const MAGIC_COOKIE: u32 = 0x2112_A442;
const FINGERPRINT_XOR: u32 = 0x5354_554E;

const BINDING_REQUEST: u16 = 0x0001;
const ALLOCATE_REQUEST: u16 = 0x0003;
const REFRESH_REQUEST: u16 = 0x0004;
const CREATE_PERM_REQUEST: u16 = 0x0008;
const CHANNEL_BIND_REQUEST: u16 = 0x0009;
const SEND_INDICATION: u16 = 0x0016;
const DATA_INDICATION: u16 = 0x0017;
/// Added to a request's type to answer it.
const SUCCESS_CLASS: u16 = 0x0100;
const ERROR_CLASS: u16 = 0x0110;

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

struct ParsedStun<'a> {
    raw: &'a [u8],
    msg_type: u16,
    tx_id: [u8; 12],
    username: Option<&'a str>,
    realm: Option<&'a str>,
    nonce: Option<&'a str>,
    /// Offset and value of MESSAGE-INTEGRITY.
    integrity: Option<(usize, [u8; 20])>,
    requested_transport: Option<u8>,
    requested_addr_family: Option<u8>,
    lifetime: Option<u32>,
    channel_number: Option<u16>,
    peer_addrs: Vec<SocketAddr>,
    data: Option<&'a [u8]>,
    unsupported_even_port: bool,
    unknown_required: Vec<u16>,
}

impl ParsedStun<'_> {
    fn is_signed_with(&self, ha1: &[u8; 16]) -> bool {
        let Some((offset, tag)) = &self.integrity else {
            return false;
        };
        let adj_len = ((offset - 20) + 24) as u16;
        let mut mac = Hmac::<Sha1>::new_from_slice(ha1).unwrap();
        mac.update(&self.raw[..2]);
        mac.update(&adj_len.to_be_bytes());
        mac.update(&self.raw[4..*offset]);
        mac.verify_slice(tag).is_ok()
    }

    fn success(&self) -> StunBuilder {
        StunBuilder::new(self.msg_type | SUCCESS_CLASS, self.tx_id)
    }

    fn error(&self, code: u16, reason: &str) -> StunBuilder {
        let mut b = StunBuilder::new(self.msg_type | ERROR_CLASS, self.tx_id);
        b.error_code(code, reason);
        b
    }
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
        raw,
        msg_type,
        tx_id,
        username: None,
        realm: None,
        nonce: None,
        integrity: None,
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
        } else if parsed.integrity.is_none() {
            match kind {
                ATTR_USERNAME => parsed.username = std::str::from_utf8(val).ok(),
                ATTR_REALM => parsed.realm = std::str::from_utf8(val).ok(),
                ATTR_NONCE => parsed.nonce = std::str::from_utf8(val).ok(),
                ATTR_MESSAGE_INTEGRITY => {
                    if len != 20 {
                        return None;
                    }
                    parsed.integrity = Some((off, val.try_into().ok()?));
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

    fn xor_addr(&mut self, kind: u16, addr: SocketAddr) {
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
                let mut val = [0u8; 20];
                val[1] = 0x02;
                val[2..4].copy_from_slice(&xport.to_be_bytes());
                // The mask is the magic cookie and the transaction id, just as the header has them.
                for (i, octet) in v6.octets().into_iter().enumerate() {
                    val[4 + i] = octet ^ self.buf[4 + i];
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
    let mut b = StunBuilder::new(DATA_INDICATION, random_bytes());
    b.xor_addr(ATTR_XOR_PEER_ADDRESS, SocketAddr::V4(peer));
    b.attr(ATTR_DATA, payload);
    b.finish_indication()
}

const REALM: &str = "raydesk";
const NONCE_TTL_SECS: u64 = 300;
const MAX_ALLOC_LIFETIME_SECS: u32 = 600;
const PERMISSION_TTL_SECS: i64 = 300;
const CHANNEL_TTL_SECS: i64 = 600;
const VPORT_START: u16 = 49152;
const VPORT_END: u16 = 65535;
const MAX_TOTAL_ALLOCATIONS: usize = 256;

/// Why a request fails, as the error its reply carries.
enum Reject {
    /// Unsigned, with the realm and a fresh nonce for signing the next attempt.
    Challenge(u16, &'static str),
    UnknownAttributes,
    Error(u16, &'static str),
}

const UNAUTHORIZED: Reject = Reject::Challenge(401, "Unauthorized");
const STALE_NONCE: Reject = Reject::Challenge(438, "Stale Nonce");
const BAD_REQUEST: Reject = Reject::Error(400, "Bad Request");
const FORBIDDEN: Reject = Reject::Error(403, "Forbidden");
const MISMATCH: Reject = Reject::Error(437, "Allocation Mismatch");
const QUOTA_REACHED: Reject = Reject::Error(486, "Allocation Quota Reached");
const NO_CAPACITY: Reject = Reject::Error(508, "Insufficient Capacity");

/// TURN credentials and allocations of every browser session. Data only ever moves between the
/// two roles of one session, so a relayed address is a name inside this table, not a socket.
struct TurnTable {
    relayed_ip: Ipv4Addr,
    nonce_key: [u8; 32],
    next_vport: u16,
    sessions: HashMap<SessionId, TurnSession>,
    users: HashMap<String, TurnUser>,
    allocations: HashMap<AllocationKey, Allocation>,
    clients: HashMap<(Transport, SocketAddr), AllocationKey>,
}

struct TurnSession {
    ticket_expires_at: i64,
    revoked: watch::Sender<bool>,
}

#[derive(Clone, Copy)]
struct TurnUser {
    session: SessionId,
    role: RelayRole,
    ha1: [u8; 16],
}

/// Each role of a session holds at most one allocation per transport.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct AllocationKey {
    session: SessionId,
    role: RelayRole,
    transport: Transport,
}

struct Allocation {
    client: Endpoint,
    tx_id: [u8; 12],
    relayed_addr: SocketAddrV4,
    lifetime: u32,
    expires_at: i64,
    permissions: HashMap<Ipv4Addr, i64>,
    channels: Vec<Channel>,
}

struct Channel {
    number: u16,
    peer: SocketAddrV4,
    expires_at: i64,
}

impl Allocation {
    fn permits(&self, ip: Ipv4Addr, now: i64) -> bool {
        self.permissions.get(&ip).is_some_and(|exp| now <= *exp)
    }

    fn live_channels(&self, now: i64) -> impl Iterator<Item = &Channel> {
        self.channels.iter().filter(move |c| now <= c.expires_at)
    }

    fn prune_expired(&mut self, now: i64) {
        self.permissions.retain(|_, exp| now <= *exp);
        self.channels.retain(|c| now <= c.expires_at);
    }
}

impl TurnTable {
    fn new(relayed_ip: Ipv4Addr) -> Self {
        Self {
            relayed_ip,
            nonce_key: random_bytes(),
            next_vport: VPORT_START,
            sessions: HashMap::new(),
            users: HashMap::new(),
            allocations: HashMap::new(),
            clients: HashMap::new(),
        }
    }

    /// Opens a session and returns its id with the host's and the viewer's credentials.
    fn open(&mut self, now: i64) -> (SessionId, TurnCredential, TurnCredential) {
        let session = random_bytes();
        let ticket_expires_at = now + HANDSHAKE_TTL_SECS;
        let (revoked, _) = watch::channel(false);
        self.sessions.insert(
            session,
            TurnSession {
                ticket_expires_at,
                revoked,
            },
        );
        let mut credential = |role| {
            let username = URL_SAFE_NO_PAD.encode(random_bytes::<16>());
            let password = URL_SAFE_NO_PAD.encode(random_bytes::<24>());
            let ha1 = Md5::digest(format!("{username}:{REALM}:{password}")).into();
            let user = TurnUser { session, role, ha1 };
            self.users.insert(username.clone(), user);
            TurnCredential { username, password }
        };
        let host = credential(RelayRole::Host);
        let viewer = credential(RelayRole::Viewer);
        (session, host, viewer)
    }

    fn revoke(&mut self, id: SessionId) {
        if let Some(session) = self.sessions.remove(&id) {
            self.users.retain(|_, user| user.session != id);
            self.remove_where(|key, _| key.session == id);
            let _ = session.revoked.send(true);
        }
    }

    fn disconnect(&mut self, peer: SocketAddr) {
        if let Some(&key) = self.clients.get(&(Transport::Tcp, peer)) {
            self.remove(key);
        }
    }

    fn session_count(&self) -> usize {
        self.sessions.len()
    }

    fn allocation_count(&self) -> usize {
        self.allocations.len()
    }

    fn sweep(&mut self, now: i64) {
        self.remove_where(|_, allocation| now > allocation.expires_at);
        for allocation in self.allocations.values_mut() {
            allocation.prune_expired(now);
        }
    }

    fn remove(&mut self, key: AllocationKey) {
        if let Some(allocation) = self.allocations.remove(&key) {
            self.clients
                .remove(&(key.transport, allocation.client.addr()));
        }
    }

    fn remove_where(&mut self, doomed: impl Fn(&AllocationKey, &Allocation) -> bool) {
        let doomed = self.allocations.iter().filter(|(k, a)| doomed(k, a));
        for key in doomed.map(|(key, _)| *key).collect::<Vec<_>>() {
            self.remove(key);
        }
    }

    /// Runs one request or Send indication. Every reply is signed and encoded here.
    fn handle(&mut self, req: &ParsedStun<'_>, from: &Endpoint, now: i64) -> Outcome {
        let run = match req.msg_type {
            SEND_INDICATION => {
                return Outcome {
                    forward: self.send_indication(req, from, now),
                    ..Default::default()
                };
            }
            ALLOCATE_REQUEST => Self::allocate,
            REFRESH_REQUEST => Self::refresh,
            CREATE_PERM_REQUEST => Self::create_permission,
            CHANNEL_BIND_REQUEST => Self::bind_channel,
            _ => return Outcome::default(),
        };
        if let Some(key) = self.bound(from)
            && self
                .allocations
                .get(&key)
                .is_some_and(|allocation| now > allocation.expires_at)
        {
            self.remove(key);
        }
        let ip = from.addr().ip();
        let mut ha1 = None;
        let result = self.authenticate(req, ip, now).and_then(|user| {
            ha1 = Some(user.ha1);
            let reply = run(self, req, &user, from, now)?;
            let session = self.sessions.get(&user.session);
            Ok((reply, session.map(|session| session.revoked.subscribe())))
        });
        match result {
            Ok((reply, revoked)) => Outcome {
                reply: Some(reply.finish(ha1.as_ref())),
                revoked,
                ..Default::default()
            },
            Err(reject) => Outcome {
                reply: Some(self.rejection(req, reject, ha1.as_ref(), ip, now)),
                ..Default::default()
            },
        }
    }

    fn rejection(
        &self,
        req: &ParsedStun<'_>,
        reject: Reject,
        ha1: Option<&[u8; 16]>,
        ip: IpAddr,
        now: i64,
    ) -> Bytes {
        match reject {
            Reject::Challenge(code, reason) => {
                let mut b = req.error(code, reason);
                b.attr(ATTR_REALM, REALM.as_bytes());
                b.attr(ATTR_NONCE, self.make_nonce(ip, now).as_bytes());
                b.finish(None)
            }
            Reject::UnknownAttributes => {
                let mut b = req.error(420, "Unknown Attribute");
                let unknown = req.unknown_required.iter().flat_map(|k| k.to_be_bytes());
                b.attr(ATTR_UNKNOWN_ATTRIBUTES, &unknown.collect::<Vec<_>>());
                b.finish(ha1)
            }
            Reject::Error(code, reason) => req.error(code, reason).finish(ha1),
        }
    }

    fn authenticate(&self, req: &ParsedStun<'_>, ip: IpAddr, now: i64) -> Result<TurnUser, Reject> {
        if req.integrity.is_none() {
            return Err(UNAUTHORIZED);
        }
        let (Some(username), Some(realm), Some(nonce)) = (req.username, req.realm, req.nonce)
        else {
            return Err(BAD_REQUEST);
        };
        if realm != REALM {
            return Err(UNAUTHORIZED);
        }
        self.check_nonce(nonce, ip, now)?;
        match self.users.get(username) {
            Some(user) if req.is_signed_with(&user.ha1) => Ok(*user),
            _ => Err(UNAUTHORIZED),
        }
    }

    fn nonce_mac(&self, issued: u64, ip: IpAddr) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.nonce_key).unwrap();
        mac.update(&issued.to_be_bytes());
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
        mac
    }

    fn make_nonce(&self, ip: IpAddr, now: i64) -> String {
        let issued = now.max(0) as u64;
        let mut raw = [0u8; 20];
        raw[..8].copy_from_slice(&issued.to_be_bytes());
        raw[8..].copy_from_slice(&self.nonce_mac(issued, ip).finalize().into_bytes()[..12]);
        URL_SAFE_NO_PAD.encode(raw)
    }

    fn check_nonce(&self, nonce: &str, ip: IpAddr, now: i64) -> Result<(), Reject> {
        let raw: [u8; 20] = URL_SAFE_NO_PAD
            .decode(nonce)
            .ok()
            .and_then(|raw| raw.try_into().ok())
            .ok_or(UNAUTHORIZED)?;
        let issued = u64::from_be_bytes(raw[..8].try_into().unwrap());
        self.nonce_mac(issued, ip)
            .verify_truncated_left(&raw[8..])
            .map_err(|_| UNAUTHORIZED)?;
        let now = now.max(0) as u64;
        if issued > now.saturating_add(60) || now.saturating_sub(issued) > NONCE_TTL_SECS {
            return Err(STALE_NONCE);
        }
        Ok(())
    }

    fn allocate(
        &mut self,
        req: &ParsedStun<'_>,
        user: &TurnUser,
        from: &Endpoint,
        now: i64,
    ) -> Result<StunBuilder, Reject> {
        if !req.unknown_required.is_empty() {
            return Err(Reject::UnknownAttributes);
        }
        let key = user.allocation_key(from);
        let success = |allocation: &Allocation| {
            let mut b = req.success();
            b.xor_addr(ATTR_XOR_RELAYED_ADDRESS, allocation.relayed_addr.into());
            b.attr(ATTR_LIFETIME, &allocation.lifetime.to_be_bytes());
            b.xor_addr(ATTR_XOR_MAPPED_ADDRESS, from.addr());
            b
        };
        if let Some(bound) = self.bound(from) {
            return match self.allocations.get(&bound) {
                // A retransmitted request gets the same answer again.
                Some(a) if bound == key && a.tx_id == req.tx_id => Ok(success(a)),
                _ => Err(MISMATCH),
            };
        }
        if req.unsupported_even_port {
            return Err(NO_CAPACITY);
        }
        match req.requested_transport {
            Some(17) => {}
            Some(_) => return Err(Reject::Error(442, "Unsupported Transport Protocol")),
            None => return Err(BAD_REQUEST),
        }
        if req.requested_addr_family.is_some_and(|fam| fam != 0x01) {
            return Err(Reject::Error(440, "Address Family not Supported"));
        }
        if self
            .sessions
            .get(&user.session)
            .is_none_or(|session| now > session.ticket_expires_at)
        {
            return Err(UNAUTHORIZED);
        }
        if self.allocations.contains_key(&key) || self.allocations.len() >= MAX_TOTAL_ALLOCATIONS {
            return Err(QUOTA_REACHED);
        }
        let vport = self.free_vport().ok_or(NO_CAPACITY)?;
        let lifetime = req
            .lifetime
            .filter(|&v| v > 0)
            .unwrap_or(MAX_ALLOC_LIFETIME_SECS)
            .min(MAX_ALLOC_LIFETIME_SECS);
        let allocation = Allocation {
            client: from.clone(),
            tx_id: req.tx_id,
            relayed_addr: SocketAddrV4::new(self.relayed_ip, vport),
            lifetime,
            expires_at: now + i64::from(lifetime),
            permissions: HashMap::new(),
            channels: Vec::new(),
        };
        let reply = success(&allocation);
        self.clients.insert((from.transport(), from.addr()), key);
        self.allocations.insert(key, allocation);
        Ok(reply)
    }

    fn free_vport(&mut self) -> Option<u16> {
        for _ in VPORT_START..=VPORT_END {
            let port = self.next_vport;
            self.next_vport = if port == VPORT_END {
                VPORT_START
            } else {
                port + 1
            };
            let taken = |a: &Allocation| a.relayed_addr.port() == port;
            if !self.allocations.values().any(taken) {
                return Some(port);
            }
        }
        None
    }

    /// The allocation made from this very endpoint.
    fn bound(&self, from: &Endpoint) -> Option<AllocationKey> {
        self.clients.get(&(from.transport(), from.addr())).copied()
    }

    /// The same, provided that this user made it.
    fn own_allocation(&self, user: &TurnUser, from: &Endpoint) -> Result<AllocationKey, Reject> {
        let key = user.allocation_key(from);
        (self.bound(from) == Some(key))
            .then_some(key)
            .ok_or(MISMATCH)
    }

    /// The only allocations `key` may exchange data with: live ones of the session's other role.
    fn peers(&self, key: AllocationKey, now: i64) -> impl Iterator<Item = &Allocation> {
        [Transport::Udp, Transport::Tcp]
            .into_iter()
            .filter_map(move |transport| {
                self.allocations.get(&AllocationKey {
                    role: key.role.opposite(),
                    transport,
                    ..key
                })
            })
            .filter(move |peer| now <= peer.expires_at)
    }

    fn refresh(
        &mut self,
        req: &ParsedStun<'_>,
        user: &TurnUser,
        from: &Endpoint,
        now: i64,
    ) -> Result<StunBuilder, Reject> {
        let key = self.own_allocation(user, from)?;
        let lifetime = req
            .lifetime
            .unwrap_or(MAX_ALLOC_LIFETIME_SECS)
            .min(MAX_ALLOC_LIFETIME_SECS);
        if lifetime == 0 {
            self.remove(key);
        } else if let Some(allocation) = self.allocations.get_mut(&key) {
            allocation.lifetime = lifetime;
            allocation.expires_at = now + i64::from(lifetime);
        }
        let mut b = req.success();
        b.attr(ATTR_LIFETIME, &lifetime.to_be_bytes());
        Ok(b)
    }

    fn create_permission(
        &mut self,
        req: &ParsedStun<'_>,
        user: &TurnUser,
        from: &Endpoint,
        now: i64,
    ) -> Result<StunBuilder, Reject> {
        let key = self.own_allocation(user, from)?;
        if req.peer_addrs.is_empty() {
            return Err(BAD_REQUEST);
        }
        // One forbidden peer refuses the whole request.
        let mut allowed = Vec::with_capacity(req.peer_addrs.len());
        for &requested in &req.peer_addrs {
            let SocketAddr::V4(requested) = requested else {
                return Err(FORBIDDEN);
            };
            let matches = |peer: &Allocation| {
                peer.relayed_addr.ip() == requested.ip()
                    && (requested.port() == 0 || peer.relayed_addr.port() == requested.port())
            };
            if !self.peers(key, now).any(matches) {
                return Err(FORBIDDEN);
            }
            allowed.push(*requested.ip());
        }
        let allocation = self.allocations.get_mut(&key).ok_or(MISMATCH)?;
        for ip in allowed {
            allocation.permissions.insert(ip, now + PERMISSION_TTL_SECS);
        }
        Ok(req.success())
    }

    fn bind_channel(
        &mut self,
        req: &ParsedStun<'_>,
        user: &TurnUser,
        from: &Endpoint,
        now: i64,
    ) -> Result<StunBuilder, Reject> {
        let key = self.own_allocation(user, from)?;
        let number = req
            .channel_number
            .filter(|c| (0x4000..=0x7FFF).contains(c))
            .ok_or(BAD_REQUEST)?;
        let &SocketAddr::V4(peer) = req.peer_addrs.first().ok_or(BAD_REQUEST)? else {
            return Err(FORBIDDEN);
        };
        if !self.peers(key, now).any(|p| p.relayed_addr == peer) {
            return Err(FORBIDDEN);
        }
        let allocation = self.allocations.get_mut(&key).ok_or(MISMATCH)?;
        allocation.prune_expired(now);
        // A channel keeps its peer, and a peer its channel, for as long as the binding lives.
        let taken = |c: &Channel| (c.number == number) != (c.peer == peer);
        if allocation.channels.iter().any(taken) {
            return Err(BAD_REQUEST);
        }
        allocation.channels.retain(|c| c.number != number);
        allocation.channels.push(Channel {
            number,
            peer,
            expires_at: now + CHANNEL_TTL_SECS,
        });
        allocation
            .permissions
            .insert(*peer.ip(), now + PERMISSION_TTL_SECS);
        Ok(req.success())
    }

    fn send_indication(&self, req: &ParsedStun<'_>, from: &Endpoint, now: i64) -> Option<Delivery> {
        let &SocketAddr::V4(target) = req.peer_addrs.first()? else {
            return None;
        };
        let (key, sender) = self.sender(from, now)?;
        if !sender.permits(*target.ip(), now) {
            return None;
        }
        self.forward(key, sender, target, req.data?, now)
    }

    fn channel_data(
        &self,
        number: u16,
        payload: &[u8],
        from: &Endpoint,
        now: i64,
    ) -> Option<Delivery> {
        let (key, sender) = self.sender(from, now)?;
        let channel = sender.live_channels(now).find(|c| c.number == number)?;
        self.forward(key, sender, channel.peer, payload, now)
    }

    fn sender(&self, from: &Endpoint, now: i64) -> Option<(AllocationKey, &Allocation)> {
        let key = self.bound(from)?;
        let sender = self.allocations.get(&key)?;
        (now <= sender.expires_at).then_some((key, sender))
    }

    fn forward(
        &self,
        key: AllocationKey,
        sender: &Allocation,
        target: SocketAddrV4,
        payload: &[u8],
        now: i64,
    ) -> Option<Delivery> {
        let receiver = self
            .peers(key, now)
            .find(|peer| peer.relayed_addr == target)?;
        if !receiver.permits(*sender.relayed_addr.ip(), now) {
            return None;
        }
        let packet = match receiver
            .live_channels(now)
            .find(|c| c.peer == sender.relayed_addr)
        {
            Some(channel) => {
                let padded = receiver.client.transport() == Transport::Tcp;
                encode_channel_data(channel.number, payload, padded)
            }
            None => encode_data_indication(sender.relayed_addr, payload),
        };
        Some(Delivery {
            to: receiver.client.clone(),
            packet,
        })
    }
}

impl TurnUser {
    fn allocation_key(&self, from: &Endpoint) -> AllocationKey {
        AllocationKey {
            session: self.session,
            role: self.role,
            transport: from.transport(),
        }
    }
}

/// Registered peers of every desktop-client session.
#[derive(Default)]
struct NativeTable {
    sessions: HashMap<SessionId, NativeSession>,
}

struct NativeSession {
    tokens: [[u8; 32]; 2],
    ticket_expires_at: i64,
    peers: [NativePeer; 2],
    revoked: watch::Sender<bool>,
}

/// One role's endpoint per transport. Packets for it take the transport it used last, or the
/// other one while that is not registered.
#[derive(Default)]
struct NativePeer {
    endpoints: [Option<Endpoint>; 2],
    active: Transport,
}

impl NativePeer {
    fn route(&self) -> Option<Endpoint> {
        let [udp, tcp] = &self.endpoints;
        match self.active {
            Transport::Udp => udp.as_ref().or(tcp.as_ref()),
            Transport::Tcp => tcp.as_ref().or(udp.as_ref()),
        }
        .cloned()
    }
}

impl NativeTable {
    /// Opens a session and returns its id with the host's and the viewer's token.
    fn open(&mut self, now: i64) -> (SessionId, [u8; 32], [u8; 32]) {
        let session_id = random_bytes();
        let tokens = [random_bytes(), random_bytes()];
        let (revoked, _) = watch::channel(false);
        let session = NativeSession {
            tokens,
            ticket_expires_at: now + HANDSHAKE_TTL_SECS,
            peers: Default::default(),
            revoked,
        };
        self.sessions.insert(session_id, session);
        let [host_token, viewer_token] = tokens;
        (session_id, host_token, viewer_token)
    }

    fn revoke(&mut self, session_id: SessionId) {
        if let Some(session) = self.sessions.remove(&session_id) {
            let _ = session.revoked.send(true);
        }
    }

    fn disconnect(&mut self, peer: SocketAddr) {
        let sessions = self.sessions.values_mut();
        for role in sessions.flat_map(|session| &mut session.peers) {
            role.endpoints[Transport::Tcp as usize].take_if(|tcp| tcp.addr() == peer);
        }
    }

    fn session_count(&self) -> usize {
        self.sessions.len()
    }

    fn handle(&mut self, opcode: u8, body: &[u8], from: &Endpoint, now: i64) -> Outcome {
        let Some((session_id, &[role, ref rest @ ..])) = body.split_first_chunk::<16>() else {
            return Outcome::default();
        };
        let role = RelayRole::from_byte(role);
        match opcode {
            NATIVE_OP_REGISTER if rest.len() == 32 => {
                let revoked = role.and_then(|r| self.register(session_id, r, rest, from, now));
                Outcome {
                    reply: Some(encode_native_reg_ack(session_id, revoked.is_none())),
                    revoked,
                    ..Default::default()
                }
            }
            NATIVE_OP_FORWARD if !rest.is_empty() => Outcome {
                forward: role
                    .and_then(|role| self.other_peer(session_id, role, from))
                    .and_then(NativePeer::route)
                    .map(|to| Delivery {
                        to,
                        packet: encode_native_frame(NATIVE_OP_FORWARD, body),
                    }),
                ..Default::default()
            },
            NATIVE_OP_KEEPALIVE if rest.is_empty() => Outcome {
                reply: role
                    .and_then(|role| self.other_peer(session_id, role, from))
                    .map(|_| encode_native_frame(NATIVE_OP_KEEPALIVE, body)),
                ..Default::default()
            },
            _ => Outcome::default(),
        }
    }

    /// Binds `from` to a role. The first endpoint of each transport keeps it, and both must share
    /// one IP address.
    fn register(
        &mut self,
        session_id: &SessionId,
        role: RelayRole,
        token: &[u8],
        from: &Endpoint,
        now: i64,
    ) -> Option<watch::Receiver<bool>> {
        let session = self.sessions.get_mut(session_id)?;
        if !ct_eq(&session.tokens[role as usize], token) {
            return None;
        }
        let peer = &mut session.peers[role as usize];
        let transport = from.transport();
        match &peer.endpoints[transport as usize] {
            Some(bound) if bound.addr() == from.addr() => {}
            Some(_) => return None,
            None => {
                let mut others = peer.endpoints.iter().flatten();
                if now > session.ticket_expires_at
                    || others.any(|other| other.addr().ip() != from.addr().ip())
                {
                    return None;
                }
                peer.endpoints[transport as usize] = Some(from.clone());
            }
        }
        peer.active = transport;
        Some(session.revoked.subscribe())
    }

    /// The peer opposite `role`, provided that `from` is registered as `role`. Notes the transport
    /// it now uses.
    fn other_peer(
        &mut self,
        session_id: &SessionId,
        role: RelayRole,
        from: &Endpoint,
    ) -> Option<&NativePeer> {
        let session = self.sessions.get_mut(session_id)?;
        let sender = &mut session.peers[role as usize];
        let bound = sender.endpoints[from.transport() as usize].as_ref()?;
        if bound.addr() != from.addr() {
            return None;
        }
        sender.active = from.transport();
        Some(&session.peers[role.opposite() as usize])
    }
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

fn encode_native_frame(opcode: u8, body: &[u8]) -> Bytes {
    let mut buf = BytesMut::with_capacity(4 + body.len());
    buf.put_u8(NATIVE_MAGIC);
    buf.put_u8(opcode);
    buf.put_u16(body.len() as u16);
    buf.put_slice(body);
    buf.freeze()
}

fn encode_native_reg_ack(session_id: &SessionId, refused: bool) -> Bytes {
    let mut body = [0u8; 17];
    body[..16].copy_from_slice(session_id);
    body[16] = u8::from(refused);
    encode_native_frame(NATIVE_OP_REG_ACK, &body)
}

const MAX_TCP_CONNS: usize = 256;
const TCP_OUTBOUND_CAP: usize = 256;
/// From accept until Allocate or Register succeeds, whatever the client sends in between.
const TCP_AUTH_TIMEOUT: Duration = Duration::from_secs(10);
/// For the rest of a packet once an authenticated client has started it.
const TCP_BODY_TIMEOUT: Duration = Duration::from_secs(10);
/// Lets connections close when accepting fails because no file descriptor is free.
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);
const MAX_TCP_MSG_LEN: usize = 16_384;
const UDP_SOCKET_BUFFER: usize = 4 * 1024 * 1024;
const SWEEP_INTERVAL: Duration = Duration::from_secs(15);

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

/// Serves both sockets until the returned sender says true or is dropped.
fn spawn_loops(
    relay: &Arc<Relay>,
    tcp: std::net::TcpListener,
    udp: std::net::UdpSocket,
) -> io::Result<watch::Sender<bool>> {
    let tcp = TcpListener::from_std(tcp)?;
    let udp = Arc::new(UdpSocket::from_std(udp)?);
    let (shutdown_tx, shutdown) = watch::channel(false);
    tokio::spawn(udp_loop(relay.clone(), udp.clone(), shutdown.clone()));
    tokio::spawn(tcp_accept_loop(relay.clone(), tcp, udp, shutdown.clone()));
    tokio::spawn(sweep_loop(relay.clone(), shutdown));
    Ok(shutdown_tx)
}

/// Sends a packet, or drops it when the receiver is too slow. False once a TCP receiver is gone.
async fn deliver(udp: &UdpSocket, to: &Endpoint, packet: Bytes) -> bool {
    match to {
        Endpoint::Udp(addr) => {
            let _ = udp.send_to(&packet, addr).await;
            true
        }
        Endpoint::Tcp(_, queue) => !matches!(queue.try_send(packet), Err(TrySendError::Closed(_))),
    }
}

async fn udp_loop(relay: Arc<Relay>, udp: Arc<UdpSocket>, mut shutdown: watch::Receiver<bool>) {
    let mut buf = [0u8; 4096];
    loop {
        let recv = tokio::select! {
            _ = wait_true(&mut shutdown) => return,
            res = udp.recv_from(&mut buf) => res,
        };
        let Ok((n, peer)) = recv else {
            continue;
        };
        let from = Endpoint::Udp(peer);
        let outcome = relay.handle(&buf[..n], &from);
        if let Some(reply) = outcome.reply {
            deliver(&udp, &from, reply).await;
        }
        if let Some(forward) = outcome.forward {
            deliver(&udp, &forward.to, forward.packet).await;
        }
    }
}

async fn tcp_accept_loop(
    relay: Arc<Relay>,
    listener: TcpListener,
    udp: Arc<UdpSocket>,
    mut shutdown: watch::Receiver<bool>,
) {
    let slots = Arc::new(Semaphore::new(MAX_TCP_CONNS));
    loop {
        let (stream, peer) = tokio::select! {
            _ = wait_true(&mut shutdown) => return,
            accepted = next_connection(|| listener.accept()) => accepted,
        };
        let Ok(slot) = slots.clone().try_acquire_owned() else {
            continue;
        };
        let authenticate_by = Instant::now() + TCP_AUTH_TIMEOUT;
        let _ = stream.set_nodelay(true);
        let (reader, writer) = stream.into_split();
        let (relay, udp, shutdown) = (relay.clone(), udp.clone(), shutdown.clone());
        tokio::spawn(async move {
            let _slot = slot;
            serve_tcp(relay, udp, reader, writer, peer, authenticate_by, shutdown).await;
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

async fn serve_tcp(
    relay: Arc<Relay>,
    udp: Arc<UdpSocket>,
    reader: impl AsyncRead + Unpin,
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

    let from = Endpoint::Tcp(peer, out_tx);
    let flush = read_tcp(&relay, &udp, reader, &from, authenticate_by, &mut shutdown).await;
    relay.disconnect(peer);
    drop(from);
    if flush {
        let _ = timeout(Duration::from_secs(1), &mut writer_task).await;
    }
    writer_task.abort();
}

/// Reads packets until the connection has to close. Returns whether to send the queued replies
/// before that.
async fn read_tcp(
    relay: &Relay,
    udp: &UdpSocket,
    mut reader: impl AsyncRead + Unpin,
    from: &Endpoint,
    authenticate_by: Instant,
    shutdown: &mut watch::Receiver<bool>,
) -> bool {
    let mut revoked: Option<watch::Receiver<bool>> = None;
    let mut speaks_native = None;
    let mut packet = Vec::with_capacity(2048);
    loop {
        packet.resize(4, 0);
        let head = tokio::select! {
            biased;
            _ = wait_true(shutdown) => return false,
            _ = wait_revoked(&mut revoked) => return false,
            _ = sleep_until(authenticate_by), if revoked.is_none() => return false,
            res = reader.read_exact(&mut packet) => res,
        };
        if head.is_err() {
            return true;
        }
        let native = packet[0] == NATIVE_MAGIC;
        if *speaks_native.get_or_insert(native) != native {
            return false;
        }
        let Some(body_len) = tcp_body_len(&packet, revoked.is_some()) else {
            return false;
        };
        packet.resize(4 + body_len, 0);
        let deadline = match revoked {
            Some(_) => Instant::now() + TCP_BODY_TIMEOUT,
            None => authenticate_by,
        };
        let body = tokio::select! {
            biased;
            _ = wait_true(shutdown) => return false,
            _ = wait_revoked(&mut revoked) => return false,
            res = timeout_at(deadline, reader.read_exact(&mut packet[4..])) => res,
        };
        if !matches!(body, Ok(Ok(_))) {
            return false;
        }

        let outcome = relay.handle(&packet, from);
        revoked = outcome.revoked.or(revoked);
        if let Some(reply) = outcome.reply
            && !deliver(udp, from, reply).await
        {
            return false;
        }
        if let Some(forward) = outcome.forward {
            deliver(udp, &forward.to, forward.packet).await;
        }
        if native && revoked.is_none() {
            return true;
        }
    }
}

/// The bytes that follow a packet's first four, or None for a packet this connection may not send.
fn tcp_body_len(head: &[u8], authenticated: bool) -> Option<usize> {
    let len = usize::from(u16::from_be_bytes([head[2], head[3]]));
    match head[0] {
        0x00..=0x03 if len <= MAX_TCP_MSG_LEN && len.is_multiple_of(4) => Some(16 + len),
        0x40..=0x7F if len <= MAX_TCP_MSG_LEN && authenticated => Some(len.next_multiple_of(4)),
        NATIVE_MAGIC if len <= MAX_NATIVE_BODY_LEN => Some(len),
        _ => None,
    }
}

async fn sweep_loop(relay: Arc<Relay>, mut shutdown: watch::Receiver<bool>) {
    let mut ticks = interval(SWEEP_INTERVAL);
    ticks.tick().await;
    loop {
        tokio::select! {
            _ = wait_true(&mut shutdown) => return,
            _ = ticks.tick() => relay.sweep(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ManualClock;
    use tokio::io::{DuplexStream, ReadHalf, WriteHalf, duplex, split};

    const NOW: i64 = 1_700_000_000;

    pub(super) fn relay() -> (Arc<Relay>, ManualClock) {
        let clock = ManualClock::new(NOW);
        let relayed_ip = "203.0.113.1".parse().unwrap();
        let relay = Relay::new(Arc::new(clock.clone()), relayed_ip);
        (Arc::new(relay), clock)
    }

    fn attribute(packet: &[u8], wanted: u16) -> Option<Vec<u8>> {
        let mut rest = &packet[20..];
        while let [k1, k2, l1, l2, tail @ ..] = rest {
            let len = usize::from(u16::from_be_bytes([*l1, *l2]));
            if u16::from_be_bytes([*k1, *k2]) == wanted {
                return Some(tail[..len].to_vec());
            }
            rest = &tail[len.next_multiple_of(4)..];
        }
        None
    }

    /// A request signed with a nonce that the relay has just issued to the client.
    pub(super) fn signed(
        relay: &Relay,
        client: &Endpoint,
        cred: &TurnCredential,
        msg_type: u16,
        tx: u8,
        attrs: &[(u16, &[u8])],
    ) -> Bytes {
        let unsigned = StunBuilder::new(REFRESH_REQUEST, [0; 12]).finish(None);
        let challenge = relay.handle(&unsigned, client).reply.unwrap();
        let mut b = StunBuilder::new(msg_type, [tx; 12]);
        for (kind, value) in attrs {
            b.attr(*kind, value);
        }
        b.attr(ATTR_USERNAME, cred.username.as_bytes());
        b.attr(ATTR_REALM, REALM.as_bytes());
        b.attr(ATTR_NONCE, &attribute(&challenge, ATTR_NONCE).unwrap());
        let ha1 = Md5::digest(format!("{}:raydesk:{}", cred.username, cred.password));
        b.finish(Some(&ha1.into()))
    }

    struct Peer<'a> {
        relay: &'a Relay,
        endpoint: Endpoint,
        cred: TurnCredential,
    }

    impl<'a> Peer<'a> {
        fn udp(relay: &'a Relay, cred: &TurnCredential, port: u16) -> Self {
            Self {
                relay,
                endpoint: Endpoint::Udp(SocketAddr::new("192.0.2.1".parse().unwrap(), port)),
                cred: cred.clone(),
            }
        }

        /// The error code of a refused request, or the reply to a successful one.
        fn request(&self, msg_type: u16, tx: u8, attrs: &[(u16, &[u8])]) -> Result<Bytes, u16> {
            let request = signed(self.relay, &self.endpoint, &self.cred, msg_type, tx, attrs);
            let reply = self.relay.handle(&request, &self.endpoint).reply.unwrap();
            match attribute(&reply, ATTR_ERROR_CODE) {
                Some(error) => Err(u16::from(error[2]) * 100 + u16::from(error[3])),
                None => Ok(reply),
            }
        }

        /// Returns the relayed address the way peers name it in their own requests.
        fn allocate(&self, tx: u8, lifetime: u32) -> Result<Vec<u8>, u16> {
            let attrs: [(u16, &[u8]); 2] = [
                (ATTR_REQUESTED_TRANSPORT, &[17, 0, 0, 0]),
                (ATTR_LIFETIME, &lifetime.to_be_bytes()),
            ];
            let reply = self.request(ALLOCATE_REQUEST, tx, &attrs)?;
            Ok(attribute(&reply, ATTR_XOR_RELAYED_ADDRESS).unwrap())
        }

        fn permit(&self, peer: &[u8]) -> Result<Bytes, u16> {
            self.request(CREATE_PERM_REQUEST, 100, &[(ATTR_XOR_PEER_ADDRESS, peer)])
        }

        fn bind(&self, number: u16, peer: &[u8]) -> Result<Bytes, u16> {
            let [hi, lo] = number.to_be_bytes();
            let channel = [hi, lo, 0, 0];
            let attrs: [(u16, &[u8]); 2] = [
                (ATTR_CHANNEL_NUMBER, &channel),
                (ATTR_XOR_PEER_ADDRESS, peer),
            ];
            self.request(CHANNEL_BIND_REQUEST, 101, &attrs)
        }

        fn send(&self, peer: &[u8], data: &[u8]) -> Option<Delivery> {
            let mut b = StunBuilder::new(SEND_INDICATION, [9; 12]);
            b.attr(ATTR_XOR_PEER_ADDRESS, peer);
            b.attr(ATTR_DATA, data);
            self.relay.handle(&b.finish(None), &self.endpoint).forward
        }
    }

    #[test]
    fn an_expired_allocation_stops_relaying_and_can_be_replaced() {
        let (relay, clock) = relay();
        let (_, host, viewer) = relay.turn.lock().unwrap().open(NOW);
        let host = Peer::udp(&relay, &host, 1);
        let viewer = Peer::udp(&relay, &viewer, 2);
        let host_addr = host.allocate(1, 10).unwrap();
        let viewer_addr = viewer.allocate(2, 600).unwrap();
        host.permit(&viewer_addr).unwrap();
        viewer.permit(&host_addr).unwrap();
        assert!(host.send(&viewer_addr, b"in time").is_some());
        assert!(viewer.send(&host_addr, b"in time").is_some());

        clock.advance(11);
        assert!(host.send(&viewer_addr, b"late").is_none());
        assert!(viewer.send(&host_addr, b"late").is_none());
        assert_eq!(viewer.permit(&host_addr).unwrap_err(), 403);
        assert_eq!(host.request(REFRESH_REQUEST, 3, &[]).unwrap_err(), 437);
        let replacement = host.allocate(4, 600).unwrap();
        assert_ne!(replacement, host_addr);
        viewer.permit(&replacement).unwrap();
    }

    #[test]
    fn allocations_are_refused_at_the_global_limit_until_a_session_ends() {
        let (relay, _) = relay();
        let mut sessions = Vec::new();
        for n in 0..128 {
            let (id, host, viewer) = relay.turn.lock().unwrap().open(NOW);
            Peer::udp(&relay, &host, 2 * n).allocate(1, 600).unwrap();
            Peer::udp(&relay, &viewer, 2 * n + 1)
                .allocate(1, 600)
                .unwrap();
            sessions.push(id);
        }
        let (_, host, _) = relay.turn.lock().unwrap().open(NOW);
        let host = Peer::udp(&relay, &host, 1000);
        assert_eq!(host.allocate(1, 600).unwrap_err(), 486);
        relay.revoke(sessions[0]);
        host.allocate(2, 600).unwrap();
    }

    #[test]
    fn permissions_lapse_after_five_minutes_and_channels_after_ten() {
        let (relay, clock) = relay();
        let (_, host, viewer) = relay.turn.lock().unwrap().open(NOW);
        let host = Peer::udp(&relay, &host, 1);
        let viewer = Peer::udp(&relay, &viewer, 2);
        let host_addr = host.allocate(1, 600).unwrap();
        let viewer_addr = viewer.allocate(2, 600).unwrap();
        host.bind(0x4001, &viewer_addr).unwrap();
        viewer.bind(0x4002, &host_addr).unwrap();
        let from_host = || {
            let forward = relay.handle(b"\x40\x01\x00\x02hi", &host.endpoint).forward;
            forward.map(|delivery| delivery.packet)
        };
        assert_eq!(from_host().unwrap(), b"\x40\x02\x00\x02hi".as_slice());

        clock.advance(301);
        assert_eq!(from_host(), None);
        viewer.permit(&host_addr).unwrap();
        assert_eq!(from_host().unwrap(), b"\x40\x02\x00\x02hi".as_slice());

        for peer in [&host, &viewer] {
            peer.request(REFRESH_REQUEST, 3, &[]).unwrap();
        }
        clock.advance(300);
        assert_eq!(from_host(), None);
        host.permit(&viewer_addr).unwrap();
        let data = host.send(&viewer_addr, b"unbound").unwrap().packet;
        assert_eq!(attribute(&data, ATTR_DATA).unwrap(), b"unbound");
    }

    #[test]
    fn a_channel_and_its_peer_stay_bound_to_each_other() {
        let (relay, _) = relay();
        let (_, host, viewer) = relay.turn.lock().unwrap().open(NOW);
        let host = Peer::udp(&relay, &host, 1);
        host.allocate(1, 600).unwrap();
        let first = Peer::udp(&relay, &viewer, 2).allocate(2, 600).unwrap();
        let second = Peer {
            endpoint: Endpoint::Tcp("192.0.2.1:3".parse().unwrap(), mpsc::channel(1).0),
            ..Peer::udp(&relay, &viewer, 3)
        };
        let second = second.allocate(3, 600).unwrap();

        host.bind(0x4001, &first).unwrap();
        assert_eq!(host.bind(0x4001, &second).unwrap_err(), 400);
        assert_eq!(host.bind(0x4002, &first).unwrap_err(), 400);
        host.bind(0x4001, &first).unwrap();
        host.bind(0x4002, &second).unwrap();
    }
    const HOST: Endpoint =
        Endpoint::Udp(SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)), 1));

    fn endpoint(addr: &str) -> Endpoint {
        Endpoint::Udp(addr.parse().unwrap())
    }

    fn tcp_endpoint(addr: &str) -> Endpoint {
        Endpoint::Tcp(addr.parse().unwrap(), mpsc::channel(1).0)
    }

    fn body(session_id: SessionId, role: RelayRole, rest: &[u8]) -> Vec<u8> {
        [&session_id, [role as u8].as_slice(), rest].concat()
    }

    fn registers(table: &mut NativeTable, register: &[u8], from: &Endpoint, now: i64) -> bool {
        let outcome = table.handle(NATIVE_OP_REGISTER, register, from, now);
        assert_eq!(outcome.reply.unwrap()[20] == 0, outcome.revoked.is_some());
        outcome.revoked.is_some()
    }

    #[test]
    fn packets_take_the_transport_a_peer_used_last_and_fall_back_when_it_closes() {
        let mut table = NativeTable::default();
        let (id, host_token, viewer_token) = table.open(0);
        let udp = endpoint("198.51.100.1:2");
        let tcp = tcp_endpoint("198.51.100.1:3");
        let viewer = body(id, RelayRole::Viewer, &viewer_token);
        assert!(registers(
            &mut table,
            &body(id, RelayRole::Host, &host_token),
            &HOST,
            0
        ));
        assert!(registers(&mut table, &viewer, &udp, 0));
        assert!(registers(&mut table, &viewer, &tcp, 0));

        let reached = |table: &mut NativeTable| {
            let packet = body(id, RelayRole::Host, b"data");
            let forward = table.handle(NATIVE_OP_FORWARD, &packet, &HOST, 0).forward;
            forward.unwrap().to.transport()
        };
        assert_eq!(reached(&mut table), Transport::Tcp);
        let keepalive = body(id, RelayRole::Viewer, &[]);
        assert!(
            table
                .handle(NATIVE_OP_KEEPALIVE, &keepalive, &udp, 0)
                .reply
                .is_some()
        );
        assert_eq!(reached(&mut table), Transport::Udp);
        assert!(
            table
                .handle(NATIVE_OP_KEEPALIVE, &keepalive, &tcp, 0)
                .reply
                .is_some()
        );
        assert_eq!(reached(&mut table), Transport::Tcp);
        table.disconnect(tcp.addr());
        assert_eq!(reached(&mut table), Transport::Udp);
    }

    #[test]
    fn a_role_keeps_its_first_endpoint_and_accepts_new_ones_only_from_the_same_ip_in_time() {
        let mut table = NativeTable::default();
        let (id, host_token, _) = table.open(0);
        let register = body(id, RelayRole::Host, &host_token);
        assert!(registers(&mut table, &register, &HOST, 30));
        assert!(!registers(
            &mut table,
            &register,
            &endpoint("192.0.2.1:9"),
            30
        ));
        assert!(!registers(
            &mut table,
            &register,
            &tcp_endpoint("198.51.100.1:1"),
            30
        ));
        assert!(!registers(
            &mut table,
            &register,
            &tcp_endpoint("192.0.2.1:1"),
            31
        ));
        assert!(registers(&mut table, &register, &HOST, 31));
        assert!(registers(
            &mut table,
            &register,
            &tcp_endpoint("192.0.2.1:1"),
            30
        ));
    }
    const SOON: Duration = Duration::from_millis(300);
    const LATER: Duration = Duration::from_secs(60);
    const CLIENT: &str = "192.0.2.1:40000";
    /// Message types of successful replies.
    const ALLOCATED: u16 = 0x0103;
    const REFRESHED: u16 = 0x0104;

    struct Client {
        reader: ReadHalf<DuplexStream>,
        writer: WriteHalf<DuplexStream>,
        served: tokio::task::JoinHandle<()>,
        _shutdown: watch::Sender<bool>,
    }

    impl Client {
        /// A client whose unread replies fill a 64-byte transport buffer.
        async fn connect(relay: &Arc<Relay>, authenticate_within: Duration) -> Self {
            let (client, server) = duplex(64);
            let (server_reader, server_writer) = split(server);
            let (shutdown, running) = watch::channel(false);
            let udp = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
            let served = tokio::spawn(serve_tcp(
                Arc::clone(relay),
                udp,
                server_reader,
                server_writer,
                CLIENT.parse().unwrap(),
                Instant::now() + authenticate_within,
                running,
            ));
            let (reader, writer) = split(client);
            Self {
                reader,
                writer,
                served,
                _shutdown: shutdown,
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

    fn turn_request(relay: &Relay, cred: &TurnCredential, msg_type: u16, tx: u8) -> Bytes {
        let client = Endpoint::Udp(CLIENT.parse().unwrap());
        let transport: &[u8] = &[17, 0, 0, 0];
        let attrs = [(ATTR_REQUESTED_TRANSPORT, transport)];
        signed(relay, &client, cred, msg_type, tx, &attrs)
    }

    fn native_host(session_id: SessionId, opcode: u8, token: &[u8]) -> Bytes {
        let body = [&session_id, [RelayRole::Host as u8].as_slice(), token].concat();
        encode_native_frame(opcode, &body)
    }

    #[tokio::test]
    async fn an_anonymous_tcp_client_is_closed_at_the_deadline_even_if_it_keeps_sending() {
        let (relay, _) = relay();
        let mut client = Client::connect(&relay, SOON).await;
        let binding = StunBuilder::new(BINDING_REQUEST, [1; 12]).finish(None);
        let chatter = async {
            while client.writer.write_all(&binding).await.is_ok() {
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
        let (relay, _) = relay();
        let (_, cred, _) = relay.turn.lock().unwrap().open(NOW);
        let (session_id, token, _) = relay.native.lock().unwrap().open(NOW);
        let mut turn = Client::connect(&relay, SOON).await;
        let mut native = Client::connect(&relay, SOON).await;
        turn.send(&turn_request(&relay, &cred, ALLOCATE_REQUEST, 1))
            .await;
        assert_eq!(turn.receive_reply_to([1; 12]).await, ALLOCATED);
        native
            .send(&native_host(session_id, NATIVE_OP_REGISTER, &token))
            .await;
        assert_eq!(native.receive().await[20], 0);

        tokio::time::sleep(SOON * 2).await;
        turn.send(&turn_request(&relay, &cred, REFRESH_REQUEST, 2))
            .await;
        assert_eq!(turn.receive_reply_to([2; 12]).await, REFRESHED);
        let keepalive = native_host(session_id, NATIVE_OP_KEEPALIVE, &[]);
        native.send(&keepalive).await;
        assert_eq!(native.receive().await, keepalive);
    }

    #[tokio::test]
    async fn a_client_that_never_reads_cannot_hold_its_socket_after_the_connection_ends() {
        let (relay, _) = relay();
        let mut client = Client::connect(&relay, LATER).await;
        let binding = StunBuilder::new(BINDING_REQUEST, [1; 12]).finish(None);
        for _ in 0..50 {
            client.send(&binding).await;
        }
        client.writer.shutdown().await.unwrap();
        client.served.await.unwrap();
        let mut unread = Vec::new();
        client.reader.read_to_end(&mut unread).await.unwrap();
        assert!(unread.len() <= 64, "{} bytes arrived late", unread.len());
    }

    #[tokio::test]
    async fn a_turn_client_with_a_full_outbound_queue_loses_replies_but_keeps_its_allocation() {
        let (relay, _) = relay();
        let (_, cred, _) = relay.turn.lock().unwrap().open(NOW);
        let mut client = Client::connect(&relay, LATER).await;
        client
            .send(&turn_request(&relay, &cred, ALLOCATE_REQUEST, 1))
            .await;
        assert_eq!(client.receive_reply_to([1; 12]).await, ALLOCATED);

        let refresh = turn_request(&relay, &cred, REFRESH_REQUEST, 2);
        for _ in 0..TCP_OUTBOUND_CAP * 2 {
            client.send(&refresh).await;
        }
        for _ in 0..TCP_OUTBOUND_CAP {
            assert_eq!(client.receive_reply_to([2; 12]).await, REFRESHED);
        }
        client
            .send(&turn_request(&relay, &cred, REFRESH_REQUEST, 3))
            .await;
        assert_eq!(client.receive_reply_to([3; 12]).await, REFRESHED);
    }

    #[tokio::test]
    async fn a_native_client_with_a_full_outbound_queue_loses_replies_but_stays_registered() {
        let (relay, _) = relay();
        let (session_id, token, _) = relay.native.lock().unwrap().open(NOW);
        let mut client = Client::connect(&relay, LATER).await;
        let register = native_host(session_id, NATIVE_OP_REGISTER, &token);
        client.send(&register).await;
        assert_eq!(client.receive().await[20], 0);

        let keepalive = native_host(session_id, NATIVE_OP_KEEPALIVE, &[]);
        for _ in 0..TCP_OUTBOUND_CAP * 2 {
            client.send(&keepalive).await;
        }
        for _ in 0..TCP_OUTBOUND_CAP {
            assert_eq!(client.receive().await, keepalive);
        }
        client.send(&register).await;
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
