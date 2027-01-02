//! A keyboard and a mouse that the kernel offers to the desktop like real ones.
use super::*;
use anyhow::Context;
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    os::{
        fd::{AsRawFd, RawFd},
        unix::fs::OpenOptionsExt,
    },
    time::Instant,
};

const SYNC: u16 = 0;
pub(super) const KEY: u16 = 1;
const RELATIVE: u16 = 2;
pub(super) const ABSOLUTE: u16 = 3;
const OTHER: u16 = 4;
pub(super) const EFFECT: u16 = 0x15;
const X: u16 = 0;
const Y: u16 = 1;
/// Each direction of a wheel in whole notches, and in parts of which a notch has 120.
const WHEELS: [(u16, u16); 2] = [(6, 12), (8, 11)];
const RANGE: i32 = 65536;
/// The last button of the pointer device. Only the mouse has the side buttons.
const MIDDLE: u16 = 0x112;

/// A button that changes again sooner looks worn out to desktops. They hold the change back then,
/// while the pointer moves on.
const STEADY: Duration = Duration::from_millis(26);

pub(super) const NAMES: [&str; 3] = ["Raydesk keyboard", "Raydesk mouse", "Raydesk pointer"];

/// The shared screen among all screens, in the units in which the desktop arranges them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Place {
    pub at: (f64, f64),
    pub size: (f64, f64),
    pub all: (f64, f64),
}

impl Place {
    /// The only screen of the desktop.
    pub(super) fn alone(width: u16, height: u16) -> Self {
        let size = (width.into(), height.into());
        Self {
            at: (0., 0.),
            size,
            all: size,
        }
    }
}

/// Desktops do not tell when they have opened a new device and changed its settings to their
/// liking. They need a fraction of this.
pub(super) const SETTLED: Duration = Duration::from_secs(1);

/// A desktop that has not begun to listen by now never will.
const PATIENCE: Duration = Duration::from_secs(5);

/// What tells whether the desktop whose screen is shared listens to the devices.
pub(super) trait Reach: Send {
    /// Whether it has begun to, which takes a moment after they appear. Asked until it has.
    fn is_listening(&mut self) -> Result<bool>;

    /// Fails as soon as the devices would act on something else than the shared screen.
    fn place(&mut self) -> Result<Place>;
}

/// The devices of the computer's own seat send to the desktop on the terminal that is shown.
pub(super) fn ensure_shown(terminal: &str) -> Result<()> {
    let shown = fs::read_to_string("/sys/class/tty/tty0/active");
    ensure!(
        shown.is_ok_and(|shown| shown.trim_end() == terminal),
        t!("error.input.elsewhere")
    );
    Ok(())
}

/// The user may not want any device.
pub(super) fn ensure_allowed() -> Result<()> {
    let chosen = std::env::var("RAYDESK_INPUT");
    ensure!(chosen.as_deref() != Ok("desktop"), t!("error.input.chosen"));
    Ok(())
}

/// Prefers the devices to the desktop's own way, which stays in use wherever they do not work.
pub(super) fn prefer<T, R>(other: T, reach: Result<R>) -> Box<dyn Inject>
where
    T: Inject + 'static,
    R: Reach + 'static,
{
    let devices = || {
        ensure_allowed()?;
        anyhow::Ok((reach?, Devices::create()?))
    };
    match devices() {
        Ok((reach, devices)) => Box::new(Preferred::new(devices, reach, other)),
        Err(error) => {
            let reason = format!("{error:#}");
            eprintln!("{}", t!("status.input.desktop", reason = reason));
            Box::new(other)
        }
    }
}

struct Preferred<T, R> {
    devices: Option<Devices>,
    since: Instant,
    listening: bool,
    /// What the other way holds down, and so must let go as well.
    held: BTreeSet<u32>,
    reach: R,
    other: T,
}

impl<T: Inject, R: Reach> Preferred<T, R> {
    fn new(devices: Devices, reach: R, other: T) -> Self {
        Self {
            devices: Some(devices),
            since: Instant::now(),
            listening: false,
            held: BTreeSet::new(),
            reach,
            other,
        }
    }

