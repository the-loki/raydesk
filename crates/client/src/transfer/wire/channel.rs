use super::{CHUNK, TIMEOUT};
use anyhow::Result;
use async_trait::async_trait;
use bytes::Bytes;
use std::sync::Arc;
use tokio::sync::{Notify, mpsc};
use tokio::time::timeout;
use webrtc::data_channel::{RTCDataChannel, data_channel_state::RTCDataChannelState};

#[derive(Debug, Clone)]
pub(crate) struct WirePacket {
    pub is_string: bool,
    pub data: Bytes,
}

#[async_trait]
pub(crate) trait WireChannel: Send {
    fn is_open(&self) -> bool;
    /// Bytes to keep sent but unacknowledged at most.
    fn send_limit(&self) -> usize;
    async fn arm_backpressure(&mut self);
    async fn buffered_amount(&mut self) -> usize;
    async fn wait_buffered_low(&mut self) -> Result<()>;
    async fn send_text(&mut self, text: String) -> Result<()>;
    async fn send_binary(&mut self, data: Bytes) -> Result<()>;
    async fn recv(&mut self) -> Option<WirePacket>;
}

pub(super) struct RtcChannel {
    dc: Arc<RTCDataChannel>,
    rx: mpsc::Receiver<WirePacket>,
    low: Arc<Notify>,
}

impl RtcChannel {
    pub fn open(dc: Arc<RTCDataChannel>) -> Self {
        let (tx, rx) = mpsc::channel(32);
        dc.on_message(Box::new(move |msg| {
            let tx = tx.clone();
            Box::pin(async move {
                let _ = tx
                    .send(WirePacket {
                        is_string: msg.is_string,
                        data: msg.data,
                    })
                    .await;
            })
        }));
        Self {
            dc,
            rx,
            low: Arc::new(Notify::new()),
        }
    }
}

#[async_trait]
impl WireChannel for RtcChannel {
    fn is_open(&self) -> bool {
        self.dc.ready_state() == RTCDataChannelState::Open
    }

    // Files share one congestion window with the input channels, so their queue stays short.
    fn send_limit(&self) -> usize {
        CHUNK * 2
    }

    async fn arm_backpressure(&mut self) {
        let signal = self.low.clone();
        self.dc.set_buffered_amount_low_threshold(CHUNK).await;
        self.dc
            .on_buffered_amount_low(Box::new(move || {
                signal.notify_one();
                Box::pin(async {})
            }))
            .await;
    }

    async fn buffered_amount(&mut self) -> usize {
        self.dc.buffered_amount().await
    }

    async fn wait_buffered_low(&mut self) -> Result<()> {
        timeout(TIMEOUT, self.low.notified()).await?;
        Ok(())
    }

    async fn send_text(&mut self, text: String) -> Result<()> {
        self.dc.send_text(text).await?;
        Ok(())
    }

    async fn send_binary(&mut self, data: Bytes) -> Result<()> {
        self.dc.send(&data).await?;
        Ok(())
    }

    async fn recv(&mut self) -> Option<WirePacket> {
        self.rx.recv().await
    }
}
