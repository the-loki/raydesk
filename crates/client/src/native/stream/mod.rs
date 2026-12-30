use super::wire::{
    Frame, MAX_SACKS, MAX_STREAM_MSG_LEN, MAX_STREAM_PAYLOAD, STREAM_FLAG_FIN, STREAM_FLAG_TEXT,
    StreamAck, StreamData,
};
use crate::transfer::{
    CHUNK,
    wire::{WireChannel, WirePacket},
};
use anyhow::{Result, ensure};
use async_trait::async_trait;
use bytes::Bytes;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Notify, mpsc};
use tokio::time::timeout;

pub(crate) const RECV_WINDOW_BYTES: u32 = 64 * 1024;
/// The application keeps the peer's whole window busy.
const SEND_LIMIT: usize = RECV_WINDOW_BYTES as usize;
const CHANNEL_TIMEOUT: Duration = Duration::from_secs(40);
const INITIAL_RATE_BPS: u64 = 48_000_000 / 8;
const MAX_RATE_BPS: u64 = 120_000_000 / 8;
const MIN_RATE_BPS: u64 = 2_000_000 / 8;
const TOKEN_BURST_BYTES: f64 = (MAX_STREAM_PAYLOAD * 8) as f64;
const MIN_RTO: Duration = Duration::from_millis(25);
const MAX_RTO: Duration = Duration::from_secs(2);
/// Used until the first round-trip sample, so it must outlast any usual WAN round trip.
const DEFAULT_RTO: Duration = Duration::from_millis(400);
const ACK_DELAY: Duration = Duration::from_millis(8);
const WINDOW_PROBE: Duration = Duration::from_millis(100);
const MAX_OUT_OF_ORDER_MSGS: u32 = 16;

struct StreamShared {
    open: AtomicBool,
    buffered: AtomicUsize,
    low: Notify,
    unread_bytes: AtomicUsize,
    window_notify: Notify,
}

impl StreamShared {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            open: AtomicBool::new(true),
            buffered: AtomicUsize::new(0),
            low: Notify::new(),
            unread_bytes: AtomicUsize::new(0),
            window_notify: Notify::new(),
        })
    }

    fn close(&self) {
        self.open.store(false, Ordering::Release);
        self.low.notify_waiters();
        self.window_notify.notify_waiters();
    }
}

pub(crate) struct NativeStream {
    shared: Arc<StreamShared>,
    tx: mpsc::UnboundedSender<WirePacket>,
    rx: mpsc::Receiver<WirePacket>,
}

impl NativeStream {
    fn enqueue(&self, is_string: bool, data: Bytes) -> Result<()> {
        ensure!(self.shared.open.load(Ordering::Acquire), "文件通道已断开");
        ensure!(data.len() <= MAX_STREAM_MSG_LEN as usize, "文件分片过大");
        let len = data.len();
        self.shared.buffered.fetch_add(len, Ordering::AcqRel);
        if self.tx.send(WirePacket { is_string, data }).is_err() {
            self.shared.buffered.fetch_sub(len, Ordering::AcqRel);
            anyhow::bail!("文件通道已断开");
        }
        Ok(())
    }
}

impl Drop for NativeStream {
    fn drop(&mut self) {
        self.shared.window_notify.notify_waiters();
    }
}

#[async_trait]
impl WireChannel for NativeStream {
    fn is_open(&self) -> bool {
        self.shared.open.load(Ordering::Acquire)
    }

    fn send_limit(&self) -> usize {
        SEND_LIMIT
    }

    async fn arm_backpressure(&mut self) {}

    async fn buffered_amount(&mut self) -> usize {
        self.shared.buffered.load(Ordering::Acquire)
    }

    async fn wait_buffered_low(&mut self) -> Result<()> {
        loop {
            let notified = self.shared.low.notified();
            if !self.is_open() {
                anyhow::bail!("文件通道已断开");
            }
            if self.shared.buffered.load(Ordering::Acquire) <= SEND_LIMIT - CHUNK {
                return Ok(());
            }
            timeout(CHANNEL_TIMEOUT, notified).await?;
        }
    }

