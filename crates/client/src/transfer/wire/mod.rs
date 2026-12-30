//! The message exchange that moves files and clipboard contents over a channel, and the host side
//! that answers it.
mod channel;
mod client;

use super::*;
use channel::RtcChannel;
pub(crate) use channel::{WireChannel, WirePacket};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::time::timeout;
use webrtc::data_channel::RTCDataChannel;

const TIMEOUT: Duration = Duration::from_secs(40);

#[derive(Debug)]
struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&t!("error.transfer.refused"))
    }
}

pub(crate) struct Wire {
    channel: Box<dyn WireChannel>,
}

struct Receiver {
    inbox: Inbox,
    clipboard: Clipboard,
    batch: Vec<PathBuf>,
}

impl Receiver {
    fn new(root: PathBuf, clipboard: Clipboard) -> Self {
        Self {
            inbox: Inbox::new(root),
            clipboard,
            batch: vec![],
        }
    }

    async fn publish(
        &mut self,
        offer: &Offer,
        received: Received,
    ) -> Result<(String, Option<PathBuf>)> {
        match received {
            Received::File(path) => {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                let saved = (offer.kind == Kind::File).then(|| path.clone());
                if offer.kind == Kind::Copy {
                    self.batch.push(path);
                    if !offer.more {
                        let paths = std::mem::take(&mut self.batch);
                        self.clipboard.set_files(&paths).await?;
                    }
                }
                Ok((name, saved))
            }
            Received::Clipboard(data) => {
                self.clipboard.set(offer.kind, data).await?;
                Ok((String::new(), None))
            }
        }
    }
}

impl Wire {
    pub async fn open(dc: Arc<RTCDataChannel>) -> Self {
        Self::from_channel(RtcChannel::open(dc))
    }

    pub(crate) fn from_channel(channel: impl WireChannel + 'static) -> Self {
        Self {
            channel: Box::new(channel),
        }
    }

    async fn message(&mut self, value: Value) -> Result<()> {
        let text = value.to_string();
        ensure!(text.len() <= CHUNK, t!("error.transfer.message_large"));
        self.channel.send_text(text).await
    }

    async fn read(&mut self) -> Result<WirePacket> {
        let data = timeout(TIMEOUT, self.channel.recv())
            .await?
            .context(t!("error.transfer.channel_lost"))?;
        ensure!(data.data.len() <= CHUNK, t!("error.transfer.data_large"));
        Ok(data)
    }

    async fn reply(&mut self, kind: &str) -> Result<Value> {
        let packet = self.read().await?;
        ensure!(packet.is_string, t!("error.transfer.expected_status"));
        let data: Value = serde_json::from_slice(&packet.data)?;
        ensure!(data["type"] != "error", Cancelled);
        ensure!(data["type"] == kind, t!("error.transfer.order"));
        Ok(data)
    }

