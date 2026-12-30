use super::wire::{
    Frame, MAX_SACKS, MAX_STREAM_MSG_LEN, MAX_STREAM_PAYLOAD, STREAM_FLAG_FIN, STREAM_FLAG_TEXT,
    StreamAck, StreamData,
};
use crate::transfer::wire::{WireChannel, WirePacket};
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
const LOW_WATERMARK: usize = crate::transfer::CHUNK;
const CHANNEL_TIMEOUT: Duration = Duration::from_secs(40);
const INITIAL_RATE_BPS: u64 = 48_000_000 / 8;
const MAX_RATE_BPS: u64 = 120_000_000 / 8;
const MIN_RATE_BPS: u64 = 2_000_000 / 8;
/// Added once per round trip while acks arrive.
const RATE_STEP_BPS: u64 = 2_000_000 / 8;
const TOKEN_BURST_BYTES: f64 = (MAX_STREAM_PAYLOAD * 8) as f64;
const MIN_RTO: Duration = Duration::from_millis(25);
const MAX_RTO: Duration = Duration::from_secs(2);
/// Used until the first round-trip sample, so it must outlast any usual WAN round trip.
const DEFAULT_RTO: Duration = Duration::from_millis(400);
const ACK_DELAY: Duration = Duration::from_millis(8);
const ZERO_WINDOW_PROBE: Duration = Duration::from_millis(100);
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
            if self.shared.buffered.load(Ordering::Acquire) <= LOW_WATERMARK {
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
    in_flight_bytes: u32,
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
    next_probe: Option<Instant>,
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
        in_flight_bytes: 0,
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
        next_probe: None,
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
        if self.last_advertised_window < LOW_WATERMARK as u32 && avail >= LOW_WATERMARK as u32 {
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
        if self.peer_window > 0 {
            self.next_probe = None;
        }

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
                    if age.is_some() {
                        self.in_flight_bytes =
                            self.in_flight_bytes.saturating_sub(u32::from(chunk.len));
                        if chunk.retransmits == 0 {
                            sample = age;
                        } else {
                            repaired = true;
                        }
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
                self.rate_bps = (self.rate_bps + RATE_STEP_BPS).min(MAX_RATE_BPS);
                self.last_growth = now;
            }
        }

        if newly_acked_bytes > 0 {
            let prev = self
                .shared
                .buffered
                .fetch_sub(newly_acked_bytes, Ordering::AcqRel);
            if prev.saturating_sub(newly_acked_bytes) <= LOW_WATERMARK {
                self.shared.low.notify_waiters();
            }
        }
    }

    pub fn next_deadline(&self, now: Instant) -> Option<Instant> {
        let mut earliest: Option<Instant> = None;
        let mut consider = |t: Instant| {
            earliest = Some(match earliest {
                Some(prev) => prev.min(t),
                None => t,
            });
        };

        if self.ack_immediate {
            consider(now);
        } else if let Some(d) = self.ack_deadline {
            consider(d);
        }

        for msg in &self.send_queue {
            for chunk in &msg.chunks {
                if chunk.acked {
                    continue;
                }
                if chunk.later_sacks >= 2 {
                    consider(now);
                } else if let Some(expires_at) = chunk.expires_at {
                    consider(expires_at.max(self.earliest_expiry));
                }
            }
        }

        if let Some(probe) = self.next_probe {
            consider(probe);
        }

        if self.has_unsent_chunk() {
            let budget = self.peer_window.min(RECV_WINDOW_BYTES);
            if self.in_flight_bytes < budget {
                let avail_tokens = self.tokens_at(now);
                if avail_tokens >= MAX_STREAM_PAYLOAD as f64 {
                    consider(now);
                } else {
                    let needed = (MAX_STREAM_PAYLOAD as f64 - avail_tokens).max(1.0);
                    let wait_secs = needed / (self.rate_bps.max(1) as f64);
                    consider(
                        now + Duration::from_secs_f64(wait_secs).max(Duration::from_micros(200)),
                    );
                }
            } else if self.in_flight_bytes == 0 && budget == 0 {
                consider(self.next_probe.unwrap_or(now + ZERO_WINDOW_PROBE));
            }
        }
        earliest
    }

    fn ack_due(&self, now: Instant) -> bool {
        self.ack_immediate || self.ack_deadline.is_some_and(|d| now >= d)
    }

    fn has_unsent_chunk(&self) -> bool {
        self.send_queue
            .iter()
            .any(|m| m.chunks.iter().any(|c| !c.acked && c.sent_at.is_none()))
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
            if out.len() >= max_frames {
                return out;
            }
        }

        // 1) Retransmissions (fast-retransmit or RTO expired).
        'retx: for msg in &mut self.send_queue {
            for chunk in &mut msg.chunks {
                if chunk.acked {
                    continue;
                }
                let fast = chunk.later_sacks >= 2;
                let expired = chunk
                    .expires_at
                    .is_some_and(|at| now >= at.max(self.earliest_expiry));
                let Some(sent_at) = chunk.sent_at.filter(|_| fast || expired) else {
                    continue;
                };
                let cost = f64::from(chunk.len.max(64));
                if self.tokens < cost && !out.is_empty() {
                    break 'retx;
                }
                self.tokens = (self.tokens - cost).max(0.0);
                // Chunks sent before the last cut or backoff belong to the loss it answered.
                if chunk.retransmits == 0 && sent_at >= self.last_cut {
                    self.rate_bps = (self.rate_bps / 2).max(MIN_RATE_BPS);
                    self.last_cut = now;
                }
                if !fast && sent_at >= self.last_backoff {
                    self.rto = (self.rto * 2).min(MAX_RTO);
                    self.last_backoff = now;
                }
                chunk.sent_at = Some(now);
                chunk.expires_at = Some(now + self.rto);
                chunk.retransmits = chunk.retransmits.saturating_add(1);
                chunk.later_sacks = 0;
                out.push(Self::make_data_frame(
                    msg.msg_seq,
                    msg.is_text,
                    &msg.data,
                    chunk,
                ));
                if out.len() >= max_frames {
                    return out;
                }
            }
        }

        // 2) Zero-window probe if peer advertised 0 credit and nothing is in flight.
        let budget = self.peer_window.min(RECV_WINDOW_BYTES);
        if self.in_flight_bytes == 0 && budget == 0 && self.has_unsent_chunk() {
            match self.next_probe {
                None => {
                    self.next_probe = Some(now + ZERO_WINDOW_PROBE);
                }
                Some(t) if now >= t => {
                    self.next_probe = Some(now + ZERO_WINDOW_PROBE);
                    out.push(self.build_ack());
                }
                Some(_) => {}
            }
            return out;
        }

        // 3) Fresh unsent chunks within peer window and pacing budget.
        'fresh: for msg in &mut self.send_queue {
            for chunk in &mut msg.chunks {
                if chunk.acked || chunk.sent_at.is_some() {
                    continue;
                }
                let len = u32::from(chunk.len);
                if self.in_flight_bytes > 0 && self.in_flight_bytes + len > budget {
                    break 'fresh;
                }
                let cost = f64::from(chunk.len.max(64));
                if self.tokens < cost {
                    break 'fresh;
                }
                self.tokens -= cost;
                chunk.sent_at = Some(now);
                chunk.expires_at = Some(now + self.rto);
                self.in_flight_bytes += len;
                out.push(Self::make_data_frame(
                    msg.msg_seq,
                    msg.is_text,
                    &msg.data,
                    chunk,
                ));
                if out.len() >= max_frames {
                    break 'fresh;
                }
            }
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
mod tests {
    use super::*;
    use crate::transfer::{CHUNK, Clipboard, Transfer, TransferEvent, wire::Wire};
    use futures_util::FutureExt;
    use rand::{Rng, SeedableRng, rngs::StdRng};

