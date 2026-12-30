use super::*;
use async_trait::async_trait;
use bytes::Bytes;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::{Notify, mpsc};
use tokio::time::timeout;
use webrtc::data_channel::{RTCDataChannel, data_channel_state::RTCDataChannelState};

const TIMEOUT: Duration = Duration::from_secs(40);

#[derive(Debug)]
struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("对端拒绝或取消传输")
    }
}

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

struct RtcChannel {
    dc: Arc<RTCDataChannel>,
    rx: mpsc::Receiver<WirePacket>,
    low: Arc<Notify>,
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
        Self::from_channel(RtcChannel {
            dc,
            rx,
            low: Arc::new(Notify::new()),
        })
    }

    pub(crate) fn from_channel(channel: impl WireChannel + 'static) -> Self {
        Self {
            channel: Box::new(channel),
        }
    }

    async fn message(&mut self, value: Value) -> Result<()> {
        let text = value.to_string();
        ensure!(text.len() <= CHUNK, "文件消息过大");
        self.channel.send_text(text).await
    }

    async fn read(&mut self) -> Result<WirePacket> {
        let data = timeout(TIMEOUT, self.channel.recv())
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
        on_file: &mut impl FnMut(IncomingFile),
    ) -> Result<()> {
        if request["type"].as_str() != Some("send") {
            ensure!(receiver.batch.is_empty(), "无效的文件批次");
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
                let file = receiver
                    .inbox
                    .open(request["name"].as_str().context("缺少文件名")?)?;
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
            _ => bail!("未知文件操作"),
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
                eprintln!("内容交换失败，{error}");
                self.message(json!({"type":"error","message":"内容交换失败，请确认文件名、大小、收件箱权限或剪贴板格式"}))
                    .await?;
            }
        }
        Ok(())
    }
}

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

    fn step(&mut self, transferred: u64, total: u64) -> Option<TransferEvent> {
        let next = ((u128::from(transferred) * 100) / u128::from(total.max(1))).min(100) as u8;
        if self.percent == Some(next)
            && transferred < total
            && transferred.saturating_sub(self.reported) < 1024 * 1024
        {
            return None;
        }
        self.percent = Some(next);
        self.reported = transferred;
        Some(TransferEvent::Progress {
            name: self.name.clone(),
            transferred,
            total,
            upload: self.upload,
        })
    }
}

impl Wire {
    pub async fn client(
        self,
        root: PathBuf,
        commands: mpsc::Receiver<Transfer>,
        on_event: impl FnMut(TransferEvent) -> bool,
    ) -> Result<()> {
        self.client_with_clipboard(root, Clipboard::for_viewer(), commands, on_event)
            .await
    }

    async fn client_with_clipboard(
        mut self,
        root: PathBuf,
        clipboard: Clipboard,
        mut commands: mpsc::Receiver<Transfer>,
        mut on_event: impl FnMut(TransferEvent) -> bool,
    ) -> Result<()> {
        let mut receiver = Receiver::new(root, clipboard);
        while let Some(cmd) = commands.recv().await {
            let event = match self.run(&mut receiver, cmd, &mut on_event).await {
                Ok(event) => event,
                Err(err) => {
                    receiver.batch.clear();
                    if !self.channel.is_open() {
                        return Err(err);
                    }
                    if !err.is::<Cancelled>() {
                        let _ = self.message(json!({"type":"error"})).await;
                    }
                    TransferEvent::Error(err.to_string())
                }
            };
            if !on_event(event) {
                break;
            }
        }
        Ok(())
    }