    fn devices(&mut self) -> Option<(&mut Devices, Place)> {
        self.devices.as_ref()?;
        let place = self.reach.place().and_then(|place| {
            if !self.listening && self.held.is_empty() {
                self.listening = self.reach.is_listening()?;
                if self.listening {
                    eprintln!("{}", t!("status.input.devices"));
                }
                ensure!(
                    self.listening || self.since.elapsed() < PATIENCE,
                    t!("error.input.unheard")
                );
            }
            Ok(place)
        });
        match place {
            Ok(place) => {
                let devices = self.devices.as_mut().filter(|_| self.listening)?;
                Some((devices, place))
            }
            Err(error) => {
                let reason = format!("{error:#}");
                eprintln!("{}", t!("status.input.desktop", reason = reason));
                self.devices = None;
                None
            }
        }
    }

    fn hold(&mut self, code: u32, down: bool) {
        if down {
            self.held.insert(code);
        } else {
            self.held.remove(&code);
        }
    }
}

impl<T: Inject, R: Reach> Inject for Preferred<T, R> {
    fn motion(&mut self, x: u16, y: u16) -> Result<()> {
        match self.devices() {
            Some((devices, place)) => devices.motion(x, y, place),
            None => self.other.motion(x, y),
        }
    }

    fn shift(&mut self, dx: i16, dy: i16) -> Result<()> {
        match self.devices() {
            Some((devices, _)) => devices.shift(dx, dy),
            None => self.other.shift(dx, dy),
        }
    }

    fn button(&mut self, button: u8, down: bool) -> Result<()> {
        let code = button_code(button)?;
        if let Some(devices) = self.devices.as_ref().filter(|_| self.listening) {
            devices.steady(code as u16);
        }
        if let Some((devices, _)) = self.devices() {
            return devices.button(code as u16, down);
        }
        self.hold(code, down);
        self.other.button(button, down)
    }

    fn key(&mut self, code: u16, down: bool) -> Result<()> {
        if let Some((devices, _)) = self.devices() {
            return devices.key(code, down);
        }
        self.hold(code.into(), down);
        self.other.key(code, down)
    }

    fn scroll(&mut self, dx: i16, dy: i16) -> Result<()> {
        match self.devices() {
            Some((devices, _)) => devices.scroll(dx, dy),
            None => self.other.scroll(dx, dy),
        }
    }

    fn watch(&mut self) {
        self.devices();
    }
}

struct Devices {
    keyboard: Device,
    /// Desktops take a device for one kind of mouse only, so each kind has its own.
    mouse: Device,
    pointer: Device,
    /// Where the pointer device was last.
    at: Option<(i32, i32)>,
    /// Whether the last movement was one of the pointer device. Buttons and wheels use the same
    /// one, as the desktop keeps the order of events only within a device.
    points: bool,
    /// The button that changed last.
    changed: Option<(u16, Instant)>,
}

impl Devices {
    fn create() -> Result<Self> {
        let [keyboard, mouse, pointer] = NAMES;
        let buttons: Vec<u16> = (0x110..0x115).collect();
        let keys: Vec<u16> = (1..128).filter_map(kernel_key).collect();
        let [(across, across_part), (down, down_part)] = WHEELS;
        let wheels = [across, across_part, down, down_part];
        Ok(Self {
            keyboard: Device::create(&Model {
                name: keyboard,
                keys: &keys,
                ..Default::default()
            })?,
            mouse: Device::create(&Model {
                name: mouse,
                keys: &buttons,
                relative: &[&[X, Y][..], &wheels].concat(),
                ..Default::default()
            })?,
            // The kernel also offers a device that has places as a joystick, which would never
            // stand still. It makes an exception for one with exactly these parts.
            pointer: Device::create(&Model {
                name: pointer,
                keys: &buttons[..3],
                relative: &wheels,
                absolute: &[(X, 0, RANGE - 1), (Y, 0, RANGE - 1)],
                others: true,
                ..Default::default()
            })?,
            at: None,
            points: false,
            changed: None,
        })
    }

    fn motion(&mut self, x: u16, y: u16, place: Place) -> Result<()> {
        let step = |coord: u16, at: f64, size: f64, all: f64| {
            let middle = at + f64::from(coord) / 65535. * (size - 1.) + 0.5;
            ((middle / all * f64::from(RANGE)) as i32).clamp(0, RANGE - 1)
        };
        let to = (
            step(x, place.at.0, place.size.0, place.all.0),
            step(y, place.at.1, place.size.1, place.all.1),
        );
        self.points = true;
        if self.at.replace(to) == Some(to) {
            // Another mouse may have moved the pointer since.
            return self.repeat(to);
        }
        self.pointer
            .send(&[(ABSOLUTE, X, to.0), (ABSOLUTE, Y, to.1)])
    }

