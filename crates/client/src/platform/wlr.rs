use super::*;
use crate::codec::{Captured, frame_len, simd::swap_red_and_blue};
use anyhow::Context;
use bytes::Bytes;
use memmap2::Mmap;
use std::{
    io::{Seek, Write},
    os::fd::{AsFd, AsRawFd},
    sync::Arc,
    time::Instant,
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_output::WlOutput,
        wl_pointer::{Axis, AxisSource, ButtonState},
        wl_registry,
        wl_seat::WlSeat,
        wl_shm::{Format, WlShm},
        wl_shm_pool::WlShmPool,
    },
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as Keyboards,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as Keyboard,
};
use wayland_protocols_wlr::{
    screencopy::v1::client::{
        zwlr_screencopy_frame_v1::{Event, Flags, ZwlrScreencopyFrameV1 as Copy},
        zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1 as Copier,
    },
    virtual_pointer::v1::client::{
        zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 as Pointers,
        zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1 as Pointer,
    },
};
use xkbcommon::xkb;

/// Devices are possible on a desktop that has this terminal.
pub(super) fn open(terminal: Result<String>) -> Result<Desktop> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Events>(&conn)?;
    let q = queue.handle();
    let copier: Copier = globals.bind(&q, 1..=3, ())?;
    let shm: WlShm = globals.bind(&q, 1..=1, ())?;
    let seat: WlSeat = globals.bind(&q, 1..=5, ())?;
    let output: WlOutput = globals.bind(&q, 1..=3, ())?;
    let pointers: Pointers = globals.bind(&q, 1..=2, ())?;
    let keyboards: Keyboards = globals.bind(&q, 1..=1, ())?;
    let mouse = if pointers.version() >= 2 {
        pointers.create_virtual_pointer_with_output(Some(&seat), Some(&output), &q, ())
    } else {
        pointers.create_virtual_pointer(Some(&seat), &q, ())
    };
    let keyboard = keyboards.create_virtual_keyboard(&seat, &q, ());
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let keymap =
        xkb::Keymap::new_from_names(&context, "", "", "", "", None, xkb::KEYMAP_COMPILE_NO_FLAGS)
            .context(t!("error.wayland.keymap"))?;
    let mut map = keymap
        .get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1)
        .into_bytes();
    map.push(0);
    let mut file = tempfile::tempfile()?;
    file.write_all(&map)?;
    file.rewind()?;
    keyboard.keymap(1, file.as_fd(), map.len() as u32);
    let masks = ["Shift", "Control", "Mod1", "Mod4", "Lock", "Mod2"].map(|name| {
        1u32.checked_shl(keymap.mod_get_index(name))
            .unwrap_or_default()
    });
    let mut events = Events::default();
    queue.roundtrip(&mut events)?;
    let input = VirtualInput {
        conn,
        mouse,
        keyboard,
        masks,
        pressed: BTreeSet::new(),
        locked: 0,
        epoch: Instant::now(),
    };
    let screens = terminal.and_then(|terminal| {
        screens::turn_back()?;
        screens::Screens::open(terminal, None, Default::default())
    });
    let input = Controls::new(uinput::prefer(input, screens));
    let capture = Box::new(Screen {
        copier,
        shm,
        output,
        events,
        queue,
        buffers: Vec::new(),
        pending: None,
        waited: Duration::ZERO,
    });
    eprintln!("{}", t!("status.wayland.wlroots"));
    Ok(Desktop {
        capture,
        input,
        display: None,
        clipboard: Default::default(),
    })
}