    async fn run(
        &mut self,
        receiver: &mut Receiver,
        cmd: Transfer,
        on_event: &mut impl FnMut(TransferEvent) -> bool,
    ) -> Result<TransferEvent> {
        let result = match cmd {
            Transfer::List => {
                self.message(json!({"type":"list"})).await?;
                let mut list = Vec::new();
                loop {
                    let data = self.reply("items").await?;
                    let entries: Vec<FileInfo> = serde_json::from_value(data["entries"].clone())?;
                    for file in &entries {
                        check_name(&file.name)?;
                    }
                    ensure!(list.len() + entries.len() <= INBOX_LIMIT, "收件箱过大");
                    ensure!(data["more"] != true || !entries.is_empty(), "无效收件箱");
                    list.extend(entries);
                    if data["more"] != true {
                        break;
                    }
                }
                return Ok(TransferEvent::Items(list));
            }
            Transfer::Upload(path) => {
                let source = Outgoing::local(&path, Kind::File)?;
                let name = source.offer.name.clone();
                let mut progress = Progress::new(name.clone(), true);
                self.send(source, |sent, total| {
                    if let Some(ev) = progress.step(sent, total) {
                        let _ = on_event(ev);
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
                            let _ = on_event(ev);
                        }
                    })
                    .await?;
                format!("已保存到 {}", receiver.inbox.path().join(saved).display())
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
                            let _ = on_event(ev);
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
                    .push(receiver.clipboard.read().await?, paste, on_event)
                    .await;
            }
            #[cfg(target_os = "linux")]
            Transfer::Selection { fd, kind, paste } => {
                return self
                    .push(Clipboard::receive(kind, fd).await?, paste, on_event)
                    .await;
            }
        };
        Ok(TransferEvent::Complete(result))
    }

