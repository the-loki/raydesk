#![cfg(target_os = "linux")]
use raydesk_client::platform::{self, Input};
use std::{
    thread,
    time::{Duration, Instant},
};
use x11rb::{connection::Connection, protocol::xproto::*};

fn shared(pixels: &[u8]) -> bool {
    let start = pixels.as_ptr() as usize;
    std::fs::read_to_string("/proc/self/maps")
        .unwrap()
        .lines()
        .any(|line| {
            let mut words = line.split_whitespace();
            let (lo, hi) = words.next().unwrap().split_once('-').unwrap();
            words.next().unwrap().ends_with('s')
                && usize::from_str_radix(lo, 16).unwrap() <= start
                && start + pixels.len() <= usize::from_str_radix(hi, 16).unwrap()
        })
}

#[track_caller]
fn until(mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "desktop did not process input"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "needs a private X server"]
fn capture_and_control_a_real_x11_root() {
    let (conn, index) = x11rb::connect(None).unwrap();
    let root = conn.setup().roots[index].root;
    conn.change_window_attributes(
        root,
        &ChangeWindowAttributesAux::new().background_pixel(0x2255aa),
    )
    .unwrap()
    .check()
    .unwrap();
    conn.clear_area(false, root, 0, 0, 0, 0)
        .unwrap()
        .check()
        .unwrap();
    let mut desktop = platform::open().unwrap();
    let frame = desktop.capture.frame().unwrap().unwrap();
    assert_eq!((frame.width, frame.height), (800, 600));
    assert_eq!(&frame.bgra[..3], &[0xaa, 0x55, 0x22]);
    let shm = conn
        .query_extension(b"MIT-SHM")
        .unwrap()
        .reply()
        .unwrap()
        .present;
    assert_eq!(shared(&frame.bgra), shm);
    assert!(
        desktop.capture.frame().unwrap().is_none(),
        "idle desktop was recaptured"
    );
    let current = thread::scope(|scope| {
        scope.spawn(|| {
            thread::sleep(Duration::from_millis(25));
            conn.change_window_attributes(
                root,
                &ChangeWindowAttributesAux::new().background_pixel(0x334455),
            )
            .unwrap()
            .check()
            .unwrap();
            conn.clear_area(false, root, 0, 0, 0, 0)
                .unwrap()
                .check()
                .unwrap();
        });
        desktop
            .capture
            .frame_timeout(Duration::from_millis(400))
            .unwrap()
    })
    .expect("an arriving repaint must wake a waiting capture");
    assert_eq!(&current.bgra[..3], &[0x55, 0x44, 0x33]);
    let start = Instant::now();
    assert!(
        desktop
            .capture
            .frame_timeout(Duration::from_millis(12))
            .unwrap()
            .is_none()
    );
    assert!(start.elapsed() >= Duration::from_millis(10));
    assert!(start.elapsed() < Duration::from_millis(300));
    assert_eq!(shared(&current.bgra), shm);
    assert_ne!(current.bgra.as_ptr(), frame.bgra.as_ptr());
    assert_eq!(&frame.bgra[..3], &[0xaa, 0x55, 0x22]);
    let input = &mut desktop.input;
    input
        .apply(Input::Move {
            x: 65535,
            y: 0,
            seq: 2,
        })
        .unwrap();
    input
        .apply(Input::Move {
            x: 0,
            y: 65535,
            seq: 1,
        })
        .unwrap();
    until(|| {
        let pos = conn.query_pointer(root).unwrap().reply().unwrap();
        (pos.root_x, pos.root_y) == (799, 0)
    });
    until(|| desktop.capture.frame().unwrap().is_some());
    assert_eq!(&frame.bgra[..3], &[0xaa, 0x55, 0x22]);
    assert_eq!(&current.bgra[..3], &[0x55, 0x44, 0x33]);
    input
        .apply(Input::Button {
            x: 0,
            y: 65535,
            seq: 3,
            button: 0,
            down: true,
        })
        .unwrap();
    input
        .apply(Input::Key {
            code: "KeyA".into(),
            down: true,
        })
        .unwrap();
    until(|| {
        let pos = conn.query_pointer(root).unwrap().reply().unwrap();
        let pressed = conn.query_keymap().unwrap().reply().unwrap();
        pos.root_y == 599 && pos.mask.contains(KeyButMask::BUTTON1) && pressed.keys[4] & 64 != 0
    });
    drop(desktop);
    assert_eq!(&frame.bgra[..3], &[0xaa, 0x55, 0x22]);
    until(|| {
        let pos = conn.query_pointer(root).unwrap().reply().unwrap();
        let pressed = conn.query_keymap().unwrap().reply().unwrap();
        !pos.mask.contains(KeyButMask::BUTTON1) && pressed.keys[4] & 64 == 0
    });
}
