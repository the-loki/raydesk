use super::remote::Rectangle;
use anyhow::{Result, ensure};
use bytes::Bytes;
use gpui::{Platform, Window};
use memmap2::MmapMut;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use raydesk_client::codec::{DisplayBuffer, frame_len};
use std::{os::fd::AsFd, rc::Rc, sync::Mutex};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    backend::ObjectId,
    delegate_noop,
    globals::GlobalList,
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_compositor::WlCompositor,
        wl_region::WlRegion,
        wl_shm::{Format, WlShm},
        wl_shm_pool::WlShmPool,
        wl_subcompositor::WlSubcompositor,
        wl_subsurface::WlSubsurface,
        wl_surface::WlSurface,
    },
};

use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};

pub struct Output {
    viewport: WpViewport,
    surface: WlSurface,
    child: WlSubsurface,
    shm: WlShm,
    queue: EventQueue<Events>,
    active: Option<Video>,
    conn: Connection,
    _platform: Rc<dyn Platform>,
}

struct Video {
    rect: Rectangle,
    slots: [Slot; 3],
    direct: bool,
}

struct Slot {
    buffer: WlBuffer,
    pixels: DisplayBuffer,
}

impl Slot {
    fn new(shm: &WlShm, q: &QueueHandle<Events>, rect: Rectangle) -> Result<Self> {
        let (w, h) = (rect.source.0 as i32, rect.source.1 as i32);
        let bytes = frame_len(w as u32, h as u32)? + DisplayBuffer::PADDING;
        let file = raydesk_client::platform::video_memory(bytes)?;
        // This anonymous file has a fixed size and the compositor only reads it.
        let pixels = DisplayBuffer::new(unsafe { MmapMut::map_mut(&file)? });
        let pool = shm.create_pool(file.as_fd(), bytes as i32, q, ());
        let buffer = pool.create_buffer(0, w, h, 4 * w, Format::Xrgb8888, q, Pin::default());
        pool.destroy();
        Ok(Self { buffer, pixels })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.pixels.retire();
        // A release event can still be queued after disconnect. With writes
        // disabled, that event no longer needs to retain the last picture.
        self.buffer.data::<Pin>().unwrap().lock().unwrap().take();
        self.buffer.destroy();
    }
}

// A reference to the published pixels prevents both the decoder and UI
// from writing to the buffer until wl_buffer.release reaches this queue.
type Pin = Mutex<Option<Bytes>>;
struct Events;

impl Dispatch<WlBuffer, Pin> for Events {
    fn event(
        _: &mut Self,
        _: &WlBuffer,
        event: wl_buffer::Event,
        pin: &Pin,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            pin.lock().unwrap().take();
        }
    }
}
delegate_noop!(Events: ignore WpViewporter);
delegate_noop!(Events: ignore WpViewport);
delegate_noop!(Events: ignore WlCompositor);
delegate_noop!(Events: ignore WlSubcompositor);
delegate_noop!(Events: ignore WlSubsurface);
delegate_noop!(Events: ignore WlSurface);
delegate_noop!(Events: ignore WlRegion);
delegate_noop!(Events: ignore WlShm);
delegate_noop!(Events: ignore WlShmPool);

impl Output {
    pub fn new(
        w: &Window,
        conn: &Connection,
        globals: &GlobalList,
        platform: Rc<dyn Platform>,
    ) -> Result<Self> {
        ensure!(
            std::env::var("RAYDESK_WAYLAND_SHM").as_deref() != Ok("0"),
            "shared presentation disabled"
        );
        let RawWindowHandle::Wayland(handle) = HasWindowHandle::window_handle(w)?.as_raw() else {
            anyhow::bail!("expected a Wayland window");
        };
        // Only use the foreign parent while the GPUI window handle is borrowed.
        // The platform keeps the display alive for the lifetime of our own proxies.
        let id =
            unsafe { ObjectId::from_ptr(WlSurface::interface(), handle.surface.as_ptr().cast())? };
        let parent = WlSurface::from_id(conn, id)?;
        let queue = conn.new_event_queue();
        let q = queue.handle();
        let scaling: WpViewporter = globals.bind(&q, 1..=1, ())?;
        let shm: WlShm = globals.bind(&q, 1..=1, ())?;
        let compositor: WlCompositor = globals.bind(&q, 3..=4, ())?;
        let subs: WlSubcompositor = globals.bind(&q, 1..=1, ())?;
        let surface = compositor.create_surface(&q, ());
        let child = subs.get_subsurface(&surface, &parent, &q, ());
        subs.destroy();
        let viewport = scaling.get_viewport(&surface, &q, ());
        scaling.destroy();
        let empty = compositor.create_region(&q, ());
        surface.set_input_region(Some(&empty));
        empty.destroy();
        child.set_desync();
        Ok(Self {
            surface,
            viewport,
            child,
            shm,
            queue,
            active: None,
            conn: conn.clone(),
            _platform: platform,
        })
    }

