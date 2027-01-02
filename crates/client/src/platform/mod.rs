use crate::codec::Picture;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, time::Duration};

#[cfg(target_os = "linux")]
mod gamepads;
mod modes;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(target_os = "linux")]
mod pulse;
#[cfg(target_os = "linux")]
mod screens;
#[cfg(target_os = "linux")]
mod uinput;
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
    /// The screen, or nothing if it did not change within this time.
    fn picture(&mut self, wait: Duration) -> Result<Option<Picture>>;

    /// No more pictures per second than this are of use from now on.
    fn pace(&mut self, _fps: u32) -> Result<()> {
        Ok(())
    }

    /// Whether the pixels should stay on the graphics card, if this desktop can do that.
    fn keep_on_card(&mut self, _on: bool) {}

    /// The card is of no use here, so the pixels come through memory from now on.
    fn leave_card(&mut self, _reason: anyhow::Error) {}

    /// Whether the program in front hid the pointer when the last picture was taken, as games do.
    /// Nothing where the desktop does not tell.
    fn pointer_hidden(&self) -> Option<bool> {
        None
    }

    /// How long the captures since the last call waited for the screen to change.
    fn take_waited(&mut self) -> Duration {
        Duration::ZERO
    }

    // Frames replaced by a newer buffer before the capture worker read them.
    fn take_overwritten(&mut self) -> u32 {
        0
    }
}

/// The resolution of the captured screen. The original one returns when this is dropped.
pub trait Display: Send {
    /// What the screen can change to, the largest first.
    fn sizes(&self) -> Vec<(u32, u32)>;

    /// Changes the resolution, or returns to the original one.
    fn resize(&mut self, size: Option<(u32, u32)>) -> Result<()>;
}

pub struct Desktop {
    pub capture: Box<dyn Capture>,
    pub input: Controls,
    /// Nothing where programs may not change the resolution.
    pub display: Option<Box<dyn Display>>,
    pub(crate) clipboard: crate::transfer::Clipboard,
}

#[cfg(target_os = "linux")]
fn wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "wayland")
}

#[cfg(target_os = "linux")]
pub(crate) use portal::forget_grant;

#[cfg(target_os = "linux")]
pub(crate) use pulse::{Ear, Speaker};
#[cfg(windows)]
pub(crate) use win::{
    sound::{Ear, Speaker},
    timers::PreciseTimers,
};

pub(crate) async fn start(_grant: &str, _fps: u32) -> Result<Desktop> {
    #[cfg(target_os = "linux")]
    if wayland() {
        use wayland_client::globals::BindError;
        if std::env::var("RAYDESK_CAPTURE").as_deref() != Ok("portal") {
            let terminal = screens::terminal().await;
            match tokio::task::spawn_blocking(|| wlr::open(terminal)).await? {
                Err(e) if e.is::<BindError>() => {}
                result => return result,
            }
        }
        return portal::open(_grant, _fps).await;
    }
    tokio::task::spawn_blocking(open).await?
}

/// Emulates the gamepads of the controller while this runs, if this system lets programs do so.
#[cfg(target_os = "linux")]
pub(crate) use gamepads::emulate as gamepads;

/// Only signed drivers can offer a gamepad to programs here.
#[cfg(windows)]
pub(crate) async fn gamepads(_: crate::gamepads::GamepadDesk) -> Option<std::future::Ready<()>> {
    None
}