    async fn send_text(&mut self, text: String) -> Result<()> {
        self.enqueue(true, Bytes::from(text))
    }

    async fn send_binary(&mut self, data: Bytes) -> Result<()> {
        self.enqueue(false, data)
    }

    async fn recv(&mut self) -> Option<WirePacket> {
        let pkt = self.rx.recv().await?;
        let charge = packet_charge(pkt.data.len());
        self.shared.unread_bytes.fetch_sub(charge, Ordering::AcqRel);
        self.shared.window_notify.notify_one();
        Some(pkt)
    }
}

fn packet_charge(len: usize) -> usize {
    len.max(1024)
}

struct ChunkState {
    offset: u32,
    len: u16,
    fin: bool,
    acked: bool,
    sent_at: Option<Instant>,
    expires_at: Option<Instant>,
    retransmits: u32,
    later_sacks: u8,
}

impl ChunkState {
    /// Pacing tokens one transmission uses.
    fn cost(&self) -> f64 {
        f64::from(self.len.max(64))
    }
}

enum Transmission {
    Chunk(usize, usize),
    WindowProbe,
}

struct OutboundMsg {
    msg_seq: u32,
    is_text: bool,
    data: Bytes,
    chunks: Vec<ChunkState>,
}

impl OutboundMsg {
    fn new(msg_seq: u32, pkt: WirePacket) -> Self {
        let mut chunks = Vec::new();
        if pkt.data.is_empty() {
            chunks.push(ChunkState {
                offset: 0,
                len: 0,
                fin: true,
                acked: false,
                sent_at: None,
                expires_at: None,
                retransmits: 0,
                later_sacks: 0,
            });
        } else {
            let total = pkt.data.len();
            let mut off = 0usize;
            while off < total {
                let len = (total - off).min(MAX_STREAM_PAYLOAD);
                let fin = off + len == total;
                chunks.push(ChunkState {
                    offset: off as u32,
                    len: len as u16,
                    fin,
                    acked: false,
                    sent_at: None,
                    expires_at: None,
                    retransmits: 0,
                    later_sacks: 0,
                });
                off += len;
            }
        }
        Self {
            msg_seq,
            is_text: pkt.is_string,
            data: pkt.data,
            chunks,
        }
    }

    fn all_acked(&self) -> bool {
        self.chunks.iter().all(|c| c.acked)
    }
}

struct RecvMsg {
    is_text: bool,
    msg_len: u32,
    next_offset: u32,
    empty_received: bool,
    buf: Vec<u8>,
    ooo: BTreeMap<u32, u32>,
}

impl RecvMsg {
    fn new(is_text: bool, msg_len: u32) -> Self {
        Self {
            is_text,
            msg_len,
            next_offset: 0,
            empty_received: false,
            buf: vec![0u8; msg_len as usize],
            ooo: BTreeMap::new(),
        }
    }

    fn insert(&mut self, offset: u32, payload: &[u8]) -> bool {
        if self.msg_len == 0 {
            self.empty_received = true;
            return false;
        }
        let end = offset + payload.len() as u32;
        if end <= self.next_offset {
            return false;
        }
        self.buf[offset as usize..end as usize].copy_from_slice(payload);
        let out_of_order = offset > self.next_offset;
        if offset <= self.next_offset {
            self.next_offset = self.next_offset.max(end);
            while let Some((&s, &e)) = self.ooo.first_key_value() {
                if s <= self.next_offset {
                    self.ooo.remove(&s);
                    self.next_offset = self.next_offset.max(e);
                } else {
                    break;
                }
            }
        } else {
            let mut merged_start = offset;
            let mut merged_end = end;
            let overlapping: Vec<(u32, u32)> = self
                .ooo
                .iter()
                .filter(|&(&s, &e)| e >= merged_start && s <= merged_end)
                .map(|(&s, &e)| (s, e))
                .collect();
            for (s, e) in overlapping {
                self.ooo.remove(&s);
                merged_start = merged_start.min(s);
                merged_end = merged_end.max(e);
            }
            self.ooo.insert(merged_start, merged_end);
        }
        out_of_order
    }

    fn is_complete(&self) -> bool {
        if self.msg_len == 0 {
            self.empty_received
        } else {
            self.next_offset == self.msg_len
        }
    }

