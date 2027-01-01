use super::{Presenter, SurfacePlacement, SurfaceRect, x11_fab_cutout_strips, x11_rect};
use anyhow::{Result, ensure};
use bytes::Bytes;
use gpui::Window;
use memmap2::MmapMut;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use raydesk_client::codec::DisplayBuffer;
use std::sync::Arc;
use tokio::sync::watch;
use x11rb::{
    connection::Connection,
    protocol::{
        shape::{ConnectionExt as _, SK, SO},
        shm::ConnectionExt as _,
        xfixes::ConnectionExt as _,
        xproto::{self, ConnectionExt as _, *},
    },
    rust_connection::RustConnection,
};

type CutoutKey = Option<(i32, i32, i32, i32)>;
type CutoutStrips = Arc<[(i16, i16, u16, u16)]>;
type FramePacket = (Bytes, CutoutStrips);

struct ActivePresenter {
    rect: SurfaceRect,
    cutout_key: CutoutKey,
    cutout_strips: CutoutStrips,
    latest: watch::Sender<FramePacket>,
    targets: Vec<DisplayBuffer>,
}

pub(crate) struct Output {
    display: RustConnection,
    window: xproto::Window,
    allow_shared: bool,
    surface: Option<ActivePresenter>,
    pointer_hidden: bool,
}

fn fab_cutout_for(
    placement: Option<SurfacePlacement>,
    rect: SurfaceRect,
) -> (CutoutKey, CutoutStrips) {
    let Some(p) = placement else {
        return (None, Arc::from([]));
    };
    let Some(fab) = p.fab_overlay else {
        return (None, Arc::from([]));
    };
    let key = Some((
        (fab.x * p.scale_factor).round() as i32,
        (fab.y * p.scale_factor).round() as i32,
        (fab.size * p.scale_factor).round() as i32,
        (fab.radius * p.scale_factor).round() as i32,
    ));
    let strips = x11_fab_cutout_strips(rect, fab, p.scale_factor);
    (key, Arc::from(strips))
}

impl Output {
    pub(crate) fn new(w: &Window) -> Option<Self> {
        let RawWindowHandle::Xcb(handle) = HasWindowHandle::window_handle(w).ok()?.as_raw() else {
            return None;
        };
        Some(Self {
            display: x11rb::connect(None).ok()?.0,
            window: handle.window.get(),
            allow_shared: std::env::var("RAYDESK_X11_SHM").as_deref() != Ok("0"),
            surface: None,
            pointer_hidden: false,
        })
    }

    fn try_hide_pointer(&self, hidden: bool) -> Result<()> {
        // The server expects to learn the version that a client uses first.
        self.display.xfixes_query_version(4, 0)?.reply()?;
        if hidden {
            self.display.xfixes_hide_cursor(self.window)?.check()?;
        } else {
            self.display.xfixes_show_cursor(self.window)?.check()?;
        }
        Ok(())
    }

    fn active(&mut self, bounds: Option<SurfaceRect>) -> Option<&mut ActivePresenter> {
        if self
            .surface
            .as_ref()
            .is_some_and(|s| Some(s.rect) != bounds)
        {
            self.surface = None;
        }
        self.surface.as_mut()
    }
}

impl Presenter for Output {
    fn hide_pointer(&mut self, hidden: bool) {
        if self.pointer_hidden != hidden {
            self.pointer_hidden = hidden;
            if let Err(error) = self.try_hide_pointer(hidden) {
                log::warn!("The pointer stays as it is: {error:#}");
            }
        }
    }

    fn targets(&self) -> Option<[DisplayBuffer; 2]> {
        let surface = self.surface.as_ref()?;
        let targets = &surface.targets;
        if let [a, b] = targets.as_slice() {
            return Some([a.clone(), b.clone()]);
        }
        // Prefer the first pair. The spare is needed only while the server
        // still owns one image and a newer picture is waiting to replace it.
        let latest = surface.latest.borrow();
        let mut available = targets.iter().filter(|b| !b.contains(&latest.0));
        Some([available.next()?.clone(), available.next()?.clone()])
    }

