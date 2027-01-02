#![cfg(target_os = "linux")]
use raydesk_client::{
    codec::Captured,
    platform::{self, Desktop, Input},
};
use std::time::{Duration, Instant};
mod support;

#[test]
fn shared_video_storage_cannot_be_resized_but_pixels_can_be_updated() {
    use std::os::unix::fs::FileExt;
    let file = platform::video_memory(8192).unwrap();
    assert_eq!(file.metadata().unwrap().len(), 8192);
    assert!(file.set_len(4096).is_err());
    assert!(file.set_len(16384).is_err());
    let copy = file.try_clone().unwrap();
    copy.write_all_at(b"BGRA", 8188).unwrap();
    let mut pixel = [0; 4];
    file.read_exact_at(&mut pixel, 8188).unwrap();
    assert_eq!(&pixel, b"BGRA");
}

fn color(desktop: &mut Desktop, channel: usize) -> Captured {
    let start = Instant::now();
    loop {
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "no desktop response"
        );
        if let Some(frame) = support::frame(&mut *desktop.capture, Duration::from_millis(20))
            && frame.bgra[channel] > 150
        {
            assert_eq!((frame.width, frame.height), (800, 600));
            return frame;
        }
    }
}

#[test]
#[ignore = "needs a private wlroots session with a responsive surface"]
fn capture_retains_the_old_screen_while_the_next_one_is_written() {
    let mut desktop = platform::open().unwrap();
    let blue = color(&mut desktop, 0);
    assert!(
        support::shared(&blue.bgra),
        "copied the native BGRA capture"
    );
    let original = blue.bgra.to_vec();
    let started = Instant::now();
    let mut unchanged = 0;
    for _ in 0..8 {
        if support::frame(&mut *desktop.capture, Duration::from_millis(25)).is_none() {
            unchanged += 1;
        }
    }
    assert!(started.elapsed() < Duration::from_millis(800));
    assert!(
        unchanged >= 4,
        "an idle screen delivered a stream of repeated pictures"
    );
    desktop
        .input
        .apply(Input::Move {
            x: 16384,
            y: 16384,
            seq: 1,
        })
        .unwrap();
    let moved = (0..12).any(|_| {
        support::frame(&mut *desktop.capture, Duration::from_millis(30)).is_some_and(|f| {
            (139..180).any(|y| {
                let offset = (y * 800 + 190) * 4;
                f.bgra[offset..offset + 160] != original[offset..offset + 160]
            })
        })
    });
    assert!(moved, "moving only the cursor left the picture stale");
    for down in [true, false] {
        desktop
            .input
            .apply(Input::Button {
                x: 32767,
                y: 32767,
                seq: 2,
                button: 0,
                down,
            })
            .unwrap();
    }
    let green = color(&mut desktop, 1);
    assert!(support::shared(&green.bgra));
    assert_ne!(blue.bgra.as_ptr(), green.bgra.as_ptr());
    let before = green.bgra.to_vec();
    desktop
        .input
        .apply(Input::MoveBy {
            x: 100,
            y: 60,
            seq: 3,
        })
        .unwrap();
    let moved = (0..12).any(|_| {
        support::frame(&mut *desktop.capture, Duration::from_millis(30)).is_some_and(|f| {
            (361..372).any(|y| {
                let offset = (y * 800 + 501) * 4;
                f.bgra[offset..offset + 32] != before[offset..offset + 32]
            })
        })
    });
    assert!(moved, "the pointer did not move from where it was");
    for down in [true, false] {
        desktop
            .input
            .apply(Input::Key {
                code: "KeyX".into(),
                down,
            })
            .unwrap();
    }
    let red = color(&mut desktop, 2);
    drop(desktop);
    assert_eq!(blue.bgra, original);
    assert!(green.bgra[1] > 150 && red.bgra[2] > 150);
}