    fn buffered_bytes(&self) -> usize {
        self.msg_len as usize
    }

    fn sacks(&self) -> Vec<(u32, u16)> {
        self.ooo
            .iter()
            .take(MAX_SACKS)
            .map(|(&s, &e)| (s, (e - s).min(u32::from(u16::MAX)) as u16))
            .collect()
    }
}

pub(crate) struct StreamEngine {
    shared: Arc<StreamShared>,
    app_rx: mpsc::UnboundedReceiver<WirePacket>,
    app_tx: mpsc::Sender<WirePacket>,
    ready_to_deliver: VecDeque<WirePacket>,
    next_send_seq: u32,
    send_queue: VecDeque<OutboundMsg>,
    peer_window: u32,
    srtt: Option<Duration>,
    /// Doubles on a timeout and keeps that value until a chunk is acked without a retransmission.
    rto: Duration,
    last_backoff: Instant,
    /// No chunk times out before this: every ack with news restarts the timer.
    earliest_expiry: Instant,
    rate_bps: u64,
    last_cut: Instant,
    last_growth: Instant,
    tokens: f64,
    last_refill: Instant,
    next_probe: Instant,
    cum_msg_seq: u32,
    recv_msgs: BTreeMap<u32, RecvMsg>,
    ack_immediate: bool,
    ack_deadline: Option<Instant>,
    chunks_since_ack: u8,
    last_advertised_window: u32,
}

impl Drop for StreamEngine {
    fn drop(&mut self) {
        self.shared.close();
    }
}

pub(crate) fn pair(now: Instant) -> (NativeStream, StreamEngine) {
    let shared = StreamShared::new();
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    let (in_tx, in_rx) = mpsc::channel(64);
    let stream = NativeStream {
        shared: shared.clone(),
        tx: out_tx,
        rx: in_rx,
    };
    let engine = StreamEngine {
        shared,
        app_rx: out_rx,
        app_tx: in_tx,
        ready_to_deliver: VecDeque::new(),
        next_send_seq: 1,
        send_queue: VecDeque::new(),
        peer_window: RECV_WINDOW_BYTES,
        srtt: None,
        rto: DEFAULT_RTO,
        last_backoff: now,
        earliest_expiry: now,
        rate_bps: INITIAL_RATE_BPS,
        last_cut: now,
        last_growth: now,
        tokens: TOKEN_BURST_BYTES,
        last_refill: now,
        next_probe: now,
        cum_msg_seq: 1,
        recv_msgs: BTreeMap::new(),
        ack_immediate: false,
        ack_deadline: None,
        chunks_since_ack: 0,
        last_advertised_window: RECV_WINDOW_BYTES,
    };
    (stream, engine)
}

impl StreamEngine {
    pub fn window_notifier(&self) -> Arc<StreamSharedHandle> {
        Arc::new(StreamSharedHandle(self.shared.clone()))
    }

    pub fn close(&self) {
        self.shared.close();
    }

    pub fn app_outbound_mut(&mut self) -> &mut mpsc::UnboundedReceiver<WirePacket> {
        &mut self.app_rx
    }

    pub fn accept_app_packet(&mut self, pkt: WirePacket) {
        let seq = self.next_send_seq;
        self.next_send_seq = self.next_send_seq.wrapping_add(1).max(1);
        self.send_queue.push_back(OutboundMsg::new(seq, pkt));
    }

    pub fn drain_app_outbound(&mut self) {
        while let Ok(pkt) = self.app_rx.try_recv() {
            self.accept_app_packet(pkt);
        }
    }

    pub fn on_app_drained(&mut self) {
        self.flush_ready_to_app();
        let avail = self.available_window();
        if avail > self.last_advertised_window && avail >= CHUNK as u32 {
            self.ack_immediate = true;
        }
    }

    fn available_window(&self) -> u32 {
        let in_reassembly: usize = self.recv_msgs.values().map(RecvMsg::buffered_bytes).sum();
        let unread = self.shared.unread_bytes.load(Ordering::Acquire);
        RECV_WINDOW_BYTES.saturating_sub((in_reassembly + unread) as u32)
    }

