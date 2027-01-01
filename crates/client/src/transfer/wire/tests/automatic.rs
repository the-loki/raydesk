//! The clipboard exchange that nobody asks for.
use super::*;

/// Long enough for everything that is going to happen.
const QUIET: Duration = Duration::from_millis(150);

/// Two computers with a clipboard each, and the one here controls the one there.
struct Pair {
    here: Clipboard,
    there: Clipboard,
    commands: mpsc::Sender<Transfer>,
    events: mpsc::UnboundedReceiver<TransferEvent>,
    dir: tempfile::TempDir,
}

impl Pair {
    fn connect() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (here, there) = (Clipboard::memory(), Clipboard::memory());
        let (client_ch, host_ch, _) = memory_pair(false);
        let (commands, cmd_rx) = mpsc::channel(8);
        let (ev_tx, events) = mpsc::unbounded_channel();
        let host = Wire::from_channel(host_ch);
        tokio::spawn(host.serve(dir.path().join("there"), there.share_memory(), |_| {}));
        let viewer = Wire::from_channel(client_ch);
        let (inbox, clipboard) = (dir.path().join("here"), here.share_memory());
        tokio::spawn(
            viewer
                .client_with_clipboard(inbox, clipboard, cmd_rx, move |ev| ev_tx.send(ev).is_ok()),
        );
        Self {
            here,
            there,
            commands,
            events,
            dir,
        }
    }

    async fn push(&self, cause: Cause) {
        self.commands.send(Transfer::Push(cause)).await.unwrap();
    }

    /// What happened until nothing more does.
    async fn events(&mut self) -> Vec<TransferEvent> {
        let mut all = Vec::new();
        while let Ok(Some(event)) = timeout(QUIET, self.events.recv()).await {
            all.push(event);
        }
        all
    }

    fn file(&self, name: &str, size: usize) -> Contents {
        let path = self.dir.path().join(name);
        fs::write(&path, vec![7; size]).unwrap();
        Contents::Files(vec![path])
    }
}

fn text(text: &str) -> Contents {
    Contents::Memory(Kind::Text, text.as_bytes().to_vec())
}

fn read_text(copied: Option<Copied>) -> String {
    match copied.map(|copied| copied.contents) {
        Some(Contents::Memory(Kind::Text, data)) => String::from_utf8(data).unwrap(),
        _ => panic!("the clipboard has no text"),
    }
}

fn read_files(copied: Option<Copied>) -> Vec<PathBuf> {
    match copied.map(|copied| copied.contents) {
        Some(Contents::Files(paths)) => paths,
        _ => panic!("the clipboard has no files"),
    }
}

#[tokio::test]
async fn a_secret_stays_where_it_is_until_someone_pastes_it() {
    let mut pair = Pair::connect();
    pair.here.set(text("public")).await.unwrap();
    pair.events().await;
    pair.there.set_secret(text("password there"));
    assert_eq!(pair.events().await, [TransferEvent::RemoteCopied]);
    assert_eq!(read_text(pair.here.read().await.unwrap()), "public");

    pair.here.set_secret(text("password here"));
    pair.push(Cause::Return).await;
    assert_eq!(pair.events().await, []);
    assert_eq!(
        read_text(pair.there.read().await.unwrap()),
        "password there"
    );
    pair.push(Cause::Paste(1)).await;
    pair.events().await;
    assert_eq!(read_text(pair.there.read().await.unwrap()), "password here");
}

#[tokio::test]
async fn what_is_copied_there_is_here_without_asking() {
    let mut pair = Pair::connect();
    pair.events().await;
    for copied in ["first", "second"] {
        pair.there.set(text(copied)).await.unwrap();
        assert_eq!(pair.events().await, [TransferEvent::RemoteCopied]);
        assert_eq!(read_text(pair.here.read().await.unwrap()), copied);
    }
}

#[tokio::test]
async fn what_is_copied_here_is_there_after_the_return_and_does_not_come_back() {
    let mut pair = Pair::connect();
    pair.here.set(text("from here")).await.unwrap();
    pair.push(Cause::Return).await;
    assert_eq!(pair.events().await, []);
    assert_eq!(read_text(pair.there.read().await.unwrap()), "from here");

    // Nothing was copied here since, so what was copied there stays.
    pair.there.set(text("from there")).await.unwrap();
    assert_eq!(pair.events().await, [TransferEvent::RemoteCopied]);
    pair.push(Cause::Return).await;
    assert_eq!(pair.events().await, []);
    assert_eq!(read_text(pair.there.read().await.unwrap()), "from there");
}