pub fn open() -> Result<Desktop> {
    #[cfg(target_os = "linux")]
    {
        if wayland() {
            return wlr::open(Err(anyhow::anyhow!("nobody asked for the session")));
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
    /// A captured mouse, which has no position. It counts how far it has moved since the session
    /// began, wrapping around, so that each event makes up for those that were lost before it.
    MoveBy {
        x: i32,
        y: i32,
        seq: u32,
    },
    ButtonBy {
        x: i32,
        y: i32,
        seq: u32,
        button: u8,
        down: bool,
    },
    Key {
        code: String,
        down: bool,
    },
    Reset,
}

impl Input {
    /// The place of a mere movement among all movements, of which only the latest matters.
    pub(crate) fn motion(&self) -> Option<u32> {
        match self {
            Self::Move { seq, .. } | Self::MoveBy { seq, .. } => Some(*seq),
            _ => None,
        }
    }
}

trait Inject: Send {
    fn motion(&mut self, x: u16, y: u16) -> Result<()>;
    /// Moves the pointer from where it is.
    fn shift(&mut self, dx: i16, dy: i16) -> Result<()>;
    fn button(&mut self, button: u8, down: bool) -> Result<()>;
    fn key(&mut self, code: u16, down: bool) -> Result<()>;
    fn scroll(&mut self, dx: i16, dy: i16) -> Result<()>;
    /// Called now and then while there is no input.
    fn watch(&mut self) {}
}

pub struct Controls {
    inject: Box<dyn Inject>,
    seq: Option<u32>,
    /// How far a captured mouse has moved already.
    moved: (i32, i32),
    buttons: BTreeSet<u8>,
    keys: BTreeSet<u16>,
}

impl Controls {
    fn new(inject: Box<dyn Inject>) -> Self {
        Self {
            inject,
            seq: None,
            moved: (0, 0),
            buttons: BTreeSet::new(),
            keys: BTreeSet::new(),
        }
    }

    fn is_outdated(&mut self, seq: u32) -> bool {
        let outdated = self.seq.is_some_and(|s| (seq.wrapping_sub(s) as i32) <= 0);
        if !outdated {
            self.seq = Some(seq);
        }
        outdated
    }

    fn press(&mut self, button: u8, down: bool) -> Result<bool> {
        ensure!(button <= 4, "unsupported button");
        if down {
            self.buttons.insert(button);
        } else if !self.buttons.remove(&button) {
            return Ok(false);
        }
        self.inject.button(button, down)?;
        Ok(down)
    }

    /// To be called now and then while there is no input.
    pub(crate) fn watch(&mut self) {
        self.inject.watch();
    }

    /// Return true when an applied input should bring the next capture forward.
    pub fn apply(&mut self, event: Input) -> Result<bool> {
        let refresh = match event {
            Input::Move { x, y, seq } => {
                if self.is_outdated(seq) {
                    return Ok(false);
                }
                self.inject.motion(x, y)?;
                true
            }
            Input::MoveBy { x, y, seq } => {
                if self.is_outdated(seq) {
                    return Ok(false);
                }
                let before = std::mem::replace(&mut self.moved, (x, y));
                let step = |from: i32, to: i32| {
                    to.wrapping_sub(from)
                        .clamp(i16::MIN.into(), i16::MAX.into()) as i16
                };
                let (dx, dy) = (step(before.0, x), step(before.1, y));
                if (dx, dy) == (0, 0) {
                    return Ok(false);
                }
                self.inject.shift(dx, dy)?;
                true
            }
            Input::Button {
                x,
                y,
                seq,
                button,
                down,
            } => {
                let moved = self.apply(Input::Move { x, y, seq })?;
                self.press(button, down)? || moved
            }
            Input::ButtonBy {
                x,
                y,
                seq,
                button,
                down,
            } => {
                let moved = self.apply(Input::MoveBy { x, y, seq })?;
                self.press(button, down)? || moved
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

#[cfg(any(target_os = "linux", test))]
fn pixel(coord: u16, dimension: u32) -> u32 {
    (u32::from(coord) * dimension.saturating_sub(1) + 32767) / 65535
}

/// The Linux code of a mouse button, whose numbers are those of the DOM.
#[cfg(target_os = "linux")]
fn button_code(button: u8) -> Result<u32> {
    use anyhow::Context as _;
    const LEFT: u32 = 0x110;
    let after = [0, 2, 1, 3, 4].get(usize::from(button));
    Ok(LEFT + after.context(t!("error.capture.mouse_button"))?)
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

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Recorded {
        Motion(u16, u16),
        Shift(i16, i16),
        Button(u8, bool),
        Key(u16, bool),
        Scroll(i16, i16),
    }

    #[derive(Clone, Default)]
    struct MemoryInject(std::sync::Arc<std::sync::Mutex<Vec<Recorded>>>);

    impl MemoryInject {
        fn take(&self) -> Vec<Recorded> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
    }

    impl Inject for MemoryInject {
        fn motion(&mut self, x: u16, y: u16) -> Result<()> {
            self.0.lock().unwrap().push(Recorded::Motion(x, y));
            Ok(())
        }

        fn shift(&mut self, dx: i16, dy: i16) -> Result<()> {
            self.0.lock().unwrap().push(Recorded::Shift(dx, dy));
            Ok(())
        }

        fn button(&mut self, button: u8, down: bool) -> Result<()> {
            self.0.lock().unwrap().push(Recorded::Button(button, down));
            Ok(())
        }

        fn key(&mut self, code: u16, down: bool) -> Result<()> {
            self.0.lock().unwrap().push(Recorded::Key(code, down));
            Ok(())
        }

        fn scroll(&mut self, dx: i16, dy: i16) -> Result<()> {
            self.0.lock().unwrap().push(Recorded::Scroll(dx, dy));
            Ok(())
        }
    }

    #[test]
    fn a_captured_mouse_makes_up_for_lost_movements_with_the_next_one() {
        let log = MemoryInject::default();
        let mut controls = Controls::new(Box::new(log.clone()));
        let mut moved = |x, y, seq| {
            let refresh = controls.apply(Input::MoveBy { x, y, seq }).unwrap();
            (refresh, log.take())
        };
        assert_eq!(moved(10, -5, 1), (true, vec![Recorded::Shift(10, -5)]));
        assert_eq!(moved(30, 0, 3), (true, vec![Recorded::Shift(20, 5)]));
        assert_eq!(moved(20, 0, 2), (false, vec![]));
        assert_eq!(moved(30, 0, 4), (false, vec![]));
        // The sum wraps around, and no single step is larger than a mouse could make it.
        assert_eq!(
            moved(i32::MAX, 0, 5),
            (true, vec![Recorded::Shift(i16::MAX, 0)])
        );
        assert_eq!(
            moved(i32::MIN + 4, 0, 6),
            (true, vec![Recorded::Shift(5, 0)])
        );

        let click = |x, seq, down| Input::ButtonBy {
            x: i32::MIN + x,
            y: 0,
            seq,
            button: 0,
            down,
        };
        controls.apply(click(7, 7, true)).unwrap();
        controls.apply(click(7, 8, false)).unwrap();
        let expected = [
            Recorded::Shift(3, 0),
            Recorded::Button(0, true),
            Recorded::Button(0, false),
        ];
        assert_eq!(log.take(), expected);
    }

    #[test]
    fn controls_release_held_modifiers_and_buttons_on_reset_or_drop_and_map_coordinates() {
        // Normalized coordinate mapping covers zero/unit dimensions, odd sizes, and 4K without overflow.
        assert_eq!(pixel(0, 0), 0);
        assert_eq!(pixel(65535, 1), 0);
        assert_eq!(pixel(0, 800), 0);
        assert_eq!(pixel(32768, 800), 400);
        assert_eq!(pixel(65535, 800), 799);
        assert_eq!(pixel(32768, 789), 394);
        assert_eq!(pixel(65535, 3840), 3839);

        let log = MemoryInject::default();
        let ctrl = keycode("ControlLeft").unwrap();
        let shift = keycode("ShiftLeft").unwrap();
        let v_key = keycode("KeyV").unwrap();

        {
            let mut controls = Controls::new(Box::new(log.clone()));

            // Sequence wraparound across u32::MAX gates motion and positioned wheel/button placement.
            assert!(
                controls
                    .apply(Input::Move {
                        x: 100,
                        y: 200,
                        seq: u32::MAX
                    })
                    .unwrap()
            );
            assert!(
                !controls
                    .apply(Input::Move {
                        x: 50,
                        y: 50,
                        seq: u32::MAX - 1
                    })
                    .unwrap()
            );
            assert!(
                controls
                    .apply(Input::WheelAt {
                        x: 300,
                        y: 400,
                        seq: 1,
                        dx: 20,
                        dy: -15
                    })
                    .unwrap()
            );
            assert_eq!(
                log.take(),
                vec![
                    Recorded::Motion(100, 200),
                    Recorded::Motion(300, 400),
                    Recorded::Scroll(8, -8),
                ]
            );

            // Smart paste chord preceded by Reset clears previously held modifiers before Ctrl+V.
            assert!(
                controls
                    .apply(Input::Key {
                        code: "ControlLeft".into(),
                        down: true
                    })
                    .unwrap()
            );
            assert!(
                controls
                    .apply(Input::Key {
                        code: "ShiftLeft".into(),
                        down: true
                    })
                    .unwrap()
            );
            let _ = log.take();

            for event in [
                Input::Reset,
                Input::Key {
                    code: "ControlLeft".into(),
                    down: true,
                },
                Input::Key {
                    code: "KeyV".into(),
                    down: true,
                },
                Input::Key {
                    code: "KeyV".into(),
                    down: false,
                },
                Input::Key {
                    code: "ControlLeft".into(),
                    down: false,
                },
            ] {
                controls.apply(event).unwrap();
            }
            // Stale ShiftLeft release after Reset is ignored instead of sending a duplicate key-up.
            assert!(
                !controls
                    .apply(Input::Key {
                        code: "ShiftLeft".into(),
                        down: false
                    })
                    .unwrap()
            );
            assert_eq!(
                log.take(),
                vec![
                    Recorded::Key(ctrl, false),
                    Recorded::Key(shift, false),
                    Recorded::Key(ctrl, true),
                    Recorded::Key(v_key, true),
                    Recorded::Key(v_key, false),
                    Recorded::Key(ctrl, false),
                ]
            );

            // Hold modifier + mouse buttons, reject out-of-range button, then drop Controls on disconnect.
            assert!(
                controls
                    .apply(Input::Button {
                        x: 500,
                        y: 600,
                        seq: 2,
                        button: 5,
                        down: true
                    })
                    .is_err()
            );
            assert!(
                controls
                    .apply(Input::Key {
                        code: "ControlLeft".into(),
                        down: true
                    })
                    .unwrap()
            );
            assert!(
                controls
                    .apply(Input::Button {
                        x: 500,
                        y: 600,
                        seq: 2,
                        button: 0,
                        down: true
                    })
                    .unwrap()
            );
            assert!(
                controls
                    .apply(Input::Button {
                        x: 500,
                        y: 600,
                        seq: 2,
                        button: 2,
                        down: true
                    })
                    .unwrap()
            );
            let _ = log.take();
        }

        // Dropping Controls on session end automatically releases remaining keys and mouse buttons.
        assert_eq!(
            log.take(),
            vec![
                Recorded::Key(ctrl, false),
                Recorded::Button(0, false),
                Recorded::Button(2, false),
            ]
        );
    }
}