    fn flush_ready_to_app(&mut self) {
        while let Some(pkt) = self.ready_to_deliver.front() {
            match self.app_tx.try_send(pkt.clone()) {
                Ok(()) => {
                    self.ready_to_deliver.pop_front();
                }
                Err(mpsc::error::TrySendError::Full(_)) => break,
                Err(mpsc::error::TrySendError::Closed(_)) => {
                    let dropped = self.ready_to_deliver.pop_front().unwrap();
                    self.shared
                        .unread_bytes
                        .fetch_sub(packet_charge(dropped.data.len()), Ordering::AcqRel);
                }
            }
        }
    }

    pub fn on_data(&mut self, data: StreamData, now: Instant) {
        if data.msg_seq < self.cum_msg_seq {
            self.ack_immediate = true;
            return;
        }
        if data.msg_seq >= self.cum_msg_seq.saturating_add(MAX_OUT_OF_ORDER_MSGS) {
            self.ack_immediate = true;
            return;
        }
        if data.msg_len > MAX_STREAM_MSG_LEN || data.payload.len() > MAX_STREAM_PAYLOAD {
            return;
        }
        if data.msg_len == 0 {
            if data.offset != 0 || !data.payload.is_empty() {
                return;
            }
        } else if data.payload.is_empty()
            || data
                .offset
                .checked_add(data.payload.len() as u32)
                .is_none_or(|e| e > data.msg_len)
        {
            return;
        }

        let is_text = (data.flags & STREAM_FLAG_TEXT) != 0;
        let is_new = !self.recv_msgs.contains_key(&data.msg_seq);
        if is_new
            && data.msg_seq != self.cum_msg_seq
            && self.available_window() < data.msg_len.max(1024)
        {
            self.ack_immediate = true;
            return;
        }

        let msg = self
            .recv_msgs
            .entry(data.msg_seq)
            .or_insert_with(|| RecvMsg::new(is_text, data.msg_len));
        if msg.msg_len != data.msg_len || msg.is_text != is_text {
            return;
        }
        let ooo = msg.insert(data.offset, &data.payload);

        let mut completed_any = false;
        while self
            .recv_msgs
            .get(&self.cum_msg_seq)
            .is_some_and(RecvMsg::is_complete)
        {
            let finished = self.recv_msgs.remove(&self.cum_msg_seq).unwrap();
            self.cum_msg_seq = self.cum_msg_seq.wrapping_add(1).max(1);
            let charge = packet_charge(finished.buf.len());
            self.shared.unread_bytes.fetch_add(charge, Ordering::AcqRel);
            self.ready_to_deliver.push_back(WirePacket {
                is_string: finished.is_text,
                data: Bytes::from(finished.buf),
            });
            completed_any = true;
        }
        self.flush_ready_to_app();

        self.chunks_since_ack = self.chunks_since_ack.saturating_add(1);
        if completed_any || ooo || self.chunks_since_ack >= 4 {
            self.ack_immediate = true;
        } else {
            self.ack_deadline.get_or_insert(now + ACK_DELAY);
        }
    }

