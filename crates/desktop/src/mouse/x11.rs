//! Keeps the pointer between barriers in the middle of the window, which still gets its clicks.

use super::Moved;
use anyhow::Result;
use std::{
    collections::{HashMap, hash_map::Entry},
    sync::Arc,
};
use x11rb::{
    NONE,
    connection::Connection,
    protocol::{
        Event,
        xfixes::{Barrier, BarrierDirections, ConnectionExt as _},
        xinput::{self, ConnectionExt as _, DeviceClassData, ValuatorMode, XIEventMask},
        xproto::{self, AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask, WindowClass},
    },
    rust_connection::RustConnection,
};

/// The distance of the barriers from the middle.
const ROOM: i16 = 8;

pub(crate) struct Hold {
    conn: Arc<RustConnection>,
    /// Gets a message when the thread has to end.
    bell: xproto::Window,
    barriers: Vec<Barrier>,
    root: xproto::Window,
    /// Where the pointer was before, and is again afterwards.
    before: (i16, i16),
}

pub(crate) fn capture(window: xproto::Window, moved: Moved) -> Result<Hold> {
    let (conn, index) = x11rb::connect(None)?;
    let root = conn.setup().roots[index].root;
    let screen = conn.get_geometry(root)?.reply()?;
    let screen = [f64::from(screen.width), f64::from(screen.height)];
    conn.xfixes_query_version(5, 0)?.reply()?;
    conn.xinput_xi_query_version(2, 2)?.reply()?;
    let bell = conn.generate_id()?;
    let none = Default::default();
    conn.create_window(
        0,
        bell,
        root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        0,
        &none,
    )?;

    let size = conn.get_geometry(window)?.reply()?;
    let (x, y) = ((size.width / 2) as i16, (size.height / 2) as i16);
    let middle = conn.translate_coordinates(window, root, x, y)?.reply()?;
    let (x, y) = (middle.dst_x, middle.dst_y);
    let pointer = conn.query_pointer(root)?.reply()?;
    conn.warp_pointer(NONE, root, 0, 0, 0, 0, x, y)?.check()?;
    let mut hold = Hold {
        conn: Arc::new(conn),
        bell,
        barriers: Vec::new(),
        root,
        before: (pointer.root_x, pointer.root_y),
    };
    let conn = &hold.conn;
    let near = |place: i16, by: i16| place.saturating_add(by).max(0) as u16;
    let (left, right) = (near(x, -ROOM), near(x, ROOM));
    let (top, bottom) = (near(y, -ROOM), near(y, ROOM));
    for (x1, y1, x2, y2) in [
        (left, top, left, bottom),
        (right, top, right, bottom),
        (left, top, right, top),
        (left, bottom, right, bottom),
    ] {
        let barrier = conn.generate_id()?;
        let both = BarrierDirections::default();
        conn.xfixes_create_pointer_barrier(barrier, root, x1, y1, x2, y2, both, &[])?
            .check()?;
        hold.barriers.push(barrier);
    }
    let wanted = xinput::EventMask {
        deviceid: xinput::Device::ALL_MASTER.into(),
        mask: vec![XIEventMask::RAW_MOTION],
    };
    conn.xinput_xi_select_events(root, &[wanted])?.check()?;
    let conn = conn.clone();
    std::thread::Builder::new()
        .name("mouse".into())
        .spawn(move || {
            if let Err(error) = read(&conn, screen, &moved) {
                log::warn!("The mouse cannot be read any more: {error:#}");
            }
        })?;
    Ok(hold)
}

fn read(conn: &RustConnection, screen: [f64; 2], moved: &Moved) -> Result<()> {
    let mut devices: HashMap<u16, Option<Places>> = HashMap::new();
    loop {
        let event = match conn.wait_for_event()? {
            Event::XinputRawMotion(event) => event,
            Event::ClientMessage(_) => return Ok(()),
            _ => continue,
        };
        let axis = |number: u32| {
            let mask = event.valuator_mask.first().copied().unwrap_or(0);
            let before = (mask & ((1 << number) - 1)).count_ones() as usize;
            let value = event.axisvalues_raw.get(before);
            value
                .filter(|_| mask & (1 << number) != 0)
                .map(|v| f64::from(v.integral) + f64::from(v.frac) / 4294967296.0)
        };
        let now = [axis(0), axis(1)];
        let source = event.sourceid;
        let device = match devices.entry(source) {
            Entry::Occupied(known) => known.into_mut(),
            // It may be gone already.
            Entry::Vacant(new) => match Places::of(conn, source, screen) {
                Ok(places) => new.insert(places),
                Err(_) => continue,
            },
        };
        let by = match device {
            None => now.map(Option::unwrap_or_default),
            Some(places) => places.step(now),
        };
        if by != [0.0; 2] && !moved.tell((by[0], by[1])) {
            return Ok(());
        }
    }
}

/// What is known of a tablet or a virtual computer, which tell places instead of distances.
#[derive(Clone, Copy)]
struct Places {
    /// How many pixels one unit is.
    scale: [f64; 2],
    last: [Option<f64>; 2],
}

impl Places {
    fn of(conn: &RustConnection, device: u16, screen: [f64; 2]) -> Result<Option<Self>> {
        let reply = conn.xinput_xi_query_device(device)?.reply()?;
        let mut scale = [None; 2];
        for class in reply.infos.iter().flat_map(|info| &info.classes) {
            if let DeviceClassData::Valuator(axis) = &class.data
                && axis.mode == ValuatorMode::ABSOLUTE
                && let Some(scale) = scale.get_mut(usize::from(axis.number))
            {
                let units = f64::from(axis.max.integral) - f64::from(axis.min.integral);
                *scale = Some(screen[usize::from(axis.number)] / units.max(1.0));
            }
        }
        Ok(match scale {
            [Some(x), Some(y)] => Some(Self {
                scale: [x, y],
                last: [None; 2],
            }),
            _ => None,
        })
    }

    fn step(&mut self, now: [Option<f64>; 2]) -> [f64; 2] {
        std::array::from_fn(|i| {
            let now = now[i].or(self.last[i]);
            let before = std::mem::replace(&mut self.last[i], now);
            let by = now.zip(before).map_or(0.0, |(now, before)| now - before);
            by * self.scale[i]
        })
    }
}

impl Hold {
    fn let_go(&self) -> Result<()> {
        for &barrier in &self.barriers {
            self.conn.xfixes_delete_pointer_barrier(barrier)?;
        }
        let (x, y) = self.before;
        self.conn.warp_pointer(NONE, self.root, 0, 0, 0, 0, x, y)?;
        let bell = ClientMessageEvent::new(32, self.bell, AtomEnum::CARDINAL, [0u32; 5]);
        self.conn
            .send_event(false, self.bell, EventMask::NO_EVENT, bell)?;
        self.conn.flush()?;
        Ok(())
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        // The barriers go with the connection if that fails.
        let _ = self.let_go();
    }
}