    /// The kernel keeps a place to itself that is the same as before.
    fn repeat(&self, at: (i32, i32)) -> Result<()> {
        self.pointer.send(&[(ABSOLUTE, X, at.0 ^ 1)])?;
        self.pointer
            .send(&[(ABSOLUTE, X, at.0), (ABSOLUTE, Y, at.1)])
    }

    fn shift(&mut self, dx: i16, dy: i16) -> Result<()> {
        self.points = false;
        self.mouse
            .send(&[(RELATIVE, X, dx.into()), (RELATIVE, Y, dy.into())])
    }

    /// Waits until this button may change again.
    fn steady(&self, code: u16) {
        if let Some((last, at)) = self.changed
            && last == code
        {
            std::thread::sleep(STEADY.saturating_sub(at.elapsed()));
        }
    }

    fn button(&mut self, code: u16, down: bool) -> Result<()> {
        self.changed = Some((code, Instant::now()));
        if down {
            if self.points
                && let Some(at) = self.at
            {
                // Plasma stops the pointer a little short of its place on another screen.
                self.repeat(at)?;
            }
            let device = if code > MIDDLE {
                &self.mouse
            } else {
                self.last_moved()
            };
            return device.send(&[(KEY, code, 1)]);
        }
        // The one that does not hold it ignores this.
        self.mouse.send(&[(KEY, code, 0)])?;
        self.pointer.send(&[(KEY, code, 0)])
    }

    fn key(&mut self, code: u16, down: bool) -> Result<()> {
        match kernel_key(code) {
            Some(code) => self.keyboard.send(&[(KEY, code, down.into())]),
            None => Ok(()),
        }
    }

    fn scroll(&mut self, dx: i16, dy: i16) -> Result<()> {
        let events: Vec<_> = WHEELS
            .into_iter()
            .zip([i32::from(dx), -i32::from(dy)])
            .filter(|(_, steps)| *steps != 0)
            .flat_map(|((whole, part), steps)| {
                [(RELATIVE, whole, steps), (RELATIVE, part, steps * 120)]
            })
            .collect();
        self.last_moved().send(&events)
    }

    fn last_moved(&self) -> &Device {
        if self.points {
            &self.pointer
        } else {
            &self.mouse
        }
    }
}

/// The key of the keyboard device, which has only those that controllers can press.
fn kernel_key(code: u16) -> Option<u16> {
    match code {
        // The kernel itself takes orders from this one, up to restarting the computer.
        // Desktops read the other key of this meaning in the same way.
        99 => Some(210),
        1..=83 | 86..=88 | 96..=111 | 119 | 125..=127 => Some(code),
        _ => None,
    }
}

/// What a device looks like to the desktop and to programs.
pub(super) struct Model<'a> {
    pub name: &'a str,
    /// The bus, the vendor, the product and the version.
    pub id: [u16; 4],
    pub keys: &'a [u16],
    pub relative: &'a [u16],
    /// Each axis with its smallest and its largest value.
    pub absolute: &'a [(u16, i32, i32)],
    /// Whether it says that it has events of another kind, which it never sends.
    pub others: bool,
    /// The kinds of effects that programs may store in it for its motors.
    pub effects: &'a [u16],
}

impl Default for Model<'_> {
    fn default() -> Self {
        Self {
            name: "",
            // A virtual device of nobody.
            id: [6, 0, 0, 1],
            keys: &[],
            relative: &[],
            absolute: &[],
            others: false,
            effects: &[],
        }
    }
}

const GROUP: u32 = b'U' as u32;

/// It disappears when the file is closed, which also lets go of everything it holds down.
pub(super) struct Device(File);

impl AsRawFd for Device {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

impl Device {
    /// Needs the permission of the system.
    pub(super) fn open() -> Result<File> {
        File::options()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open("/dev/uinput")
            .context("/dev/uinput")
    }