    type Loss = Box<dyn FnMut(Duration, &Frame) -> bool>;

    /// Two engines joined by a link with a fixed one-way delay on a virtual clock. Each side is
    /// driven like a session loop: poll, then sleep until the next deadline, arrival or read.
    struct Link {
        start: Instant,
        now: Instant,
        delay: Duration,
        lose: Loss,
        ends: [(NativeStream, StreamEngine); 2],
        flying: [VecDeque<(Instant, Frame)>; 2],
        /// Bytes the sending application keeps unacknowledged, or none once it has finished.
        keep_unacked: usize,
        /// Pause between two reads of the receiving application.
        read_pause: Duration,
        next_read: Instant,
        received: Vec<WirePacket>,
        data_frames: usize,
    }

    impl Link {
        fn new(rtt_ms: u64, lose: impl FnMut(Duration, &Frame) -> bool + 'static) -> Self {
            let start = Instant::now();
            Self {
                start,
                now: start,
                delay: Duration::from_millis(rtt_ms) / 2,
                lose: Box::new(lose),
                ends: [pair(start), pair(start)],
                flying: Default::default(),
                keep_unacked: 0,
                read_pause: Duration::ZERO,
                next_read: start,
                received: Vec::new(),
                data_frames: 0,
            }
        }

        fn send(&mut self, len: usize) {
            let sent = self.ends[0].0.send_binary(Bytes::from(vec![7; len]));
            sent.now_or_never().unwrap().unwrap();
        }

