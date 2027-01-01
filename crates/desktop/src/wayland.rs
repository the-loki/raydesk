use super::{
    FabOverlay, LastPicture, Presenter, SurfacePlacement, SurfaceRect, reserved_rows, wayland_rect,
};
use anyhow::{Result, ensure};
use bytes::Bytes;
use gpui::{Platform, Window};
use memmap2::MmapMut;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use raydesk_client::codec::{DisplayBuffer, frame_len};
use std::{
    fs::OpenOptions,
    io::Write,
    os::fd::AsFd,
    rc::Rc,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    backend::{Backend, ObjectId},
    delegate_noop,
    globals::{GlobalList, GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_compositor::WlCompositor,
        wl_region::WlRegion,
        wl_registry::{self, WlRegistry},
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

struct RegistryState;

impl Dispatch<WlRegistry, GlobalListContents> for RegistryState {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

// Keep the shared Wayland display registry independent of clipboard data-device
// bindings so zero-copy video presentation works even when selection setup fails.
pub(crate) struct DisplayContext {
    pub(crate) conn: Connection,
    pub(crate) globals: GlobalList,
    _registry_queue: EventQueue<RegistryState>,
    pub(crate) platform: Rc<dyn Platform>,
}

impl DisplayContext {
    pub(crate) fn connect(w: &Window, platform: Rc<dyn Platform>) -> Option<Rc<Self>> {
        let RawDisplayHandle::Wayland(handle) = w.display_handle().ok()?.as_raw() else {
            return None;
        };
        let backend = unsafe { Backend::from_foreign_display(handle.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        let (globals, queue) = registry_queue_init::<RegistryState>(&conn).ok()?;
        Some(Rc::new(Self {
            conn,
            globals,
            _registry_queue: queue,
            platform,
        }))
    }
}

#[derive(Clone, Copy, PartialEq)]
struct BadgeKey {
    x: i32,
    y: i32,
    logical_size: i32,
    pixel_size: u32,
    opacity: f32,
}

struct Badge {
    surface: WlSurface,
    sub: WlSubsurface,
    viewport: WpViewport,
    buffer: Option<WlBuffer>,
    key: Option<BadgeKey>,
}

impl Badge {
    fn hide(&mut self) {
        if self.key.take().is_some() {
            self.surface.attach(None, 0, 0);
            self.surface.commit();
            if let Some(buf) = self.buffer.take() {
                buf.destroy();
            }
        }
    }

    fn update(
        &mut self,
        fab: Option<FabOverlay>,
        scale_factor: f32,
        shm: &WlShm,
        q: &QueueHandle<Events>,
    ) {
        let Some(fab) = fab else {
            self.hide();
            return;
        };
        let logical_size = fab.size.round().max(1.0) as i32;
        let scale = scale_factor.clamp(1.0, 2.0);
        let pixel_size = (fab.size * scale).round().clamp(1.0, 128.0) as u32;
        let next = BadgeKey {
            x: fab.x.round() as i32,
            y: fab.y.round() as i32,
            logical_size,
            pixel_size,
            opacity: fab.opacity,
        };
        if self.key == Some(next) {
            return;
        }
        let need_redraw = self
            .key
            .is_none_or(|prev| prev.pixel_size != next.pixel_size || prev.opacity != next.opacity);
        if need_redraw {
            let pixels = rasterize_fab_badge(pixel_size, fab.opacity);
            let Ok(file) = write_badge_shm(&pixels) else {
                self.hide();
                return;
            };
            let pool = shm.create_pool(file.as_fd(), pixels.len() as i32, q, ());
            let buffer = pool.create_buffer(
                0,
                pixel_size as i32,
                pixel_size as i32,
                (pixel_size * 4) as i32,
                Format::Argb8888,
                q,
                Pin::default(),
            );
            pool.destroy();
            drop(file);
            if let Some(old) = self.buffer.replace(buffer) {
                old.destroy();
            }
            if let Some(buf) = &self.buffer {
                self.surface.attach(Some(buf), 0, 0);
                self.surface.damage(0, 0, i32::MAX, i32::MAX);
            }
        }
        self.viewport
            .set_destination(next.logical_size, next.logical_size);
        self.sub.set_position(next.x, next.y);
        self.surface.commit();
        self.key = Some(next);
    }
}

impl Drop for Badge {
    fn drop(&mut self) {
        self.hide();
        self.viewport.destroy();
        self.sub.destroy();
        self.surface.destroy();
    }
}

static BADGE_SEQ: AtomicU64 = AtomicU64::new(0);

// Unlinked per-buffer shm file avoids touching `/memfd:raydesk-video` mappings.
fn write_badge_shm(pixels: &[u8]) -> Result<std::fs::File> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let seq = BADGE_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!("raydesk-badge-{}-{seq}.shm", std::process::id()));
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)?;
    let _ = std::fs::remove_file(&path);
    file.write_all(pixels)?;
    Ok(file)
}

const LOGO_PNG: &[u8] = include_bytes!("../../../web/logo.png");
static LOGO_RGBA: OnceLock<image::RgbaImage> = OnceLock::new();

fn decoded_logo() -> &'static image::RgbaImage {
    LOGO_RGBA.get_or_init(|| {
        image::load_from_memory_with_format(LOGO_PNG, image::ImageFormat::Png)
            .expect("embedded logo.png must be a valid PNG")
            .to_rgba8()
    })
}

/// The logo as premultiplied pixels in the byte order of the compositor.
fn rasterize_fab_badge(size: u32, opacity: f32) -> Vec<u8> {
    let filter = image::imageops::FilterType::Lanczos3;
    let logo = image::imageops::resize(decoded_logo(), size, size, filter);
    let premultiplied = |pixel: &image::Rgba<u8>| {
        let [r, g, b, a] = pixel.0.map(f32::from);
        let alpha = a / 255. * opacity;
        [b * alpha, g * alpha, r * alpha, 255. * alpha].map(|value| value.round() as u8)
    };
    logo.pixels().flat_map(premultiplied).collect()
}

pub(crate) struct Output {
    viewport: WpViewport,
    surface: WlSurface,
    child: WlSubsurface,
    badge: Badge,
    shm: WlShm,
    queue: EventQueue<Events>,
    active: Option<Video>,
    conn: Connection,
    platform: Rc<dyn Platform>,
}

struct Video {
    rect: SurfaceRect,
    /// The rows at the top that the window shows itself.
    reserved: u16,
    slots: [Slot; 3],
    direct: bool,
}

struct Slot {
    buffer: WlBuffer,
    pixels: DisplayBuffer,
}

impl Slot {
    fn new(shm: &WlShm, q: &QueueHandle<Events>, rect: SurfaceRect) -> Result<Self> {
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
    pub(crate) fn new(w: &Window, ctx: &DisplayContext) -> Result<Self> {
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
        let parent = WlSurface::from_id(&ctx.conn, id)?;
        let queue = ctx.conn.new_event_queue();
        let q = queue.handle();
        let scaling: WpViewporter = ctx.globals.bind(&q, 1..=1, ())?;
        let shm: WlShm = ctx.globals.bind(&q, 1..=1, ())?;
        let compositor: WlCompositor = ctx.globals.bind(&q, 3..=4, ())?;
        let subs: WlSubcompositor = ctx.globals.bind(&q, 1..=1, ())?;
        let surface = compositor.create_surface(&q, ());
        let child = subs.get_subsurface(&surface, &parent, &q, ());
        let viewport = scaling.get_viewport(&surface, &q, ());
        let empty = compositor.create_region(&q, ());
        surface.set_input_region(Some(&empty));
        child.set_desync();

        let badge_surface = compositor.create_surface(&q, ());
        let badge_sub = subs.get_subsurface(&badge_surface, &parent, &q, ());
        let badge_viewport = scaling.get_viewport(&badge_surface, &q, ());
        badge_surface.set_input_region(Some(&empty));
        badge_sub.set_desync();
        badge_sub.place_above(&surface);

        empty.destroy();
        subs.destroy();
        scaling.destroy();
        Ok(Self {
            surface,
            viewport,
            child,
            badge: Badge {
                surface: badge_surface,
                sub: badge_sub,
                viewport: badge_viewport,
                buffer: None,
                key: None,
            },
            shm,
            queue,
            active: None,
            conn: ctx.conn.clone(),
            platform: ctx.platform.clone(),
        })
    }

    fn position(&self, rect: SurfaceRect, reserved: u16) {
        let (width, height) = (f64::from(rect.source.0), f64::from(rect.source.1));
        // The protocol counts in 256ths. A rounded sum could reach beyond the picture.
        let top = height * f64::from(reserved) / f64::from(rect.height);
        let top = (top * 256.).floor() / 256.;
        self.viewport.set_source(0., top, width, height - top);
        self.viewport
            .set_destination(i32::from(rect.width), i32::from(rect.height - reserved));
        self.child
            .set_position(i32::from(rect.x), i32::from(rect.y) + i32::from(reserved));
    }

    fn hide(&mut self) {
        let mut changed = false;
        if self.active.take().is_some() {
            self.surface.attach(None, 0, 0);
            self.surface.commit();
            changed = true;
        }
        if self.badge.key.is_some() {
            self.badge.hide();
            changed = true;
        }
        if changed {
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

impl Presenter for Output {
    fn draws_button(&self) -> bool {
        true
    }

    fn hide_pointer(&mut self, hidden: bool) {
        // The next movement shows it again by itself.
        if hidden {
            self.platform.hide_cursor_until_mouse_moves();
        }
    }

    fn targets(&self) -> Option<[DisplayBuffer; 2]> {
        let slots = &self.active.as_ref()?.slots;
        Some([slots[0].pixels.clone(), slots[1].pixels.clone()])
    }

    fn frame(&mut self, placement: Option<SurfacePlacement>, image: &Bytes) -> bool {
        let bounds = placement.and_then(wayland_rect);
        if let Some(active) = &self.active
            && let Some(rect) = bounds
            && active.rect.source == rect.source
            && active.slots[0].pixels.byte_len() == image.len()
        {
            let mut positioned = active.rect == rect;
            if let Some(p) = placement {
                positioned &= active.reserved == reserved_rows(p, rect, 1.0);
                let q = self.queue.handle();
                self.badge
                    .update(p.fab_overlay, p.scale_factor, &self.shm, &q);
            }
            if self.present(image).unwrap_or(false) {
                return positioned;
            }
            self.hide();
        }
        false
    }

    fn render(&mut self, placement: Option<SurfacePlacement>, image: &LastPicture<'_>) -> bool {
        let Some((p, rect)) = placement.and_then(|p| Some((p, wayland_rect(p)?))) else {
            self.hide();
            return false;
        };
        let reserved = reserved_rows(p, rect, 1.0);
        let q = self.queue.handle();
        if let Some(video) = &mut self.active
            && video.rect.source == rect.source
        {
            if (video.rect, video.reserved) != (rect, reserved) {
                (video.rect, video.reserved) = (rect, reserved);
                self.position(rect, reserved);
                self.surface.commit();
            }
            self.badge
                .update(p.fab_overlay, p.scale_factor, &self.shm, &q);
            let _ = self.conn.flush();
            return true;
        }
        self.hide();
        let Some(image) = image() else {
            return false;
        };
        let slot = || Slot::new(&self.shm, &q, rect);
        let (Ok(a), Ok(b), Ok(c)) = (slot(), slot(), slot()) else {
            return false;
        };
        self.active = Some(Video {
            rect,
            reserved,
            slots: [a, b, c],
            direct: false,
        });
        self.position(rect, reserved);
        self.badge
            .update(p.fab_overlay, p.scale_factor, &self.shm, &q);
        if self.present(&image).unwrap_or(false) {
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
        self.badge.hide();
        self.viewport.destroy();
        self.child.destroy();
        self.surface.destroy();
        let _ = self.conn.flush();
    }
}

#[test]
fn the_button_over_the_video_is_the_logo_with_clear_corners() {
    let size = 40;
    let pixels = rasterize_fab_badge(size, 1.0);
    let quiet = rasterize_fab_badge(size, 0.5);
    assert_eq!(pixels.len(), (size * size * 4) as usize);
    let at = |pixels: &[u8], x: u32, y: u32| -> [u8; 4] {
        let i = ((y * size + x) * 4) as usize;
        pixels[i..i + 4].try_into().unwrap()
    };
    assert!(at(&pixels, 0, 0)[3] < 16);
    // Blue, green, red and alpha of the yellow beside the letter.
    let [blue, green, red, alpha] = at(&pixels, 3, 20);
    assert!(blue < 80 && green > 180 && red > 230 && alpha == 255);
    let [_, _, dimmed, alpha] = at(&quiet, 3, 20);
    assert!((120..=124).contains(&dimmed) && (126..=129).contains(&alpha));
}
