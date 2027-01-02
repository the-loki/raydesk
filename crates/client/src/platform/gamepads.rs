//! Gamepads that the kernel offers to games like real ones.
use super::{
    screens,
    uinput::{
        ABSOLUTE, Device, EFFECTS, Effect, KEY, Model, Request, ensure_allowed, ensure_shown,
    },
    wayland, x11,
};
use crate::gamepads::{Gamepad, GamepadDesk, MAX_GAMEPADS, Rumble};
use anyhow::{Result, ensure};
use std::{
    collections::BTreeMap,
    future::poll_fn,
    task::Poll,
    time::{Duration, Instant},
};
use tokio::{io::unix::AsyncFd, time::MissedTickBehavior};

/// How often the terminal is looked at, how often turning motors are told again, and how often new
/// gamepads appear.
const WATCH: Duration = Duration::from_millis(250);
/// The system gives the permission back a moment after the terminal is shown again.
const PATIENCE: Duration = Duration::from_secs(2);

/// The bit of each button and its key in the kernel. The triggers and the cross are axes.
const BUTTONS: [(u32, u16); 11] = [
    (0, 0x130),
    (1, 0x131),
    (2, 0x133),
    (3, 0x134),
    (4, 0x136),
    (5, 0x137),
    (8, 0x13a),
    (9, 0x13b),
    (10, 0x13d),
    (11, 0x13e),
    (16, 0x13c),
];
/// To the right and downwards, for the left stick and the right one.
const STICKS: [u16; 4] = [0, 1, 3, 4];
const TRIGGERS: [u16; 2] = [2, 5];
/// Each axis of the cross with the bits of its two directions.
const CROSS: [(u16, u32, u32); 2] = [(0x10, 14, 15), (0x11, 12, 13)];

/// Returns what emulates them until it is dropped, or nothing if that is not possible here.
pub(crate) async fn emulate(desk: GamepadDesk) -> Option<impl Future<Output = ()>> {
    let possible = async {
        ensure_allowed()?;
        Device::open()?;
        // The gamepads act on whatever this computer shows, which may not be the shared desktop.
        if !wayland() {
            return tokio::task::spawn_blocking(x11::terminal).await?;
        }
        let terminal = screens::terminal().await?;
        tokio::task::spawn_blocking(screens::ensure_real).await??;
        anyhow::Ok(terminal)
    };
    match possible.await {
        Ok(terminal) => Some(async move {
            if let Err(error) = serve(&terminal, desk).await {
                tell(&error);
            }
        }),
        Err(error) => {
            tell(&error);
            None
        }
    }
}

fn tell(error: &anyhow::Error) {
    let reason = format!("{error:#}");
    eprintln!("{}", t!("status.input.no_gamepads", reason = reason));
}

async fn serve(terminal: &str, mut desk: GamepadDesk) -> Result<()> {
    let mut pads: [Option<Emulated>; MAX_GAMEPADS] = Default::default();
    let mut watch = tokio::time::interval(WATCH);
    watch.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut failing: Option<Instant> = None;
    loop {
        let ends = pads.iter().flatten().filter_map(|pad| pad.motors.end());
        let end = ends.min();
        let mut again = false;
        tokio::select! {
            changed = desk.state.changed() => if changed.is_err() {
                // The session has ended.
                return Ok(());
            },
            number = asked(&pads) => {
                if let Some(pad) = &mut pads[number] {
                    pad.take_requests()?;
                }
            }
            _ = watch.tick() => again = true,
            _ = tokio::time::sleep_until(end.unwrap_or_else(Instant::now).into()), if end.is_some() => {}
        }
        // Somebody else at the screen does not get them.
        let wanted = match ensure_shown(terminal) {
            Ok(()) => desk.state.borrow_and_update().pads,
            Err(_) => Default::default(),
        };
        for (pad, state) in pads.iter_mut().zip(wanted) {
            match (&pad, state) {
                (_, None) => *pad = None,
                (Some(pad), Some(state)) => pad.device.get_ref().send(&events(state))?,
                (None, Some(state)) if again => match Emulated::create(state) {
                    Ok(new) => (*pad, failing) = (Some(new), None),
                    Err(error) => {
                        let since = failing.get_or_insert_with(Instant::now);
                        ensure!(since.elapsed() < PATIENCE, error);
                    }
                },
                (None, Some(_)) => {}
            }
        }
        let now = Instant::now();
        let motors = pads.each_mut().map(|pad| match pad {
            Some(pad) => pad.motors.turn(now),
            None => [0; 2],
        });
        desk.rumble.send_if_modified(|told| {
            let rumble = Rumble { motors };
            let news = rumble != *told || again && rumble != Rumble::default();
            *told = rumble;
            news
        });
    }
}