    pub(super) fn create(model: &Model) -> Result<Self> {
        let device = Self(Self::open()?);
        let (kind, key, rel, abs, effect) = (100, 101, 102, 103, 107);
        let all = [
            (KEY, key, model.keys),
            (RELATIVE, rel, model.relative),
            (EFFECT, effect, model.effects),
        ];
        for (of, number, codes) in all {
            for code in codes {
                device.set(kind, of)?;
                device.set(number, *code)?;
            }
        }
        if model.others {
            device.set(kind, OTHER)?;
        }
        for &(code, minimum, maximum) in model.absolute {
            device.set(kind, ABSOLUTE)?;
            device.set(abs, code)?;
            let axis = libc::uinput_abs_setup {
                code,
                absinfo: libc::input_absinfo {
                    value: 0,
                    minimum,
                    maximum,
                    fuzz: 0,
                    flat: 0,
                    resolution: 0,
                },
            };
            let request = libc::_IOW::<libc::uinput_abs_setup>(GROUP, 4);
            // SAFETY: The request reads the structure it is named for.
            done(unsafe { libc::ioctl(device.as_raw_fd(), request, &raw const axis) })?;
        }
        let [bustype, vendor, product, version] = model.id;
        let mut setup = libc::uinput_setup {
            id: libc::input_id {
                bustype,
                vendor,
                product,
                version,
            },
            name: [0; 80],
            ff_effects_max: if model.effects.is_empty() { 0 } else { 16 },
        };
        for (to, from) in setup.name.iter_mut().zip(model.name.bytes()) {
            *to = from as _;
        }
        let request = libc::_IOW::<libc::uinput_setup>(GROUP, 3);
        // SAFETY: The request reads the structure it is named for.
        done(unsafe { libc::ioctl(device.as_raw_fd(), request, &raw const setup) })?;
        // SAFETY: This request takes nothing.
        done(unsafe { libc::ioctl(device.as_raw_fd(), libc::_IO(GROUP, 1)) })?;
        Ok(device)
    }

    fn set(&self, number: u32, value: u16) -> std::io::Result<()> {
        let request = libc::_IOW::<libc::c_int>(GROUP, number);
        // SAFETY: These requests take a number by value.
        done(unsafe { libc::ioctl(self.as_raw_fd(), request, libc::c_int::from(value)) })
    }

    pub(super) fn send(&self, events: &[(u16, u16, i32)]) -> Result<()> {
        let mut bytes = Vec::with_capacity(4 * size_of::<libc::input_event>());
        for (kind, code, value) in events.iter().chain(&[(SYNC, 0, 0)]) {
            // The kernel fills in the time.
            bytes.extend([0; size_of::<libc::timeval>()]);
            bytes.extend(kind.to_ne_bytes());
            bytes.extend(code.to_ne_bytes());
            bytes.extend(value.to_ne_bytes());
        }
        Ok((&self.0).write_all(&bytes)?)
    }
}

/// Something that a program asks of the device, or that the kernel asks for it.
#[derive(Debug, PartialEq)]
pub(super) enum Request {
    /// Keep an effect under this number, which replaces an older one.
    Store(i16, Effect),
    Forget(i16),
    /// Play it so many times, or stop it.
    Play(i16, u32),
    /// How strong all effects are, of 255.
    Gain(u8),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Effect {
    /// How strong the heavy and the light motor turn.
    pub motors: [u8; 2],
    /// Nothing if it has no end.
    pub length: Option<Duration>,
}

const RUMBLE: u16 = 0x50;
const WAVE: u16 = 0x51;
const GAIN: u16 = 0x60;
/// What the drivers of real gamepads offer, with three shapes of waves. Some programs insist on all.
pub(super) const EFFECTS: [u16; 6] = [RUMBLE, WAVE, 0x58, 0x59, 0x5a, GAIN];

impl Device {
    /// Programs wait until what they ask for has been taken.
    pub(super) fn requests(&self) -> Result<Vec<Request>> {
        const KERNEL: u16 = 0x101;
        let mut requests = Vec::new();
        let mut event = [0; size_of::<libc::input_event>()];
        loop {
            match (&self.0).read(&mut event) {
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(requests),
                read => ensure!(read? == event.len(), "a part of an event"),
            }
            let [.., a, b, c, d, e, f, g, h] = event;
            let (kind, code) = (u16::from_ne_bytes([a, b]), u16::from_ne_bytes([c, d]));
            let value = u32::from_ne_bytes([e, f, g, h]);
            match (kind, code) {
                (EFFECT, GAIN) => requests.push(Request::Gain((value >> 8).min(255) as u8)),
                (EFFECT, _) => requests.push(Request::Play(code as i16, value)),
                (KERNEL, 1) => requests.extend(self.stored(value)?),
                (KERNEL, 2) => requests.push(Request::Forget(self.forgotten(value)?)),
                _ => {}
            }
        }
    }

