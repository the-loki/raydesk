use crate::codec::Captured;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[cfg(target_os = "linux")]
mod portal;
#[cfg(windows)]
mod win;
#[cfg(target_os = "linux")]
mod wlr;
#[cfg(target_os = "linux")]
mod x11;

/// Fixed-length shared memory for Wayland capture and presentation.
/// Both sides can update pixels without resizing the other side's mapping.
#[cfg(target_os = "linux")]
pub fn video_memory(len: usize) -> Result<std::fs::File> {
    use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, memfd_create};
    let file = std::fs::File::from(memfd_create(
        c"raydesk-video",
        MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
    )?);
    file.set_len(len as u64)?;
    fcntl_add_seals(&file, SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL)?;
    Ok(file)
}

#[cfg(target_os = "linux")]
struct Pixels<T>(std::sync::Arc<T>);

#[cfg(target_os = "linux")]
impl<T: std::ops::Deref<Target = [u8]>> AsRef<[u8]> for Pixels<T> {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

pub trait Capture: Send {
    fn frame(&mut self) -> Result<Option<Captured>>;

    fn frame_timeout(&mut self, _wait: std::time::Duration) -> Result<Option<Captured>> {
        self.frame()
    }

    // Frames replaced by a newer buffer before the capture worker read them.
    fn take_overwritten(&mut self) -> u32 {
        0
    }
}

pub struct Desktop {
    pub capture: Box<dyn Capture>,
    pub input: Controls,
    pub(crate) clipboard: crate::transfer::Clipboard,
}

#[cfg(target_os = "linux")]
fn wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "wayland")
}

#[cfg(target_os = "linux")]
pub(crate) use portal::forget_grant;

pub(crate) async fn start(_remember: Option<&str>, _fps: u32) -> Result<Desktop> {
    #[cfg(target_os = "linux")]
    if wayland() {
        use wayland_client::globals::BindError;
        if std::env::var("RAYDESK_CAPTURE").as_deref() != Ok("portal") {
            match tokio::task::spawn_blocking(wlr::open).await? {
                Err(e) if e.is::<BindError>() => {}
                result => return result,
            }
        }
        return portal::open(_remember, _fps).await;
    }
    tokio::task::spawn_blocking(open).await?
}

