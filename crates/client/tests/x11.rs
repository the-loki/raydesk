#![cfg(target_os = "linux")]
use raydesk_client::platform::{self, Input};
use std::{
    thread,
    time::{Duration, Instant},
};
use x11rb::{
    connection::Connection,
    protocol::{Event, xproto::*},
};

mod support;
use support::{frame as capture, shared};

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

/// What games and libraries show instead of a pointer.
fn blank_cursor(conn: &impl Connection, root: Window) -> Cursor {
    let (shape, cursor) = (conn.generate_id().unwrap(), conn.generate_id().unwrap());
    let gc = conn.generate_id().unwrap();
    conn.create_pixmap(1, shape, root, 8, 8).unwrap();
    conn.create_gc(gc, shape, &CreateGCAux::new().foreground(0))
        .unwrap();
    let all = Rectangle {
        x: 0,
        y: 0,
        width: 8,
        height: 8,
    };
    conn.poly_fill_rectangle(shape, gc, &[all]).unwrap();
    conn.create_cursor(cursor, shape, shape, 0, 0, 0, 0, 0, 0, 0, 0)
        .unwrap()
        .check()
        .unwrap();
    cursor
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
    let frame = capture(&mut *desktop.capture, Duration::ZERO).unwrap();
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
        capture(&mut *desktop.capture, Duration::ZERO).is_none(),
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
        capture(&mut *desktop.capture, Duration::from_millis(400))
    })
    .expect("an arriving repaint must wake a waiting capture");
    assert_eq!(&current.bgra[..3], &[0x55, 0x44, 0x33]);
    let start = Instant::now();
    assert!(capture(&mut *desktop.capture, Duration::from_millis(12)).is_none());
    assert!(start.elapsed() >= Duration::from_millis(10));
    assert!(start.elapsed() < Duration::from_millis(300));
    assert_eq!(shared(&current.bgra), shm);
    assert_ne!(current.bgra.as_ptr(), frame.bgra.as_ptr());
    assert_eq!(&frame.bgra[..3], &[0xaa, 0x55, 0x22]);
    let input = &mut desktop.input;
    let movement = Input::Move {
        x: 65535,
        y: 0,
        seq: 2,
    };
    assert!(
        input.apply(movement.clone()).unwrap(),
        "New movement should wake capture"
    );
    assert!(
        !input.apply(movement).unwrap(),
        "A copy must not wake capture"
    );
    assert!(
        !input
            .apply(Input::Move {
                x: 0,
                y: 65535,
                seq: 1
            })
            .unwrap(),
        "An older position must not wake capture"
    );
    until(|| {
        let pos = conn.query_pointer(root).unwrap().reply().unwrap();
        (pos.root_x, pos.root_y) == (799, 0)
    });
    until(|| capture(&mut *desktop.capture, Duration::ZERO).is_some());
    for (x, y, seq) in [(-100, 40, 3), (-90, 90, 4)] {
        assert!(input.apply(Input::MoveBy { x, y, seq }).unwrap());
    }
    until(|| {
        let pos = conn.query_pointer(root).unwrap().reply().unwrap();
        (pos.root_x, pos.root_y) == (709, 90)
    });
    assert_eq!(&frame.bgra[..3], &[0xaa, 0x55, 0x22]);
    assert_eq!(&current.bgra[..3], &[0x55, 0x44, 0x33]);
    let shows = |cursor: Cursor| {
        conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().cursor(cursor))
            .unwrap()
            .check()
            .unwrap();
    };
    until(|| {
        capture(&mut *desktop.capture, Duration::ZERO);
        desktop.capture.pointer_hidden() == Some(false)
    });
    shows(blank_cursor(&conn, root));
    until(|| {
        capture(&mut *desktop.capture, Duration::ZERO);
        desktop.capture.pointer_hidden() == Some(true)
    });
    // Scrolling has the numbers in between, and the side buttons come after them.
    let window = conn.generate_id().unwrap();
    let pressed = CreateWindowAux::new()
        .event_mask(EventMask::BUTTON_PRESS)
        .override_redirect(1);
    conn.create_window(
        0,
        window,
        root,
        0,
        0,
        800,
        600,
        0,
        WindowClass::INPUT_ONLY,
        0,
        &pressed,
    )
    .unwrap();
    conn.map_window(window).unwrap().check().unwrap();
    for button in [3, 4] {
        for down in [true, false] {
            let seq = 5;
            let event = Input::ButtonBy {
                x: -90,
                y: 90,
                seq,
                button,
                down,
            };
            desktop.input.apply(event).unwrap();
        }
    }
    desktop.input.apply(Input::Wheel { dx: 0, dy: 1 }).unwrap();
    for expected in [8, 9, 5] {
        let Event::ButtonPress(press) = conn.wait_for_event().unwrap() else {
            panic!("expected a button");
        };
        assert_eq!(press.detail, expected);
    }
    conn.destroy_window(window).unwrap();
    shows(x11rb::NONE);
    until(|| {
        capture(&mut *desktop.capture, Duration::ZERO);
        desktop.capture.pointer_hidden() == Some(false)
    });
    let input = &mut desktop.input;
    input
        .apply(Input::Button {
            x: 0,
            y: 65535,
            seq: 6,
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

#[cfg(not(feature = "portable-h264"))]
#[test]
#[ignore = "needs an Xorg server on a graphics card that encodes video"]
fn the_screen_is_encoded_without_leaving_the_graphics_card() {
    use raydesk_client::codec::{Acceleration, Card, Decoder, Encoder, Picture};

    const SIDE: u16 = 256;
    let (conn, index) = x11rb::connect(None).unwrap();
    let screen = &conn.setup().roots[index];
    let (root, window) = (screen.root, conn.generate_id().unwrap());
    conn.create_window(
        0,
        window,
        root,
        0,
        0,
        SIDE,
        SIDE,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new().override_redirect(1),
    )
    .unwrap();
    conn.map_window(window).unwrap().check().unwrap();
    let paint = |color: u32| {
        conn.change_window_attributes(
            window,
            &ChangeWindowAttributesAux::new().background_pixel(color),
        )
        .unwrap();
        conn.clear_area(false, window, 0, 0, 0, 0)
            .unwrap()
            .check()
            .unwrap();
    };
    let warp = |x, y| {
        let none = x11rb::NONE;
        conn.warp_pointer(none, root, 0, 0, 0, 0, x, y).unwrap();
    };
    let before = conn.query_pointer(root).unwrap().reply().unwrap();
    warp(128, 128);

    // One colour everywhere in the window, apart from the surroundings of the pointer.
    let shows = |width: u32, bgra: &[u8], color: u32, shrink: usize| {
        let [side, pointer] = [SIDE as usize, 64].map(|n| n / shrink);
        let pixels = (4..side - 4).flat_map(|y| (4..side - 4).map(move |x| (x, y)));
        let middle = side / 2 - pointer / 2..side / 2 + pointer;
        pixels
            .filter(|(x, y)| !(middle.contains(x) && middle.contains(y)))
            .all(|(x, y)| {
                let start = (y * width as usize + x) * 4;
                let pixel = &bgra[start..start + 3];
                let mut pairs = pixel.iter().zip(color.to_le_bytes());
                pairs.all(|(a, b)| a.abs_diff(b) <= 10)
            })
    };
    let wait = Duration::from_millis(500);

    let mut desktop = platform::open().unwrap();
    let first = desktop.capture.picture(wait).unwrap().unwrap();
    let (width, height) = first.size();
    assert!(matches!(first, Picture::Memory(_)));
    let open = |w, h| Encoder::new(w, h, 60, 15_000_000, Acceleration::Vaapi).unwrap();
    let (mut full, mut half) = (open(width, height), open(width / 2, height / 2));
    let (mut decoder, mut small) = (Decoder::new().unwrap(), Decoder::new().unwrap());
    decoder
        .decode(&full.encode_picture(&first, true).unwrap())
        .unwrap();

    desktop.capture.keep_on_card(true);
    let colors = [0xff0000, 0x00ff00, 0x0000ff, 0xffffff, 0x000000, 0x2255aa];
    for (n, color) in colors.into_iter().cycle().take(30).enumerate() {
        paint(color);
        // A compositor may need some frames until it shows the new colour.
        let (shown, card) = (0..6)
            .find_map(|_| {
                let picture = desktop.capture.picture(wait).unwrap()?;
                let Picture::Card { card, .. } = &picture else {
                    panic!("the screen was read back into memory");
                };
                assert_eq!(picture.size(), (width, height));
                let packet = full.encode_picture(&picture, false).unwrap();
                let shown = decoder.decode(&packet).unwrap().unwrap();
                shows(width, &shown.bgra, color, 1).then(|| (shown, card.clone()))
            })
            .unwrap_or_else(|| panic!("{n}: {color:06x} did not arrive"));
        let mut around = (112..176).flat_map(|y| (112..176).map(move |x| (x, y)));
        let pointer = around.any(|(x, y)| {
            let start = (y * width as usize + x) * 4;
            let mut pairs = shown.bgra[start..start + 3].iter().zip(color.to_le_bytes());
            pairs.any(|(a, b)| a.abs_diff(b) > 60)
        });
        assert!(pointer, "{n}: the pointer is missing on {color:06x}");

        let reduced = Picture::Card {
            width: width / 2,
            height: height / 2,
            card,
        };
        let packet = half.encode_picture(&reduced, n == 0).unwrap();
        let shown = small.decode(&packet).unwrap().unwrap();
        assert_eq!((shown.width, shown.height), (width / 2, height / 2));
        let same = shows(shown.width, &shown.bgra, color, 2);
        assert!(same, "{n}: wrong picture in half size");
    }
    let elsewhere = Picture::Card {
        width,
        height,
        card: std::sync::Arc::new(Card {
            width,
            height,
            device: Some(1),
            modifier: 0,
            planes: vec![],
        }),
    };
    assert!(full.encode_picture(&elsewhere, false).is_err());
    let idle = decoder.decode(&full.refresh(true).unwrap()).unwrap();
    assert!(
        shows(width, &idle.unwrap().bgra, 0x2255aa, 1),
        "the last picture was lost"
    );

    desktop.capture.keep_on_card(false);
    let back = desktop.capture.picture(wait).unwrap().unwrap();
    assert!(shows(width, &back.memory().unwrap().bgra, 0x2255aa, 1));

    // Once the card was of no use, asking for it again changes nothing.
    desktop.capture.leave_card(anyhow::anyhow!("a test"));
    desktop.capture.keep_on_card(true);
    paint(0xff0000);
    let back = desktop.capture.picture(wait).unwrap().unwrap();
    assert!(matches!(back, Picture::Memory(_)));
    warp(before.root_x, before.root_y);
    conn.destroy_window(window).unwrap().check().unwrap();
}
