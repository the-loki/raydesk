//! The gamepads at this computer, which act on the other one while a session is in front.
use anyhow::{Result, anyhow};
use gilrs::{
    Axis, Button, Filter, GamepadId, Gilrs, GilrsBuilder, MappingSource,
    ev::filter::axis_dpad_to_button,
    ff::{BaseEffect, BaseEffectType, Effect, EffectBuilder, Repeat, Replay, Ticks},
};
use raydesk_client::gamepads::{Gamepad, Gamepads, MAX_GAMEPADS, RUMBLE_LASTS, Rumble};
use std::{
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};
use tokio::sync::watch;

/// How long the reader waits before it looks at what else there is to do.
const WAIT: Duration = Duration::from_millis(20);
/// The least time between two states.
const PAUSE: Duration = Duration::from_millis(1);

/// In the order of the bits. The triggers are no buttons.
const BUTTONS: [Option<Button>; 17] = [
    Some(Button::South),
    Some(Button::East),
    Some(Button::West),
    Some(Button::North),
    Some(Button::LeftTrigger),
    Some(Button::RightTrigger),
    None,
    None,
    Some(Button::Select),
    Some(Button::Start),
    Some(Button::LeftThumb),
    Some(Button::RightThumb),
    Some(Button::DPadUp),
    Some(Button::DPadDown),
    Some(Button::DPadLeft),
    Some(Button::DPadRight),
    Some(Button::Mode),
];

/// Tells one session the state of the gamepads until it ends.
pub(crate) struct Reader {
    /// Gamepads rest while another window is in front.
    active: Arc<AtomicBool>,
    rumble: mpsc::Sender<Rumble>,
}

/// What the thread that reads needs of a session.
struct Session {
    state: watch::Sender<Gamepads>,
    active: Arc<AtomicBool>,
    turned: mpsc::Receiver<Rumble>,
}

/// The library leaves threads behind that go on with the gamepads, so it is started only once.
static SESSIONS: LazyLock<mpsc::Sender<Session>> = LazyLock::new(|| {
    let (sessions, coming) = mpsc::channel();
    std::thread::spawn(move || {
        if let Err(error) = read(&coming) {
            log::warn!("Gamepads cannot be read: {error}");
        }
    });
    sessions
});

impl Reader {
    pub(crate) fn start(state: watch::Sender<Gamepads>) -> Self {
        let active = Arc::new(AtomicBool::new(true));
        let (rumble, turned) = mpsc::channel();
        let _ = SESSIONS.send(Session {
            state,
            active: active.clone(),
            turned,
        });
        Self { active, rumble }
    }

    pub(crate) fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::Relaxed);
    }

    pub(crate) fn turn(&self, rumble: Rumble) {
        let _ = self.rumble.send(rumble);
    }
}

fn read(sessions: &mpsc::Receiver<Session>) -> Result<()> {
    // Games have dead zones of their own.
    let gilrs = GilrsBuilder::new().with_default_filters(false).build();
    let mut gilrs = gilrs.map_err(|error| anyhow!("{error}"))?;
    for session in sessions {
        follow(&mut gilrs, &session);
    }
    Ok(())
}

fn follow(gilrs: &mut Gilrs, session: &Session) {
    let mut seats = Seats::default();
    let mut motors: [Option<Motors>; MAX_GAMEPADS] = Default::default();
    while !session.state.is_closed() {
        let mut next = gilrs.next_event_blocking(Some(WAIT));
        while next.is_some() {
            // Some gamepads have an axis for the cross.
            if let Some(event) = next.filter_ev(&axis_dpad_to_button, gilrs) {
                gilrs.update(&event);
            }
            next = gilrs.next_event();
        }
        let known = gilrs.gamepads().filter(|(_, pad)| is_known(pad));
        seats.assign(known.map(|(id, _)| id));
        let in_front = session.active.load(Ordering::Relaxed);
        let pads = seats.0.map(|id| {
            let pad = gilrs.connected_gamepad(id?)?;
            Some(match in_front {
                true => gamepad(
                    |button| pad.is_pressed(button),
                    |button| pad.button_data(button).map_or(0., |data| data.value()),
                    |axis| pad.value(axis),
                ),
                false => Gamepad::default(),
            })
        });
        let news = session.state.send_if_modified(|sent| {
            let news = pads != sent.pads;
            if news {
                *sent = Gamepads {
                    seq: sent.seq.wrapping_add(1),
                    pads,
                };
            }
            news
        });
        if let Some(rumble) = session.turned.try_iter().last() {
            for ((motors, id), strengths) in motors.iter_mut().zip(seats.0).zip(rumble.motors) {
                if motors.as_ref().map(|motors| motors.of) != id {
                    *motors = id.and_then(|id| Motors::of(id, gilrs));
                }
                if let Some(motors) = motors {
                    motors.turn(strengths);
                }
            }
        }
        if news {
            std::thread::sleep(PAUSE);
        }
    }
}