    pub fn on_ack(&mut self, ack: StreamAck, now: Instant) {
        self.peer_window = ack.window_bytes;
        self.next_probe = now + WINDOW_PROBE;

        let srtt = self.srtt.unwrap_or_default();
        let mut newly_acked_bytes = 0usize;
        // The chunk sent last gives the round trip, unless the ack had to wait for a repair.
        let mut sample: Option<Duration> = None;
        let mut repaired = false;
        for msg in &mut self.send_queue {
            if msg.msg_seq > ack.cum_msg_seq {
                break;
            }
            let whole = msg.msg_seq < ack.cum_msg_seq;
            for chunk in &mut msg.chunks {
                if chunk.acked {
                    continue;
                }
                let chunk_end = chunk.offset + u32::from(chunk.len);
                let covered = whole
                    || !msg.data.is_empty()
                        && (chunk_end <= ack.next_offset
                            || ack.sacks.iter().any(|&(s_off, s_len)| {
                                chunk.offset >= s_off && chunk_end <= s_off + u32::from(s_len)
                            }));
                let age = chunk.sent_at.map(|at| now.saturating_duration_since(at));
                if covered {
                    chunk.acked = true;
                    newly_acked_bytes += usize::from(chunk.len);
                    if chunk.retransmits > 0 {
                        repaired = true;
                    } else if age.is_some() {
                        sample = age;
                    }
                } else if ack.sacks.iter().any(|&(s_off, _)| s_off > chunk.offset)
                    // Acks sent before a retransmission could arrive say nothing about it.
                    && age.is_some_and(|age| chunk.retransmits == 0 || age >= srtt)
                {
                    chunk.later_sacks = chunk.later_sacks.saturating_add(1);
                }
            }
        }
        while self.send_queue.front().is_some_and(OutboundMsg::all_acked) {
            self.send_queue.pop_front();
        }

        if let Some(sample) = sample
            && !repaired
        {
            let srtt = match self.srtt {
                Some(prev) => (prev * 7 + sample) / 8,
                None => sample,
            };
            self.srtt = Some(srtt);
            self.rto = (srtt * 2).clamp(MIN_RTO, MAX_RTO);
        }
        if sample.is_some() || repaired {
            self.earliest_expiry = now + self.rto;
            if now >= self.last_growth + srtt {
                self.rate_bps = (self.rate_bps + self.window_rate() / 16).min(MAX_RATE_BPS);
                self.last_growth = now;
            }
        }

        if newly_acked_bytes > 0 {
            let prev = self
                .shared
                .buffered
                .fetch_sub(newly_acked_bytes, Ordering::AcqRel);
            if prev.saturating_sub(newly_acked_bytes) <= SEND_LIMIT - CHUNK {
                self.shared.low.notify_waiters();
            }
        }
    }

    pub fn next_deadline(&self, now: Instant) -> Option<Instant> {
        let ack = if self.ack_immediate {
            Some(now)
        } else {
            self.ack_deadline
        };
        let send = self.next_send(now).map(|(at, _)| at);
        ack.into_iter().chain(send).min()
    }

    fn ack_due(&self, now: Instant) -> bool {
        self.ack_immediate || self.ack_deadline.is_some_and(|d| now >= d)
    }