        fn feed(&mut self) -> bool {
            let mut fed = false;
            while self.ends[0].0.buffered_amount().now_or_never().unwrap() + CHUNK
                <= self.keep_unacked
            {
                self.send(CHUNK);
                fed = true;
            }
            fed
        }

        fn read(&mut self) -> bool {
            let mut read = false;
            while self.now >= self.next_read
                && let Some(Some(packet)) = self.ends[1].0.recv().now_or_never()
            {
                self.received.push(packet);
                self.next_read = self.now + self.read_pause;
                read = true;
            }
            if read {
                self.ends[1].1.on_app_drained();
            }
            read
        }

        /// Polls one side until it has nothing left to send now and returns its next deadline.
        fn poll(&mut self, side: usize) -> Option<Instant> {
            loop {
                let frames = self.ends[side].1.poll_send(self.now, 8);
                let idle = frames.is_empty();
                for frame in frames {
                    self.data_frames += usize::from(matches!(frame, Frame::StreamData(_)));
                    if !(self.lose)(self.now - self.start, &frame) {
                        self.flying[side].push_back((self.now + self.delay, frame));
                    }
                }
                match self.ends[side].1.next_deadline(self.now) {
                    Some(at) if at <= self.now => {
                        assert!(
                            !idle,
                            "woke at {:?} with nothing to send",
                            self.now - self.start
                        );
                    }
                    at => return at,
                }
            }
        }

        fn run(&mut self, span: Duration) {
            let end = self.now + span;
            while self.now < end {
                let deadlines = [self.poll(0), self.poll(1)];
                if self.read() | self.feed() {
                    continue;
                }
                let arrivals = self.flying.iter().filter_map(|f| Some(f.front()?.0));
                let read = Some(self.next_read).filter(|&at| at > self.now);
                self.now = arrivals
                    .chain(deadlines.into_iter().flatten())
                    .chain(read)
                    .fold(end, Instant::min);
                for side in 0..2 {
                    while self.flying[side].front().is_some_and(|f| f.0 <= self.now) {
                        let engine = &mut self.ends[1 - side].1;
                        match self.flying[side].pop_front().unwrap().1 {
                            Frame::StreamData(data) => engine.on_data(data, self.now),
                            Frame::StreamAck(ack) => engine.on_ack(ack, self.now),
                            other => panic!("unexpected {other:?}"),
                        }
                    }
                }
            }
        }

        /// Mbit/s the receiving application sees over `span`.
        fn goodput(&mut self, span: Duration) -> f64 {
            let before = self.received.len();
            self.run(span);
            let bytes: usize = self.received[before..].iter().map(|p| p.data.len()).sum();
            bytes as f64 * 8e-6 / span.as_secs_f64()
        }
    }

    fn lossless(_: Duration, _: &Frame) -> bool {
        false
    }

    fn random_loss(rate: f64) -> impl FnMut(Duration, &Frame) -> bool {
        let mut rng = StdRng::seed_from_u64(7);
        move |_, _| rng.gen_bool(rate)
    }

    /// Mbit/s when `unacked` bytes are delivered once per round trip.
    fn window_rate(unacked: usize, rtt_ms: u64) -> f64 {
        unacked as f64 * 8e-3 / rtt_ms as f64
    }

