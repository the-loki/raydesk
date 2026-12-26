use anyhow::{Result, ensure};
use gpui::{RenderImage, Window};
use memmap2::MmapMut;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::Arc;
use tokio::sync::watch;
use x11rb::{
    connection::Connection,
    protocol::{
        shape::{ConnectionExt as _, SK, SO},
        shm::ConnectionExt as _,
        xproto::{self, ConnectionExt as _, *},
    },
    rust_connection::RustConnection,
};

pub struct Output {
    display: RustConnection,
    window: xproto::Window,
    allow_shared: bool,
    surface: Option<Presenter>,
}

struct Presenter {
    rect: Rectangle,
    latest: watch::Sender<Arc<RenderImage>>,
}

impl Output {
    pub fn new(w: &Window) -> Option<Self> {
        let RawWindowHandle::Xcb(handle) = HasWindowHandle::window_handle(w).ok()?.as_raw() else {
            return None;
        };
        Some(Self {
            display: x11rb::connect(None).ok()?.0,
            window: handle.window.get(),
            allow_shared: std::env::var("RAYDESK_X11_SHM").as_deref() != Ok("0"),
            surface: None,
        })
    }

    fn active(&mut self, bounds: Option<Rectangle>) -> Option<&Presenter> {
        let coords = |r: Rectangle| (r.x, r.y, r.width, r.height);
        if self
            .surface
            .as_ref()
            .is_some_and(|s| Some(coords(s.rect)) != bounds.map(coords))
        {
            self.surface = None;
        }
        self.surface.as_ref()
    }

    pub fn frame(&mut self, bounds: Option<Rectangle>, image: &Arc<RenderImage>) -> bool {
        if let Some(current) = self.active(bounds) {
            if current.latest.send(image.clone()).is_ok() {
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
    pub fn render(&mut self, bounds: Option<Rectangle>, image: &Arc<RenderImage>) -> bool {
        if self.active(bounds).is_some() {
            return true;
        }
        if self.allow_shared
            && let Some(rect) = bounds
        {
            if self.start(rect, image).is_ok() {
                return true;
            }
            self.allow_shared = false;
        }
        false
    }

    fn start(&mut self, rect: Rectangle, image: &Arc<RenderImage>) -> Result<()> {
        let mut surface = Surface::new(self.window, rect)?;
        let (latest, mut frames) = watch::channel(image.clone());
        frames.mark_changed();
        // X11 can block on a slow compositor. Never wait for it on the UI thread,
        // and replace old pictures instead of queueing them while it is busy.
        tokio::task::spawn_blocking(move || {
            let runtime = tokio::runtime::Handle::current();
            while runtime.block_on(frames.changed()).is_ok() {
                let frame = frames.borrow_and_update().clone();
                if frames.has_changed().is_err()
                    || surface.present(frame.as_bytes(0).unwrap()).is_err()
                {
                    break;
                }
            }
        });
        self.surface = Some(Presenter { rect, latest });
        log::info!("X11 shared image {}x{}", rect.width, rect.height);
        Ok(())
    }
}

// Unscaled video need not be uploaded to a GPU atlas.
// A dedicated connection owns the child window and all its server-side resources.
struct Surface {
    conn: RustConnection,
    rect: Rectangle,
    child: xproto::Window,
    pixmap: Pixmap,
    gc: Gcontext,
    segment: u32,
    pixels: MmapMut,
    depth: u8,
    shown: bool,
}

impl Surface {
    fn new(parent: xproto::Window, rect: Rectangle) -> Result<Self> {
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
        conn.shm_query_version()?.reply()?;
        let (width, height) = (rect.width, rect.height);
        let size = u32::from(width) * u32::from(height) * 4;
        let segment = conn.generate_id()?;
        let fd = conn
            .shm_create_segment(segment, size, false)?
            .reply()?
            .shm_fd;
        // The X server reads only for ShmPutImage, completed before the next write.
        let pixels = unsafe { MmapMut::map_mut(&fd)? };
        ensure!(pixels.len() == size as usize);
        let pixmap = conn.generate_id()?;
        conn.create_pixmap(depth, pixmap, parent, width, height)?
            .check()?;
        let gc = conn.generate_id()?;
        conn.create_gc(gc, pixmap, &CreateGCAux::new())?.check()?;
        let child = conn.generate_id()?;
        conn.create_window(
            depth,
            child,
            parent,
            rect.x,
            rect.y,
            width,
            height,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new().background_pixmap(pixmap),
        )?
        .check()?;
        // All input, focus, and drag-and-drop still belong to GPUI.
        conn.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, child, 0, 0, &[])?
            .check()?;
        Ok(Self {
            conn,
            rect,
            child,
            pixmap,
            gc,
            segment,
            pixels,
            depth,
            shown: false,
        })
    }

    fn present(&mut self, pixels: &[u8]) -> Result<()> {
        let (w, h) = (self.rect.width, self.rect.height);
        ensure!(self.pixels.len() == pixels.len());
        self.pixels.copy_from_slice(pixels);
        let upload = self.conn.shm_put_image(
            self.pixmap,
            self.gc,
            w,
            h,
            0,
            0,
            w,
            h,
            0,
            0,
            self.depth,
            ImageFormat::Z_PIXMAP.into(),
            false,
            self.segment,
            0,
        )?;
        let draw = if self.shown {
            self.conn.clear_area(false, self.child, 0, 0, 0, 0)?
        } else {
            self.conn.map_window(self.child)?
        };
        draw.check()?;
        upload.check()?;
        self.shown = true;
        Ok(())
    }
}
