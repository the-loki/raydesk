//! The message exchange that moves files and clipboard contents over a channel, and the host side
//! that answers it.
mod channel;
mod client;

use super::{
    clipboard::{Mark, PLACE},
    *,
};
use channel::RtcChannel;
pub(crate) use channel::{WireChannel, WirePacket};
use serde_json::{Value, json};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use tokio::{sync::watch, time::timeout};
use webrtc::data_channel::RTCDataChannel;

const TIMEOUT: Duration = Duration::from_secs(40);
/// The same contents within this time after an exchange are no new copy. Clipboard managers, for
/// example, take over whatever arrives.
const SETTLED: Duration = Duration::from_secs(1);

#[derive(Debug)]
struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&t!("error.transfer.refused"))
    }
}

pub(crate) struct Wire {
    channel: Box<dyn WireChannel>,
    /// The last news about the clipboard of the host, which can come between any two messages.
    news: Option<Value>,
    /// Whether the host tells about its clipboard.
    watched: bool,
    /// What the clipboard of the viewer had at the last look.
    here: Option<Mark>,
    /// Hears of every copy on the computer of the viewer, where that is possible.
    copies: Option<watch::Receiver<()>>,
    /// Whether the host has something newer that is not here.
    is_behind: bool,
    /// What came here from the host at last.
    brought: Option<Mark>,
}

struct Receiver {
    inbox: Inbox,
    clipboard: Clipboard,
    batch: Vec<PathBuf>,
    /// What both clipboards had after the last exchange.
    seen: Option<Mark>,
    /// When that was.
    exchanged: Option<Instant>,
    /// What the clipboard had when contents set out that nobody asked for.
    before: Option<Mark>,
    /// Where the files are that only the clipboard knows about.
    copied: Option<TempDir>,
}

impl Drop for Receiver {
    /// They can still be pasted after the session.
    fn drop(&mut self) {
        self.copied.take().map(TempDir::keep);
    }
}

#[derive(Default)]
struct Published {
    name: String,
    path: Option<PathBuf>,
    /// Whether the clipboard kept something newer instead.
    kept: bool,
}

impl Receiver {
    fn new(root: PathBuf, clipboard: Clipboard) -> Self {
        Self {
            inbox: Inbox::new(root),
            clipboard,
            batch: vec![],
            seen: None,
            exchanged: None,
            before: None,
            copied: None,
        }
    }

    /// What the clipboard has, even if it cannot be read.
    async fn look(&mut self) -> Option<Copied> {
        let (contents, secret) = (Contents::Other, false);
        let unreadable = Some(Copied { contents, secret });
        self.clipboard.read().await.unwrap_or(unreadable)
    }

    /// Whether the same contents are a new copy, and not an echo of the last exchange.
    fn is_settled(&self) -> bool {
        self.exchanged.is_none_or(|at| at.elapsed() >= SETTLED)
    }

    async fn mark(&mut self) -> Option<Mark> {
        Some(self.look().await?.contents.mark())
    }

    /// Returns whether the clipboard has the contents now.
    async fn copy(&mut self, contents: Contents, unasked: bool) -> Result<bool> {
        // Contents that nobody asked for give way to anything copied since they set out.
        let now = if unasked { self.mark().await } else { None };
        if let Some(now) = now
            && self.before.is_none_or(|before| before.copied != now.copied)
        {
            return Ok(false);
        }
        let mark = contents.mark();
        // What is here already may come in more formats than those that arrive.
        if now != Some(mark) {
            self.clipboard.set(contents).await?;
        }
        self.seen = Some(mark);
        self.exchanged = Some(Instant::now());
        Ok(true)
    }

    async fn publish(&mut self, offer: &Offer, received: Received) -> Result<Published> {
        let mut done = Published::default();
        let contents = match received {
            Received::File(path) => {
                done.name = path.file_name().unwrap().to_string_lossy().into_owned();
                if offer.kind == Kind::File {
                    done.path = Some(path);
                    return Ok(done);
                }
                self.batch.push(path);
                if offer.more {
                    return Ok(done);
                }
                Contents::Files(std::mem::take(&mut self.batch))
            }
            Received::Clipboard(data) => Contents::Memory(offer.kind, data),
        };
        done.kept = !self.copy(contents, offer.unasked).await?;
        Ok(done)
    }
}

impl Wire {
    pub async fn open(dc: Arc<RTCDataChannel>) -> Self {
        Self::from_channel(RtcChannel::open(dc))
    }

    pub(crate) fn from_channel(channel: impl WireChannel + 'static) -> Self {
        Self {
            channel: Box::new(channel),
            news: None,
            watched: false,
            here: None,
            copies: None,
            is_behind: false,
            brought: None,
        }
    }

