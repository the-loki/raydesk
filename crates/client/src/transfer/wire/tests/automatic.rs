//! The clipboard exchange that nobody asks for.
use super::*;
use crate::transfer::wire::exchange::SETTLED;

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

    // It is the older one after something else was copied there.
    pair.here.set_secret(text("another password here"));
    pair.push(Cause::Return).await;
    pair.events().await;
    pair.there.set_secret(text("password there"));
    pair.events().await;
    pair.push(Cause::Paste(2)).await;
    pair.events().await;
    assert_eq!(
        read_text(pair.there.read().await.unwrap()),
        "password there"
    );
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

/// A viewer whose host is played by the test.
struct Viewer {
    here: Clipboard,
    peer: MemoryChannel,
    commands: mpsc::Sender<Transfer>,
    events: mpsc::UnboundedReceiver<TransferEvent>,
    dir: tempfile::TempDir,
}

impl Viewer {
    async fn connect(answer: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (client_ch, mut peer, _) = memory_pair(false);
        let (commands, cmd_rx) = mpsc::channel(8);
        let (ev_tx, events) = mpsc::unbounded_channel();
        let here = Clipboard::memory();
        let viewer = Wire::from_channel(client_ch);
        let (inbox, clipboard) = (dir.path().join("here"), here.share_memory());
        tokio::spawn(
            viewer
                .client_with_clipboard(inbox, clipboard, cmd_rx, move |ev| ev_tx.send(ev).is_ok()),
        );
        answer_watch(&mut peer, answer).await;
        Self {
            here,
            peer,
            commands,
            events,
            dir,
        }
    }

    async fn push(&self, cause: Cause) {
        self.commands.send(Transfer::Push(cause)).await.unwrap();
    }

    /// Takes what the viewer sends, and ends with the given answer.
    async fn take(&mut self, saved: Value) -> Vec<u8> {
        say(&mut self.peer, json!({"type":"ready"})).await;
        let mut data = Vec::new();
        loop {
            let packet = self.peer.recv().await.unwrap();
            if packet.is_string {
                break;
            }
            data.extend(packet.data);
        }
        say(&mut self.peer, saved).await;
        data
    }

    async fn is_silent(&mut self) -> bool {
        timeout(QUIET, self.peer.recv()).await.is_err()
    }
}

/// A host whose viewer is played by the test.
async fn host(there: &Clipboard) -> (MemoryChannel, MemoryLink, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let (mut peer, host_ch, link) = memory_pair(false);
    let host = Wire::from_channel(host_ch);
    tokio::spawn(host.serve(dir.path().to_path_buf(), there.share_memory(), |_| {}));
    say(&mut peer, json!({"type":"watch"})).await;
    assert_eq!(next(&mut peer).await, json!({"type":"watching"}));
    (peer, link, dir)
}

#[tokio::test]
async fn contents_on_their_way_here_give_way_to_a_newer_copy() {
    let Viewer {
        mut here,
        mut peer,
        commands: _commands,
        events: _events,
        dir: _dir,
    } = Viewer::connect("watching").await;
    for newer in [None, Some("newer")] {
        here.set(text("older")).await.unwrap();
        say(&mut peer, json!({"type":"changed","kind":"text","size":5})).await;
        assert_eq!(next(&mut peer).await, json!({"type":"pull","unasked":true}));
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
    let mut there = Clipboard::memory();
    there.set(text("before the session")).await.unwrap();
    let (mut peer, _link, _dir) = host(&there).await;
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
        let saved = next(&mut peer).await;
        assert_eq!(saved["type"], "saved");
        assert_eq!(saved["kept"] == true, last == "newer", "{saved}");
        assert_eq!(read_text(there.read().await.unwrap()), last);
        if last == "newer" {
            assert_eq!(next(&mut peer).await["type"], "changed");
        }
    }
}