    fn stored(&self, request_id: u32) -> Result<Option<Request>> {
        // SAFETY: The structure consists of numbers only.
        let mut upload: libc::uinput_ff_upload = unsafe { std::mem::zeroed() };
        upload.request_id = request_id;
        let request = libc::_IOWR::<libc::uinput_ff_upload>(GROUP, 200);
        // SAFETY: The request fills in the structure it is named for.
        done(unsafe { libc::ioctl(self.as_raw_fd(), request, &raw mut upload) })?;
        let effect = upload.effect;
        let known = [RUMBLE, WAVE].contains(&effect.type_);
        upload.retval = if known { 0 } else { -libc::EINVAL };
        let request = libc::_IOW::<libc::uinput_ff_upload>(GROUP, 201);
        // SAFETY: The request reads the structure it is named for.
        done(unsafe { libc::ioctl(self.as_raw_fd(), request, &raw const upload) })?;
        Ok(known.then(|| {
            let [_, strong, _, weak, low, high, ..] = effect.u[0].to_ne_bytes();
            let motors = if effect.type_ == RUMBLE {
                // Two numbers of 16 bits, of which the upper halves are enough.
                [strong, weak]
            } else {
                // Motors cannot follow a wave, so both turn as strong as it is high.
                let height = i16::from_ne_bytes([low, high]).unsigned_abs();
                [(height >> 7).min(255) as u8; 2]
            };
            let length = effect.replay.length;
            let effect = Effect {
                motors,
                length: (length > 0).then(|| Duration::from_millis(length.into())),
            };
            Request::Store(upload.effect.id, effect)
        }))
    }

