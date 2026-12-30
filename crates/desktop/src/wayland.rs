use super::{FabOverlay, Presenter, SurfacePlacement, SurfaceRect, wayland_rect};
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
        Mutex,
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

#[derive(Clone, Copy, PartialEq, Eq)]
struct BadgeKey {
    x: i32,
    y: i32,
    logical_size: i32,
    pixel_size: u32,
    status_rgb: u32,
    hovered: bool,
    quiet: bool,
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
            status_rgb: fab.status_rgb,
            hovered: fab.hovered,
            quiet: fab.fullscreen_quiet,
        };
        if self.key == Some(next) {
            return;
        }
        let need_redraw = self.key.is_none_or(|prev| {
            prev.pixel_size != next.pixel_size
                || prev.status_rgb != next.status_rgb
                || prev.hovered != next.hovered
                || prev.quiet != next.quiet
        });
        if need_redraw {
            let pixels = rasterize_fab_badge(
                pixel_size,
                fab.radius * scale,
                fab.status_rgb,
                fab.hovered,
                fab.fullscreen_quiet,
            );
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

fn blend_premul(dst: &mut [u8], r: u8, g: u8, b: u8, a: f32) {
    let src_a = a.clamp(0.0, 1.0);
    if src_a <= 0.0 {
        return;
    }
    let inv = 1.0 - src_a;
    let dst_b = f32::from(dst[0]) / 255.0;
    let dst_g = f32::from(dst[1]) / 255.0;
    let dst_r = f32::from(dst[2]) / 255.0;
    let dst_a = f32::from(dst[3]) / 255.0;
    let out_a = src_a + dst_a * inv;
    let out_r = (f32::from(r) / 255.0) * src_a + dst_r * inv;
    let out_g = (f32::from(g) / 255.0) * src_a + dst_g * inv;
    let out_b = (f32::from(b) / 255.0) * src_a + dst_b * inv;
    dst[0] = (out_b * 255.0).round().clamp(0.0, 255.0) as u8;
    dst[1] = (out_g * 255.0).round().clamp(0.0, 255.0) as u8;
    dst[2] = (out_r * 255.0).round().clamp(0.0, 255.0) as u8;
    dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

fn rounded_box_sdf(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - hx + r;
    let qy = (py - cy).abs() - hy + r;
    (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - r
}

fn seg_dist(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let len2 = vx * vx + vy * vy;
    let t = if len2 <= 1e-6 {
        0.0
    } else {
        (((px - ax) * vx + (py - ay) * vy) / len2).clamp(0.0, 1.0)
    };
    (px - (ax + vx * t)).hypot(py - (ay + vy * t))
}

pub(crate) fn rasterize_fab_badge(
    size: u32,
    radius: f32,
    status_rgb: u32,
    hovered: bool,
    quiet: bool,
) -> Vec<u8> {
    let mut buf = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let half = s * 0.5;
    let opacity = if hovered {
        1.0
    } else if quiet {
        0.42
    } else {
        0.88
    };
    let (br, bg, bb, ba) = if hovered {
        (0x5b, 0x7b, 0xff, 0.95)
    } else {
        (0xff, 0xff, 0xff, 0.22)
    };
    let sr = ((status_rgb >> 16) & 0xff) as u8;
    let sg = ((status_rgb >> 8) & 0xff) as u8;
    let sb = (status_rgb & 0xff) as u8;

    let scale = s / 34.0;
    let dot_cx = 27.0 * scale;
    let dot_cy = 27.0 * scale;
    let dot_r = 3.0 * scale;
    let ring_r = 4.5 * scale;

    let frame_hx = 7.4 * scale;
    let frame_hy = 6.4 * scale;
    let frame_r = 2.6 * scale;
    let stroke_w = 0.85 * scale;

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let idx = ((y * size + x) * 4) as usize;
            let pix = &mut buf[idx..idx + 4];

            let d = rounded_box_sdf(px, py, half, half, half - 0.5, half - 0.5, radius);
            let body_cov = (0.5 - d).clamp(0.0, 1.0);
            if body_cov > 0.0 {
                let bg_alpha = if hovered { 0.94 } else { 0.82 } * opacity * body_cov;
                blend_premul(pix, 0x0e, 0x12, 0x1c, bg_alpha);
                let border_cov = (1.0 - (d + 0.7).abs()).clamp(0.0, 1.0) * body_cov;
                if border_cov > 0.0 {
                    blend_premul(pix, br, bg, bb, ba * opacity * border_cov);
                }
            }

            // Geometric prism-ray viewport emblem centered in the badge.
            let fd = rounded_box_sdf(px, py, half, half, frame_hx, frame_hy, frame_r);
            let frame_cov = (stroke_w - fd.abs()).clamp(0.0, 1.0);
            let c1 = seg_dist(
                px,
                py,
                14.5 * scale,
                14.0 * scale,
                18.2 * scale,
                17.0 * scale,
            )
            .min(seg_dist(
                px,
                py,
                18.2 * scale,
                17.0 * scale,
                14.5 * scale,
                20.0 * scale,
            ));
            let c2 = seg_dist(
                px,
                py,
                18.8 * scale,
                14.2 * scale,
                21.4 * scale,
                17.0 * scale,
            )
            .min(seg_dist(
                px,
                py,
                21.4 * scale,
                17.0 * scale,
                18.8 * scale,
                19.8 * scale,
            ));
            let glyph_cov = frame_cov
                .max((stroke_w * 1.1 - c1).clamp(0.0, 1.0))
                .max(((stroke_w - c2).clamp(0.0, 1.0)) * 0.75);
            if glyph_cov > 0.0 && body_cov > 0.0 {
                blend_premul(pix, 0xf1, 0xf5, 0xfb, glyph_cov * opacity);
            }

            // Bottom-right live status dot with dark ring cutout.
            let dd = (px - dot_cx).hypot(py - dot_cy);
            let ring_cov = (ring_r + 0.5 - dd).clamp(0.0, 1.0);
            if ring_cov > 0.0 && body_cov > 0.0 {
                blend_premul(pix, 0x0e, 0x12, 0x1c, ring_cov * opacity);
            }
            let dot_cov = (dot_r + 0.5 - dd).clamp(0.0, 1.0);
            if dot_cov > 0.0 && body_cov > 0.0 {
                blend_premul(pix, sr, sg, sb, dot_cov * opacity.max(0.75));
            }
        }
    }
    buf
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
    _platform: Rc<dyn Platform>,
}

struct Video {
    rect: SurfaceRect,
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
            _platform: ctx.platform.clone(),
        })
    }

    fn position(&self, rect: SurfaceRect) {
        self.viewport
            .set_destination(i32::from(rect.width), i32::from(rect.height));
        self.child
            .set_position(i32::from(rect.x), i32::from(rect.y));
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
            let positioned = active.rect == rect;
            if let Some(p) = placement {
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

    fn render(&mut self, placement: Option<SurfacePlacement>, image: Option<&Bytes>) -> bool {
        let bounds = placement.and_then(wayland_rect);
        let Some((rect, image)) = bounds.zip(image) else {
            self.hide();
            return false;
        };
        let p = placement.unwrap();
        let q = self.queue.handle();
        if let Some(video) = &mut self.active
            && video.rect.source == rect.source
        {
            if video.rect != rect {
                video.rect = rect;
                self.position(rect);
                self.surface.commit();
            }
            self.badge
                .update(p.fab_overlay, p.scale_factor, &self.shm, &q);
            let _ = self.conn.flush();
            return true;
        }
        self.hide();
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
        self.badge
            .update(p.fab_overlay, p.scale_factor, &self.shm, &q);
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
        self.badge.hide();
        self.viewport.destroy();
        self.child.destroy();
        self.surface.destroy();
        let _ = self.conn.flush();
    }
}

#[test]
fn fab_badge_rasterizer_renders_transparent_corners_obsidian_fill_and_status_dot() {
    let pixels = rasterize_fab_badge(34, 10.0, 0x34d399, false, false);
    assert_eq!(pixels.len(), 34 * 34 * 4);
    let px = |x: usize, y: usize| -> [u8; 4] {
        let i = (y * 34 + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };
    // Outer rounded corner stays fully transparent.
    assert_eq!(px(0, 0)[3], 0);
    // Interior obsidian fill is dark translucent.
    let fill = px(6, 17);
    assert!(fill[3] > 150 && fill[2] < 40 && fill[1] < 40 && fill[0] < 50);
    // Bottom-right emerald status dot renders green-dominant premultiplied pixel.
    let dot = px(27, 27);
    assert!(dot[1] > dot[2] && dot[1] > 120 && dot[3] > 180);
}