/// The kernel does not tell where the buttons are, and the drivers do not agree.
fn is_known(pad: &gilrs::Gamepad) -> bool {
    !cfg!(target_os = "linux") || pad.mapping_source() == MappingSource::SdlMappings
}

/// The strong motor of a gamepad and the weak one. Each has one effect, as the library keeps the
/// place of every effect there ever was.
struct Motors {
    of: GamepadId,
    effects: [Effect; 2],
}

impl Motors {
    /// Nothing if it has none.
    fn of(id: GamepadId, gilrs: &mut Gilrs) -> Option<Self> {
        if !gilrs.connected_gamepad(id)?.is_ff_supported() {
            return None;
        }
        let lasts = Ticks::from_ms(RUMBLE_LASTS.as_millis() as u32);
        let magnitude = u16::MAX;
        let mut effect = |kind| {
            let scheduling = Replay {
                play_for: lasts,
                ..Default::default()
            };
            let effect = BaseEffect {
                kind,
                scheduling,
                ..Default::default()
            };
            let mut builder = EffectBuilder::new();
            builder.add_effect(effect).gamepads(&[id]);
            builder.repeat(Repeat::For(lasts)).finish(gilrs).ok()
        };
        Some(Self {
            of: id,
            effects: [
                effect(BaseEffectType::Strong { magnitude })?,
                effect(BaseEffectType::Weak { magnitude })?,
            ],
        })
    }

    /// For as long as the other computer does not say anything else, but not for ever.
    fn turn(&self, strengths: [u8; 2]) {
        for (effect, strength) in self.effects.iter().zip(strengths) {
            let _ = effect.set_gain(f32::from(strength) / f32::from(u8::MAX));
            let _ = effect.play();
        }
    }
}

fn gamepad(
    pressed: impl Fn(Button) -> bool,
    trigger: impl Fn(Button) -> f32,
    axis: impl Fn(Axis) -> f32,
) -> Gamepad {
    let held = BUTTONS.iter().enumerate();
    let held = held.filter(|(_, button)| button.is_some_and(&pressed));
    let to = |axis: f32| (axis * f32::from(i16::MAX)) as i16;
    Gamepad {
        buttons: held.fold(0, |bits, (bit, _)| bits | 1 << bit),
        // Upwards is positive in this library.
        sticks: [
            to(axis(Axis::LeftStickX)),
            to(-axis(Axis::LeftStickY)),
            to(axis(Axis::RightStickX)),
            to(-axis(Axis::RightStickY)),
        ],
        triggers: [Button::LeftTrigger2, Button::RightTrigger2]
            .map(|button| (trigger(button) * f32::from(u8::MAX)) as u8),
    }
}

/// Which gamepad is which for the other computer. One that stays keeps its number when another
/// one goes.
struct Seats<T = GamepadId>([Option<T>; MAX_GAMEPADS]);

impl<T> Default for Seats<T> {
    fn default() -> Self {
        Self([const { None }; MAX_GAMEPADS])
    }
}

impl<T: Copy + PartialEq> Seats<T> {
    fn assign(&mut self, connected: impl Iterator<Item = T>) {
        let connected: Vec<T> = connected.collect();
        for seat in &mut self.0 {
            *seat = seat.filter(|id| connected.contains(id));
        }
        for id in connected {
            if !self.0.contains(&Some(id))
                && let Some(seat) = self.0.iter_mut().find(|seat| seat.is_none())
            {
                *seat = Some(id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gamepad_keeps_its_number_while_others_come_and_go() {
        let mut seats = Seats::default();
        seats.assign([7, 8].into_iter());
        assert_eq!(seats.0, [Some(7), Some(8), None, None]);
        seats.assign([8].into_iter());
        assert_eq!(seats.0, [None, Some(8), None, None]);
        seats.assign([8, 9, 10, 11, 12].into_iter());
        assert_eq!(seats.0, [Some(9), Some(8), Some(10), Some(11)]);
    }

    #[test]
    fn the_parts_of_a_gamepad_arrive_as_browsers_order_them() {
        let pressed = |which: Button| gamepad(|b| b == which, |_| 0., |_| 0.).buttons;
        assert_eq!(pressed(Button::South), 1);
        assert_eq!(pressed(Button::West), 1 << 2);
        assert_eq!(pressed(Button::Select), 1 << 8);
        assert_eq!(pressed(Button::DPadLeft), 1 << 14);
        assert_eq!(pressed(Button::Mode), 1 << 16);

        let pad = gamepad(
            |_| false,
            |button| {
                if button == Button::LeftTrigger2 {
                    1.
                } else {
                    0.5
                }
            },
            |axis| match axis {
                Axis::LeftStickX => -1.,
                Axis::LeftStickY => 1.,
                Axis::RightStickY => -1.,
                _ => 0.,
            },
        );
        assert_eq!(pad.sticks, [-32767, -32767, 0, 32767]);
        assert_eq!(pad.triggers, [255, 127]);
    }
}