#[tokio::test]
async fn the_same_contents_are_newer_when_someone_copies_them_again() {
    let mut pair = Pair::connect();
    pair.here.set(text("same")).await.unwrap();
    pair.push(Cause::Return).await;
    pair.events().await;
    // Clipboard managers do this right away.
    pair.there.set(text("same")).await.unwrap();
    assert_eq!(pair.events().await, []);

    let mut changes = pair.here.watch().unwrap();
    pair.here.set(text("something else")).await.unwrap();
    tokio::time::sleep(SETTLED).await;
    pair.there.set(text("same")).await.unwrap();
    assert_eq!(pair.events().await, [TransferEvent::RemoteCopied]);
    assert_eq!(read_text(pair.here.read().await.unwrap()), "same");

    // What is here already stays as it is, with all the formats that its application offers.
    changes.mark_unchanged();
    tokio::time::sleep(SETTLED).await;
    pair.there.set(text("same")).await.unwrap();
    assert_eq!(pair.events().await, [TransferEvent::RemoteCopied]);
    assert!(!changes.has_changed().unwrap());
}

#[tokio::test]
async fn a_paste_sends_only_what_is_not_there_yet() {
    let mut pair = Pair::connect();
    let mut changes = pair.there.watch().unwrap();
    pair.push(Cause::Paste(1)).await;
    assert_eq!(pair.events().await, [TransferEvent::ClipboardReady(1)]);

    let files = pair.file("report.txt", 9);
    pair.here.set(files).await.unwrap();
    pair.push(Cause::Return).await;
    assert_eq!(pair.events().await, []);
    assert!(
        !changes.has_changed().unwrap(),
        "files went without a paste"
    );

    pair.push(Cause::Paste(2)).await;
    let last = pair.events().await.pop();
    assert_eq!(last, Some(TransferEvent::ClipboardReady(2)));
    assert!(changes.has_changed().unwrap());
    changes.mark_unchanged();

    pair.push(Cause::Paste(3)).await;
    assert_eq!(pair.events().await, [TransferEvent::ClipboardReady(3)]);
    assert!(!changes.has_changed().unwrap(), "the same files went again");
}

#[tokio::test]
async fn small_files_copied_there_are_here_outside_of_the_inbox() {
    let mut pair = Pair::connect();
    pair.events().await;
    for size in [5, 6] {
        let files = pair.file("notes.txt", size);
        pair.there.set(files).await.unwrap();
        assert_eq!(pair.events().await, [TransferEvent::RemoteCopied]);
        let copies = read_files(pair.here.read().await.unwrap());
        assert_eq!(fs::read(&copies[0]).unwrap(), vec![7; size]);
        assert_eq!(copies[0].file_name().unwrap(), "notes.txt");
        assert!(!copies[0].starts_with(pair.dir.path()));
    }
}

#[tokio::test]
async fn files_that_stay_there_are_still_newer_than_what_is_here() {
    let mut pair = Pair::connect();
    let here = pair.file("here.txt", 3);
    pair.here.set(here).await.unwrap();
    pair.push(Cause::Return).await;
    pair.events().await;
    let large = pair.file("large.bin", PNG_MAX as usize + 1);
    pair.there.set(large.clone()).await.unwrap();
    assert_eq!(pair.events().await, [TransferEvent::RemoteCopied]);

    pair.push(Cause::Paste(1)).await;
    assert_eq!(pair.events().await, [TransferEvent::ClipboardReady(1)]);
    let now = Contents::Files(read_files(pair.there.read().await.unwrap()));
    assert_eq!(now.mark(), large.mark());
}

/// What a side of the exchange that the test plays gets next.
async fn next(peer: &mut MemoryChannel) -> Value {
    let packet = timeout(Duration::from_secs(5), peer.recv()).await;
    serde_json::from_slice(&packet.unwrap().unwrap().data).unwrap()
}

async fn say(peer: &mut MemoryChannel, message: Value) {
    peer.send_text(message.to_string()).await.unwrap();
}