    fn frame(&mut self, placement: Option<SurfacePlacement>, image: &Bytes) -> bool {
        let bounds = placement.and_then(x11_rect);
        if let Some(current) = self.active(bounds) {
            let rect = current.rect;
            let (key, strips) = fab_cutout_for(placement, rect);
            if current.cutout_key != key {
                current.cutout_key = key;
                current.cutout_strips = strips;
            }
            let packet = (image.clone(), current.cutout_strips.clone());
            if current.latest.send(packet).is_ok() {
                return true;
            }
            self.allow_shared = false;
            self.surface = None;
        }

        // GPUI coalesces expose events. Wake it as soon as a new frame arrives.
        let expose = ExposeEvent {
            response_type: EXPOSE_EVENT,
            window: self.window,
            width: 1,
            height: 1,
            ..Default::default()
        };
        if let Ok(sent) = self
            .display
            .send_event(false, self.window, EventMask::EXPOSURE, expose)
        {
            sent.ignore_error();
            let _ = self.display.flush();
        }
        false
    }

    // Publish the first picture with the GPUI frame that installs its input handlers.
    fn render(&mut self, placement: Option<SurfacePlacement>, image: Option<&Bytes>) -> bool {
        let bounds = placement.and_then(x11_rect);
        if let Some(current) = self.active(bounds) {
            let rect = current.rect;
            let (key, strips) = fab_cutout_for(placement, rect);
            if current.cutout_key != key {
                current.cutout_key = key;
                current.cutout_strips = strips.clone();
                if let Some(img) = image {
                    let _ = current.latest.send((img.clone(), strips));
                }
            }
            return true;
        }
        if self.allow_shared
            && let Some(rect) = bounds
            && let Some(image) = image
        {
            let (key, strips) = fab_cutout_for(placement, rect);
            if self.start(rect, key, strips, image).is_ok() {
                return true;
            }
            self.allow_shared = false;
        }
        false
    }
}

impl Output {
    fn start(
        &mut self,
        rect: SurfaceRect,
        cutout_key: CutoutKey,
        cutout_strips: Arc<[(i16, i16, u16, u16)]>,
        image: &Bytes,
    ) -> Result<()> {
        let prefer_pixmap = std::env::var("RAYDESK_X11_SHM").as_deref() != Ok("put");
        let mut surface = Surface::new(self.window, rect, &cutout_strips, prefer_pixmap)?;
        let mode = match &surface.destination {
            Destination::Swap(_) => "pixmap",
            Destination::Upload { .. } => "image",
        };
        let (latest, mut frames) = watch::channel((image.clone(), cutout_strips.clone()));
        let targets = surface.targets();
        frames.mark_changed();
        // X11 can block on a slow compositor. Never wait for it on the UI thread,
        // and replace old pictures instead of queueing them while it is busy.
        tokio::task::spawn_blocking(move || {
            let runtime = tokio::runtime::Handle::current();
            while runtime.block_on(frames.changed()).is_ok() {
                let (frame, cutout) = frames.borrow_and_update().clone();
                if frames.has_changed().is_err()
                    || surface.sync_cutout(&cutout).is_err()
                    || surface.present(&frame).is_err()
                {
                    break;
                }
            }
        });
        self.surface = Some(ActivePresenter {
            rect,
            cutout_key,
            cutout_strips,
            latest,
            targets,
        });
        log::info!("X11 shared {mode} {}x{}", rect.width, rect.height);
        Ok(())
    }
}

// Full and half-resolution video need not be uploaded to a GPU atlas.
// A dedicated connection owns the child window and all its server-side resources.
struct Surface {
    conn: RustConnection,
    rect: SurfaceRect,
    child: xproto::Window,
    cutout: Vec<(i16, i16, u16, u16)>,
    back: Buffer,
    spare: Option<Buffer>,
    destination: Destination,
    shown: bool,
    current: Option<Bytes>,
    direct: bool,
}

enum Destination {
    Swap(Buffer),
    Upload { gc: Gcontext, depth: u8 },
}

struct Buffer {
    pixmap: Pixmap,
    segment: u32,
    pixels: DisplayBuffer,
}

impl Buffer {
    fn new(
        conn: &RustConnection,
        parent: xproto::Window,
        rect: SurfaceRect,
        depth: u8,
        shared: bool,
    ) -> Result<Self> {
        let (width, height) = (rect.width, rect.height);
        let size = u32::from(width) * u32::from(height) * 4 + DisplayBuffer::PADDING as u32;
        let segment = conn.generate_id()?;
        let fd = conn
            .shm_create_segment(segment, size, false)?
            .reply()?
            .shm_fd;
        // Only the back buffer is written. The server acknowledges the previous
        // draw before this mapping can become writable by the presenter again.
        let pixels = unsafe { MmapMut::map_mut(&fd)? };
        ensure!(pixels.len() == size as usize);
        let pixmap = conn.generate_id()?;
        if shared {
            conn.shm_create_pixmap(pixmap, parent, width, height, depth, segment, 0)?
                .check()?;
        } else {
            conn.create_pixmap(depth, pixmap, parent, width, height)?
                .check()?;
        }
        Ok(Self {
            pixmap,
            segment,
            pixels: DisplayBuffer::new(pixels),
        })
    }
}

