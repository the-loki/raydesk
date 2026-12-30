use super::{
    crypto::{CryptoSession, EphemeralKey, MAGIC_DIRECT, Role},
    path::{ActivePath, PathAction, PathState, RelayMode, UDP_RELAY_FALLBACK_TIMEOUT},
    relay::{
        RELAY_MAGIC, RelayFrame, TcpRelayHandle, connect_tcp_relay, decode_relay_frame,
        decode_stun_binding_response, encode_relay_forward, encode_relay_register,
        encode_stun_binding_request, resolve_relay_addr,
    },
    socket::{bind_udp_socket, discover_local_candidates},
    wire::Frame,
};
use crate::signal::{Signal, StartNative};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bytes::Bytes;
use rand::{RngCore, rngs::OsRng};
use raydesk_shared::signal::SignalMessage;
use std::{
    collections::VecDeque,
    net::SocketAddr,
    time::{Duration, Instant},
};
use tokio::{net::UdpSocket, time::timeout};

const PROTOCOL_VERSION: u8 = 1;
const EARLY_CANDIDATE_LIMIT: usize = 32;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);

fn decode_pubkey(encoded: &str) -> Result<[u8; 32]> {
    let raw = URL_SAFE_NO_PAD.decode(encoded).context("无效的公钥编码")?;
    raw.try_into().map_err(|_| anyhow::anyhow!("公钥长度无效"))
}

fn parse_candidates(list: &[String]) -> Vec<SocketAddr> {
    list.iter()
        .filter_map(|s| s.parse::<SocketAddr>().ok())
        .take(EARLY_CANDIDATE_LIMIT)
        .collect()
}

pub(super) struct TransportIo {
    role: Role,
    session_id: [u8; 16],
    relay_addr: Option<SocketAddr>,
    relay_token: Option<[u8; 32]>,
    relay_only: bool,
    pub(super) udp: UdpSocket,
    pub(super) tcp_relay: Option<TcpRelayHandle>,
    pub(super) tcp_connecting: Option<tokio::task::JoinHandle<Result<TcpRelayHandle>>>,
    pub(super) udp_reg_retries: VecDeque<Instant>,
    pub(super) tcp_fallback_at: Option<Instant>,
    stun_tx_id: Option<[u8; 12]>,
    stun_retries: VecDeque<Instant>,
    local_candidates: Vec<SocketAddr>,
    crypto: CryptoSession,
    pub(super) path: PathState,
    epoch: Instant,
    pub(super) signal: Signal,
    last_rtt_ms: Option<f32>,
}

pub(super) enum TransportEvent {
    None,
    Ready { relay: bool },
    Frame(Frame),
}

impl Drop for TransportIo {
    fn drop(&mut self) {
        if let Some(handle) = self.tcp_connecting.take() {
            handle.abort();
        }
    }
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
        let cand_strings: Vec<String> = local_candidates.iter().map(ToString::to_string).collect();

        let key = EphemeralKey::generate();
        let my_pk = URL_SAFE_NO_PAD.encode(key.public_bytes());

        // Start UDP relay registration & STUN Binding immediately in parallel with WSS handshake.
        let now = Instant::now();
        let mut udp_reg_retries = VecDeque::new();
        let mut tcp_fallback_at = None;
        if let (Some(addr), Some(token)) = (relay_addr, start.relay_token) {
            let reg = encode_relay_register(&start.session_id, role, &token);
            let _ = udp.send_to(&reg, addr).await;
            udp_reg_retries.push_back(now + Duration::from_millis(100));
            udp_reg_retries.push_back(now + Duration::from_millis(250));
            tcp_fallback_at = Some(now + UDP_RELAY_FALLBACK_TIMEOUT);
        }

        let mut stun_tx_id = None;
        let mut stun_retries = VecDeque::new();
        if !start.relay
            && let Some(addr) = relay_addr
        {
            let mut tx = [0u8; 12];
            OsRng.fill_bytes(&mut tx);
            let req = encode_stun_binding_request(tx);
            let _ = udp.send_to(&req, addr).await;
            stun_tx_id = Some(tx);
            stun_retries.push_back(now + Duration::from_millis(100));
            stun_retries.push_back(now + Duration::from_millis(300));
        }

