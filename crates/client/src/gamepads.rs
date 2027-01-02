//! The gamepads of the controller, which the host emulates, and their motors, which the host turns.
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::sync::watch;

/// As many as the browsers' interface and most games know.
pub const MAX_GAMEPADS: usize = 4;

/// How long the motors turn unless they are told again, so that a lost message cannot leave them on.
pub const RUMBLE_LASTS: Duration = Duration::from_secs(1);

/// One gamepad with the parts of an Xbox controller.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gamepad {
    /// A bit for each button, in the order of the browsers' standard gamepad. Those of the
    /// triggers say nothing.
    pub buttons: u32,
    /// The left stick and then the right one, each to the right and downwards.
    pub sticks: [i16; 4],
    pub triggers: [u8; 2],
}

/// All gamepads at once. Only the latest state matters, so nothing has to arrive in order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gamepads {
    pub seq: u32,
    pub pads: [Option<Gamepad>; MAX_GAMEPADS],
}

/// How strong the heavy and the light motor of each gamepad turn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rumble {
    pub motors: [[u8; 2]; MAX_GAMEPADS],
}

/// The end of the transport, which carries both over the network.
#[derive(Clone)]
pub(crate) struct GamepadLink {
    state: watch::Sender<Gamepads>,
    pub rumble: watch::Receiver<Rumble>,
}

/// The end of the system, which has the emulated gamepads.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) struct GamepadDesk {
    pub state: watch::Receiver<Gamepads>,
    pub rumble: watch::Sender<Rumble>,
}

pub(crate) fn gamepad_pair() -> (GamepadLink, GamepadDesk) {
    let (state, wanted) = watch::channel(Gamepads::default());
    let (rumble, told) = watch::channel(Rumble::default());
    let link = GamepadLink {
        state,
        rumble: told,
    };
    let desk = GamepadDesk {
        state: wanted,
        rumble,
    };
    (link, desk)
}

impl GamepadLink {
    /// Takes what the controller says unless it has said something newer before.
    pub fn take(&self, state: Gamepads) {
        self.state.send_if_modified(|held| {
            let newer = state.seq.wrapping_sub(held.seq) as i32 > 0;
            if newer {
                *held = state;
            }
            newer
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_newest_state_counts() {
        let (link, mut desk) = gamepad_pair();
        let state = |seq, buttons| {
            let pad = Gamepad {
                buttons,
                ..Default::default()
            };
            Gamepads {
                seq,
                pads: [Some(pad), None, None, None],
            }
        };
        link.take(state(2, 1));
        link.take(state(1, 0));
        assert!(desk.state.has_changed().unwrap());
        assert_eq!(*desk.state.borrow_and_update(), state(2, 1));
        link.take(state(2, 7));
        assert!(!desk.state.has_changed().unwrap());
        link.take(state(3, 0));
        assert_eq!(*desk.state.borrow_and_update(), state(3, 0));
    }
}
