//! Where the shared screen is among the screens of a Wayland desktop.
use super::uinput::{Place, Reach, SETTLED, ensure_shown};
use anyhow::{Context, Result, ensure};
use ashpd::zbus::{self, OwnedVariant, Variant};
use std::{
    io::{ErrorKind, Read, Write},
    ops::Range,
    os::unix::net::UnixStream,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    backend::WaylandError,
    delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_output::WlOutput,
        wl_registry::{self, WlRegistry},
    },
};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1::ZxdgOutputManagerV1,
    zxdg_output_v1::{self, ZxdgOutputV1},
};

/// The terminal of this user's desktop, if that is the one at the computer's own screen.
pub(super) async fn terminal() -> Result<String> {
    let bus = zbus::Connection::system().await?;
    let session = zbus::Proxy::new(
        &bus,
        "org.freedesktop.login1",
        "/org/freedesktop/login1/session/auto",
        "org.freedesktop.login1.Session",
    )
    .await?;
    let (seat, _): (String, zbus::OwnedObjectPath) = session.get_property("Seat").await?;
    ensure!(
        seat == "seat0" && session.get_property("Active").await?,
        t!("error.input.elsewhere")
    );
    Ok(format!("tty{}", session.get_property::<u32>("VTNr").await?))
}

/// Some desktops turn the buttons or the wheel of every mouse around. The one that is used has
/// its own desktop for that already.
pub(super) async fn leaves_mice_alone(bus: &zbus::Connection) -> Result<()> {
    let settings = zbus::Proxy::new(
        bus,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
    )
    .await?;
    for key in ["left-handed", "natural-scroll"] {
        let place = ("org.gnome.desktop.peripherals.mouse", key);
        // Where it does not exist, nothing is turned around.
        let value: zbus::Result<OwnedVariant> = settings.call("Read", &place).await;
        let mut value = value.as_deref().unwrap_or(&Variant::U8(0));
        while let Variant::Variant(inner) = value {
            value = inner;
        }
        ensure!(*value != Variant::Bool(true), t!("error.input.turned"));
    }
    Ok(())
}

/// Sway can be told to leave these mice alone. The other desktops without a portal do not tell
/// whether they turn every mouse around.
pub(super) fn turn_back() -> Result<()> {
    let path = std::env::var_os("SWAYSOCK").context(t!("error.input.settings"))?;
    let mut sway = UnixStream::connect(path)?;
    sway.set_read_timeout(Some(SETTLED))?;
    let commands = ["Raydesk_mouse", "Raydesk_pointer"].map(|name| {
        ["left_handed", "natural_scroll"].map(|s| format!("input 0:0:{name} {s} disabled"))
    });
    let commands = commands.concat().join("; ");
    // The kind of the message that runs commands is 0, and the answer has the same head.
    let mut message = b"i3-ipc".to_vec();
    message.extend((commands.len() as u32).to_ne_bytes());
    message.extend(0u32.to_ne_bytes());
    message.extend(commands.as_bytes());
    sway.write_all(&message)?;
    let mut head = [0; 14];
    sway.read_exact(&mut head)?;
    let len = u32::from_ne_bytes(head[6..10].try_into()?);
    let mut answers = Vec::new();
    sway.take(len.into()).read_to_end(&mut answers)?;
    let answers: Vec<serde_json::Value> = serde_json::from_slice(&answers)?;
    ensure!(
        answers.iter().all(|answer| answer["success"] == true),
        t!("error.input.turned")
    );
    Ok(())
}

/// What the desktop tells about the part of it that is shared.
pub(super) struct Shared {
    pub at: Option<(i32, i32)>,
    pub size: (i32, i32),
}

pub(super) struct Screens {
    queue: EventQueue<Layout>,
    layout: Layout,
    /// One of the screens, or all of them.
    shared: Range<usize>,
    terminal: String,
    stopped: Arc<AtomicBool>,
    since: Instant,
}

#[derive(Default)]
struct Layout {
    screens: Vec<Shown>,
    /// A screen came or went.
    changed: bool,
}

#[derive(Default)]
struct Shown {
    global: u32,
    name: String,
    at: (i32, i32),
    size: (i32, i32),
}