    fn forgotten(&self, request_id: u32) -> Result<i16> {
        let mut erase = libc::uinput_ff_erase {
            request_id,
            retval: 0,
            effect_id: 0,
        };
        let request = libc::_IOWR::<libc::uinput_ff_erase>(GROUP, 202);
        // SAFETY: The request fills in the structure it is named for.
        done(unsafe { libc::ioctl(self.as_raw_fd(), request, &raw mut erase) })?;
        let request = libc::_IOW::<libc::uinput_ff_erase>(GROUP, 203);
        // SAFETY: The request reads the structure it is named for.
        done(unsafe { libc::ioctl(self.as_raw_fd(), request, &raw const erase) })?;
        Ok(erase.effect_id as i16)
    }
}

fn done(result: libc::c_int) -> std::io::Result<()> {
    if result < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Seek},
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        },
    };

    /// Devices that write into files, which are read from the start each time.
    struct Kernel([File; 3]);

    impl Kernel {
        fn new() -> (Self, Devices) {
            let files = [(); 3].map(|()| tempfile::tempfile().unwrap());
            let [keyboard, mouse, pointer] =
                files.each_ref().map(|f| Device(f.try_clone().unwrap()));
            let devices = Devices {
                keyboard,
                mouse,
                pointer,
                at: None,
                points: false,
                changed: None,
            };
            (Self(files), devices)
        }

        /// What arrived since the last call at the keyboard, the mouse and the pointer.
        fn take(&mut self) -> [Vec<(u16, u16, i32)>; 3] {
            self.0.each_mut().map(|file| {
                file.rewind().unwrap();
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes).unwrap();
                file.set_len(0).unwrap();
                file.rewind().unwrap();
                let (events, rest) = bytes.as_chunks::<24>();
                assert!(rest.is_empty());
                let number = |b: &[u8]| u16::from_ne_bytes([b[0], b[1]]);
                let value = |b: &[u8]| i32::from_ne_bytes([b[0], b[1], b[2], b[3]]);
                events
                    .iter()
                    .map(|e| (number(&e[16..]), number(&e[18..]), value(&e[20..])))
                    .collect()
            })
        }
    }

    const SYN: (u16, u16, i32) = (0, 0, 0);
    fn only() -> Place {
        Place::alone(800, 600)
    }

    /// The pixel which a desktop of this size finds for the value.
    fn found(value: i32, size: i32) -> i32 {
        value * size / 65536
    }

    fn places(events: &[(u16, u16, i32)], size: (i32, i32)) -> Vec<(i32, i32)> {
        events
            .chunks(3)
            .map(|e| {
                assert_eq!((e[0].0, e[0].1, e[1].0, e[1].1), (3, 0, 3, 1));
                assert_eq!(e[2], SYN);
                (found(e[0].2, size.0), found(e[1].2, size.1))
            })
            .collect()
    }

    #[test]
    fn positions_reach_the_same_pixel_on_one_screen_and_on_the_right_one_of_several() {
        let (mut kernel, mut devices) = Kernel::new();
        for (x, y) in [(0, 0), (65535, 65535), (32768, 32768), (82, 110)] {
            devices.motion(x, y, only()).unwrap();
        }
        let [_, _, pointer] = kernel.take();
        assert_eq!(
            places(&pointer, (800, 600)),
            [(0, 0), (799, 599), (400, 300), (1, 1)]
        );

        for pixel in [1, 2, 3838, 3839] {
            let coord = (pixel * 65535 + 3839 / 2) / 3839;
            let place = Place::alone(3840, 2160);
            devices.motion(coord as u16, 0, place).unwrap();
            let [_, _, pointer] = kernel.take();
            assert_eq!(places(&pointer, (3840, 2160)), [(pixel, 0)]);
        }

        let right = Place {
            at: (1920., 120.),
            size: (2560., 1440.),
            all: (4480., 1560.),
        };
        devices.motion(0, 0, right).unwrap();
        devices.motion(65535, 65535, right).unwrap();
        let [_, _, pointer] = kernel.take();
        assert_eq!(places(&pointer, (4480, 1560)), [(1920, 120), (4479, 1559)]);
    }

    #[test]
    fn a_repeated_position_is_news_to_the_kernel() {
        let (mut kernel, mut devices) = Kernel::new();
        devices.motion(32768, 32768, only()).unwrap();
        let [_, _, first] = kernel.take();
        devices.motion(32768, 32768, only()).unwrap();
        let [_, _, again] = kernel.take();
        assert_ne!(again[0].2, first[0].2);
        assert_eq!(again[0].1, 0);
        assert_eq!(again[1], SYN);
        assert_eq!(again[2..], first);
    }

    #[test]
    fn buttons_and_wheels_follow_the_device_that_moved_last() {
        let (mut kernel, mut devices) = Kernel::new();
        devices.shift(3, -4).unwrap();
        devices.button(0x110, true).unwrap();
        devices.scroll(0, 2).unwrap();
        let [_, mouse, pointer] = kernel.take();
        assert_eq!(
            mouse,
            [
                (2, 0, 3),
                (2, 1, -4),
                SYN,
                (1, 0x110, 1),
                SYN,
                (2, 8, -2),
                (2, 11, -240),
                SYN
            ]
        );
        assert!(pointer.is_empty());

        devices.motion(0, 0, only()).unwrap();
        let [_, _, place] = kernel.take();
        devices.button(0x111, true).unwrap();
        devices.scroll(1, 0).unwrap();
        let [_, mouse, pointer] = kernel.take();
        assert!(mouse.is_empty());
        // The place once more, before the button goes down there.
        assert_eq!(pointer[2..5], place);
        assert_eq!(
            pointer[5..],
            [(1, 0x111, 1), SYN, (2, 6, 1), (2, 12, 120), SYN]
        );

        devices.button(0x113, true).unwrap();
        let [_, mouse, pointer] = kernel.take();
        assert_eq!(mouse, [(1, 0x113, 1), SYN]);
        assert_eq!(pointer[2..], place);

        // Whichever holds the button lets it go.
        devices.button(0x110, false).unwrap();
        let [_, mouse, pointer] = kernel.take();
        assert_eq!((&mouse[0], &pointer[0]), (&(1, 0x110, 0), &(1, 0x110, 0)));
    }

    #[test]
    fn only_the_same_button_waits_before_it_changes_again() {
        let (_kernel, devices) = Kernel::new();
        let desk = Desk {
            listening: Arc::new(true.into()),
            shown: Arc::new(true.into()),
        };
        let mut input = Preferred::new(devices, desk, Other::default());
        input.watch();
        let start = Instant::now();
        input.button(0, true).unwrap();
        input.button(2, true).unwrap();
        assert!(start.elapsed() < STEADY);
        input.button(2, false).unwrap();
        assert!(start.elapsed() >= STEADY);
        input.button(0, false).unwrap();
        assert!(start.elapsed() < STEADY * 2);
    }

    #[test]
    fn the_keyboard_cannot_give_orders_to_the_kernel() {
        let (mut kernel, mut devices) = Kernel::new();
        let print = keycode("PrintScreen").unwrap();
        devices.key(print, true).unwrap();
        devices.key(keycode("KeyA").unwrap(), true).unwrap();
        devices.key(keycode("Pause").unwrap(), true).unwrap();
        let [keyboard, ..] = kernel.take();
        assert_eq!(
            keyboard,
            [(1, 210, 1), SYN, (1, 30, 1), SYN, (1, 119, 1), SYN]
        );
        let all: Vec<_> = (0..=255).filter_map(kernel_key).collect();
        let (sysrq, power) = (99, 116);
        assert!(!all.contains(&sysrq) && !all.contains(&power));
    }

    struct Desk {
        listening: Arc<AtomicBool>,
        shown: Arc<AtomicBool>,
    }

    impl Reach for Desk {
        fn is_listening(&mut self) -> Result<bool> {
            Ok(self.listening.load(Ordering::Relaxed))
        }

        fn place(&mut self) -> Result<Place> {
            self.shown
                .load(Ordering::Relaxed)
                .then(only)
                .context("elsewhere")
        }
    }

    #[derive(Clone, Default)]
    struct Other(Arc<Mutex<Vec<(u16, bool)>>>);

    impl Inject for Other {
        fn motion(&mut self, _: u16, _: u16) -> Result<()> {
            Ok(())
        }
        fn shift(&mut self, _: i16, _: i16) -> Result<()> {
            Ok(())
        }
        fn button(&mut self, button: u8, down: bool) -> Result<()> {
            self.key(1000 + u16::from(button), down)
        }
        fn key(&mut self, code: u16, down: bool) -> Result<()> {
            self.0.lock().unwrap().push((code, down));
            Ok(())
        }
        fn scroll(&mut self, _: i16, _: i16) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn the_desktop_takes_over_until_the_devices_are_heard_and_after_it_left_the_screen() {
        let (mut kernel, devices) = Kernel::new();
        let (listening, shown) = (Arc::new(AtomicBool::new(false)), Arc::new(true.into()));
        let other = Other::default();
        let desk = Desk {
            listening: listening.clone(),
            shown: Arc::clone(&shown),
        };
        let mut input = Preferred::new(devices, desk, other.clone());
        let took = || std::mem::take(&mut *other.0.lock().unwrap());

        input.key(29, true).unwrap();
        input.button(0, true).unwrap();
        listening.store(true, Ordering::Relaxed);
        // What the desktop holds down it also lets go.
        input.key(30, true).unwrap();
        for code in [30, 29] {
            input.key(code, false).unwrap();
        }
        input.button(0, false).unwrap();
        let expected = [
            (29, true),
            (1000, true),
            (30, true),
            (30, false),
            (29, false),
            (1000, false),
        ];
        assert_eq!(took(), expected);
        assert!(kernel.take().iter().all(Vec::is_empty));

        input.key(30, true).unwrap();
        input.key(30, false).unwrap();
        assert_eq!(took(), []);
        assert_eq!(kernel.take()[0], [(1, 30, 1), SYN, (1, 30, 0), SYN]);

        shown.store(false, Ordering::Relaxed);
        input.key(31, true).unwrap();
        shown.store(true, Ordering::Relaxed);
        input.key(31, false).unwrap();
        assert_eq!(took(), [(31, true), (31, false)]);
        assert!(kernel.take()[0].is_empty());
    }

    #[test]
    fn the_devices_go_without_an_event_when_they_cannot_be_used_any_more() {
        let desk = |listening: bool, shown: bool| Desk {
            listening: Arc::new(listening.into()),
            shown: Arc::new(shown.into()),
        };
        let devices = || Kernel::new().1;
        let mut heard = Preferred::new(devices(), desk(true, true), Other::default());
        heard.watch();
        assert!(heard.devices.is_some());
        heard.reach.shown.store(false, Ordering::Relaxed);
        heard.watch();
        assert!(heard.devices.is_none());

        let mut unheard = Preferred::new(devices(), desk(false, true), Other::default());
        unheard.watch();
        assert!(unheard.devices.is_some());
        unheard.since -= PATIENCE;
        unheard.watch();
        assert!(unheard.devices.is_none());
    }
}