    async fn push(
        &mut self,
        sources: Vec<Outgoing>,
        paste: Option<u64>,
        on_event: &mut impl FnMut(TransferEvent) -> bool,
    ) -> Result<TransferEvent> {
        for source in sources {
            let mut progress = Progress::new(source.offer.name.clone(), true);
            self.send(source, |sent, total| {
                if let Some(ev) = progress.step(sent, total) {
                    let _ = on_event(ev);
                }
            })
            .await?;
        }
        Ok(match paste {
            Some(id) => TransferEvent::ClipboardReady(id),
            None => TransferEvent::Complete("已发送到远端剪贴板".into()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    };
    use tokio::sync::oneshot;
    use webrtc::{api::APIBuilder, peer_connection::configuration::RTCConfiguration};

    #[derive(Clone)]
    struct MemoryLink {
        open: Arc<AtomicBool>,
        buffered: Arc<Mutex<usize>>,
        low: Arc<Notify>,
    }

    impl MemoryLink {
        fn drain_to(&self, remaining: usize) {
            *self.buffered.lock().unwrap() = remaining;
            if remaining <= CHUNK {
                self.low.notify_waiters();
            }
        }
    }

    struct MemoryChannel {
        tx: mpsc::UnboundedSender<WirePacket>,
        rx: mpsc::UnboundedReceiver<WirePacket>,
        link: MemoryLink,
        hold_binary: bool,
        send_limit: usize,
    }

    #[async_trait]
    impl WireChannel for MemoryChannel {
        fn is_open(&self) -> bool {
            self.link.open.load(Ordering::Relaxed)
        }

        fn send_limit(&self) -> usize {
            self.send_limit
        }

        async fn arm_backpressure(&mut self) {}

        async fn buffered_amount(&mut self) -> usize {
            if self.hold_binary {
                *self.link.buffered.lock().unwrap()
            } else {
                0
            }
        }

        async fn wait_buffered_low(&mut self) -> Result<()> {
            timeout(TIMEOUT, self.link.low.notified()).await?;
            Ok(())
        }

        async fn send_text(&mut self, text: String) -> Result<()> {
            ensure!(self.is_open(), "文件通道已关闭");
            self.tx
                .send(WirePacket {
                    is_string: true,
                    data: Bytes::from(text),
                })
                .map_err(|_| anyhow::anyhow!("文件通道已断开"))
        }

        async fn send_binary(&mut self, data: Bytes) -> Result<()> {
            ensure!(self.is_open(), "文件通道已关闭");
            if self.hold_binary {
                *self.link.buffered.lock().unwrap() += data.len();
            }
            self.tx
                .send(WirePacket {
                    is_string: false,
                    data,
                })
                .map_err(|_| anyhow::anyhow!("文件通道已断开"))
        }

        async fn recv(&mut self) -> Option<WirePacket> {
            self.rx.recv().await
        }
    }

    fn memory_pair(hold_left_binary: bool) -> (MemoryChannel, MemoryChannel, MemoryLink) {
        let (a_tx, b_rx) = mpsc::unbounded_channel();
        let (b_tx, a_rx) = mpsc::unbounded_channel();
        let link = MemoryLink {
            open: Arc::new(AtomicBool::new(true)),
            buffered: Arc::new(Mutex::new(0)),
            low: Arc::new(Notify::new()),
        };
        let left = MemoryChannel {
            tx: a_tx,
            rx: a_rx,
            link: link.clone(),
            hold_binary: hold_left_binary,
            send_limit: CHUNK * 2,
        };
        let right = MemoryChannel {
            tx: b_tx,
            rx: b_rx,
            link: link.clone(),
            hold_binary: false,
            send_limit: CHUNK * 2,
        };
        (left, right, link)
    }

    #[tokio::test]
    async fn pipelined_sync_checkpoints_are_each_answered_with_the_written_size() {
        let dir = tempfile::tempdir().unwrap();
        let host_inbox = dir.path().join("host");

        let (mut raw_peer, host_ch, _) = memory_pair(false);
        let (files_tx, mut files_rx) = mpsc::unbounded_channel();
        let host_dir = host_inbox.clone();
        let serve_task = tokio::spawn(async move {
            Wire::from_channel(host_ch)
                .serve(host_dir, Clipboard::memory(), move |file| {
                    let _ = files_tx.send(file);
                })
                .await
        });

        let chunk = Bytes::from(vec![0x5a; CHUNK]);
        let total = (CHUNK * 4) as u64;
        raw_peer
            .send_text(
                json!({"type":"send","kind":"file","name":"streamed.bin","size":total}).to_string(),
            )
            .await
            .unwrap();
        let ready: Value = serde_json::from_slice(&raw_peer.recv().await.unwrap().data).unwrap();
        assert_eq!(ready, json!({"type":"ready","sync":true}));

        // Pipeline 3 chunks with 3 sync checkpoints in flight before reading acknowledgements.
        for _ in 0..3 {
            raw_peer.send_binary(chunk.clone()).await.unwrap();
            raw_peer
                .send_text(json!({"type":"sync"}).to_string())
                .await
                .unwrap();
        }
        for i in 1..=3u64 {
            let ack: Value = serde_json::from_slice(&raw_peer.recv().await.unwrap().data).unwrap();
            assert_eq!(ack, json!({"type":"written","bytes": i * CHUNK as u64}));
        }
        raw_peer.send_binary(chunk).await.unwrap();
        raw_peer
            .send_text(json!({"type":"end"}).to_string())
            .await
            .unwrap();
        let saved: Value = serde_json::from_slice(&raw_peer.recv().await.unwrap().data).unwrap();
        assert_eq!(saved, json!({"type":"saved","name":"streamed.bin"}));
        let landed = files_rx.recv().await.unwrap();
        assert_eq!(landed.bytes, total);
        drop(raw_peer);
        serve_task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn an_upload_pauses_at_the_send_limit_of_its_channel_until_it_drains() {
        for limit in [2, 4] {
            upload_past_the_send_limit(limit).await;
        }
    }

    async fn upload_past_the_send_limit(limit: usize) {
        let dir = tempfile::tempdir().unwrap();
        let viewer_inbox = dir.path().join("viewer");
        let source_file = dir.path().join("buffered.bin");
        fs::write(&source_file, vec![0x33; CHUNK * (limit + 1)]).unwrap();
        let (mut client_ch, mut peer_ch, link) = memory_pair(true);
        client_ch.send_limit = CHUNK * limit;
        let (cmd_tx, cmd_rx) = mpsc::channel(4);
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
        let client_task = tokio::spawn(async move {
            Wire::from_channel(client_ch)
                .client_with_clipboard(viewer_inbox, Clipboard::memory(), cmd_rx, move |ev| {
                    ev_tx.send(ev).is_ok()
                })
                .await
        });

        cmd_tx.send(Transfer::Upload(source_file)).await.unwrap();
        let send_hdr: Value = serde_json::from_slice(&peer_ch.recv().await.unwrap().data).unwrap();
        assert_eq!(send_hdr["type"], "send");
        peer_ch
            .send_text(json!({"type":"ready","sync":true}).to_string())
            .await
            .unwrap();

        for _ in 0..limit {
            assert!(!peer_ch.recv().await.unwrap().is_string);
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(25), peer_ch.recv())
                .await
                .is_err(),
            "a chunk passed the limit of {limit} unacknowledged chunks"
        );

        link.drain_to(CHUNK);
        let last = peer_ch.recv().await.unwrap();
        assert!(!last.is_string && last.data.len() == CHUNK);
        let end: Value = serde_json::from_slice(&peer_ch.recv().await.unwrap().data).unwrap();
        assert_eq!(end["type"], "end");
        peer_ch
            .send_text(json!({"type":"saved","name":"buffered.bin"}).to_string())
            .await
            .unwrap();

        while let Some(ev) = ev_rx.recv().await {
            if matches!(ev, TransferEvent::Complete(_)) {
                break;
            }
        }
        drop(cmd_tx);
        client_task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn write_errors_and_aborted_pipelined_uploads_keep_channel_usable() {
        let dir = tempfile::tempdir().unwrap();
        let real_inbox = dir.path().join("real_inbox");
        fs::create_dir(&real_inbox).unwrap();
        let viewer_inbox = dir.path().join("viewer_inbox");

        // 1) Symlinked destination inbox rejects write cleanly and allows subsequent recovery.
        #[cfg(unix)]
        {
            let linked_inbox = dir.path().join("linked_inbox");
            std::os::unix::fs::symlink(&real_inbox, &linked_inbox).unwrap();
            let src = dir.path().join("note.txt");
            fs::write(&src, b"hello").unwrap();

            let (client_ch, host_ch, _) = memory_pair(false);
            let (cmd_tx, cmd_rx) = mpsc::channel(4);
            let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
            let host_task = tokio::spawn(async move {
                Wire::from_channel(host_ch)
                    .serve(linked_inbox, Clipboard::memory(), |_| {})
                    .await
            });
            let v_dir = viewer_inbox.clone();
            let client_task = tokio::spawn(async move {
                Wire::from_channel(client_ch)
                    .client_with_clipboard(v_dir, Clipboard::memory(), cmd_rx, move |ev| {
                        ev_tx.send(ev).is_ok()
                    })
                    .await
            });
            cmd_tx.send(Transfer::Upload(src)).await.unwrap();
            let ev = ev_rx.recv().await.unwrap();
            assert!(matches!(ev, TransferEvent::Error(_)), "got {ev:?}");
            assert!(fs::read_dir(&real_inbox).unwrap().next().is_none());
            drop(cmd_tx);
            client_task.await.unwrap().unwrap();
            host_task.await.unwrap().unwrap();
        }

        // 2) An oversized/invalid chunk followed by pipelined sync frames must not emit extra
        // error replies that poison the next list request on the same channel.
        let (mut raw_peer, host_ch, _) = memory_pair(false);
        let host_dir = real_inbox.clone();
        let serve_task = tokio::spawn(async move {
            Wire::from_channel(host_ch)
                .serve(host_dir, Clipboard::memory(), |_| {})
                .await
        });
        raw_peer
            .send_text(
                json!({"type":"send","kind":"file","name":"broken.bin","size":4}).to_string(),
            )
            .await
            .unwrap();
        let ready: Value = serde_json::from_slice(&raw_peer.recv().await.unwrap().data).unwrap();
        assert_eq!(ready["type"], "ready");

        // Overflow declared 4-byte size while two pipelined sync frames are already in flight.
        raw_peer
            .send_binary(Bytes::from_static(b"01234567"))
            .await
            .unwrap();
        raw_peer
            .send_text(json!({"type":"sync"}).to_string())
            .await
            .unwrap();
        raw_peer
            .send_text(json!({"type":"sync"}).to_string())
            .await
            .unwrap();
        raw_peer
            .send_text(json!({"type":"end"}).to_string())
            .await
            .unwrap();

        let err_reply: Value =
            serde_json::from_slice(&raw_peer.recv().await.unwrap().data).unwrap();
        assert_eq!(err_reply["type"], "error");
        assert!(fs::read_dir(&real_inbox).unwrap().next().is_none());

        fs::write(real_inbox.join("clean.txt"), b"ok").unwrap();
        raw_peer
            .send_text(json!({"type":"list"}).to_string())
            .await
            .unwrap();
        let items: Value = serde_json::from_slice(&raw_peer.recv().await.unwrap().data).unwrap();
        assert_eq!(
            items,
            json!({"type":"items","entries":[{"name":"clean.txt","size":2}],"more":false})
        );
        drop(raw_peer);
        serve_task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn clipboard_enforces_thirty_two_item_limit_and_preserves_paste_tokens_across_focus_loss()
    {
        let dir = tempfile::tempdir().unwrap();
        let src_dir = dir.path().join("src");
        let host_inbox = dir.path().join("host_inbox");
        let viewer_inbox = dir.path().join("viewer_inbox");
        fs::create_dir_all(&src_dir).unwrap();

        let mut paths: Vec<PathBuf> = (0..33)
            .map(|i| {
                let p = src_dir.join(format!("clip_{i:02}.txt"));
                fs::write(&p, format!("item-{i}").repeat(2048)).unwrap();
                p
            })
            .collect();

        let mut viewer_clip = Clipboard::memory();
        assert!(viewer_clip.set_files(&paths).await.is_err());
        paths.pop();
        assert_eq!(paths.len(), 32);
        viewer_clip.set_files(&paths).await.unwrap();

        // 1) Delayed Paste(1) held by send backpressure while focus loss advances active paste_id
        // to 2: remote clipboard still receives all 32 files, and ClipboardReady(1) identifies the
        // stale token so paste synthesis is skipped until Paste(2) completes.
        let (client_ch, host_ch, link) = memory_pair(true);
        let (cmd_tx, cmd_rx) = mpsc::channel(4);
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
        let host_clip = Clipboard::memory();
        let host_clip_verify = host_clip.share_memory();
        let host_dir = host_inbox.clone();
        let host_task = tokio::spawn(async move {
            Wire::from_channel(host_ch)
                .serve(host_dir, host_clip, |_| {})
                .await
        });
        let v_dir = viewer_inbox.clone();
        let client_task = tokio::spawn(async move {
            Wire::from_channel(client_ch)
                .client_with_clipboard(v_dir, viewer_clip, cmd_rx, move |ev| ev_tx.send(ev).is_ok())
                .await
        });

        let mut active_paste_id = 1u64;
        cmd_tx.send(Transfer::Paste(active_paste_id)).await.unwrap();

        // Wait until the first progress event proves the paste transfer is mid-flight, then
        // simulate window focus loss advancing active_paste_id before draining the channel.
        let first_ev = ev_rx.recv().await.unwrap();
        assert!(matches!(
            first_ev,
            TransferEvent::Progress { upload: true, .. }
        ));
        active_paste_id = active_paste_id.wrapping_add(1);
        link.drain_to(0);

        let completed_token = loop {
            match ev_rx.recv().await.unwrap() {
                TransferEvent::Progress { .. } => link.drain_to(0),
                TransferEvent::ClipboardReady(token) => break token,
                other => panic!("unexpected paste event: {other:?}"),
            }
        };
        assert_eq!(completed_token, 1);
        assert_ne!(completed_token, active_paste_id);

        let mut mirrored = host_clip_verify;
        assert_eq!(mirrored.read().await.unwrap().len(), 32);

        // Uninterrupted Paste(2) matches active_paste_id, and Push emits Complete without a token.
        cmd_tx.send(Transfer::Paste(active_paste_id)).await.unwrap();
        let second_token = loop {
            match ev_rx.recv().await.unwrap() {
                TransferEvent::Progress { .. } => link.drain_to(0),
                TransferEvent::ClipboardReady(token) => break token,
                other => panic!("unexpected second paste event: {other:?}"),
            }
        };
        assert_eq!(second_token, active_paste_id);

        cmd_tx.send(Transfer::Push).await.unwrap();
        loop {
            match ev_rx.recv().await.unwrap() {
                TransferEvent::Progress { .. } => link.drain_to(0),
                TransferEvent::Complete(msg) => {
                    assert_eq!(msg, "已发送到远端剪贴板");
                    break;
                }
                other => panic!("unexpected push event: {other:?}"),
            }
        }
        drop(cmd_tx);
        client_task.await.unwrap().unwrap();
        host_task.await.unwrap().unwrap();

        // 2) Inbound peer streaming > 32 Kind::Copy items or abandoning a multi-file batch mid-way
        // is rejected and clears the batch cleanly.
        let (mut raw_peer, host_ch, _) = memory_pair(false);
        let serve_inbox = dir.path().join("batch_guard_inbox");
        let serve_task = tokio::spawn(async move {
            Wire::from_channel(host_ch)
                .serve(serve_inbox, Clipboard::memory(), |_| {})
                .await
        });

        for i in 0..32 {
            raw_peer
                .send_text(
                    json!({"type":"send","kind":"copy","name":format!("f{i}.txt"),"size":1,"more":true})
                        .to_string(),
                )
                .await
                .unwrap();
            let ready: Value =
                serde_json::from_slice(&raw_peer.recv().await.unwrap().data).unwrap();
            assert_eq!(ready["type"], "ready");
            raw_peer
                .send_binary(Bytes::from_static(b"x"))
                .await
                .unwrap();
            raw_peer
                .send_text(json!({"type":"end"}).to_string())
                .await
                .unwrap();
            let saved: Value =
                serde_json::from_slice(&raw_peer.recv().await.unwrap().data).unwrap();
            assert_eq!(saved["type"], "saved");
        }
        // 33rd item must be rejected and clear the batch.
        raw_peer
            .send_text(
                json!({"type":"send","kind":"copy","name":"f32.txt","size":1,"more":false})
                    .to_string(),
            )
            .await
            .unwrap();
        let err: Value = serde_json::from_slice(&raw_peer.recv().await.unwrap().data).unwrap();
        assert_eq!(err["type"], "error");

        // Starting a new incomplete batch (more: true) and switching to list must also fail and reset.
        raw_peer
            .send_text(
                json!({"type":"send","kind":"copy","name":"dangling.txt","size":1,"more":true})
                    .to_string(),
            )
            .await
            .unwrap();
        let _ = raw_peer.recv().await.unwrap();
        raw_peer
            .send_binary(Bytes::from_static(b"y"))
            .await
            .unwrap();
        raw_peer
            .send_text(json!({"type":"end"}).to_string())
            .await
            .unwrap();
        let _ = raw_peer.recv().await.unwrap();

        raw_peer
            .send_text(json!({"type":"list"}).to_string())
            .await
            .unwrap();
        let batch_err: Value =
            serde_json::from_slice(&raw_peer.recv().await.unwrap().data).unwrap();
        assert_eq!(batch_err["type"], "error");

        drop(raw_peer);
        serve_task.await.unwrap().unwrap();
    }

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
                .serve(host_dir, Clipboard::for_viewer(), move |file| {
                    let _ = host_ev_tx.send(file);
                })
                .await
        });
        let viewer_dir = viewer_inbox.clone();
        let viewer_task = tokio::spawn(async move {
            viewer_wire
                .client(viewer_dir, cmd_rx, move |ev| viewer_ev_tx.send(ev).is_ok())
                .await
        });

        cmd_tx.send(Transfer::Upload(source_path)).await.unwrap();
        let mut upload_progress = Vec::new();
        loop {
            match tokio::time::timeout(Duration::from_secs(5), viewer_ev_rx.recv())
                .await
                .unwrap()
                .unwrap()
            {
                TransferEvent::Progress {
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
                TransferEvent::Complete(msg) => {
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
        assert_eq!(received.name, "季度报告 (1).pdf");
        assert_eq!(received.bytes, payload.len() as u64);
        assert_eq!(received.path, host_inbox.join("季度报告 (1).pdf"));
        assert_eq!(fs::read(&received.path).unwrap(), payload);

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
                TransferEvent::Progress {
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
                TransferEvent::Complete(_) => break,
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
            Some(TransferEvent::Error(_))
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

        let Some(TransferEvent::Progress {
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
        let Some(TransferEvent::Progress { transferred, .. }) = progress.step(1040 * 1024, total)
        else {
            panic!("expected 1 MiB step progress within same percent bucket");
        };
        assert_eq!(transferred, 1040 * 1024);

        let Some(TransferEvent::Progress { transferred, .. }) = progress.step(total, total) else {
            panic!("expected final completion progress");
        };
        assert_eq!(transferred, total);
    }
}