#[tokio::test]
async fn a_host_that_does_not_tell_gets_the_clipboard_with_every_paste_and_never_else() {
    let mut viewer = Viewer::connect("error").await;
    viewer.here.set(text("again")).await.unwrap();
    for id in [1, 2] {
        for cause in [Cause::Return, Cause::Paste(id)] {
            viewer.push(cause).await;
        }
        let offer = next(&mut viewer.peer).await;
        assert_eq!(
            (&offer["type"], &offer["size"]),
            (&json!("send"), &json!(5))
        );
        assert_eq!(viewer.take(json!({"type":"saved"})).await, b"again");
        let ready = TransferEvent::ClipboardReady(id);
        while timeout(QUIET * 10, viewer.events.recv()).await.unwrap() != Some(ready.clone()) {}
    }
    assert!(viewer.is_silent().await);
}

#[tokio::test]
async fn no_more_than_a_picture_arrives_unasked_whatever_the_host_told() {
    let mut viewer = Viewer::connect("watching").await;
    let offer =
        |size, more| json!({"type":"send","kind":"copy","name":"a","size":size,"more":more});
    for small in [0, 1] {
        say(
            &mut viewer.peer,
            json!({"type":"changed","kind":"copy","size":1}),
        )
        .await;
        assert_eq!(next(&mut viewer.peer).await["type"], "pull");
        for _ in 0..small {
            say(&mut viewer.peer, offer(1, true)).await;
            assert_eq!(next(&mut viewer.peer).await["type"], "ready");
            viewer
                .peer
                .send_binary(Bytes::from_static(b"x"))
                .await
                .unwrap();
            say(&mut viewer.peer, json!({"type":"end"})).await;
            assert_eq!(next(&mut viewer.peer).await["type"], "saved");
        }
        say(&mut viewer.peer, offer(PNG_MAX + 1 - small, false)).await;
        assert_eq!(next(&mut viewer.peer).await, json!({"type":"error"}));
    }
    assert!(viewer.here.read().await.unwrap().is_none());
}

#[tokio::test]
async fn contents_that_gave_way_are_not_taken_for_those_there() {
    let mut viewer = Viewer::connect("watching").await;
    viewer.here.set(text("mine")).await.unwrap();
    for (cause, saved) in [
        (Cause::Return, json!({"type":"saved","kept":true})),
        (Cause::Paste(1), json!({"type":"saved"})),
    ] {
        viewer.push(cause).await;
        assert_eq!(next(&mut viewer.peer).await["type"], "send");
        assert_eq!(viewer.take(saved).await, b"mine");
    }
    viewer.push(Cause::Paste(2)).await;
    assert!(viewer.is_silent().await);
}

#[tokio::test]
async fn older_contents_do_not_replace_what_was_copied_there_while_they_set_out() {
    let mut viewer = Viewer::connect("watching").await;
    viewer.here.set(text("older")).await.unwrap();
    viewer.push(Cause::Return).await;
    assert_eq!(next(&mut viewer.peer).await["type"], "send");
    say(&mut viewer.peer, json!({"type":"changed"})).await;
    say(&mut viewer.peer, json!({"type":"ready"})).await;
    assert_eq!(next(&mut viewer.peer).await, json!({"type":"error"}));
    for cause in [Cause::Return, Cause::Paste(1)] {
        viewer.push(cause).await;
        assert!(viewer.is_silent().await);
    }

    // The same during a transfer that makes the news and the return wait for each other.
    viewer.here.set(text("old")).await.unwrap();
    let path = viewer.dir.path().join("file");
    fs::write(&path, b"12345").unwrap();
    viewer.commands.send(Transfer::Upload(path)).await.unwrap();
    viewer.push(Cause::Return).await;
    assert_eq!(next(&mut viewer.peer).await["kind"], "file");
    say(&mut viewer.peer, json!({"type":"changed"})).await;
    assert_eq!(viewer.take(json!({"type":"saved"})).await, b"12345");
    viewer.push(Cause::Paste(2)).await;
    assert!(viewer.is_silent().await);
}

#[tokio::test]
async fn a_secret_does_not_go_to_someone_who_expects_what_was_there_before() {
    let there = Clipboard::memory();
    let (mut peer, _link, _dir) = host(&there).await;
    there.set_secret(text("password"));
    assert_eq!(next(&mut peer).await, json!({"type":"changed"}));
    say(&mut peer, json!({"type":"pull","unasked":true})).await;
    assert_eq!(next(&mut peer).await["type"], "error");
    say(&mut peer, json!({"type":"pull"})).await;
    assert_eq!(next(&mut peer).await["type"], "send");
}

