//! Where the shared screen is among the screens of a Wayland desktop.
use super::uinput::{Place, Reach, SETTLED, ensure_shown};
use anyhow::{Context, Result, ensure};
use ashpd::zbus::{self, OwnedVariant, Variant};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop,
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

pub(super) struct Screens {
    queue: EventQueue<Layout>,
    layout: Layout,
    shared: usize,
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

impl Screens {
    /// The shared one is at this place, or the first. The devices are of no use any more when
    /// the desktop ends the sharing.
    pub(super) fn open(
        terminal: String,
        at: Option<(i32, i32)>,
        stopped: Arc<AtomicBool>,
    ) -> Result<Self> {
        let conn = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<Layout>(&conn)?;
        let q = queue.handle();
        let manager: ZxdgOutputManagerV1 = globals.bind(&q, 2..=3, ())?;
        let mut layout = Layout::default();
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
        let shared = match at {
            Some(at) => layout.screens.iter().position(|s| s.at == at),
            None => Some(0),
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
    /// Nothing once it cannot be known any more.
    fn place(&self, shared: usize) -> Option<Place> {
        let screens = &self.screens;
        let shown = screens.get(shared).filter(|_| !self.changed)?;
        let left = screens.iter().map(|s| s.at.0).min()?;
        let top = screens.iter().map(|s| s.at.1).min()?;
        let right = screens.iter().map(|s| s.at.0 + s.size.0).max()?;
        let bottom = screens.iter().map(|s| s.at.1 + s.size.1).max()?;
        let both = |(x, y): (i32, i32)| (f64::from(x), f64::from(y));
        (shown.size.0 > 0 && shown.size.1 > 0).then(|| Place {
            at: both((shown.at.0 - left, shown.at.1 - top)),
            size: both(shown.size),
            all: both((right - left, bottom - top)),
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
            let _ = events.read();
        }
        self.queue.dispatch_pending(&mut self.layout)?;
        let place = self.layout.place(self.shared);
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

    #[test]
    fn the_shared_screen_is_placed_within_all_of_them() {
        let screen = |at, size| Shown {
            at,
            size,
            ..Default::default()
        };
        let mut layout = Layout {
            screens: vec![
                screen((-1280, 200), (1280, 720)),
                screen((0, 0), (1920, 1080)),
            ],
            changed: false,
        };
        let all = (3200., 1080.);
        let place = Place {
            at: (0., 200.),
            size: (1280., 720.),
            all,
        };
        assert_eq!(layout.place(0), Some(place));
        let place = Place {
            at: (1280., 0.),
            size: (1920., 1080.),
            all,
        };
        assert_eq!(layout.place(1), Some(place));
        layout.changed = true;
        assert_eq!(layout.place(1), None);
    }
}