    /// What goes out next, and the earliest moment the retransmission timer, the peer's window
    /// and the pacer all allow it.
    fn next_send(&self, now: Instant) -> Option<(Instant, Transmission)> {
        let mut next: Option<(Instant, usize, usize)> = None;
        // Room for messages the peer had not begun to receive when it announced its window.
        let mut reserved = 0;
        'queue: for (m, msg) in self.send_queue.iter().enumerate() {
            let charge = packet_charge(msg.data.len());
            if msg.chunks[0].sent_at.is_none() && reserved + charge > self.peer_window as usize {
                break;
            }
            for (c, chunk) in msg.chunks.iter().enumerate().filter(|(_, c)| !c.acked) {
                let ready = match chunk.expires_at {
                    Some(at) if chunk.later_sacks < 2 => at.max(self.earliest_expiry).max(now),
                    _ => now,
                };
                if next.is_none_or(|(at, ..)| ready < at) {
                    next = Some((ready, m, c));
                }
                if ready == now {
                    break 'queue;
                }
            }
            if !msg.chunks.iter().any(|c| c.acked) {
                reserved += charge;
            }
        }
        match next {
            Some((ready, m, c)) => {
                let missing = self.send_queue[m].chunks[c].cost() - self.tokens_at(now);
                let paced = if missing > 0.0 {
                    let wait = Duration::from_secs_f64(missing / self.rate_bps as f64);
                    now + wait + Duration::from_micros(1)
                } else {
                    now
                };
                Some((ready.max(paced), Transmission::Chunk(m, c)))
            }
            // Everything sent has arrived and the next message does not fit.
            None if !self.send_queue.is_empty() => {
                Some((self.next_probe.max(now), Transmission::WindowProbe))
            }
            None => None,
        }
    }

    /// Bytes per second when the whole window is acknowledged once per round trip.
    fn window_rate(&self) -> u64 {
        let srtt = self.srtt.unwrap_or(self.rto);
        (f64::from(RECV_WINDOW_BYTES) / srtt.as_secs_f64()) as u64
    }

    fn transmit(&mut self, msg: usize, chunk: usize, now: Instant) -> Frame {
        let window_rate = self.window_rate();
        let msg = &mut self.send_queue[msg];
        let chunk = &mut msg.chunks[chunk];
        self.tokens = (self.tokens - chunk.cost()).max(0.0);
        if let Some(sent_at) = chunk.sent_at {
            // Chunks sent before the last cut or backoff belong to the loss it answered.
            if chunk.retransmits == 0 && sent_at >= self.last_cut {
                self.rate_bps = (self.rate_bps.min(window_rate) / 2).max(MIN_RATE_BPS);
                self.last_cut = now;
            }
            if chunk.later_sacks < 2 && sent_at >= self.last_backoff {
                self.rto = (self.rto * 2).min(MAX_RTO);
                self.last_backoff = now;
            }
            chunk.retransmits = chunk.retransmits.saturating_add(1);
        }
        chunk.sent_at = Some(now);
        chunk.expires_at = Some(now + self.rto);
        chunk.later_sacks = 0;
        Self::make_data_frame(msg.msg_seq, msg.is_text, &msg.data, chunk)
    }

    /// Repeats the end of an acknowledged message, which the peer answers with its window.
    fn probe_window(&mut self, now: Instant) -> Frame {
        self.next_probe = now + WINDOW_PROBE;
        Frame::StreamData(StreamData {
            msg_seq: self.send_queue[0].msg_seq - 1,
            offset: 0,
            msg_len: 0,
            flags: STREAM_FLAG_FIN,
            payload: Bytes::new(),
        })
    }

    fn tokens_at(&self, now: Instant) -> f64 {
        let elapsed = now
            .saturating_duration_since(self.last_refill)
            .as_secs_f64();
        (self.tokens + elapsed * self.rate_bps as f64).min(TOKEN_BURST_BYTES)
    }

    fn refill(&mut self, now: Instant) {
        self.tokens = self.tokens_at(now);
        self.last_refill = now;
    }

    fn build_ack(&mut self) -> Frame {
        self.ack_immediate = false;
        self.ack_deadline = None;
        self.chunks_since_ack = 0;
        let window_bytes = self.available_window();
        self.last_advertised_window = window_bytes;
        let (next_offset, sacks) = self
            .recv_msgs
            .get(&self.cum_msg_seq)
            .map_or((0, Vec::new()), |m| (m.next_offset, m.sacks()));
        Frame::StreamAck(StreamAck {
            cum_msg_seq: self.cum_msg_seq,
            next_offset,
            window_bytes,
            sacks,
        })
    }

    fn make_data_frame(msg_seq: u32, is_text: bool, data: &Bytes, chunk: &ChunkState) -> Frame {
        let start = chunk.offset as usize;
        let end = start + usize::from(chunk.len);
        let mut flags = if is_text { STREAM_FLAG_TEXT } else { 0 };
        if chunk.fin {
            flags |= STREAM_FLAG_FIN;
        }
        Frame::StreamData(StreamData {
            msg_seq,
            offset: chunk.offset,
            msg_len: data.len() as u32,
            flags,
            payload: data.slice(start..end),
        })
    }

    pub fn poll_send(&mut self, now: Instant, max_frames: usize) -> Vec<Frame> {
        self.drain_app_outbound();
        self.flush_ready_to_app();
        self.refill(now);

        let mut out = Vec::new();
        if max_frames == 0 {
            return out;
        }

        if self.ack_due(now) {
            out.push(self.build_ack());
        }

        while out.len() < max_frames
            && let Some((at, what)) = self.next_send(now)
            && at <= now
        {
            out.push(match what {
                Transmission::Chunk(msg, chunk) => self.transmit(msg, chunk, now),
                Transmission::WindowProbe => self.probe_window(now),
            });
        }
        out
    }
}

pub(crate) struct StreamSharedHandle(Arc<StreamShared>);

impl StreamSharedHandle {
    pub async fn notified(&self) {
        self.0.window_notify.notified().await;
    }
}

#[cfg(test)]
mod tests;