    fn position(&self, rect: Rectangle) {
        self.viewport
            .set_destination(i32::from(rect.width), i32::from(rect.height));
        self.child
            .set_position(i32::from(rect.x), i32::from(rect.y));
    }

    fn hide(&mut self) {
        if self.active.take().is_some() {
            self.surface.attach(None, 0, 0);
            self.surface.commit();
            let _ = self.conn.flush();
        }
    }

    fn present(&mut self, image: &Bytes) -> Result<bool> {
        self.queue.dispatch_pending(&mut Events)?;
        let Some(video) = self.active.as_mut() else {
            return Ok(false);
        };
        let direct = video.slots.iter().position(|s| s.pixels.contains(image));
        let (index, pixels) = if let Some(index) = direct {
            if !video.direct {
                log::info!(
                    "Wayland direct decode {}x{}",
                    video.rect.source.0,
                    video.rect.source.1
                );
                video.direct = true;
            }
            (index, image.clone())
        } else {
            let mut available = None;
            for (i, slot) in video.slots.iter().enumerate() {
                if let Some(bytes) = slot.pixels.write(|out| {
                    out[..image.len()].copy_from_slice(image);
                    Ok(())
                })? {
                    available = Some((i, bytes));
                    break;
                }
            }
            let Some(pair) = available else {
                return Ok(false);
            };
            pair
        };
        // Keep the two previous slots available to the decoder. The most
        // recently attached slot cannot be reused until a later release.
        video.slots.swap(index, 2);
        let slot = &video.slots[2];
        *slot.buffer.data::<Pin>().unwrap().lock().unwrap() = Some(pixels);
        self.surface.attach(Some(&slot.buffer), 0, 0);
        self.surface.damage(0, 0, i32::MAX, i32::MAX);
        self.surface.commit();
        self.conn.flush()?;
        Ok(true)
    }
}

impl super::remote::Output for Output {
    fn compositor_scales(&self) -> bool {
        true
    }

    fn targets(&self) -> Option<[DisplayBuffer; 2]> {
        let slots = &self.active.as_ref()?.slots;
        Some([slots[0].pixels.clone(), slots[1].pixels.clone()])
    }

    fn frame(&mut self, bounds: Option<Rectangle>, image: &Bytes) -> bool {
        if let Some(active) = &self.active
            && let Some(rect) = bounds
            && active.rect.source == rect.source
            && active.slots[0].pixels.byte_len() == image.len()
        {
            let positioned = active.rect == rect;
            if self.present(image).unwrap_or(false) {
                return positioned;
            }
            self.hide();
        }
        false
    }

    fn render(&mut self, bounds: Option<Rectangle>, image: Option<&Bytes>) -> bool {
        let Some((rect, image)) = bounds.zip(image) else {
            self.hide();
            return false;
        };
        if let Some(video) = &mut self.active
            && video.rect.source == rect.source
        {
            if video.rect != rect {
                video.rect = rect;
                self.position(rect);
                self.surface.commit();
                let _ = self.conn.flush();
            }
            return true;
        }
        self.hide();
        let q = self.queue.handle();
        let slot = || Slot::new(&self.shm, &q, rect);
        let (Ok(a), Ok(b), Ok(c)) = (slot(), slot(), slot()) else {
            return false;
        };
        self.active = Some(Video {
            rect,
            slots: [a, b, c],
            direct: false,
        });
        self.position(rect);
        if self.present(image).unwrap_or(false) {
            log::info!("Wayland shared video {}x{}", rect.width, rect.height);
            true
        } else {
            self.hide();
            false
        }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.active = None;
        self.viewport.destroy();
        self.child.destroy();
        self.surface.destroy();
        let _ = self.conn.flush();
    }
}