/// The gamepad of which a program wants something.
async fn asked(pads: &[Option<Emulated>]) -> usize {
    poll_fn(|cx| {
        for (number, pad) in pads.iter().enumerate() {
            if let Some(pad) = pad
                && let Poll::Ready(Ok(mut ready)) = pad.device.poll_read_ready(cx)
            {
                // Everything that is there now is read next.
                ready.clear_ready();
                return Poll::Ready(number);
            }
        }
        Poll::Pending
    })
    .await
}

struct Emulated {
    device: AsyncFd<Device>,
    motors: Motors,
}

impl Emulated {
    fn create(state: Gamepad) -> Result<Self> {
        let sticks = STICKS.map(|axis| (axis, i16::MIN.into(), i16::MAX.into()));
        let triggers = TRIGGERS.map(|axis| (axis, 0, 255));
        let cross = CROSS.map(|(axis, ..)| (axis, -1, 1));
        let model = Model {
            // Games know how to read this one, by its name or by its numbers.
            name: "Microsoft X-Box 360 pad",
            id: [3, 0x045e, 0x028e, 0x0110],
            keys: &BUTTONS.map(|(_, key)| key),
            absolute: &[&sticks[..], &triggers, &cross].concat(),
            effects: &EFFECTS,
            ..Default::default()
        };
        let device = Device::create(&model)?;
        device.send(&events(state))?;
        Ok(Self {
            // SAFETY: The device keeps the same file open for as long as it lives.
            device: unsafe { AsyncFd::register(device) }?,
            motors: Motors::default(),
        })
    }

    fn take_requests(&mut self) -> Result<()> {
        for request in self.device.get_ref().requests()? {
            self.motors.take(request, Instant::now());
        }
        Ok(())
    }
}

/// The whole state. The kernel passes on only what has changed.
fn events(pad: Gamepad) -> Vec<(u16, u16, i32)> {
    let held = |bit: u32| i32::from(pad.buttons >> bit & 1 == 1);
    let buttons = BUTTONS.map(|(bit, key)| (KEY, key, held(bit)));
    let cross = CROSS.map(|(axis, back, forth)| (ABSOLUTE, axis, held(forth) - held(back)));
    let sticks = STICKS.into_iter().zip(pad.sticks.map(i32::from));
    let triggers = TRIGGERS.into_iter().zip(pad.triggers.map(i32::from));
    let axes = sticks.chain(triggers);
    let axes = axes.map(|(axis, value)| (ABSOLUTE, axis, value));
    buttons.into_iter().chain(cross).chain(axes).collect()
}

/// The effects that programs have stored for the motors of a gamepad.
struct Motors {
    stored: BTreeMap<i16, Stored>,
    gain: u8,
}

impl Default for Motors {
    fn default() -> Self {
        Self {
            stored: BTreeMap::new(),
            gain: u8::MAX,
        }
    }
}

struct Stored {
    effect: Effect,
    /// When it ends, if it plays. Some have no end.
    plays: Option<Option<Instant>>,
}

impl Motors {
    fn take(&mut self, request: Request, now: Instant) {
        match request {
            Request::Store(id, effect) => {
                // One that plays begins again, as the drivers of real gamepads do it.
                let old = self.stored.get(&id).and_then(|stored| stored.plays);
                let plays = old.map(|_| effect.length.map(|length| now + length));
                self.stored.insert(id, Stored { effect, plays });
            }
            Request::Gain(gain) => self.gain = gain,
            Request::Forget(id) => _ = self.stored.remove(&id),
            Request::Play(id, times) => {
                if let Some(stored) = self.stored.get_mut(&id) {
                    let length = stored.effect.length;
                    // Nobody feels the end of more than that.
                    let end = length.map(|length| now + length * times.min(1000));
                    stored.plays = (times > 0).then_some(end);
                }
            }
        }
    }