    #[test]
    fn goodput_without_loss_is_bounded_by_the_window_at_any_round_trip() {
        for rtt_ms in [5, 20, 70, 150] {
            let mut link = Link::new(rtt_ms, lossless);
            link.keep_unacked = CHUNK * 2;
            let goodput = link.goodput(Duration::from_secs(5));
            let limit = window_rate(link.keep_unacked, rtt_ms);
            assert!(
                goodput > limit * 0.8,
                "{rtt_ms} ms: {goodput:.1} of {limit:.1} Mbit/s"
            );
        }
    }

    #[test]
    fn goodput_adapts_when_the_path_becomes_slower_than_the_retransmission_timer() {
        let mut link = Link::new(5, lossless);
        link.keep_unacked = CHUNK * 2;
        link.run(Duration::from_secs(2));
        link.delay = Duration::from_millis(250);
        link.run(Duration::from_secs(5));
        let sent = link.data_frames;
        let goodput = link.goodput(Duration::from_secs(10));
        let limit = window_rate(link.keep_unacked, 500);
        assert!(goodput > limit * 0.8, "{goodput:.2} of {limit:.2} Mbit/s");
        let sent = ((link.data_frames - sent) * MAX_STREAM_PAYLOAD) as f64 * 8e-7;
        assert!(
            sent < goodput * 1.2,
            "sent {sent:.2} for {goodput:.2} Mbit/s"
        );
    }

    #[test]
    fn half_a_percent_of_loss_costs_less_than_half_of_the_window_rate() {
        for rtt_ms in [5, 20, 70, 150] {
            let mut link = Link::new(rtt_ms, random_loss(0.005));
            link.keep_unacked = CHUNK * 2;
            let goodput = link.goodput(Duration::from_secs(20));
            let limit = window_rate(link.keep_unacked, rtt_ms);
            let delivered: usize = link.received.iter().map(|p| p.data.len()).sum();
            // Framing 16 KiB messages costs 5.5%, repairing the losses 0.5% more.
            let sent = (link.data_frames * MAX_STREAM_PAYLOAD) as f64 / delivered as f64;
            assert!(sent < 1.08, "{rtt_ms} ms: sent {sent:.3} bytes per byte");
            assert!(
                goodput > limit * 0.5,
                "{rtt_ms} ms: {goodput:.1} of {limit:.1} Mbit/s"
            );
        }
    }

    #[test]
    fn goodput_recovers_within_two_seconds_of_a_loss_burst() {
        for rtt_ms in [5, 20, 70, 150] {
            let mut random = random_loss(0.3);
            let mut link = Link::new(rtt_ms, move |at, frame| {
                (2000..3000).contains(&at.as_millis()) && random(at, frame)
            });
            link.keep_unacked = CHUNK * 2;
            link.run(Duration::from_secs(5));
            let goodput = link.goodput(Duration::from_secs(2));
            let limit = window_rate(link.keep_unacked, rtt_ms);
            assert!(
                goodput > limit * 0.8,
                "{rtt_ms} ms: {goodput:.1} of {limit:.1} Mbit/s"
            );
        }
    }

    fn deliver_frames(
        src: &mut StreamEngine,
        dst: &mut StreamEngine,
        now: Instant,
        drop_every: Option<usize>,
        counter: &mut usize,
    ) -> usize {
        let frames = src.poll_send(now, 16);
        let count = frames.len();
        for frame in frames {
            *counter += 1;
            if let Some(n) = drop_every
                && (*counter).is_multiple_of(n)
                && matches!(frame, Frame::StreamData(_))
            {
                continue;
            }
            match frame {
                Frame::StreamData(d) => dst.on_data(d, now),
                Frame::StreamAck(a) => dst.on_ack(a, now),
                _ => {}
            }
        }
        count
    }