/// The place and the size of an area.
type Area = ((i32, i32), (i32, i32));

impl Screens {
    /// The first screen is shared if the desktop tells nothing. The devices are of no use any
    /// more when the desktop ends the sharing.
    pub(super) fn open(
        terminal: String,
        shared: Option<Shared>,
        stopped: Arc<AtomicBool>,
    ) -> Result<Self> {
        let (queue, layout) = Layout::open()?;
        let shared = match shared {
            Some(shared) => layout.find(&shared),
            None => Some(0..1),
        };
        Ok(Self {
            shared: shared.context(t!("error.input.place"))?,
            queue,
            layout,
            terminal,
            stopped,
            since: Instant::now(),
        })
    }
}

/// The desktop could also be one in a window of another, whose terminal this user has as well.
pub(super) fn ensure_real() -> Result<()> {
    Layout::open().map(drop)
}

/// The kind and the number of a connector. Only some desktops tell its subtype, as in HDMI-A-1.
fn connector(name: &str) -> (String, String) {
    let mut parts = name.split('-');
    let kind = parts.next().unwrap_or_default();
    (kind.into(), parts.next_back().unwrap_or_default().into())
}

fn connectors() -> Result<Vec<(String, String)>> {
    let names = std::fs::read_dir("/sys/class/drm")?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok());
    Ok(names
        .filter_map(|name| Some(connector(name.split_once('-')?.1)))
        .collect())
}

impl Layout {
    /// Fails if a screen of the desktop is not one of this computer.
    fn open() -> Result<(EventQueue<Self>, Self)> {
        let conn = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<Self>(&conn)?;
        let q = queue.handle();
        let manager: ZxdgOutputManagerV1 = globals.bind(&q, 2..=3, ())?;
        let mut layout = Self::default();
        for global in globals.contents().clone_list() {
            if global.interface == WlOutput::interface().name {
                let output: WlOutput = globals.registry().bind(global.name, 1, &q, ());
                manager.get_xdg_output(&output, &q, layout.screens.len());
                layout.screens.push(Shown {
                    global: global.name,
                    ..Default::default()
                });
            }
        }
        queue.roundtrip(&mut layout)?;
        let real = connectors()?;
        for shown in &layout.screens {
            ensure!(
                real.contains(&connector(&shown.name)),
                t!("error.input.screen", name = shown.name)
            );
        }
        Ok((queue, layout))
    }

    fn find(&self, shared: &Shared) -> Option<Range<usize>> {
        let count = self.screens.len();
        let near = |a: (i32, i32), b: (i32, i32)| a.0.abs_diff(b.0) < 2 && a.1.abs_diff(b.1) < 2;
        let mut matches = (0..count)
            .map(|i| i..i + 1)
            .chain(std::iter::once(0..count))
            .filter(|part| {
                self.area(part).is_some_and(|(at, size)| {
                    near(size, shared.size) && shared.at.is_none_or(|place| near(at, place))
                })
            });
        let found = matches.next()?;
        // Screens of the same size look alike if the desktop does not tell the place.
        let area = self.area(&found);
        matches
            .all(|other| self.area(&other) == area)
            .then_some(found)
    }

    /// What these screens cover together.
    fn area(&self, part: &Range<usize>) -> Option<Area> {
        let screens = self.screens.get(part.clone())?;
        let left = screens.iter().map(|s| s.at.0).min()?;
        let top = screens.iter().map(|s| s.at.1).min()?;
        let right = screens.iter().map(|s| s.at.0 + s.size.0).max()?;
        let bottom = screens.iter().map(|s| s.at.1 + s.size.1).max()?;
        Some(((left, top), (right - left, bottom - top)))
    }

    /// Nothing once it cannot be known any more.
    fn place(&self, shared: &Range<usize>) -> Option<Place> {
        let (at, size) = self.area(shared).filter(|_| !self.changed)?;
        let (origin, all) = self.area(&(0..self.screens.len()))?;
        let both = |(x, y): (i32, i32)| (f64::from(x), f64::from(y));
        (size.0 > 0 && size.1 > 0).then(|| Place {
            at: both((at.0 - origin.0, at.1 - origin.1)),
            size: both(size),
            all: both(all),
        })
    }
}

