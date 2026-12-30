use super::{RECV_WINDOW_BYTES, channel::StreamShared, packet_charge};
use crate::{
    native::wire::{
        Frame, MAX_STREAM_PAYLOAD, STREAM_FLAG_FIN, STREAM_FLAG_TEXT, StreamAck, StreamData,
    },
    transfer::wire::WirePacket,
};
use bytes::Bytes;
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};

const INITIAL_RATE_BPS: u64 = 48_000_000 / 8;
const MAX_RATE_BPS: u64 = 120_000_000 / 8;
const MIN_RATE_BPS: u64 = 2_000_000 / 8;
const TOKEN_BURST_BYTES: f64 = (MAX_STREAM_PAYLOAD * 8) as f64;
const MIN_RTO: Duration = Duration::from_millis(25);
const MAX_RTO: Duration = Duration::from_secs(2);
/// Used until the first round-trip sample, so it must outlast any usual WAN round trip.
const DEFAULT_RTO: Duration = Duration::from_millis(400);
const WINDOW_PROBE: Duration = Duration::from_millis(100);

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

pub(super) struct StreamSender {
    shared: Arc<StreamShared>,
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
}

impl StreamSender {
    pub fn new(shared: Arc<StreamShared>, now: Instant) -> Self {
        Self {
            shared,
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
        }
    }

    pub fn accept(&mut self, pkt: WirePacket) {
        let seq = self.next_send_seq;
        self.next_send_seq = self.next_send_seq.wrapping_add(1).max(1);
        self.send_queue.push_back(OutboundMsg::new(seq, pkt));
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
            self.shared.on_acked(newly_acked_bytes);
        }
    }

    pub fn next_deadline(&self, now: Instant) -> Option<Instant> {
        self.next_send(now).map(|(at, _)| at)
    }

    /// The next frame, if one may go out now.
    pub fn poll(&mut self, now: Instant) -> Option<Frame> {
        self.refill(now);
        let (_, what) = self.next_send(now).filter(|(at, _)| *at <= now)?;
        Some(match what {
            Transmission::Chunk(msg, chunk) => self.transmit(msg, chunk, now),
            Transmission::WindowProbe => self.probe_window(now),
        })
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
}
