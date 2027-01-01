//! The resolution of the primary monitor.
use super::{Display, frame_len};
use anyhow::{Context, Result, ensure};
use windows::Win32::Graphics::Gdi::*;

/// Smaller screens are of no use, and some programs cannot show their buttons on them.
const LEAST: (u32, u32) = (800, 600);

pub(super) struct Monitor {
    /// The fastest mode of each size, the largest size first.
    modes: Vec<DEVMODEW>,
    changed: bool,
}

impl Monitor {
    pub fn open() -> Self {
        let size = size_of::<DEVMODEW>() as u16;
        let mut modes: Vec<_> = (0..)
            .map_while(|index| {
                let mut mode = DEVMODEW {
                    dmSize: size,
                    ..Default::default()
                };
                let index = ENUM_DISPLAY_SETTINGS_MODE(index);
                unsafe { EnumDisplaySettingsW(None, index, &mut mode) }
                    .as_bool()
                    .then_some(mode)
            })
            .filter(|mode| {
                let (width, height) = pixels(mode);
                mode.dmBitsPerPel == 32
                    && width >= LEAST.0
                    && height >= LEAST.1
                    && width.is_multiple_of(2)
                    && height.is_multiple_of(2)
                    && frame_len(width, height).is_ok()
            })
            .collect();
        modes.sort_by_key(|mode| {
            let (width, height) = pixels(mode);
            std::cmp::Reverse((width * height, width, mode.dmDisplayFrequency))
        });
        modes.dedup_by_key(|mode| pixels(mode));
        Self {
            modes,
            changed: false,
        }
    }
}

fn pixels(mode: &DEVMODEW) -> (u32, u32) {
    (mode.dmPelsWidth, mode.dmPelsHeight)
}

impl Display for Monitor {
    fn sizes(&self) -> Vec<(u32, u32)> {
        self.modes.iter().map(pixels).collect()
    }

    /// Windows does not save the change, and returns to the saved resolution without a mode.
    fn resize(&mut self, size: Option<(u32, u32)>) -> Result<()> {
        let mode = match size {
            Some(size) => {
                let mode = self.modes.iter().find(|mode| pixels(mode) == size);
                Some(mode.context("the monitor cannot show this")?)
            }
            None if !self.changed => return Ok(()),
            None => None,
        };
        let flags = mode.map_or(CDS_TYPE(0), |_| CDS_FULLSCREEN);
        let result = unsafe {
            ChangeDisplaySettingsExW(None, mode.map(|mode| mode as *const _), None, flags, None)
        };
        ensure!(
            result == DISP_CHANGE_SUCCESSFUL,
            "the monitor refused ({})",
            result.0
        );
        self.changed = mode.is_some();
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