#[tokio::test]
async fn contents_on_their_way_here_give_way_to_a_newer_copy() {
    let dir = tempfile::tempdir().unwrap();
    let (client_ch, mut peer, _) = memory_pair(false);
    let (_commands, cmd_rx) = mpsc::channel(8);
    let mut here = Clipboard::memory();
    let viewer = Wire::from_channel(client_ch);
    let inbox = dir.path().to_path_buf();
    tokio::spawn(viewer.client_with_clipboard(inbox, here.share_memory(), cmd_rx, |_| true));
    answer_watch(&mut peer, "watching").await;
    for newer in [None, Some("newer")] {
        here.set(text("older")).await.unwrap();
        say(&mut peer, json!({"type":"changed","kind":"text","size":5})).await;
        assert_eq!(next(&mut peer).await, json!({"type":"pull"}));
        say(&mut peer, json!({"type":"send","kind":"text","size":5})).await;
        assert_eq!(next(&mut peer).await["type"], "ready");
        if let Some(newer) = newer {
            here.set(text(newer)).await.unwrap();
        }
        peer.send_binary(Bytes::from_static(b"there"))
            .await
            .unwrap();
        say(&mut peer, json!({"type":"end"})).await;
        assert_eq!(next(&mut peer).await["type"], "saved");
        let now = read_text(here.read().await.unwrap());
        assert_eq!(now, newer.unwrap_or("there"));
    }
}

#[tokio::test]
async fn contents_on_their_way_there_give_way_to_a_newer_copy_unless_they_are_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let (mut peer, host_ch, _) = memory_pair(false);
    let mut there = Clipboard::memory();
    there.set(text("before the session")).await.unwrap();
    let host = Wire::from_channel(host_ch);
    tokio::spawn(host.serve(dir.path().to_path_buf(), there.share_memory(), |_| {}));
    say(&mut peer, json!({"type":"watch"})).await;
    assert_eq!(next(&mut peer).await, json!({"type":"watching"}));
    for (unasked, newer, last) in [
        (true, None, "here"),
        (true, Some("newer"), "newer"),
        (false, Some("newest"), "here"),
    ] {
        say(
            &mut peer,
            json!({"type":"send","kind":"text","size":4,"unasked":unasked}),
        )
        .await;
        assert_eq!(next(&mut peer).await["type"], "ready");
        if let Some(newer) = newer {
            there.set(text(newer)).await.unwrap();
        }
        peer.send_binary(Bytes::from_static(b"here")).await.unwrap();
        say(&mut peer, json!({"type":"end"})).await;
        assert_eq!(next(&mut peer).await["type"], "saved");
        assert_eq!(read_text(there.read().await.unwrap()), last);
        if last == "newer" {
            assert_eq!(next(&mut peer).await["type"], "changed");
        }
    }
}

#[tokio::test]
async fn a_host_that_does_not_tell_gets_the_clipboard_with_every_paste_and_never_else() {
    let dir = tempfile::tempdir().unwrap();
    let (client_ch, mut peer, _) = memory_pair(false);
    let (commands, cmd_rx) = mpsc::channel(8);
    let (ev_tx, mut events) = mpsc::unbounded_channel();
    let mut here = Clipboard::memory();
    here.set(text("again")).await.unwrap();
    let viewer = Wire::from_channel(client_ch);
    let inbox = dir.path().to_path_buf();
    tokio::spawn(
        viewer.client_with_clipboard(inbox, here.share_memory(), cmd_rx, move |ev| {
            ev_tx.send(ev).is_ok()
        }),
    );
    answer_watch(&mut peer, "error").await;
    for id in [1, 2] {
        for cause in [Cause::Return, Cause::Paste(id)] {
            commands.send(Transfer::Push(cause)).await.unwrap();
        }
        let offer = next(&mut peer).await;
        assert_eq!(
            (&offer["type"], &offer["size"]),
            (&json!("send"), &json!(5))
        );
        peer.send_text(json!({"type":"ready"}).to_string())
            .await
            .unwrap();
        assert_eq!(&peer.recv().await.unwrap().data[..], b"again");
        peer.recv().await.unwrap();
        peer.send_text(json!({"type":"saved"}).to_string())
            .await
            .unwrap();
        let ready = TransferEvent::ClipboardReady(id);
        while timeout(QUIET * 10, events.recv()).await.unwrap() != Some(ready.clone()) {}
    }
    assert!(timeout(QUIET, peer.recv()).await.is_err());
}

#[test]
fn contents_are_the_same_if_an_application_sees_no_difference() {
    assert_eq!(text("a\r\nb").mark(), text("a\nb").mark());
    assert_ne!(text("a\n").mark(), text("a").mark());
    assert_ne!(text("a\nb").mark(), text("ab").mark());

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("list.txt");
    fs::write(&path, b"one").unwrap();
    let files = || Contents::Files(vec![path.clone()]).mark();
    let before = files();
    assert_eq!(files(), before);
    fs::write(&path, b"one more").unwrap();
    assert_ne!(files(), before);
}