impl Reach for Screens {
    fn is_listening(&mut self) -> Result<bool> {
        Ok(self.since.elapsed() > SETTLED)
    }

    fn place(&mut self) -> Result<Place> {
        ensure!(
            !self.stopped.load(Ordering::Acquire),
            t!("error.portal.withdrawn")
        );
        ensure_shown(&self.terminal)?;
        // Takes what has arrived, and does not wait for more.
        if let Some(events) = self.queue.prepare_read() {
            match events.read() {
                Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => {}
                // The desktop has ended, which leaves its terminal to another program.
                read => _ = read?,
            }
        }
        self.queue.dispatch_pending(&mut self.layout)?;
        let place = self.layout.place(&self.shared);
        place.context(t!("error.input.changed"))
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Layout {
    fn event(
        layout: &mut Self,
        _: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        layout.changed |= match event {
            wl_registry::Event::Global { interface, .. } => interface == WlOutput::interface().name,
            wl_registry::Event::GlobalRemove { name } => {
                layout.screens.iter().any(|s| s.global == name)
            }
            _ => false,
        };
    }
}

impl Dispatch<ZxdgOutputV1, usize> for Layout {
    fn event(
        layout: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        &index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let shown = &mut layout.screens[index];
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => shown.at = (x, y),
            zxdg_output_v1::Event::LogicalSize { width, height } => shown.size = (width, height),
            zxdg_output_v1::Event::Name { name } => shown.name = name,
            _ => {}
        }
    }
}

delegate_noop!(Layout: ignore WlOutput);
delegate_noop!(Layout: ignore ZxdgOutputManagerV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connectors_are_the_same_with_and_without_their_subtype() {
        assert_eq!(connector("HDMI-A-1"), connector("HDMI-1"));
        assert_eq!(connector("DP-2"), ("DP".into(), "2".into()));
        assert_ne!(connector("DP-2"), connector("DP-1"));
        assert_ne!(connector("eDP-1"), connector("DP-1"));
        assert_ne!(connector("WL-1"), connector("X11-1"));
    }

    fn two_screens() -> Layout {
        let screen = |at, size| Shown {
            at,
            size,
            ..Default::default()
        };
        Layout {
            screens: vec![
                screen((-1280, 200), (1280, 720)),
                screen((0, 0), (1920, 1080)),
            ],
            changed: false,
        }
    }

    #[test]
    fn the_shared_screen_is_placed_within_all_of_them() {
        let mut layout = two_screens();
        let all = (3200., 1080.);
        let place = |at, size| Some(Place { at, size, all });
        assert_eq!(layout.place(&(0..1)), place((0., 200.), (1280., 720.)));
        assert_eq!(layout.place(&(1..2)), place((1280., 0.), (1920., 1080.)));
        assert_eq!(layout.place(&(0..2)), place((0., 0.), all));
        layout.changed = true;
        assert_eq!(layout.place(&(1..2)), None);
    }

    #[test]
    fn what_is_shared_is_one_screen_or_all_of_them() {
        let mut layout = two_screens();
        let find = |layout: &Layout, at, size| layout.find(&Shared { at, size });
        assert_eq!(find(&layout, Some((0, 0)), (1920, 1080)), Some(1..2));
        // Parts of a pixel are rounded in different ways.
        assert_eq!(find(&layout, Some((0, 0)), (1919, 1080)), Some(1..2));
        assert_eq!(find(&layout, None, (1280, 720)), Some(0..1));
        assert_eq!(find(&layout, None, (3200, 1080)), Some(0..2));
        // The place of the first screen, and the size of all of them.
        layout.screens[0].at = (-1280, 0);
        assert_eq!(find(&layout, Some((-1280, 0)), (3200, 1080)), Some(0..2));

        assert_eq!(find(&layout, Some((0, 0)), (1280, 720)), None);
        assert_eq!(find(&layout, None, (640, 480)), None);
        layout.screens[0].size = (1920, 1080);
        assert_eq!(find(&layout, None, (1920, 1080)), None);
        // Two screens that show the same.
        layout.screens[0].at = (0, 0);
        assert_eq!(find(&layout, None, (1920, 1080)), Some(0..1));
    }
}
