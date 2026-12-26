use super::*;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::{Notify, mpsc};
use tokio::time::timeout;
use webrtc::data_channel::{
    RTCDataChannel, data_channel_message::DataChannelMessage,
    data_channel_state::RTCDataChannelState,
};

const TIMEOUT: Duration = Duration::from_secs(40);

#[derive(Debug)]
struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("对端拒绝或取消传输")
    }
}

pub(crate) struct Wire {
    dc: Arc<RTCDataChannel>,
    rx: mpsc::Receiver<DataChannelMessage>,
}

pub(crate) struct Receiver {
    root: PathBuf,
    clipboard: Clipboard,
    batch: Vec<PathBuf>,
}

impl Receiver {
    fn new(root: PathBuf, clipboard: Clipboard) -> Self {
        Self {
            root,
            clipboard,
            batch: vec![],
        }
    }
    async fn publish(&mut self, offer: &Offer, received: Received) -> Result<String> {
        match received {
            Received::File(path) => {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if offer.kind == Kind::Copy {
                    self.batch.push(path);
                    if !offer.more {
                        let paths = std::mem::take(&mut self.batch);
                        self.clipboard.set_files(&paths).await?;
                    }
                }
                Ok(name)
            }
            Received::Clipboard(data) => {
                self.clipboard.set(offer.kind, data).await?;
                Ok(String::new())
            }
        }
    }
}

impl Wire {
    pub async fn open(dc: Arc<RTCDataChannel>) -> Self {
        let (tx, rx) = mpsc::channel(32);
        dc.on_message(Box::new(move |msg| {
            let tx = tx.clone();
            Box::pin(async move {
                let _ = tx.send(msg).await;
            })
        }));
        Self { dc, rx }
    }

    async fn message(&self, value: Value) -> Result<()> {
        let text = value.to_string();
        ensure!(text.len() <= CHUNK, "文件消息过大");
        self.dc.send_text(text).await?;
        Ok(())
    }

    async fn read(&mut self) -> Result<DataChannelMessage> {
        let data = timeout(TIMEOUT, self.rx.recv())
            .await?
            .context("文件通道已断开")?;
        ensure!(data.data.len() <= CHUNK, "数据分片过大");
        Ok(data)
    }

    async fn reply(&mut self, kind: &str) -> Result<Value> {
        let packet = self.read().await?;
        ensure!(packet.is_string, "需要传输状态消息");
        let data: Value = serde_json::from_slice(&packet.data)?;
        ensure!(data["type"] != "error", Cancelled);
        ensure!(data["type"] == kind, "传输顺序异常");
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
        let low = Arc::new(Notify::new());
        let signal = low.clone();
        self.dc.set_buffered_amount_low_threshold(CHUNK).await;
        self.dc
            .on_buffered_amount_low(Box::new(move || {
                signal.notify_one();
                Box::pin(async {})
            }))
            .await;
        let mut written = 0;
        while let Some(block) = source.next_chunk()? {
            while self.dc.buffered_amount().await + block.len() > CHUNK * 2 {
                timeout(TIMEOUT, low.notified()).await?;
            }
            self.dc.send(&block).await?;
            let sent = source.offer.size - source.left;
            progress(sent, source.offer.size);
            // A browser may drain SCTP long before a writable stream reaches disk.
            if flush && sent - written >= 1024 * 1024 && source.left != 0 {
                self.message(json!({"type":"sync"})).await?;
                ensure!(
                    self.reply("written").await?["bytes"] == sent,
                    "接收进度不符"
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
    ) -> Result<String> {
        ensure!(
            receiver.batch.len() < 32 && (receiver.batch.is_empty() || offer.kind == Kind::Copy),
            "一次最多复制 32 个文件"
        );
        let mut target = Incoming::begin(&receiver.root, offer.clone())?;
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
                ensure!(value["type"] == "end", "传输顺序异常");
                break;
            }
            target.push(&packet.data)?;
            progress(target.bytes, offer.size);
        }
        let received = target.finish()?;
        let name = receiver.publish(&offer, received).await?;
        self.message(json!({"type":"saved","name":name})).await?;
        Ok(name)
    }

    async fn handle(&mut self, receiver: &mut Receiver, request: Value) -> Result<()> {
        match request["type"].as_str() {
            Some("send") => {
                self.receive(receiver, serde_json::from_value(request)?, |_, _| {})
                    .await?;
            }
            Some("get") => {
                let file = Outgoing::inbox(
                    &receiver.root,
                    request["name"].as_str().context("缺少文件名")?,
                )?;
                self.send(file, |_, _| {}).await?;
            }
            Some("list") => {
                let mut entries = vec![];
                if receiver.root.try_exists()? {
                    ensure!(
                        !fs::symlink_metadata(&receiver.root)?.is_symlink(),
                        "收件箱不能是链接"
                    );
                    for file in fs::read_dir(&receiver.root)?.take(1024) {
                        let entry = file?;
                        let Some(name) = entry.file_name().to_str().map(String::from) else {
                            continue;
                        };
                        if check_name(&name).is_ok() && entry.file_type()?.is_file() {
                            entries.push(json!({"name":name,"size":entry.metadata()?.len()}));
                        }
                        if entries.len() == 48 {
                            self.message(json!({"type":"items","entries":entries,"more":true}))
                                .await?;
                            entries.clear();
                        }
                    }
                }
                self.message(json!({"type":"items","entries":entries,"more":false}))
                    .await?;
            }
            Some("pull") => {
                for source in receiver.clipboard.read().await? {
                    self.send(source, |_, _| {}).await?;
                }
            }
            _ => bail!("未知文件操作"),
        }
        Ok(())
    }

    pub async fn serve(mut self, root: PathBuf, clipboard: Clipboard) -> Result<()> {
        let mut receiver = Receiver::new(root, clipboard);
        while let Some(request) = self.rx.recv().await {
            if !request.is_string || request.data.len() > CHUNK {
                continue;
            }
            let Ok(value) = serde_json::from_slice::<Value>(&request.data) else {
                continue;
            };
            if matches!(
                value["type"].as_str(),
                Some("error" | "end" | "saved" | "ready")
            ) {
                continue;
            }
            if let Err(error) = self.handle(&mut receiver, value).await {
                receiver.batch.clear();
                // The peer has already finished this exchange. A second error
                // would be interpreted as a response to its next request.
                if error.is::<Cancelled>() {
                    continue;
                }
                if self.dc.ready_state() != RTCDataChannelState::Open {
                    return Ok(());
                }
                eprintln!("内容交换失败，{error}");
                self.message(json!({"type":"error","message":"内容交换失败，请确认文件名、大小、收件箱权限或剪贴板格式"})).await?;
            }
        }
        Ok(())
    }
}

use crate::viewer::{Event, FileInfo, Transfer};

impl Wire {
    pub async fn client(
        mut self,
        root: PathBuf,
        mut commands: mpsc::Receiver<Transfer>,
        events: mpsc::UnboundedSender<Event>,
    ) -> Result<()> {
        let mut receiver = Receiver::new(root, Clipboard::for_viewer());
        while let Some(cmd) = commands.recv().await {
            let mut percent = 0;
            let progress = |bytes: u64, total: u64| {
                let next = (100 * bytes / total.max(1)) as u8;
                if percent != next {
                    percent = next;
                    let _ = events.send(Event::Progress(percent));
                }
            };
            let event = match self.run(&mut receiver, cmd, progress).await {
                Ok(event) => event,
                Err(err) => {
                    receiver.batch.clear();
                    if self.dc.ready_state() != RTCDataChannelState::Open {
                        return Err(err);
                    }
                    let _ = self.message(json!({"type":"error"})).await;
                    Event::Error(err.to_string())
                }
            };
            if events.send(event).is_err() {
                break;
            }
        }
        Ok(())
    }

