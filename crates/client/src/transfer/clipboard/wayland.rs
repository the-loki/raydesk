//! Hears of changes of the clipboard on desktops that let every program look at it.
use super::*;
use std::{os::fd::AsRawFd, thread, time::Duration};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat::WlSeat},
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self as device, ZwlrDataControlDeviceV1 as Device},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1 as Manager,
    zwlr_data_control_offer_v1::ZwlrDataControlOfferV1 as Offer,
};

/// How often to look whether anyone still listens.
const PATIENCE: Duration = Duration::from_secs(3);

struct Changes(watch::Sender<()>);

pub(super) fn watch() -> Result<watch::Receiver<()>> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Changes>(&conn)?;
    let q = queue.handle();
    let manager: Manager = globals.bind(&q, 1..=2, ())?;
    let seat: WlSeat = globals.bind(&q, 1..=1, ())?;
    manager.get_data_device(&seat, &q, ());
    let mut changes = Changes(watch::Sender::default());
    // The first answer tells what the clipboard has already.
    queue.roundtrip(&mut changes)?;
    let watched = changes.0.subscribe();
    thread::Builder::new()
        .name("clipboard watch".into())
        .spawn(move || -> Result<()> {
            while !changes.0.is_closed() {
                queue.flush()?;
                if let Some(read) = queue.prepare_read() {
                    let mut socket = libc::pollfd {
                        fd: read.connection_fd().as_raw_fd(),
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    // The read guard keeps this single descriptor open for poll.
                    if unsafe { libc::poll(&mut socket, 1, PATIENCE.as_millis() as i32) } > 0 {
                        read.read()?;
                    }
                }
                queue.dispatch_pending(&mut changes)?;
            }
            Ok(())
        })?;
    Ok(watched)
}

delegate_noop!(Changes: ignore WlSeat);
delegate_noop!(Changes: ignore Offer);
delegate_noop!(Changes: Manager);

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Changes {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<Device, ()> for Changes {
    fn event(
        this: &mut Self,
        _: &Device,
        event: device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // The contents are read elsewhere, so their offers are of no use here.
        match event {
            device::Event::Selection { id } => {
                if let Some(offer) = id {
                    offer.destroy();
                }
                this.0.send_replace(());
            }
            device::Event::PrimarySelection { id: Some(offer) } => offer.destroy(),
            _ => {}
        }
    }

    event_created_child!(Changes, Device, [
        device::EVT_DATA_OFFER_OPCODE => (Offer, ()),
    ]);
}
