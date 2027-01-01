//! The resolution of the monitor, changed through RandR.
use super::{Display, frame_len};
use anyhow::{Context, Result, ensure};
use x11rb::{
    connection::Connection,
    protocol::{
        randr::{ConnectionExt as _, Crtc, GetCrtcInfoReply, ModeInfo, Rotation, SetConfig},
        xproto::{ConnectionExt as _, Window},
    },
    rust_connection::RustConnection,
};

/// Smaller screens are of no use, and some programs cannot show their buttons on them.
const LEAST: (u16, u16) = (800, 600);

pub(super) struct Monitor {
    conn: RustConnection,
    root: Window,
    crtc: Crtc,
    original: GetCrtcInfoReply,
    /// The size of the screen in pixels and in millimeters.
    screen: (u16, u16, u32, u32),
    /// The fastest mode of each size, the largest size first.
    modes: Vec<ModeInfo>,
    changed: bool,
}

impl Monitor {
    /// shortcut: one upright monitor only, several would have to be arranged anew
    pub fn open(conn: RustConnection, root: Window) -> Result<Self> {
        let version = conn.randr_query_version(1, 3)?.reply()?;
        ensure!(
            (version.major_version, version.minor_version) >= (1, 3),
            "RandR is too old"
        );
        let resources = conn.randr_get_screen_resources_current(root)?.reply()?;
        let time = resources.config_timestamp;
        let mut used = Vec::new();
        for &crtc in &resources.crtcs {
            let info = conn.randr_get_crtc_info(crtc, time)?.reply()?;
            if info.mode != 0 {
                used.push((crtc, info));
            }
        }
        ensure!(used.len() == 1, "the screen has {} monitors", used.len());
        let (crtc, original) = used.remove(0);
        ensure!(
            !(original.rotation.contains(Rotation::ROTATE90)
                || original.rotation.contains(Rotation::ROTATE270)),
            "the monitor is rotated"
        );
        let output = *original.outputs.first().context("no monitor")?;
        let output = conn.randr_get_output_info(output, time)?.reply()?;
        let mut modes: Vec<_> = resources
            .modes
            .into_iter()
            .filter(|mode| {
                output.modes.contains(&mode.id)
                    && mode.width >= LEAST.0
                    && mode.height >= LEAST.1
                    && mode.width.is_multiple_of(2)
                    && mode.height.is_multiple_of(2)
                    && frame_len(mode.width.into(), mode.height.into()).is_ok()
            })
            .collect();
        modes.sort_by_key(|mode| {
            let pixels = u32::from(mode.width) * u32::from(mode.height);
            std::cmp::Reverse((pixels, mode.width, refresh(mode)))
        });
        modes.dedup_by_key(|mode| (mode.width, mode.height));
        let setup = conn
            .setup()
            .roots
            .iter()
            .find(|screen| screen.root == root)
            .context("no screen")?;
        let millimeters = (
            u32::from(setup.width_in_millimeters),
            u32::from(setup.height_in_millimeters),
        );
        let now = conn.get_geometry(root)?.reply()?;
        Ok(Self {
            root,
            crtc,
            original,
            screen: (now.width, now.height, millimeters.0, millimeters.1),
            modes,
            changed: false,
            conn,
        })
    }

    /// The server refuses a screen that is smaller than what the monitor shows.
    fn show(&self, mode: u32, screen: (u16, u16, u32, u32)) -> Result<()> {
        self.conn.grab_server()?;
        let result = self.switch(mode, screen);
        self.conn.ungrab_server()?;
        self.conn.flush()?;
        result
    }

    fn switch(
        &self,
        mode: u32,
        (width, height, mm_width, mm_height): (u16, u16, u32, u32),
    ) -> Result<()> {
        let (conn, root, old) = (&self.conn, self.root, &self.original);
        let configure = |mode, outputs: &[u32]| -> Result<()> {
            let set = conn.randr_set_crtc_config(
                self.crtc,
                x11rb::CURRENT_TIME,
                x11rb::CURRENT_TIME,
                old.x,
                old.y,
                mode,
                old.rotation,
                outputs,
            )?;
            let status = set.reply()?.status;
            ensure!(
                status == SetConfig::SUCCESS,
                "the monitor refused ({status:?})"
            );
            Ok(())
        };
        let now = conn.get_geometry(root)?.reply()?;
        let grows = width >= now.width && height >= now.height;
        if !grows {
            configure(0, &[])?;
        }
        conn.randr_set_screen_size(root, width, height, mm_width, mm_height)?
            .check()?;
        configure(mode, &old.outputs)
    }
}

impl Display for Monitor {
    fn sizes(&self) -> Vec<(u32, u32)> {
        let size = |mode: &ModeInfo| (mode.width.into(), mode.height.into());
        self.modes.iter().map(size).collect()
    }

    fn resize(&mut self, size: Option<(u32, u32)>) -> Result<()> {
        let Some(size) = size else {
            if self.changed {
                self.show(self.original.mode, self.screen)?;
                self.changed = false;
            }
            return Ok(());
        };
        let mode = self
            .modes
            .iter()
            .find(|mode| (mode.width.into(), mode.height.into()) == size)
            .context("the monitor cannot show this")?;
        let (width, height, mm_width, mm_height) = self.screen;
        // Programs take the density from the size in millimeters. It stays the same.
        let scaled = |mm: u32, new: u16, old: u16| (mm * u32::from(new) / u32::from(old)).max(1);
        let screen = (
            mode.width,
            mode.height,
            scaled(mm_width, mode.width, width),
            scaled(mm_height, mode.height, height),
        );
        self.changed = true;
        if let Err(error) = self.show(mode.id, screen) {
            self.show(self.original.mode, self.screen)?;
            self.changed = false;
            return Err(error);
        }
        Ok(())
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        if let Err(error) = self.resize(None) {
            eprintln!("{}", t!("error.capture.resolution", reason = error));
        }
    }
}

fn refresh(mode: &ModeInfo) -> u32 {
    let pixels = u32::from(mode.htotal) * u32::from(mode.vtotal);
    mode.dot_clock.checked_div(pixels).unwrap_or(0)
}
