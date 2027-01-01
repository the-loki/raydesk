use super::wayland::DisplayContext;
use anyhow::Result;
use gpui::Platform;
use raydesk_client::{
    transfer::Clipboard,
    viewer::{Cause, Transfer},
};
use std::{os::fd::AsFd, rc::Rc};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, delegate_noop, event_created_child,
    protocol::{
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::WlDataDeviceManager,
        wl_data_offer::{self, WlDataOffer},
        wl_seat::WlSeat,
    },
};

#[derive(Default)]
struct Offers {
    current: Option<WlDataOffer>,
    drag: Option<WlDataOffer>,
    types: Vec<(WlDataOffer, String)>,
}

// Install the data device before the compositor gives the window focus. The
// current offer contains formats only. Its contents are requested on user input.
pub(crate) struct Selection {
    offers: Offers,
    device: WlDataDevice,
    seat: WlSeat,
    queue: EventQueue<Offers>,
    conn: Connection,
    _platform: Rc<dyn Platform>,
}

impl Selection {
    pub(crate) fn new(ctx: &DisplayContext) -> Result<Self> {
        let queue = ctx.conn.new_event_queue::<Offers>();
        let q = queue.handle();
        let manager: WlDataDeviceManager = ctx.globals.bind(&q, 3..=3, ())?;
        let seat: WlSeat = ctx.globals.bind(&q, 5..=5, ())?;
        let device = manager.get_data_device(&seat, &q, ());
        ctx.conn.flush()?;
        Ok(Self {
            offers: Offers::default(),
            device,
            seat,
            queue,
            conn: ctx.conn.clone(),
            _platform: ctx.platform.clone(),
        })
    }

    pub(crate) fn dispatch(&mut self) {
        let _ = self.queue.dispatch_pending(&mut self.offers);
    }

    pub(crate) fn read(&mut self, cause: Cause) -> Option<Transfer> {
        self.queue.roundtrip(&mut self.offers).ok()?;
        let current = self.offers.current.as_ref()?;
        let has = |mime: &str| {
            let mut types = self.offers.types.iter();
            types.any(|(offer, t)| offer == current && t == mime)
        };
        if cause == Cause::Return && Clipboard::is_secret(has) {
            return None;
        }
        let (kind, mime) = Clipboard::format(has)?;
        let (read, write) = std::io::pipe().ok()?;
        current.receive(mime.to_owned(), write.as_fd());
        self.conn.flush().ok()?;
        Some(Transfer::Selection {
            cause,
            kind,
            fd: read.into(),
        })
    }
}

impl Drop for Selection {
    fn drop(&mut self) {
        for offer in [self.offers.current.take(), self.offers.drag.take()]
            .into_iter()
            .flatten()
        {
            offer.destroy();
        }
        self.device.release();
        self.seat.release();
        let _ = self.conn.flush();
    }
}

delegate_noop!(Offers: ignore WlSeat);
delegate_noop!(Offers: ignore WlDataDeviceManager);

impl Dispatch<WlDataDevice, ()> for Offers {
    fn event(
        this: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::Selection { id } => {
                if let Some(old) = std::mem::replace(&mut this.current, id) {
                    this.types.retain(|(offer, _)| offer != &old);
                    old.destroy();
                }
            }
            // Drag-and-drop is handled by GPUI on its own device.
            wl_data_device::Event::Enter { id, .. } => this.drag = id,
            wl_data_device::Event::Leave | wl_data_device::Event::Drop => {
                if let Some(old) = this.drag.take() {
                    this.types.retain(|(offer, _)| offer != &old);
                    old.destroy();
                }
            }
            _ => {}
        }
    }
    event_created_child!(Offers,WlDataDevice,[
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer,()),
    ]);
}

impl Dispatch<WlDataOffer, ()> for Offers {
    fn event(
        this: &mut Self,
        offer: &WlDataOffer,
        event: wl_data_offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = event
            && this.types.len() < 256
            && (Clipboard::format(|mime| mime == mime_type).is_some()
                || Clipboard::is_secret(|mime| mime == mime_type))
        {
            this.types.push((offer.clone(), mime_type));
        }
    }
}