    #[tokio::test]
    async fn credit_window_sack_fast_retransmit_and_loss_recovery_preserve_messages() {
        let start = Instant::now();
        let mut now = start;
        let (mut left_ch, mut left_eng) = pair(now);
        let (mut right_ch, mut right_eng) = pair(now);

        // Send 6 x 16 KiB chunks (96 KiB > 64 KiB receive window) under 1-in-7 packet loss.
        let payload = Bytes::from(
            (0..crate::transfer::CHUNK)
                .map(|i| (i % 251) as u8)
                .collect::<Vec<_>>(),
        );
        for i in 0..6u8 {
            let mut p = payload.to_vec();
            p[0] = i;
            left_ch.send_binary(Bytes::from(p)).await.unwrap();
        }
        left_ch.send_text(r#"{"type":"end"}"#.into()).await.unwrap();

        let mut counter = 0usize;
        let mut received = Vec::new();
        for step in 0..400 {
            now = start + Duration::from_millis(step * 5);
            deliver_frames(&mut left_eng, &mut right_eng, now, Some(7), &mut counter);
            deliver_frames(&mut right_eng, &mut left_eng, now, None, &mut counter);
            while let Ok(pkt) = right_ch.rx.try_recv() {
                let charge = packet_charge(pkt.data.len());
                right_ch
                    .shared
                    .unread_bytes
                    .fetch_sub(charge, Ordering::AcqRel);
                right_eng.on_app_drained();
                received.push(pkt);
            }
            if received.len() == 7 {
                break;
            }
        }

        assert_eq!(received.len(), 7);
        for (i, pkt) in received[..6].iter().enumerate() {
            assert!(!pkt.is_string);
            assert_eq!(pkt.data.len(), crate::transfer::CHUNK);
            assert_eq!(pkt.data[0], i as u8);
            assert_eq!(&pkt.data[1..], &payload[1..]);
        }
        assert!(received[6].is_string);
        assert_eq!(&received[6].data[..], br#"{"type":"end"}"#);
        assert_eq!(left_ch.buffered_amount().await, 0);
    }

    #[tokio::test]
    async fn native_stream_plugs_into_wire_for_bidirectional_2mib_transfer() {
        let dir = tempfile::tempdir().unwrap();
        let host_inbox = dir.path().join("host");
        let viewer_inbox = dir.path().join("viewer");
        let body: Vec<u8> = (0..(2 * 1024 * 1024 + 333))
            .map(|i| ((i * 31 + 7) % 251) as u8)
            .collect();
        let src_file = dir.path().join("payload.bin");
        std::fs::write(&src_file, &body).unwrap();

        let now = Instant::now();
        let (host_ch, mut host_eng) = pair(now);
        let (viewer_ch, mut viewer_eng) = pair(now);

        let pump = tokio::spawn(async move {
            let mut c = 0usize;
            loop {
                let t = Instant::now();
                let a = deliver_frames(&mut viewer_eng, &mut host_eng, t, Some(23), &mut c);
                let b = deliver_frames(&mut host_eng, &mut viewer_eng, t, Some(29), &mut c);
                viewer_eng.on_app_drained();
                host_eng.on_app_drained();
                if a == 0 && b == 0 {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                } else {
                    tokio::task::yield_now().await;
                }
            }
        });

        let h_inbox = host_inbox.clone();
        let serve = tokio::spawn(async move {
            Wire::from_channel(host_ch)
                .serve(h_inbox, Clipboard::memory(), |_| {})
                .await
        });

        let (cmd_tx, cmd_rx) = mpsc::channel(4);
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
        let v_inbox = viewer_inbox.clone();
        let client = tokio::spawn(async move {
            Wire::from_channel(viewer_ch)
                .client(v_inbox, cmd_rx, move |ev| ev_tx.send(ev).is_ok())
                .await
        });

        cmd_tx.send(Transfer::Upload(src_file)).await.unwrap();
        loop {
            match tokio::time::timeout(Duration::from_secs(10), ev_rx.recv())
                .await
                .unwrap()
                .unwrap()
            {
                TransferEvent::Complete(_) => break,
                TransferEvent::Progress { .. } => {}
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(std::fs::read(host_inbox.join("payload.bin")).unwrap(), body);

        cmd_tx
            .send(Transfer::Download("payload.bin".into()))
            .await
            .unwrap();
        loop {
            match tokio::time::timeout(Duration::from_secs(10), ev_rx.recv())
                .await
                .unwrap()
                .unwrap()
            {
                TransferEvent::Complete(_) => break,
                TransferEvent::Progress { .. } => {}
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(
            std::fs::read(viewer_inbox.join("payload.bin")).unwrap(),
            body
        );

        drop(cmd_tx);
        let _ = client.await;
        pump.abort();
        serve.abort();
    }
}
