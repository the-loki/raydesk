#![cfg(target_os = "linux")]
use raydesk_client::platform;
use std::time::{Duration, Instant};
use x11rb::{
    connection::Connection,
    protocol::{
        randr::{ConnectionExt as _, ModeFlag, ModeInfo},
        xproto::ConnectionExt as _,
    },
    rust_connection::RustConnection,
};

/// The monitor of Xvfb starts with a single resolution.
fn add_mode(conn: &RustConnection, root: u32, width: u16, height: u16) {
    let name = format!("{width}x{height}");
    let mode = ModeInfo {
        id: 0,
        width,
        height,
        dot_clock: u32::from(width) * u32::from(height) * 60,
        hsync_start: width,
        hsync_end: width,
        htotal: width,
        hskew: 0,
        vsync_start: height,
        vsync_end: height,
        vtotal: height,
        name_len: name.len() as u16,
        mode_flags: ModeFlag::from(0u32),
    };
    let mode = conn.randr_create_mode(root, mode, name.as_bytes()).unwrap();
    let mode = mode.reply().unwrap().mode;
    let resources = conn.randr_get_screen_resources_current(root).unwrap();
    let output = resources.reply().unwrap().outputs[0];
    let added = conn.randr_add_output_mode(output, mode).unwrap();
    added.check().unwrap();
}

#[test]
#[ignore = "needs a private X server"]
fn the_resolution_changes_for_the_session_and_returns_afterwards() {
    let (conn, index) = x11rb::connect(None).unwrap();
    let root = conn.setup().roots[index].root;
    let shown = || {
        let now = conn.get_geometry(root).unwrap().reply().unwrap();
        (u32::from(now.width), u32::from(now.height))
    };
    let original = shown();
    add_mode(&conn, root, 1024, 768);
    add_mode(&conn, root, 800, 600);
    let mut desktop = platform::open().unwrap();
    let mut display = desktop.display.take().expect("a screen that can change");
    let sizes = display.sizes();
    assert!(sizes.contains(&original), "{sizes:?}");
    assert!(
        sizes.is_sorted_by(|a, b| a.0 * a.1 >= b.0 * b.1),
        "{sizes:?}"
    );
    assert!(display.resize(Some((1234, 567))).is_err());
    assert_eq!(shown(), original);

    let others: Vec<_> = sizes.iter().filter(|s| **s != original).collect();
    assert!(others.len() >= 2, "{sizes:?}");
    for &&size in &others[..2] {
        display.resize(Some(size)).unwrap();
        assert_eq!(shown(), size);
        let start = Instant::now();
        loop {
            let frame = desktop.capture.frame_timeout(Duration::from_millis(50));
            if let Ok(Some(frame)) = frame
                && (frame.width, frame.height) == size
            {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(4), "no such picture");
        }
    }
    drop(display);
    assert_eq!(shown(), original);
}