        let mut remote_candidates = Vec::new();
        let peer_pk = match role {
            Role::Viewer => {
                signal
                    .send(SignalMessage::NativeOffer {
                        public_key: my_pk,
                        version: PROTOCOL_VERSION,
                        candidates: cand_strings,
                    })
                    .await?;
                timeout(HANDSHAKE_TIMEOUT, async {
                    loop {
                        match signal.recv().await.context("信令已断开")? {
                            SignalMessage::NativeCandidate { addr } => {
                                if let Ok(sa) = addr.parse::<SocketAddr>()
                                    && remote_candidates.len() < EARLY_CANDIDATE_LIMIT
                                {
                                    remote_candidates.push(sa);
                                }
                            }
                            SignalMessage::NativeAnswer {
                                public_key,
                                version,
                                candidates,
                            } => {
                                ensure!(version == PROTOCOL_VERSION, "不支持的协议版本");
                                remote_candidates.extend(parse_candidates(&candidates));
                                return decode_pubkey(&public_key);
                            }
                            _ => bail!("协议协商失败"),
                        }
                    }
                })
                .await
                .context("等待远端协商超时")??
            }
            Role::Host => {
                let peer_pk = timeout(HANDSHAKE_TIMEOUT, async {
                    loop {
                        match signal.recv().await.context("信令已断开")? {
                            SignalMessage::NativeCandidate { addr } => {
                                if let Ok(sa) = addr.parse::<SocketAddr>()
                                    && remote_candidates.len() < EARLY_CANDIDATE_LIMIT
                                {
                                    remote_candidates.push(sa);
                                }
                            }
                            SignalMessage::NativeOffer {
                                public_key,
                                version,
                                candidates,
                            } => {
                                ensure!(version == PROTOCOL_VERSION, "不支持的协议版本");
                                remote_candidates.extend(parse_candidates(&candidates));
                                return decode_pubkey(&public_key);
                            }
                            _ => bail!("协议协商失败"),
                        }
                    }
                })
                .await
                .context("等待主控端协商超时")??;
                signal
                    .send(SignalMessage::NativeAnswer {
                        public_key: my_pk,
                        version: PROTOCOL_VERSION,
                        candidates: cand_strings,
                    })
                    .await?;
                peer_pk
            }
        };

        let crypto = key.derive(peer_pk, start.session_id, role)?;
        let established = Instant::now();
        let mut path = PathState::new(established, start.relay);
        for cand in remote_candidates {
            path.add_candidate(cand, established);
        }

