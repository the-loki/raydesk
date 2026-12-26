use super::*;
use crate::codec::frame_len;
use memmap2::Mmap;
use x11rb::{
    connection::Connection,
    protocol::{
        Event,
        damage::{ConnectionExt as _, ReportLevel},
        shm::ConnectionExt as _,
        xfixes::ConnectionExt as _,
        xproto::*,
        xtest::ConnectionExt as _,
    },
    rust_connection::RustConnection,
};

struct Screen {
    conn: RustConnection,
    root: Window,
    width: u16,
    height: u16,
    shared: Option<(u32, Mmap)>,
    cursor: bool,
    damage: Option<u32>,
    pointer: Option<(i16, i16, u32)>,
    last: Option<std::time::Instant>,
}

pub(super) fn open() -> Result<Desktop> {
    let (conn, index) = x11rb::connect(None)?;
    let s = &conn.setup().roots[index];
    let (width, height, root) = (s.width_in_pixels & !1, s.height_in_pixels & !1, s.root);
    ensure!(
        s.root_depth == 24 || s.root_depth == 32,
        "expected a true-color X11 display"
    );
    let size = frame_len(width.into(), height.into())?;
    let shared = shared_memory(&conn, size).ok();
    let cursor = conn
        .xfixes_query_version(4, 0)
        .ok()
        .and_then(|c| c.reply().ok())
        .is_some();
    let damage = damage_events(&conn, root).ok();
    let capture = Box::new(Screen {
        conn,
        root,
        width,
        height,
        shared,
        cursor,
        damage,
        pointer: None,
        last: None,
    });
    let (conn, _) = x11rb::connect(None)?;
    conn.xtest_get_version(2, 2)?.reply()?;
    let input = Controls::new(Pointer {
        conn,
        root,
        width,
        height,
    });
    Ok(Desktop {
        capture,
        input,
        clipboard: Default::default(),
    })
}

fn damage_events(conn: &RustConnection, root: Window) -> Result<u32> {
    conn.damage_query_version(1, 1)?.reply()?;
    let id = conn.generate_id()?;
    conn.damage_create(id, root, ReportLevel::NON_EMPTY)?
        .check()?;
    Ok(id)
}

fn shared_memory(conn: &RustConnection, size: usize) -> Result<(u32, Mmap)> {
    let id = conn.generate_id()?;
    conn.shm_query_version()?.reply()?;
    let segment = conn.shm_create_segment(id, size as u32, false)?.reply()?;
    // Read only after the matching GetImage reply, before issuing another request.
    let map = unsafe { Mmap::map(&segment.shm_fd)? };
    ensure!(map.len() >= size, "short shared memory segment");
    Ok((id, map))
}

impl Capture for Screen {
    fn frame(&mut self) -> Result<Option<Frame>> {
        let (w, h) = (self.width, self.height);
        let len = usize::from(w) * usize::from(h) * 4;
        let cursor = if self.cursor {
            Some(self.conn.xfixes_get_cursor_image()?)
        } else {
            None
        };
        let mut cursor = cursor;
        let mut image = None;
        if let Some(damage) = self.damage {
            let mut changed = self.last.is_none_or(|t| t.elapsed().as_secs() >= 2);
            while let Some(event) = self.conn.poll_for_event()? {
                if matches!(event, Event::DamageNotify(_)) {
                    changed = true;
                }
            }
            if !changed {
                // The cursor is composed separately and does not invalidate the root.
                image = cursor.take().map(|cookie| cookie.reply()).transpose()?;
                let position = image.as_ref().map(|c| (c.x, c.y, c.cursor_serial));
                if self.pointer == position {
                    return Ok(None);
                }
            }
            // Clear before fetching so a concurrent repaint schedules another capture.
            self.conn.damage_subtract(damage, 0u32, 0u32)?;
        }
        let mut bgra = if let Some((id, map)) = &self.shared {
            let reply = self
                .conn
                .shm_get_image(
                    self.root,
                    0,
                    0,
                    w,
                    h,
                    u32::MAX,
                    ImageFormat::Z_PIXMAP.into(),
                    *id,
                    0,
                )?
                .reply()?;
            ensure!(reply.size as usize == len, "unexpected X11 pixel format");
            map[..len].to_vec()
        } else {
            let data = self
                .conn
                .get_image(ImageFormat::Z_PIXMAP, self.root, 0, 0, w, h, u32::MAX)?
                .reply()?
                .data;
            ensure!(data.len() == len, "unexpected X11 pixel format");
            data
        };
        if let Some(cursor) = cursor {
            image = Some(cursor.reply()?);
        }
        self.last = Some(std::time::Instant::now());
        if let Some(c) = image {
            self.pointer = Some((c.x, c.y, c.cursor_serial));
            let (x0, y0) = (
                i32::from(c.x) - i32::from(c.xhot),
                i32::from(c.y) - i32::from(c.yhot),
            );
            for (i, color) in c.cursor_image.into_iter().enumerate() {
                let (x, y) = (
                    x0 + i as i32 % i32::from(c.width).max(1),
                    y0 + i as i32 / i32::from(c.width).max(1),
                );
                if x < 0 || y < 0 || x >= i32::from(w) || y >= i32::from(h) {
                    continue;
                }
                let base = (y as usize * w as usize + x as usize) * 4;
                let inv = 255 - (color >> 24);
                for (byte, src) in bgra[base..base + 3].iter_mut().zip(color.to_le_bytes()) {
                    *byte = src.saturating_add((u32::from(*byte) * inv / 255) as u8);
                }
            }
        }
        Ok(Some(Frame {
            width: w.into(),
            height: h.into(),
            bgra,
        }))
    }
}

struct Pointer {
    conn: RustConnection,
    root: Window,
    width: u16,
    height: u16,
}

impl Pointer {
    fn event(&self, kind: u8, detail: u8, x: i16, y: i16) -> Result<()> {
        self.conn
            .xtest_fake_input(kind, detail, 0, self.root, x, y, 0)?;
        self.conn.flush()?;
        Ok(())
    }
}

impl Inject for Pointer {
    fn motion(&mut self, x: u16, y: u16) -> Result<()> {
        self.event(
            MOTION_NOTIFY_EVENT,
            0,
            pixel(x, self.width.into()) as i16,
            pixel(y, self.height.into()) as i16,
        )
    }
    fn button(&mut self, button: u8, down: bool) -> Result<()> {
        self.event(
            if down {
                BUTTON_PRESS_EVENT
            } else {
                BUTTON_RELEASE_EVENT
            },
            button + 1,
            0,
            0,
        )
    }
    fn key(&mut self, code: u16, down: bool) -> Result<()> {
        self.event(
            if down {
                KEY_PRESS_EVENT
            } else {
                KEY_RELEASE_EVENT
            },
            (code + 8) as u8,
            0,
            0,
        )
    }
    fn scroll(&mut self, dx: i16, dy: i16) -> Result<()> {
        for (distance, button) in [
            (dy, if dy < 0 { 3 } else { 4 }),
            (dx, if dx < 0 { 5 } else { 6 }),
        ] {
            for _ in 0..distance.unsigned_abs() {
                self.button(button, true)?;
                self.button(button, false)?;
            }
        }
        Ok(())
    }
}

impl Drop for Pointer {
    fn drop(&mut self) {
        // Wait for pending releases before the X server discards this client's queue.
        if let Ok(request) = self.conn.get_input_focus() {
            let _ = request.reply();
        }
    }
}