#[tokio::test]
async fn what_this_program_copied_for_one_person_is_a_secret() {
    let mut pair = Pair::connect();
    pair.events().await;
    let invitation = "the number and the password of this computer";
    keep_secret(invitation);
    pair.there.set(text(invitation)).await.unwrap();
    assert_eq!(pair.events().await, [TransferEvent::RemoteCopied]);
    assert!(pair.here.read().await.unwrap().is_none());

    pair.there.set(text("public")).await.unwrap();
    pair.events().await;
    pair.here.set(text(invitation)).await.unwrap();
    pair.push(Cause::Return).await;
    assert_eq!(pair.events().await, []);
    assert_eq!(read_text(pair.there.read().await.unwrap()), "public");
}

#[tokio::test]
async fn files_that_a_session_brought_do_not_go_on_to_the_next_computer() {
    let mut pair = Pair::connect();
    pair.events().await;
    let files = pair.file("first.txt", 5);
    pair.there.set(files).await.unwrap();
    pair.events().await;
    let brought = pair.here.read().await.unwrap().unwrap().contents;

    let mut back = Pair::connect();
    back.events().await;
    back.there.set(brought).await.unwrap();
    assert_eq!(back.events().await, [TransferEvent::RemoteCopied]);
    assert!(back.here.read().await.unwrap().is_none());
}

#[tokio::test]
async fn the_same_contents_go_again_after_something_else_was_there() {
    let mut pair = Pair::connect();
    for cause in [Cause::Return, Cause::Return, Cause::Paste(1)] {
        pair.here.set(text("name")).await.unwrap();
        pair.push(cause).await;
        pair.events().await;
        assert_eq!(read_text(pair.there.read().await.unwrap()), "name");
        pair.there.set_secret(text("password"));
        pair.events().await;
        // Coming back alone does not make the older contents newer.
        pair.push(Cause::Return).await;
        pair.push(Cause::Paste(2)).await;
        pair.events().await;
        assert_eq!(read_text(pair.there.read().await.unwrap()), "password");
    }
}

#[tokio::test]
async fn an_emptied_clipboard_gets_the_contents_here_again() {
    let mut pair = Pair::connect();
    pair.here.set(text("mine")).await.unwrap();
    for cause in [Cause::Return, Cause::Paste(1)] {
        pair.push(cause).await;
        pair.events().await;
        assert_eq!(read_text(pair.there.read().await.unwrap()), "mine");
        pair.there.empty();
        assert_eq!(pair.events().await, [TransferEvent::RemoteEmptied]);
        assert_eq!(read_text(pair.here.read().await.unwrap()), "mine");
    }
}

#[tokio::test]
async fn what_was_cleared_there_only_returns_with_a_paste() {
    let mut pair = Pair::connect();
    pair.events().await;
    pair.there.set(text("password")).await.unwrap();
    pair.events().await;
    pair.there.empty();
    pair.events().await;
    pair.push(Cause::Return).await;
    pair.events().await;
    assert!(pair.there.read().await.unwrap().is_none());
    pair.push(Cause::Paste(1)).await;
    pair.events().await;
    assert_eq!(read_text(pair.there.read().await.unwrap()), "password");
}

#[tokio::test]
async fn what_came_from_there_goes_back_when_someone_copies_it_after_something_else() {
    let mut pair = Pair::connect();
    pair.events().await;
    pair.there.set(text("theirs")).await.unwrap();
    pair.events().await;
    for copied in ["mine", "theirs"] {
        pair.here.set(text(copied)).await.unwrap();
        pair.push(Cause::Return).await;
        pair.events().await;
        assert_eq!(read_text(pair.there.read().await.unwrap()), copied);
    }
}

