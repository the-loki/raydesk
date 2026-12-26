use crate::codec::Frame;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[cfg(target_os = "linux")]
mod portal;
#[cfg(target_os = "linux")]
mod wlr;
#[cfg(target_os = "linux")]
mod x11;

pub trait Capture: Send {
    fn frame(&mut self) -> Result<Option<Frame>>;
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
        anyhow::bail!("display not available")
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

    pub fn apply(&mut self, event: Input) -> Result<()> {
        match event {
            Input::Move { x, y, seq } => {
                if self.seq.is_none_or(|s| (seq.wrapping_sub(s) as i32) > 0) {
                    self.seq = Some(seq);
                    self.inject.motion(x, y)?;
                }
            }
            Input::Button {
                x,
                y,
                seq,
                button,
                down,
            } => {
                ensure!(button <= 2, "unsupported button");
                self.apply(Input::Move { x, y, seq })?;
                if down {
                    self.buttons.insert(button);
                } else if !self.buttons.remove(&button) {
                    return Ok(());
                }
                self.inject.button(button, down)?;
            }
            Input::Key { code, down } => {
                if let Some(code) = keycode(&code) {
                    if down {
                        self.keys.insert(code);
                    } else if !self.keys.remove(&code) {
                        return Ok(());
                    }
                    self.inject.key(code, down)?;
                }
            }
            Input::Wheel { dx, dy } => self.inject.scroll(dx.clamp(-8, 8), dy.clamp(-8, 8))?,
            Input::Reset => self.reset(),
        }
        Ok(())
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