    async fn send(
        &mut self,
        mut source: Outgoing,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<()> {
        let mut header = serde_json::to_value(&source.offer)?;
        header["type"] = json!("send");
        self.message(header).await?;
        let flush = self.reply("ready").await?["flush"] == true;
        // Remote channels attach their SCTP stream after the data-channel callback.
        self.channel.arm_backpressure().await;
        let mut written = 0;
        while let Some(block) = source.next_chunk()? {
            while self.channel.buffered_amount().await + block.len() > self.channel.send_limit() {
                self.channel.wait_buffered_low().await?;
            }
            self.channel.send_binary(block).await?;
            let sent = source.offer.size - source.left;
            progress(sent, source.offer.size);
            // A browser may drain SCTP long before a writable stream reaches disk.
            if flush && sent - written >= 1024 * 1024 && source.left != 0 {
                self.message(json!({"type":"sync"})).await?;
                ensure!(
                    self.reply("written").await?["bytes"] == sent,
                    t!("error.transfer.progress")
                );
                written = sent;
            }
        }
        self.message(json!({"type":"end"})).await?;
        self.reply("saved").await?;
        Ok(())
    }

    async fn receive(
        &mut self,
        receiver: &mut Receiver,
        offer: Offer,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<(String, Option<PathBuf>)> {
        ensure!(
            receiver.batch.len() < 32 && (receiver.batch.is_empty() || offer.kind == Kind::Copy),
            t!("error.clipboard.file_count")
        );
        let mut target = receiver.inbox.begin(offer.clone())?;
        self.message(json!({"type":"ready","sync":true})).await?;
        let mut written = 0;
        loop {
            let packet = self.read().await?;
            if packet.is_string {
                let value: Value = serde_json::from_slice(&packet.data)?;
                if value["type"] == "sync" && target.bytes > written {
                    written = target.bytes;
                    self.message(json!({"type":"written","bytes":written}))
                        .await?;
                    continue;
                }
                ensure!(value["type"] != "error", Cancelled);
                ensure!(value["type"] == "end", t!("error.transfer.order"));
                break;
            }
            target.push(&packet.data)?;
            progress(target.bytes, offer.size);
        }
        let received = target.finish()?;
        let (name, saved) = receiver.publish(&offer, received).await?;
        self.message(json!({"type":"saved","name":name})).await?;
        Ok((name, saved))
    }

    async fn handle(
        &mut self,
        receiver: &mut Receiver,
        request: Value,
        on_file: &mut impl FnMut(IncomingFile),
    ) -> Result<()> {
        if request["type"].as_str() != Some("send") {
            ensure!(receiver.batch.is_empty(), t!("error.transfer.batch"));
        }
        match request["type"].as_str() {
            Some("send") => {
                let offer: Offer = serde_json::from_value(request)?;
                let bytes = offer.size;
                let (name, saved) = self.receive(receiver, offer, |_, _| {}).await?;
                if let Some(path) = saved {
                    on_file(IncomingFile { name, bytes, path });
                }
            }
            Some("get") => {
                let file = receiver.inbox.open(
                    request["name"]
                        .as_str()
                        .context(t!("error.transfer.no_name"))?,
                )?;
                self.send(file, |_, _| {}).await?;
            }
            Some("list") => {
                let all = receiver.inbox.list()?;
                let mut rest = all.as_slice();
                while rest.len() > INBOX_PAGE {
                    let (page, tail) = rest.split_at(INBOX_PAGE);
                    self.message(json!({"type":"items","entries":page,"more":true}))
                        .await?;
                    rest = tail;
                }
                self.message(json!({"type":"items","entries":rest,"more":false}))
                    .await?;
            }
            Some("pull") => {
                for source in receiver.clipboard.read().await? {
                    self.send(source, |_, _| {}).await?;
                }
            }
            _ => bail!(t!("error.transfer.operation")),
        }
        Ok(())
    }

    pub async fn serve(
        mut self,
        root: PathBuf,
        clipboard: Clipboard,
        mut on_file: impl FnMut(IncomingFile),
    ) -> Result<()> {
        let mut receiver = Receiver::new(root, clipboard);
        while let Some(request) = self.channel.recv().await {
            if !request.is_string || request.data.len() > CHUNK {
                continue;
            }
            let Ok(value) = serde_json::from_slice::<Value>(&request.data) else {
                continue;
            };
            if matches!(
                value["type"].as_str(),
                Some("error" | "end" | "saved" | "ready" | "sync" | "written")
            ) {
                continue;
            }
            if let Err(error) = self.handle(&mut receiver, value, &mut on_file).await {
                receiver.batch.clear();
                // The peer has already finished this exchange. A second error
                // would be interpreted as a response to its next request.
                if error.is::<Cancelled>() {
                    continue;
                }
                if !self.channel.is_open() {
                    return Ok(());
                }
                eprintln!("{}", t!("error.transfer.failed", reason = error));
                self.message(json!({"type":"error","message":t!("error.transfer.failed_hint")}))
                    .await?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
