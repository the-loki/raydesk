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
    ) -> Result<(String, Option<PathBuf>)> {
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
        let (name, saved) = receiver.publish(&offer, received).await?;
        self.message(json!({"type":"saved","name":name})).await?;
        Ok((name, saved))
    }

    async fn handle(
        &mut self,
        receiver: &mut Receiver,
        request: Value,
        events: &mpsc::UnboundedSender<crate::host::HostEvent>,
    ) -> Result<()> {
        match request["type"].as_str() {
            Some("send") => {
                let offer: Offer = serde_json::from_value(request)?;
                let bytes = offer.size;
                let (name, saved) = self.receive(receiver, offer, |_, _| {}).await?;
                if let Some(path) = saved {
                    let _ = events.send(crate::host::HostEvent::FileReceived { name, bytes, path });
                }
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

    pub async fn serve(
        mut self,
        root: PathBuf,
        clipboard: Clipboard,
        events: mpsc::UnboundedSender<crate::host::HostEvent>,
    ) -> Result<()> {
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
            if let Err(error) = self.handle(&mut receiver, value, &events).await {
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

struct Progress {
    name: String,
    upload: bool,
    percent: Option<u8>,
    reported: u64,
}

impl Progress {
    fn new(name: impl Into<String>, upload: bool) -> Self {
        Self {
            name: name.into(),
            upload,
            percent: None,
            reported: 0,
        }
    }

    fn step(&mut self, transferred: u64, total: u64) -> Option<Event> {
        let next = ((u128::from(transferred) * 100) / u128::from(total.max(1))).min(100) as u8;
        if self.percent == Some(next)
            && transferred < total
            && transferred.saturating_sub(self.reported) < 1024 * 1024
        {
            return None;
        }
        self.percent = Some(next);
        self.reported = transferred;
        Some(Event::Progress {
            name: self.name.clone(),
            transferred,
            total,
            upload: self.upload,
        })
    }
}

impl Wire {
    pub async fn client(
        mut self,
        root: PathBuf,
        mut commands: mpsc::Receiver<Transfer>,
        events: mpsc::UnboundedSender<Event>,
    ) -> Result<()> {
        let mut receiver = Receiver::new(root, Clipboard::for_viewer());
        while let Some(cmd) = commands.recv().await {
            let event = match self.run(&mut receiver, cmd, &events).await {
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
        events: &mpsc::UnboundedSender<Event>,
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
                let mut progress = Progress::new(name.clone(), true);
                self.send(source, |sent, total| {
                    if let Some(ev) = progress.step(sent, total) {
                        let _ = events.send(ev);
                    }
                })
                .await?;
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
                let mut progress = Progress::new(offer.name.clone(), false);
                let (saved, _) = self
                    .receive(receiver, offer, |received, total| {
                        if let Some(ev) = progress.step(received, total) {
                            let _ = events.send(ev);
                        }
                    })
                    .await?;
                format!("已保存到 {}", receiver.root.join(saved).display())
            }
            Transfer::Pull => {
                self.message(json!({"type":"pull"})).await?;
                loop {
                    let offer: Offer = serde_json::from_value(self.reply("send").await?)?;
                    ensure!(offer.kind != Kind::File, "无效剪贴板格式");
                    let more = offer.more;
                    let mut progress = Progress::new(offer.name.clone(), false);
                    self.receive(receiver, offer, |received, total| {
                        if let Some(ev) = progress.step(received, total) {
                            let _ = events.send(ev);
                        }
                    })
                    .await?;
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
                    .push(receiver.clipboard.read().await?, paste, events)
                    .await;
            }
            #[cfg(target_os = "linux")]
            Transfer::Selection { fd, kind, paste } => {
                return self
                    .push(Clipboard::receive(kind, fd).await?, paste, events)
                    .await;
            }
        };
        Ok(Event::Complete(result))
    }

    async fn push(
        &mut self,
        sources: Vec<Outgoing>,
        paste: Option<u64>,
        events: &mpsc::UnboundedSender<Event>,
    ) -> Result<Event> {
        for source in sources {
            let mut progress = Progress::new(source.offer.name.clone(), true);
            self.send(source, |sent, total| {
                if let Some(ev) = progress.step(sent, total) {
                    let _ = events.send(ev);
                }
            })
            .await?;
        }
        Ok(match paste {
            Some(id) => Event::ClipboardReady(id),
            None => Event::Complete("已发送到远端剪贴板".into()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::HostEvent;
    use tokio::sync::oneshot;
    use webrtc::{api::APIBuilder, peer_connection::configuration::RTCConfiguration};

    async fn channel_pair() -> (
        Arc<webrtc::peer_connection::RTCPeerConnection>,
        Arc<webrtc::peer_connection::RTCPeerConnection>,
        Wire,
        Wire,
    ) {
        let api = APIBuilder::new().build();
        let left = Arc::new(
            api.new_peer_connection(RTCConfiguration::default())
                .await
                .unwrap(),
        );
        let right = Arc::new(
            api.new_peer_connection(RTCConfiguration::default())
                .await
                .unwrap(),
        );
        let (incoming_tx, incoming_rx) = oneshot::channel();
        let mut incoming_slot = Some(incoming_tx);
        right.on_data_channel(Box::new(move |dc| {
            let tx = incoming_slot.take();
            Box::pin(async move {
                if let Some(tx) = tx {
                    let _ = tx.send(Wire::open(dc).await);
                }
            })
        }));
        let dc = left.create_data_channel("files", None).await.unwrap();
        let (open_tx, open_rx) = oneshot::channel();
        let mut open_slot = Some(open_tx);
        dc.on_open(Box::new(move || {
            if let Some(open_tx) = open_slot.take() {
                let _ = open_tx.send(());
            }
            Box::pin(async {})
        }));
        let left_wire = Wire::open(dc).await;

        let offer = left.create_offer(None).await.unwrap();
        let mut gather_left = left.gathering_complete_promise().await;
        left.set_local_description(offer).await.unwrap();
        let _ = gather_left.recv().await;
        right
            .set_remote_description(left.local_description().await.unwrap())
            .await
            .unwrap();
        let answer = right.create_answer(None).await.unwrap();
        let mut gather_right = right.gathering_complete_promise().await;
        right.set_local_description(answer).await.unwrap();
        let _ = gather_right.recv().await;
        left.set_remote_description(right.local_description().await.unwrap())
            .await
            .unwrap();

        open_rx.await.unwrap();
        let right_wire = incoming_rx.await.unwrap();
        (left, right, left_wire, right_wire)
    }

    #[tokio::test]
    async fn file_upload_and_download_report_directional_byte_progress_and_notify_host_inbox() {
        let dir = tempfile::tempdir().unwrap();
        let viewer_inbox = dir.path().join("viewer_inbox");
        let host_inbox = dir.path().join("host_inbox");
        fs::create_dir_all(&viewer_inbox).unwrap();
        fs::create_dir_all(&host_inbox).unwrap();
        fs::write(host_inbox.join("季度报告.pdf"), b"older").unwrap();

        let payload: Vec<u8> = (0..65_543).map(|i| (i % 251) as u8).collect();
        let source_path = dir.path().join("季度报告.pdf");
        fs::write(&source_path, &payload).unwrap();

        let (viewer_pc, host_pc, viewer_wire, host_wire) = channel_pair().await;
        let (cmd_tx, cmd_rx) = mpsc::channel(8);
        let (viewer_ev_tx, mut viewer_ev_rx) = mpsc::unbounded_channel();
        let (host_ev_tx, mut host_ev_rx) = mpsc::unbounded_channel();

        let host_dir = host_inbox.clone();
        let host_task = tokio::spawn(async move {
            host_wire
                .serve(host_dir, Clipboard::for_viewer(), host_ev_tx)
                .await
        });
        let viewer_dir = viewer_inbox.clone();
        let viewer_task =
            tokio::spawn(async move { viewer_wire.client(viewer_dir, cmd_rx, viewer_ev_tx).await });

        cmd_tx.send(Transfer::Upload(source_path)).await.unwrap();
        let mut upload_progress = Vec::new();
        loop {
            match tokio::time::timeout(Duration::from_secs(5), viewer_ev_rx.recv())
                .await
                .unwrap()
                .unwrap()
            {
                Event::Progress {
                    name,
                    transferred,
                    total,
                    upload,
                } => {
                    assert_eq!(name, "季度报告.pdf");
                    assert_eq!(total, payload.len() as u64);
                    assert!(upload);
                    upload_progress.push(transferred);
                }
                Event::Complete(msg) => {
                    assert_eq!(msg, "已发送 季度报告.pdf");
                    break;
                }
                other => panic!("unexpected upload event: {other:?}"),
            }
        }
        assert!(upload_progress.len() >= 4, "{upload_progress:?}");
        assert!(upload_progress.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(upload_progress.last().copied(), Some(payload.len() as u64));

        let received = tokio::time::timeout(Duration::from_secs(2), host_ev_rx.recv())
            .await
            .unwrap()
            .unwrap();
        let HostEvent::FileReceived { name, bytes, path } = received else {
            panic!("expected FileReceived, got {received:?}");
        };
        assert_eq!(name, "季度报告 (1).pdf");
        assert_eq!(bytes, payload.len() as u64);
        assert_eq!(path, host_inbox.join("季度报告 (1).pdf"));
        assert_eq!(fs::read(&path).unwrap(), payload);

        cmd_tx
            .send(Transfer::Download("季度报告 (1).pdf".into()))
            .await
            .unwrap();
        let mut download_progress = Vec::new();
        loop {
            match tokio::time::timeout(Duration::from_secs(5), viewer_ev_rx.recv())
                .await
                .unwrap()
                .unwrap()
            {
                Event::Progress {
                    name,
                    transferred,
                    total,
                    upload,
                } => {
                    assert_eq!(name, "季度报告 (1).pdf");
                    assert_eq!(total, payload.len() as u64);
                    assert!(!upload);
                    download_progress.push(transferred);
                }
                Event::Complete(_) => break,
                other => panic!("unexpected download event: {other:?}"),
            }
        }
        assert!(download_progress.len() >= 4, "{download_progress:?}");
        assert!(download_progress.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(
            download_progress.last().copied(),
            Some(payload.len() as u64)
        );
        assert_eq!(
            fs::read(viewer_inbox.join("季度报告 (1).pdf")).unwrap(),
            payload
        );
        assert!(host_ev_rx.try_recv().is_err());

        cmd_tx
            .send(Transfer::Upload(dir.path().join(".hidden")))
            .await
            .unwrap();
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(2), viewer_ev_rx.recv())
                .await
                .unwrap(),
            Some(Event::Error(_))
        ));
        assert!(host_ev_rx.try_recv().is_err());

        drop(cmd_tx);
        viewer_task.abort();
        host_task.abort();
        let _ = viewer_pc.close().await;
        let _ = host_pc.close().await;
    }

    #[test]
    fn progress_throttles_sub_percent_chunks_until_one_megabyte_or_completion() {
        let total = 500 * 1024 * 1024;
        let mut progress = Progress::new("archive.tar", true);

        let Some(Event::Progress {
            name,
            transferred,
            total: reported_total,
            upload,
        }) = progress.step(16 * 1024, total)
        else {
            panic!("expected initial chunk progress");
        };
        assert_eq!(name, "archive.tar");
        assert_eq!(transferred, 16 * 1024);
        assert_eq!(reported_total, total);
        assert!(upload);

        assert!(progress.step(512 * 1024, total).is_none());
        let Some(Event::Progress { transferred, .. }) = progress.step(1040 * 1024, total) else {
            panic!("expected 1 MiB step progress within same percent bucket");
        };
        assert_eq!(transferred, 1040 * 1024);

        let Some(Event::Progress { transferred, .. }) = progress.step(total, total) else {
            panic!("expected final completion progress");
        };
        assert_eq!(transferred, total);
    }
}
