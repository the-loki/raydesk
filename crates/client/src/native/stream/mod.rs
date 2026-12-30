//! Reliable message stream for files and the clipboard, carried by session frames.
mod channel;
mod receiver;
mod sender;

use super::wire::{Frame, StreamAck, StreamData};
use crate::transfer::wire::WirePacket;
use channel::StreamShared;
pub(crate) use channel::{NativeStream, StreamSharedHandle};
use receiver::StreamReceiver;
use sender::StreamSender;
use std::{sync::Arc, time::Instant};
use tokio::sync::mpsc;

pub(crate) const RECV_WINDOW_BYTES: u32 = 64 * 1024;

/// Window a message uses from its first chunk until the application reads it.
fn packet_charge(len: usize) -> usize {
    len.max(1024)
}

pub(crate) struct StreamEngine {
    shared: Arc<StreamShared>,
    app_rx: mpsc::UnboundedReceiver<WirePacket>,
    sender: StreamSender,
    receiver: StreamReceiver,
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
    let engine = StreamEngine {
        app_rx: out_rx,
        sender: StreamSender::new(shared.clone(), now),
        receiver: StreamReceiver::new(shared.clone(), in_tx),
        shared: shared.clone(),
    };
    (NativeStream::new(shared, out_tx, in_rx), engine)
}

impl StreamEngine {
    pub fn window_notifier(&self) -> Arc<StreamSharedHandle> {
        Arc::new(StreamSharedHandle::new(self.shared.clone()))
    }

    pub fn close(&self) {
        self.shared.close();
    }

    pub fn app_outbound_mut(&mut self) -> &mut mpsc::UnboundedReceiver<WirePacket> {
        &mut self.app_rx
    }

    pub fn accept_app_packet(&mut self, pkt: WirePacket) {
        self.sender.accept(pkt);
    }

    pub fn on_app_drained(&mut self) {
        self.receiver.on_app_drained();
    }

    pub fn on_data(&mut self, data: StreamData, now: Instant) {
        self.receiver.on_data(data, now);
    }

    pub fn on_ack(&mut self, ack: StreamAck, now: Instant) {
        self.sender.on_ack(ack, now);
    }

    /// When `poll_send` next has something to say, given what it knows now.
    pub fn next_deadline(&self, now: Instant) -> Option<Instant> {
        let ack = self.receiver.next_ack(now);
        ack.into_iter().chain(self.sender.next_deadline(now)).min()
    }

    pub fn poll_send(&mut self, now: Instant, max_frames: usize) -> Vec<Frame> {
        while let Ok(pkt) = self.app_rx.try_recv() {
            self.sender.accept(pkt);
        }
        self.receiver.flush_ready_to_app();
        let ack_due = self.receiver.next_ack(now).is_some_and(|at| at <= now);
        let mut out = Vec::new();
        if ack_due && max_frames > 0 {
            out.push(self.receiver.build_ack());
        }
        while out.len() < max_frames
            && let Some(frame) = self.sender.poll(now)
        {
            out.push(frame);
        }
        out
    }
}

#[cfg(test)]
mod tests;