    async fn message(&mut self, value: Value) -> Result<()> {
        let text = value.to_string();
        ensure!(text.len() <= CHUNK, t!("error.transfer.message_large"));
        self.channel.send_text(text).await
    }

    async fn read(&mut self) -> Result<WirePacket> {
        loop {
            let packet = timeout(TIMEOUT, self.channel.recv())
                .await?
                .context(t!("error.transfer.channel_lost"))?;
            ensure!(packet.data.len() <= CHUNK, t!("error.transfer.data_large"));
            if !self.is_news(&packet) {
                return Ok(packet);
            }
        }
    }

    /// Keeps what the host tells about its clipboard for later.
    fn is_news(&mut self, packet: &WirePacket) -> bool {
        let news = packet
            .is_string
            .then(|| serde_json::from_slice(&packet.data));
        match news {
            Some(Ok(Value::Object(news))) if news["type"] == "changed" => {
                self.news = Some(news.into());
                true
            }
            _ => false,
        }
    }

    async fn reply(&mut self, kind: &str) -> Result<Value> {
        let packet = self.read().await?;
        ensure!(packet.is_string, t!("error.transfer.expected_status"));
        let data: Value = serde_json::from_slice(&packet.data)?;
        ensure!(data["type"] != "error", Cancelled);
        ensure!(data["type"] == kind, t!("error.transfer.order"));
        Ok(data)
    }

    /// Returns whether the other clipboard kept something newer instead.
    async fn send(
        &mut self,
        mut source: Outgoing,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<bool> {
        let mut header = serde_json::to_value(&source.offer)?;
        header["type"] = json!("send");
        self.message(header).await?;
        let flush = self.reply("ready").await?["flush"] == true;
        ensure!(
            !source.offer.unasked || self.news.is_none(),
            "something newer was copied there before these contents set out"
        );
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
        Ok(self.reply("saved").await?["kept"] == true)
    }

    async fn receive(
        &mut self,
        receiver: &mut Receiver,
        offer: Offer,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<Published> {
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
        let done = receiver.publish(&offer, received).await?;
        let mut saved = json!({"type":"saved","name":done.name});
        if done.kept {
            saved["kept"] = json!(true);
        }
        self.message(saved).await?;
        Ok(done)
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
                // A change that the viewer does not know of yet is newer too.
                receiver.before = receiver.seen;
                let done = self.receive(receiver, offer, |_, _| {}).await?;
                if let Some(path) = done.path {
                    let name = done.name;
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
                // What the viewer heard of may have been replaced by something that stays here.
                let copied = receiver.clipboard.read().await?;
                let copied = copied
                    .filter(|copied| request["unasked"] != true || copied.spreads())
                    .context(t!("error.clipboard.nothing"))?;
                for source in copied.contents.offers()? {
                    self.send(source, |_, _| {}).await?;
                }
            }
            _ => bail!(t!("error.transfer.operation")),
        }
        Ok(())
    }

    /// Tells the viewer that someone copied something here, and what it can fetch unasked.
    async fn announce(&mut self, receiver: &mut Receiver) -> Result<()> {
        let copied = receiver.look().await;
        let mark = copied.as_ref().map(|copied| copied.contents.mark());
        if mark.is_some() && mark == receiver.seen && !receiver.is_settled() {
            return Ok(());
        }
        receiver.seen = mark;
        receiver.exchanged = Some(Instant::now());
        let mut news = json!({"type":"changed"});
        if copied.is_none() {
            news["empty"] = json!(true);
        } else if let Some(copied) = copied.filter(Copied::spreads)
            && let Ok(offers) = copied.contents.offers()
        {
            news["kind"] = json!(offers[0].offer.kind);
            let size: u64 = offers.iter().map(|source| source.offer.size).sum();
            news["size"] = json!(size);
        }
        self.message(news).await
    }

    pub async fn serve(
        mut self,
        root: PathBuf,
        clipboard: Clipboard,
        mut on_file: impl FnMut(IncomingFile),
    ) -> Result<()> {
        let mut receiver = Receiver::new(root, clipboard);
        let mut changes: Option<watch::Receiver<()>> = None;
        loop {
            let change = async {
                match &mut changes {
                    Some(changes) if receiver.batch.is_empty() => changes.changed().await.is_ok(),
                    _ => false,
                }
            };
            let request = tokio::select! {
                request = self.channel.recv() => request,
                true = change => {
                    // Without anyone who listens, the session still goes on.
                    if self.announce(&mut receiver).await.is_err() {
                        changes = None;
                    }
                    continue;
                }
            };
            let Some(request) = request else { break };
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
            if value["type"] == "watch" {
                changes = changes.or_else(|| receiver.clipboard.watch().ok());
                if changes.is_some() {
                    receiver.seen = receiver.mark().await;
                    self.message(json!({"type":"watching"})).await?;
                    continue;
                }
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
