use raydesk_client::transfer::{Incoming, Kind, Offer, Received};
use std::fs;

fn offer(name: &str, size: u64) -> Offer {
    Offer {
        kind: Kind::File,
        name: name.into(),
        size,
        more: false,
    }
}

#[test]
fn receiver_only_publishes_complete_files_and_never_overwrites_existing_files() {
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path();
    fs::write(inbox.join("文件.txt"), b"original").unwrap();
    let mut upload = Incoming::begin(inbox, offer("文件.txt", 5)).unwrap();
    upload.push(b"he").unwrap();
    upload.push(b"llo").unwrap();
    let Received::File(path) = upload.finish().unwrap() else {
        panic!("expected a file")
    };
    assert_eq!(path, inbox.join("文件 (1).txt"));
    assert_eq!(fs::read(path).unwrap(), b"hello");
    assert_eq!(fs::read(inbox.join("文件.txt")).unwrap(), b"original");
    let mut interrupted = Incoming::begin(inbox, offer("partial", 6)).unwrap();
    interrupted.push(b"part").unwrap();
    assert!(interrupted.finish().is_err());
    let mut oversized = Incoming::begin(inbox, offer("overflow", 1)).unwrap();
    assert!(oversized.push(b"hi").is_err());
    drop(oversized);
    assert_eq!(fs::read_dir(inbox).unwrap().count(), 2);
    for name in [
        "",
        ".",
        "..",
        "../name",
        "F:\\file",
        "/absolute",
        "NUL.txt",
        "dir/file",
        "name.",
        ".private",
        "image:stream",
    ] {
        assert!(
            Incoming::begin(inbox, offer(name, 1)).is_err(),
            "accepted {name}"
        );
    }
}

#[test]
#[cfg(unix)]
fn sender_only_exports_regular_inbox_files() {
    use raydesk_client::transfer::Outgoing;
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path().join("inbox");
    fs::create_dir(&inbox).unwrap();
    let other = tmp.path().join("private");
    fs::write(&other, b"separate").unwrap();
    symlink(&other, inbox.join("linked")).unwrap();
    fs::hard_link(&other, inbox.join("hardlinked")).unwrap();
    fs::write(inbox.join("single"), b"content").unwrap();
    assert!(Outgoing::inbox(&inbox, "linked").is_err());
    assert!(Outgoing::inbox(&inbox, "hardlinked").is_err());
    assert!(Outgoing::inbox(&inbox, "../private").is_err());
    let mut stream = Outgoing::inbox(&inbox, "single").unwrap();
    assert_eq!(stream.offer.size, 7);
    assert_eq!(&stream.next_chunk().unwrap().unwrap()[..], b"content");
    assert!(stream.next_chunk().unwrap().is_none());
}

#[tokio::test]
#[cfg(target_os = "linux")]
#[ignore = "needs an isolated clipboard"]
async fn text_png_and_files_round_trip_through_the_system_clipboard() {
    use raydesk_client::transfer::Clipboard;
    use std::io::Cursor;
    let mut clipboard = Clipboard::new();
    let text = "剪贴板测试\nsecond line";
    clipboard
        .set(Kind::Text, text.as_bytes().to_owned())
        .await
        .unwrap();
    let get = async |clipboard: &mut Clipboard, expected| {
        let mut items = clipboard.read().await.unwrap();
        assert_eq!(items.len(), 1);
        let mut item = items.pop().unwrap();
        assert_eq!(item.offer.kind, expected);
        let mut out = vec![];
        while let Some(block) = item.next_chunk().unwrap() {
            out.extend_from_slice(&block);
        }
        out
    };
    assert_eq!(get(&mut clipboard, Kind::Text).await, text.as_bytes());
    assert!(clipboard.set(Kind::Png, b"bogus".to_vec()).await.is_err());
    let mut png = Cursor::new(vec![]);
    let original = image::RgbaImage::from_pixel(17, 11, image::Rgba([0x15, 0x44, 0x66, 0xff]));
    original
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    clipboard.set(Kind::Png, png.into_inner()).await.unwrap();
    let restored = image::load_from_memory(&get(&mut clipboard, Kind::Png).await)
        .unwrap()
        .to_rgba8();
    assert_eq!(restored, original);
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("剪贴板 1.txt");
    fs::write(&file, b"copied file").unwrap();
    clipboard.set_files(&[file]).await.unwrap();
    assert_eq!(get(&mut clipboard, Kind::Copy).await, b"copied file");
}
