use super::*;
use async_trait::async_trait;
use bytes::Bytes;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::{Notify, mpsc, oneshot};
use webrtc::{api::APIBuilder, peer_connection::configuration::RTCConfiguration};

mod automatic;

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
        ensure!(self.is_open(), "closed");
        self.tx
            .send(WirePacket {
                is_string: true,
                data: Bytes::from(text),
            })
            .map_err(|_| anyhow::anyhow!("disconnected"))
    }

    async fn send_binary(&mut self, data: Bytes) -> Result<()> {
        ensure!(self.is_open(), "closed");
        if self.hold_binary {
            *self.link.buffered.lock().unwrap() += data.len();
        }
        self.tx
            .send(WirePacket {
                is_string: false,
                data,
            })
            .map_err(|_| anyhow::anyhow!("disconnected"))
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

/// Plays the host that is asked to tell about its clipboard.
async fn answer_watch(peer: &mut MemoryChannel, answer: &str) {
    let asked: Value = serde_json::from_slice(&peer.recv().await.unwrap().data).unwrap();
    assert_eq!(asked, json!({"type":"watch"}));
    peer.send_text(json!({"type":answer}).to_string())
        .await
        .unwrap();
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

    answer_watch(&mut peer_ch, "error").await;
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
        .send_text(json!({"type":"send","kind":"file","name":"broken.bin","size":4}).to_string())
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

    let err_reply: Value = serde_json::from_slice(&raw_peer.recv().await.unwrap().data).unwrap();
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
async fn clipboard_enforces_thirty_two_item_limit_and_preserves_paste_tokens_across_focus_loss() {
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
    assert!(
        viewer_clip
            .set(Contents::Files(paths.clone()))
            .await
            .is_err()
    );
    paths.pop();
    assert_eq!(paths.len(), 32);
    viewer_clip.set(Contents::Files(paths)).await.unwrap();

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
    cmd_tx
        .send(Transfer::Push(Cause::Paste(active_paste_id)))
        .await
        .unwrap();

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
    let copied = mirrored.read().await.unwrap().unwrap();
    assert_eq!(copied.contents.offers().unwrap().len(), 32);

    // Uninterrupted Paste(2) matches active_paste_id, and Push emits Complete without a token.
    cmd_tx
        .send(Transfer::Push(Cause::Paste(active_paste_id)))
        .await
        .unwrap();
    let second_token = loop {
        match ev_rx.recv().await.unwrap() {
            TransferEvent::Progress { .. } => link.drain_to(0),
            TransferEvent::ClipboardReady(token) => break token,
            other => panic!("unexpected second paste event: {other:?}"),
        }
    };
    assert_eq!(second_token, active_paste_id);

    cmd_tx.send(Transfer::Push(Cause::Menu)).await.unwrap();
    loop {
        match ev_rx.recv().await.unwrap() {
            TransferEvent::Progress { .. } => link.drain_to(0),
            TransferEvent::Complete(msg) => {
                assert_eq!(msg, "Sent to the remote clipboard");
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
        let ready: Value = serde_json::from_slice(&raw_peer.recv().await.unwrap().data).unwrap();
        assert_eq!(ready["type"], "ready");
        raw_peer
            .send_binary(Bytes::from_static(b"x"))
            .await
            .unwrap();
        raw_peer
            .send_text(json!({"type":"end"}).to_string())
            .await
            .unwrap();
        let saved: Value = serde_json::from_slice(&raw_peer.recv().await.unwrap().data).unwrap();
        assert_eq!(saved["type"], "saved");
    }
    // 33rd item must be rejected and clear the batch.
    raw_peer
        .send_text(
            json!({"type":"send","kind":"copy","name":"f32.txt","size":1,"more":false}).to_string(),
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
    let batch_err: Value = serde_json::from_slice(&raw_peer.recv().await.unwrap().data).unwrap();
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
                assert_eq!(msg, "Sent 季度报告.pdf");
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
