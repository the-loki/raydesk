mod native;
mod net;
mod stun;
mod turn;

use crate::Clock;
use anyhow::Result;
use bytes::Bytes;
use native::NativeTable;
use rand::{RngCore, rngs::OsRng};
use raydesk_shared::signal::IceServer;
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs},
    sync::{Arc, Mutex},
};
use stun::{ATTR_XOR_MAPPED_ADDRESS, BINDING_REQUEST};
use tokio::sync::{mpsc, watch};
use turn::TurnTable;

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
                let Some(request) = stun::parse_stun(packet) else {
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
        let (tcp, udp) = net::bind_dual(listen)?;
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
        let shutdown = net::spawn_loops(&relay, tcp, udp)?;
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
