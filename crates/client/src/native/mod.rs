pub(crate) mod crypto;
pub(crate) mod input;
pub(crate) mod path;
pub(crate) mod stream;
pub(crate) mod video;
pub(crate) mod wire;

use crate::{
    platform::Input,
    rate::{BURST_PACKETS, BurstClock, Rate, SendPacer},
    signal::{Signal, StartNative},
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bytes::Bytes;
use crypto::{CryptoSession, EphemeralKey, MAGIC_DIRECT, Role};
use input::{NativeInputReceiver, NativeInputSender};
use path::{
    ActivePath, PathAction, PathState, RelayMode, TcpRelayHandle, UDP_RELAY_FALLBACK_TIMEOUT,
    bind_udp_socket, connect_tcp_relay, discover_local_candidates, resolve_relay_addr,
};
use rand::{RngCore, rngs::OsRng};
use raydesk_shared::signal::SignalMessage;
use std::{
    collections::VecDeque,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use stream::{NativeStream, StreamEngine};
use tokio::{
    net::UdpSocket,
    sync::{mpsc, oneshot},
    time::timeout,
};
use video::{NativeVideoAssembler, VideoSender};
use wire::{
    Frame, RELAY_MAGIC, RelayFrame, VideoFrag, decode_relay_frame, decode_stun_binding_response,
    encode_relay_forward, encode_relay_register, encode_stun_binding_request,
};

const PROTOCOL_VERSION: u8 = 1;
const EARLY_CANDIDATE_LIMIT: usize = 32;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
const VIDEO_ACK_INTERVAL: Duration = Duration::from_millis(125);
const RETX_BATCH_LIMIT: usize = 32;

pub(crate) struct EncodedFrame {
    pub data: Bytes,
    pub duration: Duration,
}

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

struct TransportIo {
    role: Role,
    session_id: [u8; 16],
    relay_addr: Option<SocketAddr>,
    relay_token: Option<[u8; 32]>,
    relay_only: bool,
    udp: UdpSocket,
    tcp_relay: Option<TcpRelayHandle>,
    tcp_connecting: Option<tokio::task::JoinHandle<Result<TcpRelayHandle>>>,
    udp_reg_retries: VecDeque<Instant>,
    tcp_fallback_at: Option<Instant>,
    stun_tx_id: Option<[u8; 12]>,
    stun_retries: VecDeque<Instant>,
    local_candidates: Vec<SocketAddr>,
    crypto: CryptoSession,
    path: PathState,
    epoch: Instant,
    signal: Signal,
    last_rtt_ms: Option<f32>,
}

enum TransportEvent {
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
    async fn establish(role: Role, mut signal: Signal, start: StartNative) -> Result<Self> {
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

    fn now_us(&self, now: Instant) -> u64 {
        now.saturating_duration_since(self.epoch).as_micros() as u64
    }

    fn is_ready(&self) -> bool {
        self.path.is_ready()
    }

    fn rtt_us(&self) -> u32 {
        self.path.rtt_us().unwrap_or(0)
    }

    fn rtt_ms(&self) -> Option<f32> {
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

    async fn send_active(&mut self, frame: &Frame) -> Result<()> {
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

    async fn handle_udp(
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

    async fn handle_relay_bytes(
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

    fn handle_signal(&mut self, msg: Option<SignalMessage>, now: Instant) -> Result<bool> {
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

    fn next_deadline(&self) -> Instant {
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

    async fn poll_timers(&mut self, now: Instant) -> Result<Option<bool>> {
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

async fn recv_tcp_opt(tcp: &mut Option<TcpRelayHandle>) -> Option<Bytes> {
    match tcp {
        Some(handle) => handle.rx.recv().await,
        None => std::future::pending().await,
    }
}

async fn wait_tcp_opt(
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

pub(crate) struct ViewerSessionIo {
    pub input_rx: mpsc::Receiver<Input>,
    pub frame_tx: mpsc::Sender<(Vec<u8>, Instant)>,
    pub decode_loss_rx: mpsc::Receiver<()>,
    pub wire_bytes: Arc<AtomicU64>,
    pub on_ready: Box<dyn FnMut(bool) + Send>,
    pub on_rtt: Box<dyn FnMut(f32) + Send>,
}

pub(crate) async fn run_viewer(
    signal: Signal,
    start: StartNative,
    mut stream_engine: StreamEngine,
    mut io: ViewerSessionIo,
) -> Result<()> {
    let mut transport = TransportIo::establish(Role::Viewer, signal, start).await?;
    let mut assembler = NativeVideoAssembler::default();
    let mut inputs = NativeInputSender::default();
    let win_notify = stream_engine.window_notifier();
    let mut next_video_ack = Instant::now() + VIDEO_ACK_INTERVAL;
    let mut udp_buf = [0u8; 2048];
    let mut p0_queue: VecDeque<Frame> = VecDeque::new();
    let mut loss_open = true;
    let mut app_stream_open = true;

    // Kick initial probes immediately.
    if let Some(relay) = transport.poll_timers(Instant::now()).await? {
        (io.on_ready)(relay);
    }

    loop {
        let now = Instant::now();

        // Strict priority flush: P0 (inputs/nacks/plis) -> P1 (VideoAck) -> P2 (Stream).
        if transport.is_ready() {
            while let Some(frame) = p0_queue.pop_front() {
                transport.send_active(&frame).await?;
            }
            if now >= next_video_ack {
                next_video_ack = now + VIDEO_ACK_INTERVAL;
                if let Some(stats) = assembler.take_ack_stats(now) {
                    let ack = Frame::VideoAck {
                        highest_seq: stats.highest_seq,
                        total_lost: stats.total_lost,
                        rtt_us: transport.rtt_us(),
                        recv_rate_kbps: stats.recv_rate_kbps,
                    };
                    transport.send_active(&ack).await?;
                }
            }
            if p0_queue.is_empty() {
                let frames = stream_engine.poll_send(now, 8);
                for frame in frames {
                    transport.send_active(&frame).await?;
                }
            }
        }

        let mut next_wake = transport.next_deadline();
        if transport.is_ready() {
            next_wake = next_wake.min(next_video_ack);
            if let Some(d) = assembler.deadline() {
                next_wake = next_wake.min(d);
            }
            if let Some(d) = inputs.next_deadline() {
                next_wake = next_wake.min(d);
            }
            if let Some(d) = stream_engine.next_deadline(now) {
                next_wake = next_wake.min(d);
            }
        }

        tokio::select! {
            biased;

            // 1) Network receive (UDP + optional TCP relay).
            res = transport.udp.recv_from(&mut udp_buf) => {
                let (n, src) = res?;
                let at = Instant::now();
                match transport.handle_udp(&udp_buf[..n], src, at).await? {
                    TransportEvent::Ready { relay } => {
                        (io.on_ready)(relay);
                        if let Some(rtt) = transport.rtt_ms() {
                            (io.on_rtt)(rtt);
                        }
                    }
                    TransportEvent::Frame(frame) => {
                        handle_viewer_frame(
                            frame,
                            at,
                            &transport,
                            &mut assembler,
                            &mut inputs,
                            &mut stream_engine,
                            &mut p0_queue,
                            &mut io,
                        );
                    }
                    TransportEvent::None => {
                        if let Some(rtt) = transport.rtt_ms() {
                            (io.on_rtt)(rtt);
                        }
                    }
                }
            }

            tcp_msg = recv_tcp_opt(&mut transport.tcp_relay), if transport.tcp_relay.is_some() => {
                let at = Instant::now();
                match tcp_msg {
                    Some(raw) => {
                        match transport.handle_relay_bytes(&raw, true, at).await? {
                            TransportEvent::Ready { relay } => {
                                (io.on_ready)(relay);
                                if let Some(rtt) = transport.rtt_ms() {
                                    (io.on_rtt)(rtt);
                                }
                            }
                            TransportEvent::Frame(frame) => {
                                handle_viewer_frame(
                                    frame,
                                    at,
                                    &transport,
                                    &mut assembler,
                                    &mut inputs,
                                    &mut stream_engine,
                                    &mut p0_queue,
                                    &mut io,
                                );
                            }
                            TransportEvent::None => {
                                if let Some(rtt) = transport.rtt_ms() {
                                    (io.on_rtt)(rtt);
                                }
                            }
                        }
                    }
                    None => {
                        transport.tcp_relay = None;
                        if transport.path.relay_mode().via_tcp() {
                            transport.path.set_relay_mode(RelayMode::None, at);
                            if matches!(transport.path.active(), ActivePath::Relay { .. }) {
                                bail!("中继连接已断开");
                            }
                        }
                    }
                }
            }

            tcp_connected = wait_tcp_opt(&mut transport.tcp_connecting), if transport.tcp_connecting.is_some() => {
                let at = Instant::now();
                match tcp_connected {
                    Ok(handle) => {
                        transport.tcp_relay = Some(handle);
                        transport.udp_reg_retries.clear();
                        transport.path.set_relay_mode(RelayMode::Tcp, at);
                    }
                    Err(_) => {
                        if !transport.path.relay_mode().is_ready() && !transport.path.is_ready() {
                            transport.tcp_fallback_at = Some(at + Duration::from_secs(1));
                        }
                    }
                }
            }

            // 2) Priority 0: local user inputs & decoder loss PLI.
            ev = io.input_rx.recv(), if transport.is_ready() => {
                let Some(ev) = ev else {
                    stream_engine.close();
                    return Ok(());
                };
                let at = Instant::now();
                inputs.push(ev, at);
                p0_queue.extend(inputs.poll(at, transport.now_us(at)).into_iter().map(Frame::Input));
            }

            lost = io.decode_loss_rx.recv(), if transport.is_ready() && loss_open => {
                match lost {
                    Some(()) => {
                        let at = Instant::now();
                        if assembler.request_keyframe(at) {
                            p0_queue.push_back(Frame::VideoPli {
                                last_good_frame_id: assembler.last_good_frame_id(),
                            });
                        }
                    }
                    None => loss_open = false,
                }
            }

            // 3) Signaling monitor (NativeCandidate & disconnect teardown).
            sig = transport.signal.recv() => {
                if !transport.handle_signal(sig, Instant::now())? {
                    stream_engine.close();
                    return Ok(());
                }
            }

            // 4) Priority 2: File/clipboard outbound messages & window drain wake.
            pkt = stream_engine.app_outbound_mut().recv(), if transport.is_ready() && app_stream_open => {
                match pkt {
                    Some(pkt) => stream_engine.accept_app_packet(pkt),
                    None => app_stream_open = false,
                }
            }

            _ = win_notify.notified(), if transport.is_ready() => {
                stream_engine.on_app_drained();
            }

            // 5) Unified timer tick.
            _ = tokio::time::sleep_until(tokio::time::Instant::from_std(next_wake)) => {
                let at = Instant::now();
                if let Some(relay) = transport.poll_timers(at).await? {
                    (io.on_ready)(relay);
                }
                if transport.is_ready() {
                    let retries = inputs.poll(at, transport.now_us(at));
                    for retry in retries {
                        p0_queue.push_back(Frame::Input(retry));
                    }
                    let step = assembler.on_timeout(at);
                    apply_assembler_step(step, at, &mut assembler, &mut p0_queue, &mut io);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_viewer_frame(
    frame: Frame,
    now: Instant,
    transport: &TransportIo,
    assembler: &mut NativeVideoAssembler,
    inputs: &mut NativeInputSender,
    stream_engine: &mut StreamEngine,
    p0_queue: &mut VecDeque<Frame>,
    io: &mut ViewerSessionIo,
) {
    match frame {
        Frame::VideoFrag(frag) => {
            let step = assembler.push_frag(frag, now);
            apply_assembler_step(step, now, assembler, p0_queue, io);
        }
        Frame::VideoFec(fec) => {
            let step = assembler.push_fec(fec, now);
            apply_assembler_step(step, now, assembler, p0_queue, io);
        }
        Frame::InputAck {
            ack_order,
            echo_ts_us,
        } => {
            if let Some(rtt_ms) = inputs.on_ack(ack_order, echo_ts_us, transport.now_us(now)) {
                (io.on_rtt)(rtt_ms);
            }
        }
        Frame::StreamData(data) => {
            stream_engine.on_data(data, now);
        }
        Frame::StreamAck(ack) => {
            stream_engine.on_ack(ack, now);
        }
        _ => {}
    }
}

fn apply_assembler_step(
    step: video::AssemblerStep,
    now: Instant,
    assembler: &mut NativeVideoAssembler,
    p0_queue: &mut VecDeque<Frame>,
    io: &mut ViewerSessionIo,
) {
    if step.wire_bytes > 0 {
        io.wire_bytes.fetch_add(step.wire_bytes, Ordering::Relaxed);
    }
    if !step.nack.is_empty() {
        p0_queue.push_back(Frame::VideoNack(step.nack));
    }
    let mut need_pli = step.send_pli;
    for unit in step.frames {
        if io.frame_tx.try_send((unit, now)).is_err() {
            need_pli |= assembler.request_keyframe(now);
        }
    }
    if need_pli {
        p0_queue.push_back(Frame::VideoPli {
            last_good_frame_id: assembler.last_good_frame_id(),
        });
    }
}

pub(crate) struct HostNativeHooks {
    pub ready_tx: Option<oneshot::Sender<()>>,
    pub encoded_rx: mpsc::Receiver<EncodedFrame>,
    pub input_tx: mpsc::Sender<Input>,
    pub force_keyframe: Arc<AtomicBool>,
    pub target_bitrate: Arc<AtomicU32>,
    pub max_bitrate: u32,
}

pub(crate) async fn run_host(
    signal: Signal,
    start: StartNative,
    mut stream_engine: StreamEngine,
    mut hooks: HostNativeHooks,
) -> Result<()> {
    let mut transport = TransportIo::establish(Role::Host, signal, start).await?;
    let mut video_sender = VideoSender::default();
    let mut input_rx = NativeInputReceiver::default();
    let mut rate = Rate::new(hooks.max_bitrate);
    let mut pacer = SendPacer::default();
    let win_notify = stream_engine.window_notifier();
    let mut udp_buf = [0u8; 2048];

    let mut p0_queue: VecDeque<Frame> = VecDeque::new();
    let mut retx_queue: VecDeque<VideoFrag> = VecDeque::new();
    let mut fresh_video: VecDeque<Frame> = VecDeque::new();
    let mut burst_clock: Option<BurstClock> = None;
    let mut burst_sent = 0usize;
    let mut app_stream_open = true;

    if let Some(_relay) = transport.poll_timers(Instant::now()).await?
        && let Some(tx) = hooks.ready_tx.take()
    {
        let _ = tx.send(());
    }

    loop {
        let now = Instant::now();
        while let Ok(slot) = hooks.input_tx.try_reserve()
            && let Some(event) = input_rx.pop(now)
        {
            slot.send(event);
        }

        if transport.is_ready() {
            // Priority 0: InputAck and control frames immediately, zero pacing.
            while let Some(frame) = p0_queue.pop_front() {
                transport.send_active(&frame).await?;
            }

            // Priority 1a: NACK retransmissions immediately before fresh video.
            let mut retx_count = 0usize;
            while retx_count < RETX_BATCH_LIMIT
                && let Some(frag) = retx_queue.pop_front()
            {
                transport.send_active(&Frame::VideoFrag(frag)).await?;
                retx_count += 1;
            }

            // Priority 1b: Fresh video fragments + XOR FEC paced in 32-packet bursts.
            if !fresh_video.is_empty() {
                let wait_until = burst_clock.as_ref().and_then(|c| c.wait_until(now));
                if wait_until.is_none() {
                    if let Some(clock) = &mut burst_clock
                        && burst_sent == 0
                    {
                        clock.mark_batch_started(now);
                    }
                    while burst_sent < BURST_PACKETS
                        && let Some(frame) = fresh_video.pop_front()
                    {
                        transport.send_active(&frame).await?;
                        burst_sent += 1;
                    }
                    if fresh_video.is_empty() {
                        burst_clock = None;
                        burst_sent = 0;
                    } else if burst_sent >= BURST_PACKETS {
                        burst_sent = 0;
                        if let Some(clock) = &mut burst_clock {
                            clock.mark_batch_started(Instant::now());
                        }
                    }
                }
            }

            // Priority 2: Reliable stream ONLY when P0 and P1 queues are clear.
            if p0_queue.is_empty() && retx_queue.is_empty() && fresh_video.is_empty() {
                let frames = stream_engine.poll_send(now, 8);
                for frame in frames {
                    transport.send_active(&frame).await?;
                }
            }
        }

        let mut next_wake = transport.next_deadline();
        if transport.is_ready() {
            if let Some(d) = input_rx.next_deadline() {
                next_wake = next_wake.min(d);
            }
            if !fresh_video.is_empty()
                && let Some(until) = burst_clock.as_ref().and_then(|c| c.wait_until(now))
            {
                next_wake = next_wake.min(until);
            }
            if fresh_video.is_empty()
                && retx_queue.is_empty()
                && let Some(d) = stream_engine.next_deadline(now)
            {
                next_wake = next_wake.min(d);
            }
        }

        tokio::select! {
            biased;

            // 1) Network receive (UDP + optional TCP relay).
            res = transport.udp.recv_from(&mut udp_buf) => {
                let (n, src) = res?;
                let at = Instant::now();
                match transport.handle_udp(&udp_buf[..n], src, at).await? {
                    TransportEvent::Ready { .. } => {
                        if let Some(tx) = hooks.ready_tx.take() {
                            let _ = tx.send(());
                        }
                    }
                    TransportEvent::Frame(frame) => {
                        handle_host_frame(
                            frame,
                            at,
                            &video_sender,
                            &mut input_rx,
                            &mut rate,
                            &mut pacer,
                            &mut stream_engine,
                            &mut p0_queue,
                            &mut retx_queue,
                            &hooks,
                        );
                    }
                    TransportEvent::None => {}
                }
            }

            tcp_msg = recv_tcp_opt(&mut transport.tcp_relay), if transport.tcp_relay.is_some() => {
                let at = Instant::now();
                match tcp_msg {
                    Some(raw) => {
                        match transport.handle_relay_bytes(&raw, true, at).await? {
                            TransportEvent::Ready { .. } => {
                                if let Some(tx) = hooks.ready_tx.take() {
                                    let _ = tx.send(());
                                }
                            }
                            TransportEvent::Frame(frame) => {
                                handle_host_frame(
                                    frame,
                                    at,
                                    &video_sender,
                                    &mut input_rx,
                                    &mut rate,
                                    &mut pacer,
                                    &mut stream_engine,
                                    &mut p0_queue,
                                    &mut retx_queue,
                                    &hooks,
                                );
                            }
                            TransportEvent::None => {}
                        }
                    }
                    None => {
                        transport.tcp_relay = None;
                        if transport.path.relay_mode().via_tcp() {
                            transport.path.set_relay_mode(RelayMode::None, at);
                            if matches!(transport.path.active(), ActivePath::Relay { .. }) {
                                bail!("中继连接已断开");
                            }
                        }
                    }
                }
            }

            tcp_connected = wait_tcp_opt(&mut transport.tcp_connecting), if transport.tcp_connecting.is_some() => {
                let at = Instant::now();
                match tcp_connected {
                    Ok(handle) => {
                        transport.tcp_relay = Some(handle);
                        transport.udp_reg_retries.clear();
                        transport.path.set_relay_mode(RelayMode::Tcp, at);
                    }
                    Err(_) => {
                        if !transport.path.relay_mode().is_ready() && !transport.path.is_ready() {
                            transport.tcp_fallback_at = Some(at + Duration::from_secs(1));
                        }
                    }
                }
            }

            // 2) Signaling monitor (NativeCandidate & disconnect teardown).
            sig = transport.signal.recv() => {
                if !transport.handle_signal(sig, Instant::now())? {
                    stream_engine.close();
                    return Ok(());
                }
            }

            // 3) Encoded video frame ready when previous frame finished sending.
            encoded = hooks.encoded_rx.recv(), if transport.is_ready() && fresh_video.is_empty() => {
                let Some(sample) = encoded else {
                    stream_engine.close();
                    return Ok(());
                };
                let at = Instant::now();
                let fec_active = pacer.repair_active(at);
                let (frags, fecs) = video_sender.packetize(sample.data, transport.now_us(at), fec_active);
                let total_pkts = frags.len() + fecs.len();
                if total_pkts > 0 {
                    // Interleave each FEC block immediately after its 16-frag group.
                    let mut fec_iter = fecs.into_iter();
                    for chunk in frags.chunks(usize::from(wire::MAX_FEC_GROUP)) {
                        for frag in chunk {
                            fresh_video.push_back(Frame::VideoFrag(frag.clone()));
                        }
                        if let Some(fec) = fec_iter.next() {
                            fresh_video.push_back(Frame::VideoFec(fec));
                        }
                    }
                    burst_clock = Some(SendPacer::plan_bursts(at, total_pkts, true, None));
                    burst_sent = 0;
                }
            }

            // 4) Priority 2: File/clipboard outbound messages & window drain wake.
            pkt = stream_engine.app_outbound_mut().recv(), if transport.is_ready() && app_stream_open => {
                match pkt {
                    Some(pkt) => stream_engine.accept_app_packet(pkt),
                    None => app_stream_open = false,
                }
            }

            _ = win_notify.notified(), if transport.is_ready() => {
                stream_engine.on_app_drained();
            }

            // Events that found the queue full move on as soon as it has room.
            Ok(_) = hooks.input_tx.reserve(), if hooks.input_tx.capacity() == 0 => {}

            // 5) Unified timer tick.
            _ = tokio::time::sleep_until(tokio::time::Instant::from_std(next_wake)) => {
                let at = Instant::now();
                if let Some(_relay) = transport.poll_timers(at).await?
                    && let Some(tx) = hooks.ready_tx.take()
                {
                    let _ = tx.send(());
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_host_frame(
    frame: Frame,
    now: Instant,
    video_sender: &VideoSender,
    input_rx: &mut NativeInputReceiver,
    rate: &mut Rate,
    pacer: &mut SendPacer,
    stream_engine: &mut StreamEngine,
    p0_queue: &mut VecDeque<Frame>,
    retx_queue: &mut VecDeque<VideoFrag>,
    hooks: &HostNativeHooks,
) {
    match frame {
        Frame::Input(ev) => {
            if let Some((ack_order, echo_ts_us)) = input_rx.on_frame(ev) {
                p0_queue.push_back(Frame::InputAck {
                    ack_order,
                    echo_ts_us,
                });
            }
        }
        Frame::VideoNack(seqs) => {
            pacer.on_nack(now);
            for frag in video_sender.retransmit(&seqs) {
                if retx_queue.len() < 128 {
                    retx_queue.push_back(frag);
                }
            }
        }
        Frame::VideoPli { .. } => {
            hooks.force_keyframe.store(true, Ordering::Relaxed);
        }
        Frame::VideoAck {
            highest_seq,
            total_lost,
            rtt_us,
            ..
        } => {
            let rtt_ms = (rtt_us > 0).then_some(rtt_us / 1000);
            let target = rate.feedback_stats(highest_seq, total_lost, rtt_ms);
            hooks.target_bitrate.store(target, Ordering::Relaxed);
        }
        Frame::StreamData(data) => {
            stream_engine.on_data(data, now);
        }
        Frame::StreamAck(ack) => {
            stream_engine.on_ack(ack, now);
        }
        _ => {}
    }
}

pub(crate) fn stream_pair() -> (NativeStream, StreamEngine) {
    stream::pair(Instant::now())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transfer::{Clipboard, Transfer, TransferEvent, wire::Wire};
    use raydesk_server::relay::{NativeTicket, RelayHub};
    use std::sync::Mutex;
    use tokio_util::task::AbortOnDropHandle;

    const WAIT: Duration = Duration::from_secs(5);

    struct HostEnd {
        ready: oneshot::Receiver<()>,
        encoded: mpsc::Sender<EncodedFrame>,
        inputs: mpsc::Receiver<Input>,
        stream: NativeStream,
        _task: AbortOnDropHandle<Result<()>>,
    }

    fn start_host(signal: Signal, start: StartNative, queue: usize) -> HostEnd {
        let (stream, engine) = stream_pair();
        let (ready_tx, ready) = oneshot::channel();
        let (encoded, encoded_rx) = mpsc::channel(4);
        let (input_tx, inputs) = mpsc::channel(queue);
        let hooks = HostNativeHooks {
            ready_tx: Some(ready_tx),
            encoded_rx,
            input_tx,
            force_keyframe: Arc::new(AtomicBool::new(false)),
            target_bitrate: Arc::new(AtomicU32::new(4_000_000)),
            max_bitrate: 15_000_000,
        };
        HostEnd {
            ready,
            encoded,
            inputs,
            stream,
            _task: AbortOnDropHandle::new(tokio::spawn(run_host(signal, start, engine, hooks))),
        }
    }

    struct ViewerEnd {
        ready: mpsc::UnboundedReceiver<bool>,
        input: mpsc::Sender<Input>,
        frames: mpsc::Receiver<(Vec<u8>, Instant)>,
        wire_bytes: Arc<AtomicU64>,
        rtt: Arc<Mutex<Option<f32>>>,
        stream: NativeStream,
        _loss: mpsc::Sender<()>,
        _task: AbortOnDropHandle<Result<()>>,
    }

    fn start_viewer(signal: Signal, start: StartNative) -> ViewerEnd {
        let (stream, engine) = stream_pair();
        let (input, input_rx) = mpsc::channel(64);
        let (frame_tx, frames) = mpsc::channel(8);
        let (loss, decode_loss_rx) = mpsc::channel(2);
        let (ready_tx, ready) = mpsc::unbounded_channel();
        let wire_bytes = Arc::new(AtomicU64::new(0));
        let rtt = Arc::new(Mutex::new(None));
        let last_rtt = rtt.clone();
        let io = ViewerSessionIo {
            input_rx,
            frame_tx,
            decode_loss_rx,
            wire_bytes: wire_bytes.clone(),
            on_ready: Box::new(move |relay| {
                let _ = ready_tx.send(relay);
            }),
            on_rtt: Box::new(move |ms| *last_rtt.lock().unwrap() = Some(ms)),
        };
        ViewerEnd {
            ready,
            input,
            frames,
            wire_bytes,
            rtt,
            stream,
            _loss: loss,
            _task: AbortOnDropHandle::new(tokio::spawn(run_viewer(signal, start, engine, io))),
        }
    }

    fn start_hub() -> RelayHub {
        let clock = Arc::new(raydesk_server::SystemClock);
        RelayHub::start("127.0.0.1:0".parse().unwrap(), Some("127.0.0.1"), clock).unwrap()
    }

    fn direct_start() -> StartNative {
        StartNative {
            session_id: [0x55; 16],
            relay_addr: None,
            relay_token: None,
            relay: false,
            signaling_is_loopback: true,
        }
    }

    fn relay_start(ticket: &NativeTicket, token: [u8; 32], relay_addr: String) -> StartNative {
        StartNative {
            session_id: ticket.session_id,
            relay_addr: Some(relay_addr),
            relay_token: Some(token),
            relay: true,
            signaling_is_loopback: true,
        }
    }

    async fn connected(host: &mut HostEnd, viewer: &mut ViewerEnd) -> bool {
        let relay = timeout(WAIT, viewer.ready.recv()).await.unwrap().unwrap();
        timeout(WAIT, &mut host.ready).await.unwrap().unwrap();
        relay
    }

    fn key(code: &str) -> Input {
        Input::Key {
            code: code.into(),
            down: true,
        }
    }

    fn is_key(input: &Input, expected: &str) -> bool {
        matches!(input, Input::Key { code, down: true } if code == expected)
    }

    async fn show(host: &HostEnd, viewer: &mut ViewerEnd, idr: Vec<u8>) {
        host.encoded
            .send(EncodedFrame {
                data: Bytes::from(idr.clone()),
                duration: Duration::from_millis(16),
            })
            .await
            .unwrap();
        let (shown, _) = timeout(WAIT, viewer.frames.recv()).await.unwrap().unwrap();
        assert_eq!(shown, idr);
    }

    async fn stream_and_upload(mut host: HostEnd, mut viewer: ViewerEnd) {
        // A frame of several fragments arrives bit-exact.
        let mut idr = vec![0, 0, 0, 1, 0x65];
        idr.extend((0..15_000).map(|i| (i % 251) as u8));
        show(&host, &mut viewer, idr).await;
        assert!(viewer.wire_bytes.load(Ordering::Relaxed) >= 15_000);

        let dir = tempfile::tempdir().unwrap();
        let body: Vec<u8> = (0..(1024 * 1024)).map(|i| ((i * 13) % 251) as u8).collect();
        let source = dir.path().join("bulk.bin");
        std::fs::write(&source, &body).unwrap();
        let inbox = dir.path().join("host");
        let _serving = AbortOnDropHandle::new(tokio::spawn(
            Wire::from_channel(host.stream).serve(inbox.clone(), Clipboard::memory(), |_| {}),
        ));
        let (commands, command_rx) = mpsc::channel(4);
        let (event_tx, mut events) = mpsc::unbounded_channel();
        let _client = AbortOnDropHandle::new(tokio::spawn(
            Wire::from_channel(viewer.stream)
                .client(dir.path().join("viewer"), command_rx, move |ev| {
                    event_tx.send(ev).is_ok()
                }),
        ));

        // A key pressed during the upload does not wait for it.
        commands.send(Transfer::Upload(source)).await.unwrap();
        let pressed = Instant::now();
        viewer.input.send(key("KeyZ")).await.unwrap();
        let input = timeout(WAIT, host.inputs.recv()).await.unwrap().unwrap();
        assert!(is_key(&input, "KeyZ"));
        let waited = pressed.elapsed();
        assert!(
            waited < Duration::from_millis(250),
            "input stalled behind upload: {waited:?}"
        );

        loop {
            match timeout(WAIT * 2, events.recv()).await.unwrap().unwrap() {
                TransferEvent::Complete(_) => break,
                TransferEvent::Progress { .. } => {}
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(std::fs::read(inbox.join("bulk.bin")).unwrap(), body);
        assert!(viewer.rtt.lock().unwrap().is_some());
    }

    #[tokio::test]
    async fn a_direct_session_carries_video_input_and_files() {
        let (host_signal, viewer_signal) = Signal::memory_pair();
        let mut host = start_host(host_signal, direct_start(), 64);
        let mut viewer = start_viewer(viewer_signal, direct_start());
        assert!(!connected(&mut host, &mut viewer).await);
        stream_and_upload(host, viewer).await;
    }

    #[tokio::test]
    async fn a_relayed_session_carries_video_input_and_files() {
        let hub = start_hub();
        let ticket = hub.open_native_session();
        let start = |token| relay_start(&ticket, token, hub.public_addr());
        let (host_signal, viewer_signal) = Signal::memory_pair();
        let mut host = start_host(host_signal, start(ticket.host_token), 64);
        let mut viewer = start_viewer(viewer_signal, start(ticket.viewer_token));
        assert!(connected(&mut host, &mut viewer).await);
        stream_and_upload(host, viewer).await;
    }

    #[tokio::test]
    async fn a_viewer_without_udp_reaches_a_udp_host_through_the_tcp_relay() {
        let hub = start_hub();
        let relay = hub.local_addr();
        let ticket = hub.open_native_session();

        // The proxy forwards TCP, its UDP port swallows every datagram.
        let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy.local_addr().unwrap();
        let _blackhole = UdpSocket::bind(proxy_addr).await.unwrap();
        let _proxying = AbortOnDropHandle::new(tokio::spawn(async move {
            while let Ok((mut client, _)) = proxy.accept().await {
                if let Ok(mut upstream) = tokio::net::TcpStream::connect(relay).await {
                    tokio::spawn(async move {
                        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
                    });
                }
            }
        }));

        let (host_signal, viewer_signal) = Signal::memory_pair();
        let host_start = relay_start(&ticket, ticket.host_token, relay.to_string());
        let viewer_start = relay_start(&ticket, ticket.viewer_token, proxy_addr.to_string());
        let mut host = start_host(host_signal, host_start, 16);
        let mut viewer = start_viewer(viewer_signal, viewer_start);
        assert!(connected(&mut host, &mut viewer).await);

        show(&host, &mut viewer, vec![0, 0, 0, 1, 0x65, 1, 2, 3, 4, 5]).await;
        viewer.input.send(key("KeyT")).await.unwrap();
        let input = timeout(WAIT, host.inputs.recv()).await.unwrap().unwrap();
        assert!(is_key(&input, "KeyT"));
    }

    #[tokio::test]
    async fn inputs_wait_in_order_while_the_host_queue_is_full() {
        let (host_signal, viewer_signal) = Signal::memory_pair();
        let mut host = start_host(host_signal, direct_start(), 1);
        let mut viewer = start_viewer(viewer_signal, direct_start());
        connected(&mut host, &mut viewer).await;

        let codes = ["KeyA", "KeyB", "KeyC", "KeyD", "KeyE"];
        for code in codes {
            viewer.input.send(key(code)).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        for code in codes {
            let input = timeout(WAIT, host.inputs.recv()).await.unwrap().unwrap();
            assert!(is_key(&input, code), "expected {code}, got {input:?}");
        }
    }
}