#[derive(Default)]
struct Events {
    layout: Option<Layout>,
    ready: bool,
    prepared: bool,
    failed: bool,
    flip: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct Layout {
    width: u32,
    height: u32,
    stride: u32,
    format: Format,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Events {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Events: ignore WlOutput);
delegate_noop!(Events: ignore WlSeat);
delegate_noop!(Events: ignore WlShm);
delegate_noop!(Events: ignore WlShmPool);
delegate_noop!(Events: ignore WlBuffer);
delegate_noop!(Events: ignore Pointers);
delegate_noop!(Events: ignore Pointer);
delegate_noop!(Events: ignore Keyboards);
delegate_noop!(Events: ignore Keyboard);
delegate_noop!(Events: ignore Copier);

impl Dispatch<Copy, ()> for Events {
    fn event(
        s: &mut Self,
        frame: &Copy,
        event: Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            Event::Buffer {
                format: WEnum::Value(format),
                width,
                height,
                stride,
            } => {
                s.layout = Some(Layout {
                    width,
                    height,
                    stride,
                    format,
                });
                s.prepared = frame.version() < 3;
            }
            Event::BufferDone => s.prepared = true,
            Event::Ready { .. } => s.ready = true,
            Event::Flags {
                flags: WEnum::Value(flags),
            } => s.flip = flags.contains(Flags::YInvert),
            Event::Failed => s.failed = true,
            _ => {}
        }
    }
}

struct Buffer {
    layout: Layout,
    object: WlBuffer,
    bytes: Arc<Mmap>,
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.object.destroy()
    }
}

struct Screen {
    copier: Copier,
    output: WlOutput,
    shm: WlShm,
    events: Events,
    queue: EventQueue<Events>,
    buffers: Vec<Buffer>,
    pending: Option<(Copy, usize)>,
    waited: Duration,
}

impl Screen {
    fn dispatch_until(&mut self, wait: Duration, done: impl Fn(&Events) -> bool) -> Result<bool> {
        let start = Instant::now();
        loop {
            self.queue.dispatch_pending(&mut self.events)?;
            ensure!(!self.events.failed, t!("error.wayland.refused"));
            if done(&self.events) {
                return Ok(true);
            }
            self.queue.flush()?;
            let Some(read) = self.queue.prepare_read() else {
                continue;
            };
            let mut fd = libc::pollfd {
                fd: read.connection_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let timeout = wait
                .saturating_sub(start.elapsed())
                .as_micros()
                .div_ceil(1000)
                .min(i32::MAX as u128) as i32;
            // The read guard keeps this single descriptor open for poll.
            let n = unsafe { libc::poll(&mut fd, 1, timeout) };
            if n < 0 {
                let error = std::io::Error::last_os_error();
                if error.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error.into());
            }
            if n == 0 {
                return Ok(false);
            }
            read.read()?;
        }
    }

    fn prepare(&mut self, layout: Layout) -> Result<usize> {
        self.buffers.retain(|b| b.layout == layout);
        if let Some(index) = self
            .buffers
            .iter_mut()
            .position(|b| Arc::get_mut(&mut b.bytes).is_some())
        {
            return Ok(index);
        }
        let Layout {
            width,
            height,
            stride,
            format,
        } = layout;
        frame_len(width, height)?;
        ensure!(
            matches!(
                format,
                Format::Argb8888 | Format::Xrgb8888 | Format::Abgr8888 | Format::Xbgr8888
            ),
            t!("error.wayland.pixel_format", format = format : {:?})
        );
        ensure!(
            stride >= width * 4 && stride <= 65536,
            t!("error.wayland.row_size")
        );
        let len = stride * height;
        let file = video_memory(len as usize)?;
        let q = self.queue.handle();
        let pool = self.shm.create_pool(file.as_fd(), len as i32, &q, ());
        let object = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            stride as i32,
            format,
            &q,
            (),
        );
        pool.destroy();
        // Only read the mapping between Ready and the next copy request.
        let bytes = unsafe { Mmap::map(&file) }?;
        // A retained frame keeps its mapping alive after the wl_buffer is retired.
        if self.buffers.len() == 2 {
            self.buffers.swap_remove(0);
        }
        self.buffers.push(Buffer {
            layout,
            object,
            bytes: Arc::new(bytes),
        });
        Ok(self.buffers.len() - 1)
    }
}

impl Capture for Screen {
    fn take_waited(&mut self) -> Duration {
        std::mem::take(&mut self.waited)
    }