    async fn run(
        &mut self,
        receiver: &mut Receiver,
        cmd: Transfer,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<Event> {
        let result = match cmd {
            Transfer::List => {
                self.message(json!({"type":"list"})).await?;
                let mut list = Vec::new();
                loop {
                    let data = self.reply("items").await?;
                    let entries: Vec<FileInfo> = serde_json::from_value(data["entries"].clone())?;
                    for file in &entries {
                        check_name(&file.name)?
                    }
                    ensure!(list.len() + entries.len() <= 1024, "收件箱过大");
                    ensure!(data["more"] != true || !entries.is_empty(), "无效收件箱");
                    list.extend(entries);
                    if data["more"] != true {
                        break;
                    }
                }
                return Ok(Event::Items(list));
            }
            Transfer::Upload(path) => {
                let source = Outgoing::local(&path, Kind::File)?;
                let name = source.offer.name.clone();
                self.send(source, progress).await?;
                format!("已发送 {name}")
            }
            Transfer::Download(name) => {
                check_name(&name)?;
                self.message(json!({"type":"get","name":name})).await?;
                let offer: Offer = serde_json::from_value(self.reply("send").await?)?;
                ensure!(
                    offer.kind == Kind::File && offer.name == name,
                    "文件与请求不符"
                );
                let name = self.receive(receiver, offer, progress).await?;
                format!("已保存到 {}", receiver.root.join(name).display())
            }
            Transfer::Pull => {
                self.message(json!({"type":"pull"})).await?;
                loop {
                    let offer: Offer = serde_json::from_value(self.reply("send").await?)?;
                    ensure!(offer.kind != Kind::File, "无效剪贴板格式");
                    let more = offer.more;
                    self.receive(receiver, offer, &mut progress).await?;
                    if !more {
                        break;
                    }
                }
                "已复制到本机剪贴板".into()
            }
            Transfer::Push | Transfer::Paste(_) => {
                let paste = if let Transfer::Paste(id) = cmd {
                    Some(id)
                } else {
                    None
                };
                return self
                    .push(receiver.clipboard.read().await?, paste, progress)
                    .await;
            }
            #[cfg(target_os = "linux")]
            Transfer::Selection { fd, kind, paste } => {
                return self
                    .push(Clipboard::receive(kind, fd).await?, paste, progress)
                    .await;
            }
        };
        Ok(Event::Complete(result))
    }

    async fn push(
        &mut self,
        sources: Vec<Outgoing>,
        paste: Option<u64>,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<Event> {
        for source in sources {
            self.send(source, &mut progress).await?;
        }
        Ok(match paste {
            Some(id) => Event::ClipboardReady(id),
            None => Event::Complete("已发送到远端剪贴板".into()),
        })
    }
}