impl Surface {
    fn apply_bounding_shape(
        conn: &RustConnection,
        child: xproto::Window,
        rect: SurfaceRect,
        strips: &[(i16, i16, u16, u16)],
    ) -> Result<()> {
        let full = [Rectangle {
            x: 0,
            y: 0,
            width: rect.width,
            height: rect.height,
        }];
        conn.shape_rectangles(
            SO::SET,
            SK::BOUNDING,
            ClipOrdering::UNSORTED,
            child,
            0,
            0,
            &full,
        )?
        .check()?;
        if !strips.is_empty() {
            let hole: Vec<Rectangle> = strips
                .iter()
                .map(|&(x, y, width, height)| Rectangle {
                    x,
                    y,
                    width,
                    height,
                })
                .collect();
            conn.shape_rectangles(
                SO::SUBTRACT,
                SK::BOUNDING,
                ClipOrdering::UNSORTED,
                child,
                0,
                0,
                &hole,
            )?
            .check()?;
        }
        Ok(())
    }

    fn new(
        parent: xproto::Window,
        rect: SurfaceRect,
        cutout: &[(i16, i16, u16, u16)],
        prefer_pixmap: bool,
    ) -> Result<Self> {
        let (conn, _) = x11rb::connect(None)?;
        let depth = conn.get_geometry(parent)?.reply()?.depth;
        ensure!(
            matches!(depth, 24 | 32)
                && conn
                    .setup()
                    .pixmap_formats
                    .iter()
                    .any(|f| f.depth == depth && f.bits_per_pixel == 32)
        );
        let shm = conn.shm_query_version()?.reply()?;
        let shared = prefer_pixmap
            && shm.shared_pixmaps
            && shm.pixmap_format == u8::from(ImageFormat::Z_PIXMAP);
        let back = Buffer::new(&conn, parent, rect, depth, shared)?;
        let (destination, background) = if shared {
            let front = Buffer::new(&conn, parent, rect, depth, true)?;
            let background = front.pixmap;
            (Destination::Swap(front), background)
        } else {
            let gc = conn.generate_id()?;
            conn.create_gc(gc, back.pixmap, &CreateGCAux::new())?
                .check()?;
            (Destination::Upload { gc, depth }, back.pixmap)
        };
        let spare = if shared && u32::from(rect.width) * u32::from(rect.height) > 1920 * 1080 {
            Buffer::new(&conn, parent, rect, depth, true).ok()
        } else {
            None
        };
        let child = conn.generate_id()?;
        conn.create_window(
            depth,
            child,
            parent,
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new().background_pixmap(background),
        )?
        .check()?;
        // All input, focus, and drag-and-drop still belong to GPUI.
        conn.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, child, 0, 0, &[])?
            .check()?;
        if !cutout.is_empty() {
            Self::apply_bounding_shape(&conn, child, rect, cutout)?;
        }
        let current = match &destination {
            Destination::Swap(front) => front.pixels.write(|_| Ok(()))?,
            Destination::Upload { .. } => None,
        };
        Ok(Self {
            conn,
            rect,
            child,
            cutout: cutout.to_vec(),
            back,
            spare,
            destination,
            shown: false,
            current,
            direct: false,
        })
    }

    fn sync_cutout(&mut self, next: &[(i16, i16, u16, u16)]) -> Result<()> {
        if self.cutout.as_slice() != next {
            Self::apply_bounding_shape(&self.conn, self.child, self.rect, next)?;
            self.cutout.clear();
            self.cutout.extend_from_slice(next);
        }
        Ok(())
    }

    fn targets(&self) -> Vec<DisplayBuffer> {
        match &self.destination {
            Destination::Swap(front) => {
                let mut targets = vec![self.back.pixels.clone(), front.pixels.clone()];
                if let Some(spare) = &self.spare {
                    targets.push(spare.pixels.clone());
                }
                targets
            }
            Destination::Upload { .. } => Vec::new(),
        }
    }

    fn present(&mut self, pixels: &Bytes) -> Result<()> {
        let (w, h) = (self.rect.width, self.rect.height);
        if let Some(spare) = &mut self.spare
            && spare.pixels.contains(pixels)
        {
            std::mem::swap(spare, &mut self.back);
        }
        let output = &self.back.pixels;
        let next = if output.contains(pixels) {
            if !self.direct {
                log::info!("X11 direct decode {w}x{h}");
                self.direct = true;
            }
            pixels.clone()
        } else {
            let Some(image) = output.write(|map| {
                let target = &mut map[..output.byte_len()];
                if target.len() == pixels.len() {
                    target.copy_from_slice(pixels);
                } else {
                    ensure!(w % 2 == 0 && h % 2 == 0 && target.len() == 4 * pixels.len());
                    double(pixels, target, usize::from(w) * 4);
                }
                Ok(())
            })?
            else {
                // A newer frame already owns the back buffer.
                return Ok(());
            };
            image
        };
        let update = match self.destination {
            Destination::Swap(_) => self.conn.change_window_attributes(
                self.child,
                &ChangeWindowAttributesAux::new().background_pixmap(self.back.pixmap),
            )?,
            Destination::Upload { gc, depth } => self.conn.shm_put_image(
                self.back.pixmap,
                gc,
                w,
                h,
                0,
                0,
                w,
                h,
                0,
                0,
                depth,
                ImageFormat::Z_PIXMAP.into(),
                false,
                self.back.segment,
                0,
            )?,
        };
        let draw = if self.shown {
            self.conn.clear_area(false, self.child, 0, 0, 0, 0)?
        } else {
            self.conn.map_window(self.child)?
        };
        draw.check()?;
        update.check()?;
        if let Destination::Swap(front) = &mut self.destination {
            std::mem::swap(front, &mut self.back);
            // Keep the displayed mapping read-only until the next swap is acknowledged.
            self.current = Some(next);
        }
        self.shown = true;
        Ok(())
    }
}

