//! Pictures of the screen that stay on the graphics card.
use crate::codec::{Card, Plane};
use anyhow::{Context, Result, bail, ensure};
use std::{fs::File, os::unix::fs::MetadataExt, sync::Arc};
use x11rb::{
    connection::Connection,
    protocol::{
        dri3::ConnectionExt as _,
        render::{ConnectionExt as _, CreatePictureAux, PictOp, PictType, Pictformat, Picture},
        sync::ConnectionExt as _,
        xfixes::GetCursorImageReply,
        xproto::*,
    },
    rust_connection::RustConnection,
};

/// A copy of the screen that the encoder can read through its descriptors.
pub(super) struct Copy {
    size: (u16, u16),
    pixmap: Pixmap,
    picture: Picture,
    gc: Gcontext,
    fence: u32,
    argb: Pictformat,
    pointer: Option<(u32, Picture)>,
    card: Arc<Card>,
}

impl Copy {
    pub fn new(conn: &RustConnection, root: Window, depth: u8, size: (u16, u16)) -> Result<Self> {
        let [pixmap, picture, gc, fence] = [(); 4].map(|()| conn.generate_id());
        let (pixmap, picture, gc, fence) = (pixmap?, picture?, gc?, fence?);
        let made = Self::share(conn, root, depth, size, pixmap).and_then(|(argb, rgb, card)| {
            conn.create_gc(
                gc,
                pixmap,
                &CreateGCAux::new().subwindow_mode(SubwindowMode::INCLUDE_INFERIORS),
            )?
            .check()?;
            // New pixmaps show whatever was in that memory before.
            let (width, height) = size;
            let all = Rectangle {
                x: 0,
                y: 0,
                width,
                height,
            };
            conn.poly_fill_rectangle(pixmap, gc, &[all])?.check()?;
            conn.render_create_picture(picture, pixmap, rgb, &CreatePictureAux::new())?
                .check()?;
            conn.sync_create_fence(root, fence, false)?.check()?;
            Ok((argb, card))
        });
        // What does not exist yet only causes an error event, which nobody reads.
        let (argb, card) = made.inspect_err(|_| {
            let _ = release(conn, pixmap, picture, gc, fence);
        })?;
        Ok(Self {
            size,
            pixmap,
            picture,
            gc,
            fence,
            argb,
            pointer: None,
            card: Arc::new(card),
        })
    }

    /// Creates the pixmap and returns the picture formats of the pointer and the screen with it.
    fn share(
        conn: &RustConnection,
        root: Window,
        depth: u8,
        (width, height): (u16, u16),
        pixmap: Pixmap,
    ) -> Result<(Pictformat, Pictformat, Card)> {
        let version = conn.dri3_query_version(1, 2)?.reply()?;
        ensure!(
            (version.major_version, version.minor_version) >= (1, 2),
            "the X server cannot share its buffers"
        );
        let node = conn.dri3_open(root, 0)?.reply()?.device_fd;
        let device = render_node(File::from(node).metadata()?.rdev())?;

        let formats = conn.render_query_pict_formats()?.reply()?.formats;
        let format = |depth: u8| {
            let found = formats.iter().find(|f| {
                let c = &f.direct;
                f.type_ == PictType::DIRECT
                    && f.depth == depth
                    && (c.red_shift, c.green_shift, c.blue_shift) == (16, 8, 0)
                    && (c.red_mask, c.green_mask, c.blue_mask) == (255, 255, 255)
                    && (depth == 24 || (c.alpha_shift, c.alpha_mask) == (24, 255))
            });
            found.map(|f| f.id).context("no BGRA pictures")
        };
        let (argb, rgb) = (format(32)?, format(depth)?);

        conn.create_pixmap(depth, pixmap, root, width, height)?
            .check()?;
        let shared = conn.dri3_buffers_from_pixmap(pixmap)?.reply()?;
        ensure!(shared.bpp == 32, "expected 32 bits for each pixel");
        let planes = shared
            .buffers
            .into_iter()
            .zip(shared.offsets.into_iter().zip(shared.strides))
            .map(|(fd, (offset, stride))| Plane { fd, offset, stride })
            .collect();
        let card = Card {
            width: width.into(),
            height: height.into(),
            device: Some(device),
            modifier: shared.modifier,
            planes,
        };
        Ok((argb, rgb, card))
    }

