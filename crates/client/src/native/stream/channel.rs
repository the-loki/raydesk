use super::{RECV_WINDOW_BYTES, packet_charge};
use crate::{
    native::wire::MAX_STREAM_MSG_LEN,
    transfer::{
        CHUNK,
        wire::{WireChannel, WirePacket},
    },
};
use anyhow::{Result, ensure};
use async_trait::async_trait;
use bytes::Bytes;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{Notify, mpsc},
    time::timeout,
};

/// The application keeps the peer's whole window busy.
const SEND_LIMIT: usize = RECV_WINDOW_BYTES as usize;
const CHANNEL_TIMEOUT: Duration = Duration::from_secs(40);

/// What the application side and the engine know about each other.
pub(super) struct StreamShared {
    open: AtomicBool,
    buffered: AtomicUsize,
    low: Notify,
    unread_bytes: AtomicUsize,
    window_notify: Notify,
}

impl StreamShared {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            open: AtomicBool::new(true),
            buffered: AtomicUsize::new(0),
            low: Notify::new(),
            unread_bytes: AtomicUsize::new(0),
            window_notify: Notify::new(),
        })
    }

    pub fn close(&self) {
        self.open.store(false, Ordering::Release);
        self.low.notify_waiters();
        self.window_notify.notify_waiters();
    }

    /// The peer acknowledged this many bytes the application sent.
    pub fn on_acked(&self, bytes: usize) {
        let before = self.buffered.fetch_sub(bytes, Ordering::AcqRel);
        if before.saturating_sub(bytes) <= SEND_LIMIT - CHUNK {
            self.low.notify_waiters();
        }
    }

    pub fn unread_bytes(&self) -> usize {
        self.unread_bytes.load(Ordering::Acquire)
    }

    pub fn add_unread(&self, len: usize) {
        self.unread_bytes
            .fetch_add(packet_charge(len), Ordering::AcqRel);
    }

    pub fn remove_unread(&self, len: usize) {
        self.unread_bytes
            .fetch_sub(packet_charge(len), Ordering::AcqRel);
    }
}

pub(crate) struct NativeStream {
    shared: Arc<StreamShared>,
    tx: mpsc::UnboundedSender<WirePacket>,
    rx: mpsc::Receiver<WirePacket>,
}

impl NativeStream {
    pub(super) fn new(
        shared: Arc<StreamShared>,
        tx: mpsc::UnboundedSender<WirePacket>,
        rx: mpsc::Receiver<WirePacket>,
    ) -> Self {
        Self { shared, tx, rx }
    }

    fn enqueue(&self, is_string: bool, data: Bytes) -> Result<()> {
        ensure!(
            self.shared.open.load(Ordering::Acquire),
            t!("error.transfer.channel_lost")
        );
        ensure!(
            data.len() <= MAX_STREAM_MSG_LEN as usize,
            t!("error.transfer.part_too_large")
        );
        let len = data.len();
        self.shared.buffered.fetch_add(len, Ordering::AcqRel);
        if self.tx.send(WirePacket { is_string, data }).is_err() {
            self.shared.buffered.fetch_sub(len, Ordering::AcqRel);
            anyhow::bail!(t!("error.transfer.channel_lost"));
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
                anyhow::bail!(t!("error.transfer.channel_lost"));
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
        self.shared.remove_unread(pkt.data.len());
        self.shared.window_notify.notify_one();
        Some(pkt)
    }
}

pub(crate) struct StreamSharedHandle(Arc<StreamShared>);

impl StreamSharedHandle {
    pub(super) fn new(shared: Arc<StreamShared>) -> Self {
        Self(shared)
    }

    pub async fn notified(&self) {
        self.0.window_notify.notified().await;
    }
}