    fn picture(&mut self, wait: Duration) -> Result<Option<Picture>> {
        let timeout = Duration::from_secs(2);
        let (copy, index) = match self.pending.take() {
            Some(pending) => pending,
            None => {
                self.events = Events::default();
                let copy = self
                    .copier
                    .capture_output(1, &self.output, &self.queue.handle(), ());
                ensure!(
                    self.dispatch_until(timeout, |e| e.prepared)?,
                    t!("error.wayland.no_response")
                );
                let layout = self.events.layout.context(t!("error.wayland.no_picture"))?;
                let changed = copy.version() >= 2 && !self.buffers.is_empty();
                let index = self.prepare(layout)?;
                let object = &self.buffers[index].object;
                if changed {
                    copy.copy_with_damage(object);
                } else {
                    copy.copy(object);
                    ensure!(
                        self.dispatch_until(timeout, |e| e.ready)?,
                        t!("error.wayland.no_response")
                    );
                }
                (copy, index)
            }
        };
        let idle = Instant::now();
        let ready = self.dispatch_until(wait, |e| e.ready)?;
        self.waited += idle.elapsed();
        if !ready {
            // An idle capture stays armed. The compositor owns the buffer until Ready.
            self.pending = Some((copy, index));
            return Ok(None);
        }
        copy.destroy();
        let layout = self.buffers[index].layout;
        let width = layout.width & !1;
        let height = layout.height & !1;
        let bytes = &self.buffers[index].bytes;
        let len = frame_len(width, height)?;
        let swap = matches!(layout.format, Format::Abgr8888 | Format::Xbgr8888);
        if !self.events.flip && !swap && layout.stride == width * 4 {
            return Ok(Some(Picture::Memory(Captured {
                width,
                height,
                bgra: Bytes::from_owner(Pixels(bytes.clone())).slice(..len),
            })));
        }
        let mut bgra = Vec::with_capacity(len);
        for row in 0..height {
            let y = if self.events.flip {
                layout.height - row - 1
            } else {
                row
            };
            let begin = (layout.stride * y) as usize;
            bgra.extend_from_slice(&bytes[begin..begin + (width * 4) as usize]);
        }
        if swap {
            swap_red_and_blue(&mut bgra);
        }
        Ok(Some(Picture::Memory(Captured {
            width,
            height,
            bgra: bgra.into(),
        })))
    }
}

struct VirtualInput {
    conn: Connection,
    mouse: Pointer,
    keyboard: Keyboard,
    masks: [u32; 6],
    pressed: BTreeSet<u16>,
    locked: u32,
    epoch: Instant,
}
impl VirtualInput {
    fn now(&self) -> u32 {
        self.epoch.elapsed().as_millis() as u32
    }
    fn flush(&self) -> Result<()> {
        self.mouse.frame();
        self.conn.flush()?;
        Ok(())
    }
}

impl Inject for VirtualInput {
    fn motion(&mut self, x: u16, y: u16) -> Result<()> {
        self.mouse
            .motion_absolute(self.now(), x.into(), y.into(), 65536, 65536);
        self.flush()
    }
    fn shift(&mut self, dx: i16, dy: i16) -> Result<()> {
        self.mouse.motion(self.now(), dx.into(), dy.into());
        self.flush()
    }
    fn button(&mut self, button: u8, down: bool) -> Result<()> {
        self.mouse.button(
            self.now(),
            button_code(button)?,
            if down {
                ButtonState::Pressed
            } else {
                ButtonState::Released
            },
        );
        self.flush()
    }
    fn key(&mut self, code: u16, down: bool) -> Result<()> {
        if down && !self.pressed.insert(code) {
            return Ok(());
        }
        if !down {
            self.pressed.remove(&code);
        }
        self.keyboard.key(self.now(), code.into(), down.into());
        if down {
            match code {
                58 => self.locked ^= self.masks[4],
                69 => self.locked ^= self.masks[5],
                _ => {}
            }
        }
        let mut mods = 0;
        for k in &self.pressed {
            mods |= match k {
                42 | 54 => self.masks[0],
                29 | 97 => self.masks[1],
                56 | 100 => self.masks[2],
                125 | 126 => self.masks[3],
                _ => 0,
            };
        }
        self.keyboard.modifiers(mods, 0, self.locked, 0);
        self.conn.flush()?;
        Ok(())
    }
    fn scroll(&mut self, dx: i16, dy: i16) -> Result<()> {
        self.mouse.axis_source(AxisSource::Wheel);
        for (axis, steps) in [(Axis::VerticalScroll, dy), (Axis::HorizontalScroll, dx)] {
            if steps != 0 {
                self.mouse
                    .axis_discrete(self.now(), axis, f64::from(steps) * 15., steps.into())
            }
        }
        self.flush()
    }
}