        Ok(Self {
            role,
            session_id: start.session_id,
            relay_addr,
            relay_token: start.relay_token,
            relay_only: start.relay,
            udp,
            tcp_relay: None,
            tcp_connecting: None,
            udp_reg_retries,
            tcp_fallback_at,
            stun_tx_id,
            stun_retries,
            local_candidates,
            crypto,
            path,
            epoch: established,
            signal,
            last_rtt_ms: None,
        })
    }

    pub(super) fn now_us(&self, now: Instant) -> u64 {
        now.saturating_duration_since(self.epoch).as_micros() as u64
    }

    pub(super) fn is_ready(&self) -> bool {
        self.path.is_ready()
    }

    pub(super) fn rtt_us(&self) -> u32 {
        self.path.rtt_us().unwrap_or(0)
    }

    pub(super) fn rtt_ms(&self) -> Option<f32> {
        self.last_rtt_ms
            .or_else(|| self.path.rtt_us().map(|us| us as f32 / 1000.0))
    }

    async fn send_direct(&mut self, to: SocketAddr, frame: &Frame) -> Result<()> {
        let plain = frame.encode()?;
        let datagram = self.crypto.encrypt(&plain)?;
        let _ = self.udp.send_to(&datagram, to).await;
        Ok(())
    }

    async fn send_relay_datagram(&mut self, datagram: &[u8]) {
        let envelope = encode_relay_forward(&self.session_id, self.role, datagram);
        if let Some(tcp) = &self.tcp_relay {
            let _ = tcp.tx.try_send(envelope);
        } else if let Some(addr) = self.relay_addr {
            let _ = self.udp.send_to(&envelope, addr).await;
        }
    }

    async fn send_relay(&mut self, frame: &Frame) -> Result<()> {
        let plain = frame.encode()?;
        let datagram = self.crypto.encrypt(&plain)?;
        self.send_relay_datagram(&datagram).await;
        Ok(())
    }

    pub(super) async fn send_active(&mut self, frame: &Frame) -> Result<()> {
        match self.path.active() {
            ActivePath::Direct { peer, .. } => self.send_direct(peer, frame).await,
            ActivePath::Relay { .. } => self.send_relay(frame).await,
            ActivePath::Connecting => Ok(()),
        }
    }

    async fn send_relay_keepalive(&mut self) {
        let ka = PathState::relay_keepalive_bytes(&self.session_id, self.role);
        if let Some(tcp) = &self.tcp_relay {
            let _ = tcp.tx.try_send(ka);
        } else if let Some(addr) = self.relay_addr {
            let _ = self.udp.send_to(&ka, addr).await;
        }
    }

    async fn handle_decrypted_frame(
        &mut self,
        frame: Frame,
        direct_src: Option<SocketAddr>,
        via_tcp: bool,
        now: Instant,
    ) -> Result<TransportEvent> {
        let now_us = self.now_us(now);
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
                if let Some(src) = direct_src {
                    self.send_direct(src, &pong).await?;
                } else {
                    self.send_relay(&pong).await?;
                }
                Ok(TransportEvent::None)
            }
            Frame::Pong { echo_ts_us, .. } => {
                let rtt_us = now_us.saturating_sub(echo_ts_us).min(u64::from(u32::MAX)) as u32;
                let action = if let Some(src) = direct_src {
                    self.path.on_direct_pong(src, rtt_us, now)
                } else {
                    self.path.on_relay_pong(via_tcp, rtt_us, now)
                };
                if rtt_us < 10_000_000 && self.path.is_ready() {
                    let on_this_path = match (self.path.active(), direct_src) {
                        (ActivePath::Direct { peer, .. }, Some(src)) => peer == src,
                        (ActivePath::Relay { .. }, None) => true,
                        _ => false,
                    };
                    if on_this_path {
                        self.last_rtt_ms = Some(rtt_us as f32 / 1000.0);
                    }
                }
                match action {
                    Some(PathAction::Ready { relay }) => Ok(TransportEvent::Ready { relay }),
                    _ => Ok(TransportEvent::None),
                }
            }
            other => Ok(TransportEvent::Frame(other)),
        }
    }

    pub(super) async fn handle_udp(
        &mut self,
        raw: &[u8],
        src: SocketAddr,
        now: Instant,
    ) -> Result<TransportEvent> {
        if raw.is_empty() {
            return Ok(TransportEvent::None);
        }
        match raw[0] {
            0x00..=0x03 => {
                if !self.relay_only
                    && self.relay_addr == Some(src)
                    && let Some(tx_id) = self.stun_tx_id
                    && let Some(mapped) = decode_stun_binding_response(raw, &tx_id)
                {
                    self.stun_tx_id = None;
                    self.stun_retries.clear();
                    if !self.local_candidates.contains(&mapped) {
                        self.local_candidates.push(mapped);
                        let _ = self
                            .signal
                            .send(SignalMessage::NativeCandidate {
                                addr: mapped.to_string(),
                            })
                            .await;
                    }
                }
                Ok(TransportEvent::None)
            }
            RELAY_MAGIC => {
                if self.relay_addr != Some(src) {
                    return Ok(TransportEvent::None);
                }
                self.handle_relay_bytes(raw, false, now).await
            }
            MAGIC_DIRECT => {
                if self.relay_only {
                    return Ok(TransportEvent::None);
                }
                let Ok(plain) = self.crypto.decrypt(raw) else {
                    return Ok(TransportEvent::None);
                };
                let Ok(frame) = Frame::decode(plain) else {
                    return Ok(TransportEvent::None);
                };
                if !self.path.on_direct_recv(src, now) {
                    return Ok(TransportEvent::None);
                }
                self.handle_decrypted_frame(frame, Some(src), false, now)
                    .await
            }
            _ => Ok(TransportEvent::None),
        }
    }

    pub(super) async fn handle_relay_bytes(
        &mut self,
        raw: &[u8],
        via_tcp: bool,
        now: Instant,
    ) -> Result<TransportEvent> {
        let Some(relay_frame) = decode_relay_frame(raw) else {
            return Ok(TransportEvent::None);
        };
        match relay_frame {
            RelayFrame::RegAck { session_id, status } => {
                if session_id == self.session_id && status == 0 {
                    self.udp_reg_retries.clear();
                    self.tcp_fallback_at = None;
                    if !via_tcp && !self.path.relay_mode().via_tcp() {
                        self.path.set_relay_mode(RelayMode::Udp, now);
                    }
                }
                Ok(TransportEvent::None)
            }
            RelayFrame::Forward {
                session_id,
                sender_role,
                datagram,
            } => {
                if session_id != self.session_id || sender_role != self.role.opposite() {
                    return Ok(TransportEvent::None);
                }
                let Ok(plain) = self.crypto.decrypt(datagram) else {
                    return Ok(TransportEvent::None);
                };
                let Ok(frame) = Frame::decode(plain) else {
                    return Ok(TransportEvent::None);
                };
                self.path.on_relay_recv(via_tcp, now);
                self.handle_decrypted_frame(frame, None, via_tcp, now).await
            }
            RelayFrame::Keepalive { .. } => Ok(TransportEvent::None),
        }
    }

    pub(super) fn handle_signal(
        &mut self,
        msg: Option<SignalMessage>,
        now: Instant,
    ) -> Result<bool> {
        let Some(msg) = msg else {
            return Ok(false);
        };
        match msg {
            SignalMessage::NativeCandidate { addr } => {
                if let Ok(sa) = addr.parse::<SocketAddr>() {
                    self.path.add_candidate(sa, now);
                }
                Ok(true)
            }
            _ => bail!("不支持重新协商"),
        }
    }

    pub(super) fn next_deadline(&self) -> Instant {
        let mut d = self.path.next_deadline();
        if let Some(&t) = self.udp_reg_retries.front() {
            d = d.min(t);
        }
        if let Some(t) = self.tcp_fallback_at {
            d = d.min(t);
        }
        if let Some(&t) = self.stun_retries.front() {
            d = d.min(t);
        }
        d
    }

    pub(super) async fn poll_timers(&mut self, now: Instant) -> Result<Option<bool>> {
        // Retry UDP relay registration while not yet confirmed.
        while let Some(&due) = self.udp_reg_retries.front() {
            if now < due {
                break;
            }
            self.udp_reg_retries.pop_front();
            if !self.path.relay_mode().is_ready()
                && let (Some(addr), Some(token)) = (self.relay_addr, self.relay_token)
            {
                let reg = encode_relay_register(&self.session_id, self.role, &token);
                let _ = self.udp.send_to(&reg, addr).await;
            }
        }

        // Retry STUN Binding request while pending.
        while let Some(&due) = self.stun_retries.front() {
            if now < due {
                break;
            }
            self.stun_retries.pop_front();
            if let (Some(addr), Some(tx_id)) = (self.relay_addr, self.stun_tx_id) {
                let req = encode_stun_binding_request(tx_id);
                let _ = self.udp.send_to(&req, addr).await;
            }
        }

        // Automatic 350ms TCP fallback if UDP relay registration did not succeed.
        if let Some(fallback_at) = self.tcp_fallback_at
            && now >= fallback_at
        {
            self.tcp_fallback_at = None;
            if !self.path.relay_mode().is_ready()
                && self.tcp_connecting.is_none()
                && let (Some(addr), Some(token)) = (self.relay_addr, self.relay_token)
            {
                let sid = self.session_id;
                let role = self.role;
                self.tcp_connecting = Some(tokio::spawn(async move {
                    connect_tcp_relay(addr, sid, role, token).await
                }));
            }
        }

        // Poll completed TCP relay connect attempt without blocking.
        if let Some(handle) = &self.tcp_connecting
            && handle.is_finished()
        {
            let handle = self.tcp_connecting.take().unwrap();
            match handle.await {
                Ok(Ok(tcp)) => {
                    self.tcp_relay = Some(tcp);
                    self.udp_reg_retries.clear();
                    self.path.set_relay_mode(RelayMode::Tcp, now);
                }
                _ => {
                    if !self.path.relay_mode().is_ready() && !self.path.is_ready() {
                        self.tcp_fallback_at = Some(now + Duration::from_secs(1));
                    }
                }
            }
        }

        let now_us = self.now_us(now);
        let mut ready_change = None;
        for action in self.path.poll(now, now_us) {
            match action {
                PathAction::SendDirect { to, frame } => {
                    self.send_direct(to, &frame).await?;
                }
                PathAction::SendRelay { frame } => {
                    self.send_relay(&frame).await?;
                }
                PathAction::SendRelayKeepalive => {
                    self.send_relay_keepalive().await;
                }
                PathAction::Ready { relay } => {
                    ready_change = Some(relay);
                }
                PathAction::Failed(msg) => {
                    bail!("{msg}");
                }
            }
        }
        Ok(ready_change)
    }
}

pub(super) async fn recv_tcp_opt(tcp: &mut Option<TcpRelayHandle>) -> Option<Bytes> {
    match tcp {
        Some(handle) => handle.rx.recv().await,
        None => std::future::pending().await,
    }
}

pub(super) async fn wait_tcp_opt(
    connecting: &mut Option<tokio::task::JoinHandle<Result<TcpRelayHandle>>>,
) -> Result<TcpRelayHandle> {
    match connecting {
        Some(handle) => match handle.await {
            Ok(res) => {
                *connecting = None;
                res
            }
            Err(err) => {
                *connecting = None;
                Err(err.into())
            }
        },
        None => std::future::pending().await,
    }
}
