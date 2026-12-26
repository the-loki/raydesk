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
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            clipboard: Clipboard::new(),
            batch: vec![],
        }
    }
    fn publish(&mut self, offer: &Offer, received: Received) -> Result<String> {
        match received {
            Received::File(path) => {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if offer.kind == Kind::Copy {
                    self.batch.push(path);
                    if !offer.more {
                        let paths = std::mem::take(&mut self.batch);
                        self.clipboard.set_files(&paths)?;
                    }
                }
                Ok(name)
            }
            Received::Clipboard(data) => {
                self.clipboard.set(offer.kind, data)?;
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
        ensure!(data["type"] == kind, "对端拒绝或取消传输");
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
        self.reply("ready").await?;
        // Remote channels attach their SCTP stream after the data-channel callback.
        let low = Arc::new(Notify::new());
        let signal = low.clone();
        self.dc.set_buffered_amount_low_threshold(64 * 1024).await;
        self.dc
            .on_buffered_amount_low(Box::new(move || {
                signal.notify_one();
                Box::pin(async {})
            }))
            .await;
        while let Some(block) = source.next_chunk()? {
            while self.dc.buffered_amount().await + block.len() > 256 * 1024 {
                timeout(TIMEOUT, low.notified()).await?;
            }
            self.dc.send(&block).await?;
            progress(source.offer.size - source.left, source.offer.size);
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
        self.message(json!({"type":"ready"})).await?;
        loop {
            let packet = self.read().await?;
            if packet.is_string {
                let value: Value = serde_json::from_slice(&packet.data)?;
                ensure!(value["type"] == "end", "传输已取消");
                break;
            }
            target.push(&packet.data)?;
            progress(target.bytes, offer.size);
        }
        let received = target.finish()?;
        let name = receiver.publish(&offer, received)?;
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
                for source in receiver.clipboard.read()? {
                    self.send(source, |_, _| {}).await?;
                }
            }
            _ => bail!("未知文件操作"),
        }
        Ok(())
    }

    pub async fn serve(mut self, root: PathBuf) -> Result<()> {
        let mut receiver = Receiver::new(root);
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