// Bilinear 2x at pixel centers. Each odd line holds the horizontal result
// until the next row arrives, so no intermediate image is needed.
fn double(source: &[u8], target: &mut [u8], stride: usize) {
    let mix = |a: u8, b: u8| ((3 * u16::from(a) + u16::from(b) + 2) >> 2) as u8;
    let mut previous: Option<&mut [u8]> = None;
    for (pixels, rows) in source
        .chunks_exact(stride / 2)
        .zip(target.chunks_exact_mut(stride * 2))
    {
        let (even, odd) = rows.split_at_mut(stride);
        odd[..4].copy_from_slice(&pixels[..4]);
        odd[stride - 4..].copy_from_slice(&pixels[pixels.len() - 4..]);
        for (pair, neighbors) in odd[4..stride - 4]
            .as_chunks_mut::<8>()
            .0
            .iter_mut()
            .zip(pixels.windows(8).step_by(4))
        {
            for c in 0..4 {
                pair[c] = mix(neighbors[c], neighbors[c + 4]);
                pair[c + 4] = mix(neighbors[c + 4], neighbors[c]);
            }
        }
        if let Some(prev) = previous {
            for ((a, b), out) in prev.iter_mut().zip(odd.iter()).zip(even) {
                *out = mix(*b, *a);
                *a = mix(*a, *b);
            }
        } else {
            even.copy_from_slice(odd);
        }
        previous = Some(odd);
    }
}

#[test]
fn doubling_preserves_corners_and_interpolates_both_axes() {
    let pixels = [
        0, 0, 20, 255, 200, 0, 20, 255, 0, 120, 20, 255, 200, 120, 20, 255,
    ];
    let mut out = [0; 64];
    double(&pixels, &mut out, 16);
    for (y, row) in out.as_chunks::<16>().0.iter().enumerate() {
        for (x, pixel) in row.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(*pixel, [[0, 50, 150, 200][x], [0, 30, 90, 120][y], 20, 255]);
        }
    }
}