#[tokio::test]
async fn what_is_copied_during_a_long_transfer_is_not_taken_for_an_older_copy() {
    let mut viewer = Viewer::connect("watching").await;
    viewer.here.set(text("before")).await.unwrap();
    for name in ["one", "two"] {
        let path = viewer.dir.path().join(name);
        fs::write(&path, name).unwrap();
        viewer.commands.send(Transfer::Upload(path)).await.unwrap();
    }
    viewer.push(Cause::Return).await;
    assert_eq!(next(&mut viewer.peer).await["name"], "one");
    say(
        &mut viewer.peer,
        json!({"type":"changed","kind":"text","size":5}),
    )
    .await;
    viewer.take(json!({"type":"saved"})).await;
    assert_eq!(next(&mut viewer.peer).await["type"], "pull");
    say(
        &mut viewer.peer,
        json!({"type":"send","kind":"text","size":5}),
    )
    .await;
    assert_eq!(next(&mut viewer.peer).await["type"], "ready");
    let there = Bytes::from_static(b"there");
    viewer.peer.send_binary(there).await.unwrap();
    say(&mut viewer.peer, json!({"type":"end"})).await;
    assert_eq!(next(&mut viewer.peer).await["type"], "saved");

    assert_eq!(next(&mut viewer.peer).await["name"], "two");
    assert_eq!(read_text(viewer.here.read().await.unwrap()), "there");
    viewer.here.set(text("newest")).await.unwrap();
    viewer.push(Cause::Return).await;
    viewer.take(json!({"type":"saved"})).await;
    let offer = next(&mut viewer.peer).await;
    assert_eq!(
        (&offer["kind"], &offer["size"]),
        (&json!("text"), &json!(6))
    );
    assert_eq!(viewer.take(json!({"type":"saved"})).await, b"newest");
}

#[tokio::test]
async fn files_fetched_in_the_menu_do_not_go_back() {
    let mut pair = Pair::connect();
    pair.events().await;
    let large = pair.file("large.bin", PNG_MAX as usize + 1);
    pair.there.set(large).await.unwrap();
    pair.events().await;
    pair.commands.send(Transfer::Pull).await.unwrap();
    pair.events().await;
    assert_eq!(read_files(pair.here.read().await.unwrap()).len(), 1);
    pair.push(Cause::Paste(1)).await;
    assert_eq!(pair.events().await, [TransferEvent::ClipboardReady(1)]);
    assert!(!pair.dir.path().join("there").exists());
}

#[tokio::test]
async fn a_clipboard_manager_that_takes_over_what_arrived_copies_nothing() {
    let mut pair = Pair::connect();
    pair.events().await;
    pair.there.set(text("name")).await.unwrap();
    pair.events().await;
    pair.there.set_secret(text("password"));
    pair.events().await;
    for (pause, last) in [(Duration::ZERO, "password"), (SETTLED, "name")] {
        tokio::time::sleep(pause).await;
        pair.here.set(text("name")).await.unwrap();
        tokio::time::sleep(QUIET).await;
        pair.push(Cause::Paste(1)).await;
        pair.events().await;
        assert_eq!(read_text(pair.there.read().await.unwrap()), last);
    }
}

#[tokio::test]
async fn a_file_that_changed_since_is_no_newer_copy() {
    let mut pair = Pair::connect();
    pair.events().await;
    let large = pair.file("large.bin", PNG_MAX as usize + 1);
    pair.there.set(large).await.unwrap();
    pair.events().await;
    pair.file("large.bin", 3);
    pair.here.set(text("mine")).await.unwrap();
    pair.push(Cause::Return).await;
    pair.events().await;
    assert_eq!(read_text(pair.there.read().await.unwrap()), "mine");
}

#[tokio::test]
async fn a_host_goes_on_when_its_news_cannot_be_told() {
    let mut there = Clipboard::memory();
    let (mut peer, link, _dir) = host(&there).await;
    link.open.store(false, Ordering::Relaxed);
    there.set(text("unheard")).await.unwrap();
    tokio::time::sleep(QUIET).await;
    link.open.store(true, Ordering::Relaxed);
    for (request, answer) in [
        ("list", "items"),
        ("watch", "watching"),
        ("watch", "watching"),
    ] {
        say(&mut peer, json!({"type":request})).await;
        assert_eq!(next(&mut peer).await["type"], answer);
    }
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
    assert_eq!(files().copied, before.copied);
    fs::remove_file(&path).unwrap();
    assert_eq!(files().copied, before.copied);
}