pub fn open() -> Result<Desktop> {
    #[cfg(target_os = "linux")]
    {
        if wayland() {
            return wlr::open();
        }
        x11::open()
    }
    #[cfg(windows)]
    {
        win::open()
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Input {
    Move {
        x: u16,
        y: u16,
        seq: u32,
    },
    Button {
        x: u16,
        y: u16,
        seq: u32,
        button: u8,
        down: bool,
    },
    Wheel {
        dx: i16,
        dy: i16,
    },
    WheelAt {
        x: u16,
        y: u16,
        seq: u32,
        dx: i16,
        dy: i16,
    },
    Key {
        code: String,
        down: bool,
    },
    Reset,
}

trait Inject: Send {
    fn motion(&mut self, x: u16, y: u16) -> Result<()>;
    fn button(&mut self, button: u8, down: bool) -> Result<()>;
    fn key(&mut self, code: u16, down: bool) -> Result<()>;
    fn scroll(&mut self, dx: i16, dy: i16) -> Result<()>;
}

pub struct Controls {
    inject: Box<dyn Inject>,
    seq: Option<u32>,
    buttons: BTreeSet<u8>,
    keys: BTreeSet<u16>,
}

impl Controls {
    fn new(inject: impl Inject + 'static) -> Self {
        Self {
            inject: Box::new(inject),
            seq: None,
            buttons: BTreeSet::new(),
            keys: BTreeSet::new(),
        }
    }

    /// Return true when an applied input should bring the next capture forward.
    pub fn apply(&mut self, event: Input) -> Result<bool> {
        let refresh = match event {
            Input::Move { x, y, seq } => {
                if self.seq.is_some_and(|s| (seq.wrapping_sub(s) as i32) <= 0) {
                    return Ok(false);
                }
                self.seq = Some(seq);
                self.inject.motion(x, y)?;
                true
            }
            Input::Button {
                x,
                y,
                seq,
                button,
                down,
            } => {
                ensure!(button <= 2, "unsupported button");
                let moved = self.apply(Input::Move { x, y, seq })?;
                if down {
                    self.buttons.insert(button);
                } else if !self.buttons.remove(&button) {
                    return Ok(moved);
                }
                self.inject.button(button, down)?;
                down || moved
            }
            Input::Key { code, down } => {
                let Some(code) = keycode(&code) else {
                    return Ok(false);
                };
                if down {
                    self.keys.insert(code);
                } else if !self.keys.remove(&code) {
                    return Ok(false);
                }
                self.inject.key(code, down)?;
                down
            }
            Input::Wheel { dx, dy } => {
                self.inject.scroll(dx.clamp(-8, 8), dy.clamp(-8, 8))?;
                true
            }
            Input::WheelAt { x, y, seq, dx, dy } => {
                self.apply(Input::Move { x, y, seq })?;
                self.apply(Input::Wheel { dx, dy })?
            }
            Input::Reset => {
                self.reset();
                false
            }
        };
        Ok(refresh)
    }

    fn reset(&mut self) {
        for key in std::mem::take(&mut self.keys) {
            let _ = self.inject.key(key, false);
        }
        for button in std::mem::take(&mut self.buttons) {
            let _ = self.inject.button(button, false);
        }
    }
}

impl Drop for Controls {
    fn drop(&mut self) {
        self.reset()
    }
}

#[cfg(target_os = "linux")]
fn pixel(coord: u16, dimension: u32) -> u32 {
    (u32::from(coord) * (dimension - 1) + 32767) / 65535
}

// DOM physical codes map to Linux evdev, independent of the local text layout.
fn keycode(name: &str) -> Option<u16> {
    const ROWS: &[(u16, &str)] = &[
        (
            1,
            "Escape Digit1 Digit2 Digit3 Digit4 Digit5 Digit6 Digit7 Digit8 Digit9 Digit0 Minus Equal Backspace Tab",
        ),
        (
            16,
            "KeyQ KeyW KeyE KeyR KeyT KeyY KeyU KeyI KeyO KeyP BracketLeft BracketRight Enter ControlLeft",
        ),
        (
            30,
            "KeyA KeyS KeyD KeyF KeyG KeyH KeyJ KeyK KeyL Semicolon Quote Backquote ShiftLeft Backslash",
        ),
        (
            44,
            "KeyZ KeyX KeyC KeyV KeyB KeyN KeyM Comma Period Slash ShiftRight NumpadMultiply AltLeft Space CapsLock",
        ),
        (59, "F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 NumLock ScrollLock"),
        (
            71,
            "Numpad7 Numpad8 Numpad9 NumpadSubtract Numpad4 Numpad5 Numpad6 NumpadAdd Numpad1 Numpad2 Numpad3 Numpad0 NumpadDecimal",
        ),
        (86, "IntlBackslash F11 F12"),
        (
            96,
            "NumpadEnter ControlRight NumpadDivide PrintScreen AltRight",
        ),
        (
            102,
            "Home ArrowUp PageUp ArrowLeft ArrowRight End ArrowDown PageDown Insert Delete",
        ),
        (119, "Pause"),
        (125, "MetaLeft MetaRight ContextMenu"),
    ];
    ROWS.iter().find_map(|(first, keys)| {
        keys.split_whitespace()
            .position(|key| key == name)
            .map(|n| first + n as u16)
    })
}

// Scan code set 1 uses an E0 prefix for the dedicated navigation keys.
#[cfg(any(windows, test))]
fn scan_code(evdev: u16) -> Option<(u16, bool)> {
    let extended = match evdev {
        69 => 0x45,
        1..=83 | 86..=88 => return Some((evdev, false)),
        96..=100 => [0x1c, 0x1d, 0x35, 0x37, 0x38][usize::from(evdev - 96)],
        102..=111 => {
            [0x47, 0x48, 0x49, 0x4b, 0x4d, 0x4f, 0x50, 0x51, 0x52, 0x53][usize::from(evdev - 102)]
        }
        125..=127 => evdev - 125 + 0x5b,
        _ => return None,
    };
    Some((extended, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_keystrokes_distinguish_navigation_and_numeric_keys() {
        let scan = |code: &str| scan_code(keycode(code).unwrap());
        assert_eq!(scan("KeyQ"), Some((0x10, false)));
        assert_eq!(scan("ControlRight"), Some((0x1d, true)));
        assert_eq!(scan("NumpadEnter"), Some((0x1c, true)));
        assert_eq!(scan("Numpad4"), Some((0x4b, false)));
        assert_eq!(scan("ArrowLeft"), Some((0x4b, true)));
        assert_eq!(scan("Delete"), Some((0x53, true)));
        assert_eq!(scan("MetaLeft"), Some((0x5b, true)));
        assert_eq!(scan("F12"), Some((0x58, false)));
        assert_eq!(scan_code(0), None);
    }
}