    fn end(&self) -> Option<Instant> {
        self.stored
            .values()
            .filter_map(|stored| stored.plays?)
            .min()
    }

    /// How strong the motors turn now, with everything that plays at the same time.
    fn turn(&mut self, now: Instant) -> [u8; 2] {
        let mut sum = [0; 2];
        for stored in self.stored.values_mut() {
            if stored.plays.flatten().is_some_and(|end| end <= now) {
                stored.plays = None;
            }
            if stored.plays.is_some() {
                for (sum, motor) in sum.iter_mut().zip(stored.effect.motors) {
                    *sum += u32::from(motor);
                }
            }
        }
        sum.map(|motor| (motor * u32::from(self.gain) / 255).min(255) as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(pad: Gamepad, kind: u16, code: u16) -> i32 {
        let found: Vec<_> = events(pad)
            .into_iter()
            .filter(|event| (event.0, event.1) == (kind, code))
            .collect();
        assert_eq!(found.len(), 1, "{code:#x}");
        found[0].2
    }

    #[test]
    fn every_part_of_a_gamepad_has_its_place_in_the_kernel() {
        let pressed = |bit: u32| Gamepad {
            buttons: 1 << bit,
            ..Default::default()
        };
        // A, B, X, Y, both shoulders, back, start, both sticks and the guide.
        let keys = [
            (0, 304),
            (1, 305),
            (2, 307),
            (3, 308),
            (4, 310),
            (5, 311),
            (8, 314),
            (9, 315),
            (10, 317),
            (11, 318),
            (16, 316),
        ];
        for (bit, key) in keys {
            assert_eq!(value(pressed(bit), KEY, key), 1);
            assert_eq!(value(Gamepad::default(), KEY, key), 0);
        }
        // Up, down, left and right.
        for (bit, axis, to) in [(12, 17, -1), (13, 17, 1), (14, 16, -1), (15, 16, 1)] {
            assert_eq!(value(pressed(bit), ABSOLUTE, axis), to);
        }
        let pad = Gamepad {
            sticks: [-32768, 1, 32767, -2],
            triggers: [3, 255],
            ..Default::default()
        };
        let axes = [(0, -32768), (1, 1), (3, 32767), (4, -2), (2, 3), (5, 255)];
        for (axis, to) in axes {
            assert_eq!(value(pad, ABSOLUTE, axis), to);
        }
    }

    #[test]
    fn effects_add_up_and_end_by_themselves() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let effect = |motors, ms: u64| Effect {
            motors,
            length: (ms > 0).then(|| Duration::from_millis(ms)),
        };
        let mut motors = Motors::default();
        motors.take(Request::Store(0, effect([100, 0], 500)), at(0));
        motors.take(Request::Store(1, effect([200, 50], 0)), at(0));
        assert_eq!(motors.turn(at(0)), [0, 0]);
        motors.take(Request::Play(0, 2), at(0));
        assert_eq!(
            (motors.turn(at(999)), motors.end()),
            ([100, 0], Some(at(1000)))
        );
        motors.take(Request::Play(1, 1), at(0));
        assert_eq!(motors.turn(at(999)), [255, 50]);
        assert_eq!((motors.turn(at(1000)), motors.end()), ([200, 50], None));
        // An effect that a game changes while it plays begins again.
        motors.take(Request::Store(1, effect([10, 10], 300)), at(1000));
        assert_eq!(
            (motors.turn(at(1299)), motors.end()),
            ([10, 10], Some(at(1300)))
        );
        motors.take(Request::Store(1, effect([10, 10], 0)), at(1299));
        assert_eq!(motors.turn(at(90_000)), [10, 10]);
        motors.take(Request::Gain(127), at(90_000));
        assert_eq!(motors.turn(at(90_000)), [4, 4]);
        motors.take(Request::Play(1, 0), at(90_000));
        assert_eq!(motors.turn(at(90_000)), [0, 0]);
        motors.take(Request::Play(1, 1), at(90_000));
        motors.take(Request::Forget(1), at(90_000));
        assert_eq!(motors.turn(at(90_000)), [0, 0]);
    }
}