    pub fn update(
        &mut self,
        conn: &RustConnection,
        root: Window,
        pointer: Option<&GetCursorImageReply>,
    ) -> Result<Arc<Card>> {
        let (width, height) = self.size;
        let copied = conn.copy_area(root, self.pixmap, self.gc, 0, 0, 0, 0, width, height)?;
        if let Some(image) = pointer
            && image.width > 0
            && image.height > 0
        {
            let source = self.pointer(conn, image)?;
            conn.render_composite(
                PictOp::OVER,
                source,
                0u32,
                self.picture,
                0,
                0,
                0,
                0,
                image.x - image.xhot as i16,
                image.y - image.yhot as i16,
                image.width,
                image.height,
            )?;
        }
        // Triggering a fence passes all earlier drawing on to the card. Readers
        // of the shared buffer wait there until the card has finished it.
        conn.sync_trigger_fence(self.fence)?;
        conn.sync_reset_fence(self.fence)?.check()?;
        copied.check()?;
        Ok(self.card.clone())
    }

    fn pointer(&mut self, conn: &RustConnection, image: &GetCursorImageReply) -> Result<Picture> {
        if let Some((serial, picture)) = self.pointer {
            if serial == image.cursor_serial {
                return Ok(picture);
            }
            self.pointer = None;
            conn.render_free_picture(picture)?;
        }
        let (pixmap, gc) = (conn.generate_id()?, conn.generate_id()?);
        conn.create_pixmap(32, pixmap, self.pixmap, image.width, image.height)?;
        conn.create_gc(gc, pixmap, &CreateGCAux::new())?;
        let pixels: Vec<u8> = image
            .cursor_image
            .iter()
            .flat_map(|argb| argb.to_ne_bytes())
            .collect();
        conn.put_image(
            ImageFormat::Z_PIXMAP,
            pixmap,
            gc,
            image.width,
            image.height,
            0,
            0,
            0,
            32,
            &pixels,
        )?;
        let picture = conn.generate_id()?;
        conn.render_create_picture(picture, pixmap, self.argb, &CreatePictureAux::new())?;
        conn.free_gc(gc)?;
        conn.free_pixmap(pixmap)?;
        self.pointer = Some((image.cursor_serial, picture));
        Ok(picture)
    }

    pub fn free(self, conn: &RustConnection) -> Result<()> {
        if let Some((_, picture)) = self.pointer {
            conn.render_free_picture(picture)?;
        }
        release(conn, self.pixmap, self.picture, self.gc, self.fence)
    }
}

fn release(
    conn: &RustConnection,
    pixmap: Pixmap,
    picture: Picture,
    gc: Gcontext,
    fence: u32,
) -> Result<()> {
    conn.render_free_picture(picture)?;
    conn.sync_destroy_fence(fence)?;
    conn.free_gc(gc)?;
    conn.free_pixmap(pixmap)?;
    Ok(())
}

/// The node for rendering of the card with this node. The X server may name the one for displays.
fn render_node(device: u64) -> Result<u64> {
    let (major, minor) = (libc::major(device), libc::minor(device));
    let nodes = std::fs::read_dir(format!("/sys/dev/char/{major}:{minor}/device/drm"))?;
    for node in nodes {
        let node = node?;
        if node.file_name().as_encoded_bytes().starts_with(b"renderD") {
            let numbers = std::fs::read_to_string(node.path().join("dev"))?;
            let (major, minor) = numbers.trim().split_once(':').context("no device number")?;
            return Ok(libc::makedev(major.parse()?, minor.parse()?));
        }
    }
    bail!("the card of the screen does not render")
}
