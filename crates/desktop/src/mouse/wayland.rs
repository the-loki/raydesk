//! Asks the compositor to lock the pointer. The window still gets its clicks.

use super::Moved;
use crate::surface::wayland::DisplayContext;
use anyhow::{Result, ensure};
use gpui::Platform;
use std::{
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    protocol::{
        wl_callback::WlCallback, wl_pointer::WlPointer, wl_seat::WlSeat, wl_surface::WlSurface,
    },
};
use wayland_protocols::wp::{
    pointer_constraints::zv1::client::{
        zwp_locked_pointer_v1::ZwpLockedPointerV1,
        zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1},
    },
    relative_pointer::zv1::client::{
        zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
        zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
    },
};

struct Mouse(Moved);

pub(crate) struct Hold {
    conn: Connection,
    queue: QueueHandle<Mouse>,
    seat: WlSeat,
    pointer: WlPointer,
    lock: ZwpLockedPointerV1,
    relative: ZwpRelativePointerV1,
    ended: Arc<AtomicBool>,
    _platform: Rc<dyn Platform>,
}

pub(crate) fn capture(ctx: &DisplayContext, window: &WlSurface, moved: Moved) -> Result<Hold> {
    let (conn, globals) = (&ctx.conn, &ctx.globals);
    let mut events = conn.new_event_queue::<Mouse>();
    let queue = events.handle();
    let constraints: ZwpPointerConstraintsV1 = globals.bind(&queue, 1..=1, ())?;
    let relatives: ZwpRelativePointerManagerV1 = globals.bind(&queue, 1..=1, ())?;
    let seat: WlSeat = globals.bind(&queue, 5..=5, ())?;
    let pointer = seat.get_pointer(&queue, ());
    let lock = constraints.lock_pointer(window, &pointer, None, Lifetime::Persistent, &queue, ());
    let relative = relatives.get_relative_pointer(&pointer, &queue, ());
    constraints.destroy();
    relatives.destroy();
    conn.flush()?;
    ensure!(conn.protocol_error().is_none(), "the lock was refused");

    let ended = Arc::new(AtomicBool::new(false));
    let over = ended.clone();
    let mut mouse = Mouse(moved);
    std::thread::Builder::new()
        .name("mouse".into())
        .spawn(move || {
            while !over.load(Ordering::Acquire) {
                if let Err(error) = events.blocking_dispatch(&mut mouse) {
                    log::warn!("The mouse cannot be read any more: {error:#}");
                    return;
                }
            }
        })?;
    Ok(Hold {
        conn: conn.clone(),
        queue,
        seat,
        pointer,
        lock,
        relative,
        ended,
        _platform: ctx.platform.clone(),
    })
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.lock.destroy();
        self.relative.destroy();
        self.pointer.release();
        self.seat.release();
        self.ended.store(true, Ordering::Release);
        // The answer wakes the thread for the last time.
        self.conn.display().sync(&self.queue, ());
        let _ = self.conn.flush();
    }
}

impl Dispatch<ZwpRelativePointerV1, ()> for Mouse {
    fn event(
        this: &mut Self,
        _: &ZwpRelativePointerV1,
        event: zwp_relative_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_relative_pointer_v1::Event::RelativeMotion {
            dx_unaccel,
            dy_unaccel,
            ..
        } = event
        {
            let _ = this.0.send((dx_unaccel, dy_unaccel));
        }
    }
}

delegate_noop!(Mouse: ZwpPointerConstraintsV1);
delegate_noop!(Mouse: ZwpRelativePointerManagerV1);
delegate_noop!(Mouse: ignore ZwpLockedPointerV1);
delegate_noop!(Mouse: ignore WlSeat);
delegate_noop!(Mouse: ignore WlPointer);
delegate_noop!(Mouse: ignore WlCallback);
