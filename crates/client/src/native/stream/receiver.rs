use super::{RECV_WINDOW_BYTES, channel::StreamShared};
use crate::{
    native::wire::{
        Frame, MAX_SACKS, MAX_STREAM_MSG_LEN, MAX_STREAM_PAYLOAD, STREAM_FLAG_TEXT, StreamAck,
        StreamData,
    },
    transfer::{CHUNK, wire::WirePacket},
};
use bytes::Bytes;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

const ACK_DELAY: Duration = Duration::from_millis(8);
const MAX_OUT_OF_ORDER_MSGS: u32 = 16;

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

pub(super) struct StreamReceiver {
    shared: Arc<StreamShared>,
    app_tx: mpsc::Sender<WirePacket>,
    ready_to_deliver: VecDeque<WirePacket>,
    cum_msg_seq: u32,
    recv_msgs: BTreeMap<u32, RecvMsg>,
    ack_immediate: bool,
    ack_deadline: Option<Instant>,
    chunks_since_ack: u8,
    last_advertised_window: u32,
}

impl StreamReceiver {
    pub fn new(shared: Arc<StreamShared>, app_tx: mpsc::Sender<WirePacket>) -> Self {
        Self {
            shared,
            app_tx,
            ready_to_deliver: VecDeque::new(),
            cum_msg_seq: 1,
            recv_msgs: BTreeMap::new(),
            ack_immediate: false,
            ack_deadline: None,
            chunks_since_ack: 0,
            last_advertised_window: RECV_WINDOW_BYTES,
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
        RECV_WINDOW_BYTES.saturating_sub((in_reassembly + self.shared.unread_bytes()) as u32)
    }

    pub fn flush_ready_to_app(&mut self) {
        while let Some(pkt) = self.ready_to_deliver.front() {
            match self.app_tx.try_send(pkt.clone()) {
                Ok(()) => {
                    self.ready_to_deliver.pop_front();
                }
                Err(mpsc::error::TrySendError::Full(_)) => break,
                Err(mpsc::error::TrySendError::Closed(_)) => {
                    let dropped = self.ready_to_deliver.pop_front().unwrap();
                    self.shared.remove_unread(dropped.data.len());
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
            self.shared.add_unread(finished.buf.len());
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

    /// When the next acknowledgement is due.
    pub fn next_ack(&self, now: Instant) -> Option<Instant> {
        if self.ack_immediate {
            Some(now)
        } else {
            self.ack_deadline
        }
    }

    pub fn build_ack(&mut self) -> Frame {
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
}
