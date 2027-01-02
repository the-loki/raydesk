use super::*;
use crate::codec::{Captured, frame_len};
use anyhow::Context;
use bytes::Bytes;
use memmap2::MmapMut;
use std::{
    io::Write,
    os::fd::AsRawFd,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use x11rb::{
    connection::Connection,
    protocol::{
        Event,
        damage::{ConnectionExt as _, ReportLevel},
        shm::ConnectionExt as _,
        xfixes::{ConnectionExt as _, GetCursorImageReply},
        xinput::{ConnectionExt as _, Device, XIChangePropertyAux},
        xproto::*,
        xtest::ConnectionExt as _,
    },
    rust_connection::RustConnection,
};

#[cfg(ffmpeg)]
mod card;
mod display;

struct Segment {
    id: u32,
    map: Arc<MmapMut>,
}

struct Screen {
    conn: RustConnection,
    root: Window,
    #[cfg(ffmpeg)]
    depth: u8,
    #[cfg(ffmpeg)]
    card: Option<card::Copy>,
    #[cfg(ffmpeg)]
    card_failed: bool,
    size: Arc<Mutex<(u16, u16)>>,
    shared: Vec<Segment>,
    cursor: bool,
    damage: Option<u32>,
    pointer: Option<(i16, i16, u32)>,
    pointer_hidden: Option<bool>,
    last: Option<Instant>,
    waited: Duration,
}

pub(super) fn open() -> Result<Desktop> {
    let (conn, index) = x11rb::connect(None)?;
    let s = &conn.setup().roots[index];
    let root = s.root;
    conn.change_window_attributes(
        root,
        &ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY),
    )?
    .check()?;
    let geometry = conn.get_geometry(root)?.reply()?;
    let (width, height) = (geometry.width & !1, geometry.height & !1);
    let dimensions = Arc::new(Mutex::new((width, height)));
    ensure!(
        s.root_depth == 24 || s.root_depth == 32,
        "expected a true-color X11 display"
    );
    #[cfg(ffmpeg)]
    let depth = s.root_depth;
    let size = frame_len(width.into(), height.into())?;
    let shared = segments(&conn, size);
    let cursor = conn
        .xfixes_query_version(4, 0)
        .ok()
        .and_then(|c| c.reply().ok())
        .is_some();
    let damage = damage_events(&conn, root).ok();
    let capture = Box::new(Screen {
        conn,
        root,
        #[cfg(ffmpeg)]
        depth,
        #[cfg(ffmpeg)]
        card: None,
        #[cfg(ffmpeg)]
        card_failed: false,
        size: dimensions.clone(),
        shared,
        cursor,
        damage,
        pointer: None,
        pointer_hidden: None,
        last: None,
        waited: Duration::ZERO,
    });
    let (conn, _) = x11rb::connect(None)?;
    conn.xtest_get_version(2, 2)?.reply()?;
    let input = Pointer {
        conn,
        root,
        size: dimensions.clone(),
    };
    let input = Controls::new(uinput::prefer(input, Devices::find(root, dimensions)));
    let (conn, _) = x11rb::connect(None)?;
    let display = display::Monitor::open(conn, root)
        .inspect_err(|error| eprintln!("the resolution stays as it is: {error:#}"))
        .ok();
    Ok(Desktop {
        capture,
        input,
        display: display.map(|monitor| Box::new(monitor) as _),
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

fn segments(conn: &RustConnection, size: usize) -> Vec<Segment> {
    (0..2)
        .map_while(|_| shared_memory(conn, size).ok())
        .collect()
}

fn shared_memory(conn: &RustConnection, size: usize) -> Result<Segment> {
    let id = conn.generate_id()?;
    conn.shm_query_version()?.reply()?;
    let segment = conn.shm_create_segment(id, size as u32, false)?.reply()?;
    // Read only after the matching GetImage reply, before issuing another request.
    let map = unsafe { MmapMut::map_mut(&segment.shm_fd)? };
    ensure!(map.len() >= size, "short shared memory segment");
    Ok(Segment {
        id,
        map: Arc::new(map),
    })
}

impl Capture for Screen {
    fn pointer_hidden(&self) -> Option<bool> {
        self.pointer_hidden
    }

    fn picture(&mut self, wait: Duration) -> Result<Option<Picture>> {
        let start = Instant::now();
        let event = self.conn.poll_for_event()?;
        let current = self.capture(event)?;
        if current.is_some() || self.damage.is_none() || wait.is_zero() {
            return Ok(current);
        }
        // Reading the cursor reply can already have queued the next Damage event.
        if let Some(event) = self.conn.poll_for_event()? {
            return self.capture(Some(event));
        }
        let mut socket = libc::pollfd {
            fd: self.conn.stream().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = wait
            .saturating_sub(start.elapsed())
            .as_micros()
            .div_ceil(1000);
        let idle = Instant::now();
        // The connection keeps this descriptor open throughout the bounded wait.
        let ready = unsafe { libc::poll(&mut socket, 1, ms.min(i32::MAX as u128) as i32) };
        self.waited += idle.elapsed();
        if ready < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::Interrupted {
                return Err(error.into());
            }
        }
        if ready > 0 {
            let event = self.conn.poll_for_event()?;
            return self.capture(event);
        }
        Ok(None)
    }

    fn take_waited(&mut self) -> Duration {
        std::mem::take(&mut self.waited)
    }

    #[cfg(ffmpeg)]
    fn keep_on_card(&mut self, on: bool) {
        if on == self.card.is_some() {
            return;
        }
        if let Some(copy) = self.card.take() {
            let _ = copy.free(&self.conn);
        }
        if on {
            self.open_card();
        }
        self.last = None;
    }

    #[cfg(ffmpeg)]
    fn leave_card(&mut self, reason: anyhow::Error) {
        eprintln!("the screen is read back into memory: {reason:#}");
        self.card_failed = true;
        self.keep_on_card(false);
    }
}

impl Screen {
    #[cfg(ffmpeg)]
    fn open_card(&mut self) {
        // Pictures on the card are not compared, so the server has to report the changes.
        if self.card_failed || self.damage.is_none() {
            return;
        }
        let size = *self.size.lock().unwrap();
        match card::Copy::new(&self.conn, self.root, self.depth, size) {
            Ok(copy) => self.card = Some(copy),
            Err(error) => self.leave_card(error),
        }
    }

    #[cfg(ffmpeg)]
    fn on_card(&self) -> bool {
        self.card.is_some()
    }

    #[cfg(not(ffmpeg))]
    fn on_card(&self) -> bool {
        false
    }

    fn capture(&mut self, mut pending: Option<Event>) -> Result<Option<Picture>> {
        // Look again now and then, unless every look counts as a change.
        let mut changed = self
            .last
            .is_none_or(|t| t.elapsed().as_secs() >= 2 && !self.on_card());
        let mut size = *self.size.lock().unwrap();
        while let Some(event) = pending {
            match event {
                Event::DamageNotify(_) => changed = true,
                Event::ConfigureNotify(e) => size = (e.width & !1, e.height & !1),
                _ => {}
            }
            pending = self.conn.poll_for_event()?;
        }
        changed |= self.resize(size)?;
        match self.read_frame(size, changed) {
            Ok(frame) => Ok(frame),
            Err(err) => {
                // A shrink between the event poll and GetImage invalidates the rectangle.
                let g = self.conn.get_geometry(self.root)?.reply()?;
                if self.resize((g.width & !1, g.height & !1))? {
                    Ok(None)
                } else {
                    Err(err)
                }
            }
        }
    }

    fn resize(&mut self, size: (u16, u16)) -> Result<bool> {
        let mut current = self.size.lock().unwrap();
        if *current == size {
            return Ok(false);
        }
        let len = frame_len(size.0.into(), size.1.into())?;
        if self.shared.iter().any(|s| s.map.len() < len) {
            for segment in self.shared.drain(..) {
                self.conn.shm_detach(segment.id)?;
            }
            self.shared = segments(&self.conn, len);
        }
        *current = size;
        drop(current);
        self.last = None;
        #[cfg(ffmpeg)]
        if let Some(copy) = self.card.take() {
            copy.free(&self.conn)?;
            self.open_card();
        }
        Ok(true)
    }

    fn note_pointer(&mut self, image: Option<&GetCursorImageReply>) {
        self.pointer = image.map(|c| (c.x, c.y, c.cursor_serial));
        // A program hides it by giving it a shape that is transparent all over.
        self.pointer_hidden = image.map(|c| c.cursor_image.iter().all(|color| color >> 24 == 0));
    }

    fn read_frame(&mut self, (w, h): (u16, u16), changed: bool) -> Result<Option<Picture>> {
        let len = usize::from(w) * usize::from(h) * 4;
        let cursor = if self.cursor {
            Some(self.conn.xfixes_get_cursor_image()?)
        } else {
            None
        };
        let mut cursor = cursor;
        let mut image = None;
        if let Some(damage) = self.damage {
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
        #[cfg(ffmpeg)]
        if let Some(copy) = &mut self.card {
            if let Some(reply) = cursor.map(|cookie| cookie.reply()).transpose()? {
                image = Some(reply);
            }
            let card = match copy.update(&self.conn, self.root, image.as_ref()) {
                Ok(card) => card,
                Err(error) => {
                    self.leave_card(error);
                    return Ok(None);
                }
            };
            self.last = Some(Instant::now());
            self.note_pointer(image.as_ref());
            return Ok(Some(Picture::Card {
                width: w.into(),
                height: h.into(),
                card,
            }));
        }
        // The encoder can still be comparing or reading the last picture.
        // Only ask X11 to overwrite a segment with no outstanding readers.
        let free = self
            .shared
            .iter_mut()
            .position(|segment| Arc::get_mut(&mut segment.map).is_some());
        let mut private = Vec::new();
        let bgra: &mut [u8] = if let Some(index) = free {
            let segment = &mut self.shared[index];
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
                    segment.id,
                    0,
                )?
                .reply()?;
            ensure!(reply.size as usize == len, "unexpected X11 pixel format");
            &mut Arc::get_mut(&mut segment.map).unwrap()[..len]
        } else {
            private = self
                .conn
                .get_image(ImageFormat::Z_PIXMAP, self.root, 0, 0, w, h, u32::MAX)?
                .reply()?
                .data;
            ensure!(private.len() == len, "unexpected X11 pixel format");
            &mut private
        };
        if let Some(reply) = cursor.map(|cookie| cookie.reply()).transpose()? {
            image = Some(reply);
        }
        self.last = Some(Instant::now());
        if let Some(c) = &image {
            let (x0, y0) = (
                i32::from(c.x) - i32::from(c.xhot),
                i32::from(c.y) - i32::from(c.yhot),
            );
            for (i, color) in c.cursor_image.iter().enumerate() {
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
        self.note_pointer(image.as_ref());
        let bgra = match free {
            Some(index) => Bytes::from_owner(Pixels(self.shared[index].map.clone())).slice(..len),
            None => private.into(),
        };
        Ok(Some(Picture::Memory(Captured {
            width: w.into(),
            height: h.into(),
            bgra,
        })))
    }
}

struct Pointer {
    conn: RustConnection,
    root: Window,
    size: Arc<Mutex<(u16, u16)>>,
}

impl Pointer {
    fn event(&self, kind: u8, detail: u8, x: i16, y: i16) -> Result<()> {
        self.conn
            .xtest_fake_input(kind, detail, 0, self.root, x, y, 0)?;
        self.conn.flush()?;
        Ok(())
    }

    fn click(&self, number: u8, down: bool) -> Result<()> {
        let kind = if down {
            BUTTON_PRESS_EVENT
        } else {
            BUTTON_RELEASE_EVENT
        };
        self.event(kind, number, 0, 0)
    }
}

impl Inject for Pointer {
    fn motion(&mut self, x: u16, y: u16) -> Result<()> {
        let (width, height) = *self.size.lock().unwrap();
        self.event(
            MOTION_NOTIFY_EVENT,
            0,
            pixel(x, width.into()) as i16,
            pixel(y, height.into()) as i16,
        )
    }
    fn shift(&mut self, dx: i16, dy: i16) -> Result<()> {
        const RELATIVE: u8 = 1;
        self.event(MOTION_NOTIFY_EVENT, RELATIVE, dx, dy)
    }
    fn button(&mut self, button: u8, down: bool) -> Result<()> {
        // The numbers in between stand for scrolling.
        self.click(if button < 3 { button + 1 } else { button + 5 }, down)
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
            (dy, if dy < 0 { 4 } else { 5 }),
            (dx, if dx < 0 { 6 } else { 7 }),
        ] {
            for _ in 0..distance.unsigned_abs() {
                self.click(button, true)?;
                self.click(button, false)?;
            }
        }
        Ok(())
    }
}

/// The terminal of this desktop, if that is the one at the computer's own screen.
pub(super) fn terminal() -> Result<String> {
    let (conn, index) = x11rb::connect(None)?;
    let root = conn.setup().roots[index].root;
    terminal_of(&conn, root)
}

fn terminal_of(conn: &RustConnection, root: Window) -> Result<String> {
    // Only a server at the computer's own screen has it.
    let name = conn.intern_atom(false, b"XFree86_VT")?.reply()?.atom;
    let number = conn
        .get_property(false, root, name, AtomEnum::INTEGER, 0, 1)?
        .reply()?
        .value32()
        .and_then(|mut values| values.next());
    let terminal = format!("tty{}", number.unwrap_or_default());
    uinput::ensure_shown(&terminal)?;
    Ok(terminal)
}

/// The devices which the X server reads.
struct Devices {
    conn: RustConnection,
    terminal: String,
    size: Arc<Mutex<(u16, u16)>>,
    since: Instant,
}

impl Devices {
    fn find(root: Window, size: Arc<Mutex<(u16, u16)>>) -> Result<Self> {
        let (conn, _) = x11rb::connect(None)?;
        conn.xinput_xi_query_version(2, 0)?.reply()?;
        Ok(Self {
            terminal: terminal_of(&conn, root)?,
            conn,
            size,
            since: Instant::now(),
        })
    }

    /// Whoever uses the mouse has already chosen these on their own desktop.
    fn turn_back(&self, mouse: u16) -> Result<()> {
        for name in ["Left Handed Enabled", "Natural Scrolling Enabled"] {
            let name = format!("libinput {name}");
            let property = self.conn.intern_atom(true, name.as_bytes())?.reply()?.atom;
            if property != x11rb::NONE {
                let off = XIChangePropertyAux::Data8(vec![0]);
                let (mode, kind) = (PropMode::REPLACE, AtomEnum::INTEGER.into());
                self.conn
                    .xinput_xi_change_property(mouse, mode, property, kind, 1, &off)?
                    .check()?;
            }
        }
        Ok(())
    }
}

/// A new keyboard has the layout of the system, whatever the user has chosen since.
fn copy_layout(keyboard: u16) -> Result<()> {
    // Every X server needs this program itself.
    let compiler = || {
        let mut command = Command::new("xkbcomp");
        command.arg("-w0").stderr(Stdio::null());
        command
    };
    let display = std::env::var("DISPLAY")?;
    let layout = compiler().args(["-xkb", &display, "-"]).output()?;
    ensure!(layout.status.success(), "xkbcomp: {}", layout.status);
    let mut load = compiler()
        .args(["-i", &keyboard.to_string(), "-", &display])
        .stdin(Stdio::piped())
        .spawn()?;
    let sent = load.stdin.take().map(|mut to| to.write_all(&layout.stdout));
    let status = load.wait()?;
    sent.transpose()?;
    ensure!(status.success(), "xkbcomp: {status}");
    Ok(())
}

impl uinput::Reach for Devices {
    fn is_listening(&mut self) -> Result<bool> {
        if self.since.elapsed() < uinput::SETTLED {
            return Ok(false);
        }
        let all = self.conn.xinput_xi_query_device(Device::ALL)?.reply()?;
        let [Some(keyboard), Some(mouse), Some(pointer)] = uinput::NAMES.map(|name| {
            // The server lists new devices before it reads them.
            let mut enabled = all.infos.iter().filter(|info| info.enabled);
            let info = enabled.find(|info| info.name == name.as_bytes());
            info.map(|info| info.deviceid)
        }) else {
            return Ok(false);
        };
        for mouse in [mouse, pointer] {
            self.turn_back(mouse)?;
        }
        copy_layout(keyboard).context(t!("error.input.layout"))?;
        Ok(true)
    }

    fn place(&mut self) -> Result<uinput::Place> {
        uinput::ensure_shown(&self.terminal)?;
        // Fails once the server has ended, which leaves its terminal to another program.
        self.conn.poll_for_event()?;
        let (width, height) = *self.size.lock().unwrap();
        Ok(uinput::Place::alone(width, height))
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
