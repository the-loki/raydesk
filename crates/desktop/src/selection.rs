use anyhow::Result;
use gpui::{Platform, Window};
use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use raydesk_client::{transfer::Clipboard, viewer::Transfer};
use std::{os::fd::AsFd, rc::Rc};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle,
    backend::Backend,
    delegate_noop, event_created_child,
    globals::{GlobalList, GlobalListContents, registry_queue_init},
    protocol::{
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::WlDataDeviceManager,
        wl_data_offer::{self, WlDataOffer},
        wl_registry::{self, WlRegistry},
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
pub struct Selection {
    offers: Offers,
    device: WlDataDevice,
    seat: WlSeat,
    queue: EventQueue<Offers>,
    globals: GlobalList,
    conn: Connection,
    _platform: Rc<dyn Platform>,
}

impl Selection {
    pub fn new(w: &Window, platform: Rc<dyn Platform>) -> Result<Option<Self>> {
        let RawDisplayHandle::Wayland(handle) = w.display_handle()?.as_raw() else {
            return Ok(None);
        };
        // The fixed GPUI platform owns the display. Keep it alive until all
        // guest objects and the event queue have been destroyed on the UI thread.
        let backend = unsafe { Backend::from_foreign_display(handle.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        let (globals, queue) = registry_queue_init::<Offers>(&conn)?;
        let q = queue.handle();
        let manager: WlDataDeviceManager = globals.bind(&q, 3..=3, ())?;
        let seat: WlSeat = globals.bind(&q, 5..=5, ())?;
        let device = manager.get_data_device(&seat, &q, ());
        conn.flush()?;
        Ok(Some(Self {
            offers: Offers::default(),
            device,
            seat,
            queue,
            globals,
            conn,
            _platform: platform,
        }))
    }
    pub fn video(&self, w: &Window) -> Option<Box<dyn super::remote::Output>> {
        super::wayland::Output::new(w, &self.conn, &self.globals, self._platform.clone())
            .ok()
            .map(|output| Box::new(output) as _)
    }
    pub fn dispatch(&mut self) {
        let _ = self.queue.dispatch_pending(&mut self.offers);
    }
    pub fn read(&mut self, paste: Option<u64>) -> Option<Transfer> {
        self.queue.roundtrip(&mut self.offers).ok()?;
        let current = self.offers.current.as_ref()?;
        let (kind, mime) = Clipboard::format(|mime| {
            self.offers
                .types
                .iter()
                .any(|(offer, t)| offer == current && t == mime)
        })?;
        let (read, write) = std::io::pipe().ok()?;
        current.receive(mime.to_owned(), write.as_fd());
        self.conn.flush().ok()?;
        Some(Transfer::Selection {
            paste,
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
impl Dispatch<WlRegistry, GlobalListContents> for Offers {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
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
            && Clipboard::format(|mime| mime == mime_type).is_some()
        {
            this.types.push((offer.clone(), mime_type));
        }
    }
}