#[test]
#[ignore = "needs a display with X11 shared pixmaps"]
fn direct_frame_can_replace_a_queued_4k_picture_before_the_screen_is_released() -> Result<()> {
    let (conn, index) = x11rb::connect(None)?;
    let root = conn.setup().roots[index].root;
    let rect = SurfaceRect {
        width: 3840,
        height: 2160,
        ..Default::default()
    };
    let mut surface = Surface::new(root, rect, &[], true)?;
    let targets = surface.targets();
    let paint = |value: u8| -> Result<Bytes> {
        for target in &targets {
            if let Some(pixels) = target.write(|pixels| {
                pixels.fill(value);
                Ok(())
            })? {
                return Ok(pixels);
            }
        }
        anyhow::bail!("no writable shared picture")
    };
    surface.present(&paint(0x41)?)?;
    let older = paint(0x42)?;
    let latest = paint(0x43)?;
    assert!(paint(0x44).is_err());
    surface.present(&latest)?;
    let pixel = conn
        .get_image(ImageFormat::Z_PIXMAP, surface.child, 8, 8, 1, 1, !0)?
        .reply()?
        .data[0];
    assert_eq!(pixel, 0x43);
    assert_eq!(older[0], 0x42);
    assert!(paint(0x45).is_ok());
    Ok(())
}

#[test]
#[ignore = "needs an isolated X display with shared pixmaps"]
fn direct_frame_remains_read_only_until_the_replacement_is_visible() -> Result<()> {
    let (conn, index) = x11rb::connect(None)?;
    let root = conn.setup().roots[index].root;
    let mut surface = Surface::new(
        root,
        SurfaceRect {
            width: 96,
            height: 64,
            ..Default::default()
        },
        &[],
        true,
    )?;
    let sample = |window| -> Result<u8> {
        conn.clear_area(false, window, 8, 8, 1, 1)?;
        Ok(conn
            .get_image(ImageFormat::Z_PIXMAP, window, 8, 8, 1, 1, !0)?
            .reply()?
            .data[0])
    };
    assert!(matches!(surface.destination, Destination::Swap(_)));
    let first = surface.back.pixels.clone();
    let paint = |target: &DisplayBuffer, color: u8| {
        target.write(|map| {
            map.fill(color);
            Ok(())
        })
    };
    let pixels = paint(&first, 0x34)?.unwrap();
    surface.present(&pixels)?;
    drop(pixels);
    assert!(paint(&first, 0x17)?.is_none());
    assert_eq!(sample(surface.child)?, 0x34);
    let newer = paint(&surface.back.pixels, 0xee)?.unwrap();
    surface.present(&Bytes::from(vec![1; 96 * 64 * 4]))?;
    assert_eq!(sample(surface.child)?, 0x34);
    surface.present(&newer)?;
    assert!(paint(&first, 0x41)?.is_some());
    assert_eq!(sample(surface.child)?, 0xee);
    Ok(())
}

#[test]
#[ignore = "needs an isolated X display with two equal-height video regions"]
fn redraw_latest_pixels_after_swapping_backgrounds() -> Result<()> {
    use std::time::Instant;
    let (conn, index) = x11rb::connect(None)?;
    let screen = &conn.setup().roots[index];
    let rect = SurfaceRect {
        width: screen.width_in_pixels,
        height: screen.height_in_pixels / 2,
        ..Default::default()
    };
    let lower = SurfaceRect {
        y: rect.height as i16,
        ..rect
    };
    let mut surfaces = [
        Surface::new(screen.root, rect, &[], false)?,
        Surface::new(screen.root, lower, &[], true)?,
    ];
    assert!(matches!(surfaces[1].destination, Destination::Swap(_)));
    let len = usize::from(rect.width) * usize::from(rect.height) * 4;
    let colors = [0x21, 0xbc, 0x83].map(|c| Bytes::from(vec![c; len]));
    let mut elapsed = [Vec::new(), Vec::new()];
    for n in 0..210 {
        let pixels = &colors[n % colors.len()];
        for i in [n % 2, 1 - n % 2] {
            let surface = &mut surfaces[i];
            let start = Instant::now();
            surface.present(pixels)?;
            if n >= 10 {
                elapsed[i].push(start.elapsed().as_secs_f64() * 1e3);
            }
            conn.clear_area(false, surface.child, 8, 8, 1, 1)?;
            let sample = conn
                .get_image(ImageFormat::Z_PIXMAP, surface.child, 8, 8, 1, 1, !0)?
                .reply()?;
            assert_eq!(sample.data[..3], pixels[..3]);
        }
    }
    for (path, mut times) in ["image", "pixmap"].into_iter().zip(elapsed) {
        times.sort_by(f64::total_cmp);
        println!(
            "{path} {}x{} median {:.3} ms p95 {:.3} ms",
            rect.width, rect.height, times[99], times[189]
        );
    }
    Ok(())
}
