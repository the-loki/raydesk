//! A control session in the main window: its connection, its inputs and its transfers.

mod core;
mod hud;
mod menu;
mod picture;
mod view;

use self::{
    core::{KeyPress, PointerButton, SessionCore, StreamStats, Viewport},
    picture::{Choice, Picture},
};
use crate::{desk::Desk, frame::draw_own_frame, pictures::small_height, theme::PICTURE_WIDTH};
use gpui::{prelude::*, *};
use raydesk_client::{
    api::{User, default_inbox_dir},
    platform::Input,
    viewer::{self, Cause, Event, Transfer, Viewer},
};
use raydesk_shared::Device;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

/// The least time between two drawings of the rows beside a direct picture.
const ROWS_PAUSE: Duration = Duration::from_millis(50);

/// How long a desktop takes at most to end the full screen of a window.
const LEAVING: Duration = Duration::from_millis(250);

pub(crate) struct Remote {
    pub(crate) device: i64,
    _session: Task<()>,
    wake_timer: Option<Task<()>>,
    scheduled_wake: Option<Instant>,
    core: SessionCore,
    view: Viewer,
    /// The upper rows of the last picture, as far as the window shows them itself.
    image: Option<Arc<RenderImage>>,
    /// Whether the pointer is over the performance bar.
    over_bar: bool,
    /// The last picture, unless `image` has taken it over as a whole.
    pixels: Option<bytes::Bytes>,
    /// Runs after these rows were drawn, until they may be drawn again.
    rest: Option<Task<()>>,
    /// Whether the window became larger for the picture and has to shrink again.
    enlarged: bool,
}

/// Gives the first picture the room of the screen. Tells whether the window was maximized for it.
fn make_room(fullscreen: bool, w: &mut Window) -> bool {
    if w.is_fullscreen() || (!fullscreen && w.is_maximized()) {
        return false;
    }
    if fullscreen {
        w.toggle_fullscreen();
    } else {
        w.zoom_window();
    }
    !fullscreen
}

/// Gives back what `make_room` took.
fn shrink(w: &mut Window) {
    #[cfg(not(windows))]
    w.zoom_window();
    // There `zoom_window` only enlarges.
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::UI::WindowsAndMessaging::{SW_RESTORE, ShowWindowAsync};
        let handle = HasWindowHandle::window_handle(w).map(|handle| handle.as_raw());
        if let Ok(RawWindowHandle::Win32(window)) = handle {
            unsafe { ShowWindowAsync(window.hwnd.get() as _, SW_RESTORE) };
        }
    }
}

impl Desk {
    /// Who asks the server for other computers, once it has answered.
    pub(crate) fn caller(&self) -> Option<&User> {
        self.hub.client().or(self.guest.as_ref())
    }

    pub(crate) fn open_session(
        &mut self,
        device: Device,
        secret: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.remote.is_some() {
            return;
        }
        let Some(user) = self.caller().cloned() else {
            self.refusal = t!("home.no_number").into();
            return;
        };
        self.close_overlay();
        self.surface.ensure_attached(w);
        let (view, mut events) =
            viewer::connect(user, device.id, secret.clone(), default_inbox_dir());
        self.hub.clear_status();
        self.refusal.clear();
        self.focus.focus(w, cx);
        let (number, name) = (device.id, device.name.clone());
        let task = cx.spawn_in(w, async move |this, cx| {
            while let Some(event) = events.recv().await {
                if this
                    .update_in(cx, |s, w, cx| {
                        let Some(r) = &mut s.remote else { return };
                        let now = Instant::now();
                        match event {
                            Event::Accepted(name) => {
                                s.call_accepted(&device, name, secret.as_ref(), cx);
                            }
                            Event::Refused => {
                                s.disconnect(w, cx);
                                return s.password_refused(number, w, cx);
                            }
                            Event::Ready { relay } => {
                                r.core.on_ready(relay);
                                if w.is_window_active() {
                                    s.push_clipboard(Cause::Return, cx);
                                }
                            }
                            Event::Frame => {
                                let Some(f) = r.view.take_frame() else { return };
                                if r.core.on_frame(f.width, f.height) {
                                    log::info!("First video surface {}x{}", f.width, f.height);
                                    draw_own_frame(false, w);
                                    r.enlarged = make_room(s.settings.fullscreen, w);
                                }
                                let placement = r
                                    .core
                                    .direct_surface_placement(Viewport::from_window(w), now);
                                let presented =
                                    s.surface.present_frame(placement, &f.bgra, &r.view);
                                r.pixels = Some(f.bgra);
                                if presented && (r.rest.is_some() || r.rows_are_current()) {
                                    return;
                                }
                            }
                            Event::Stats {
                                decoder,
                                width,
                                height,
                                fps,
                                receive_ms,
                                decode_ms,
                                bitrate_kbps,
                            } => {
                                let stats = StreamStats {
                                    decoder,
                                    fps,
                                    receive_ms,
                                    decode_ms,
                                    bitrate_kbps,
                                    rtt_ms: r.view.rtt_ms(),
                                };
                                r.core.on_stats(stats, (width, height));
                            }
                            Event::Report(report) => {
                                if let Some(wanted) = r.core.picture.on_report(report) {
                                    r.view.ask(wanted);
                                }
                            }
                            Event::Closed(message) => {
                                s.disconnect(w, cx);
                                s.refusal = message;
                                return;
                            }
                            Event::ClipboardReady(id) => {
                                let active = w.is_window_active();
                                let keys = r.core.on_clipboard_ready(id, active, now);
                                r.transmit(keys);
                                r.schedule_wake(now, cx);
                            }
                            Event::RemoteCopied => {
                                r.core.on_remote_copied(w.is_window_active());
                            }
                            Event::RemoteEmptied => r.core.on_remote_emptied(),
                            Event::Progress {
                                name,
                                transferred,
                                total,
                                upload,
                            } => {
                                r.core
                                    .on_transfer_progress(name, transferred, total, upload);
                            }
                            Event::Complete(msg) => {
                                if r.core.on_transfer_complete(msg, now) {
                                    let _ = r.view.files.try_send(Transfer::List);
                                }
                                r.schedule_wake(now, cx);
                            }
                            Event::Items(items) => {
                                r.core.on_inbox_items(items);
                            }
                            Event::Error(e) => {
                                let keys = r.core.on_transfer_error(e, now);
                                r.transmit(keys);
                                r.schedule_wake(now, cx);
                            }
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
                if !events.is_empty() {
                    tokio::task::yield_now().await;
                }
            }
        });
        let mut core = SessionCore::new(name);
        core.picture = Picture::new(self.settings.picture);
        self.remote = Some(Remote {
            device: number,
            _session: task,
            wake_timer: None,
            scheduled_wake: None,
            core,
            view,
            image: None,
            over_bar: false,
            pixels: None,
            rest: None,
            enlarged: false,
        });
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &mut self.remote else { return };
        let now = Instant::now();
        let Some((id, resets)) = r.core.begin_paste(now) else {
            return;
        };
        r.transmit(resets);
        r.schedule_wake(now, cx);
        self.push_clipboard(Cause::Paste(id), cx);
    }

    pub(crate) fn push_clipboard(&mut self, cause: Cause, cx: &mut Context<Self>) {
        let Some(r) = self.remote.as_mut().filter(|r| r.core.is_ready()) else {
            return;
        };
        // Whoever comes back often during a long transfer still gets to ask for other things.
        if cause == Cause::Return && r.view.files.capacity() < 16 {
            return;
        }
        let op = self
            .clipboard
            .read_selection(cause)
            .unwrap_or(Transfer::Push(cause));
        r.request(op, Instant::now(), cx);
    }

    pub fn session_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(remote) = &mut self.remote else {
            return;
        };
        let k = &e.keystroke;
        match remote.core.press_key(&k.key, k.modifiers.into(), e.is_held) {
            KeyPress::Remote(events) => {
                for ev in events {
                    remote.send(ev);
                }
                return;
            }
            KeyPress::Disconnect => self.disconnect(w, cx),
            KeyPress::Paste => self.paste(cx),
            KeyPress::Handled => w.prevent_default(),
        }
        cx.notify();
    }

    /// Ends the session, if there is one, and keeps its last picture. The window stays as it is,
    /// because X11 cannot change one that is about to close. Tells whether it was enlarged.
    pub(crate) fn end_session(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let mut r = self.remote.take()?;
        self.surface.hide();
        r.reset();
        let last = r.last_picture();
        let outdated = last.and_then(|last| self.pictures.keep(r.device, last));
        for old in r.image.take().into_iter().chain(outdated) {
            cx.drop_image(old, Some(w))
        }
        self.hub.clear_status();
        Some(r.enlarged)
    }

    /// Ends the session and shows the first page again, as large as it was.
    pub fn disconnect(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(enlarged) = self.end_session(w, cx) {
            let fullscreen = w.is_fullscreen();
            if fullscreen {
                w.toggle_fullscreen();
            }
            if enlarged && !fullscreen && w.is_maximized() {
                shrink(w);
            } else if enlarged && fullscreen {
                // Some desktops tell only afterwards that the window is maximized again.
                cx.spawn_in(w, async move |this, cx| {
                    cx.background_executor().timer(LEAVING).await;
                    let _ = this.update_in(cx, |s, w, _| {
                        if s.remote.is_none() && w.is_maximized() {
                            shrink(w);
                        }
                    });
                })
                .detach();
            }
            // In the opposite order of the beginning, so that the frame adds nothing to the size.
            draw_own_frame(true, w);
            // The computer counts as busy until it has noticed that nobody is there.
            self.refresh = Some(self.refresh_profile(Duration::from_secs(1), w, cx));
            self.page_focus(cx).focus(w, cx);
            cx.notify();
        }
    }

    fn choose_picture(&mut self, choice: Choice) {
        let Some(r) = &mut self.remote else { return };
        if let Some(wanted) = r.core.picture.choose(choice) {
            r.view.ask(wanted);
        }
        self.settings.picture = r.core.picture.kept();
        if let Err(e) = self.save_settings() {
            self.hub.set_status(format!("{e:#}"));
        }
    }

    fn upload(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.remote else { return };
        r.core.dismiss_all();
        let files = r.view.files.clone();
        let request = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(t!("transfer.pick_files").into()),
        });
        cx.spawn(async move |this, cx| match request.await {
            Ok(Ok(Some(paths))) => {
                queue_uploads(files, paths.into_iter().map(Transfer::Upload).collect()).await
            }
            Ok(Ok(None)) => {}
            _ => {
                let _ = this.update(cx, |s, cx| {
                    if let Some(r) = &mut s.remote {
                        let now = Instant::now();
                        r.core
                            .show_toast(t!("error.transfer.file_picker"), true, now);
                        r.schedule_wake(now, cx);
                        cx.notify()
                    }
                });
            }
        })
        .detach();
    }
}

impl Remote {
    /// Whether nothing of the other computer can be seen yet.
    pub(crate) fn is_waiting(&self) -> bool {
        !self.core.has_picture()
    }

    /// A small copy of the picture that was shown last, to recognize the computer by.
    fn last_picture(&self) -> Option<image::RgbaImage> {
        let (width, height) = self.core.dimensions();
        let pixels = match &self.pixels {
            Some(pixels) => &pixels[..],
            None => self.image.as_ref()?.as_bytes(0)?,
        };
        let frame = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(width, height, pixels)?;
        Some(image::imageops::thumbnail(
            &frame,
            PICTURE_WIDTH,
            small_height(width, height),
        ))
    }

    fn last_pixels(&self) -> Option<bytes::Bytes> {
        self.pixels.clone().or_else(|| {
            let taken = self.image.as_ref()?.as_bytes(0)?;
            Some(bytes::Bytes::copy_from_slice(taken))
        })
    }

    /// Drawing the window holds up a direct picture, for long where there is no graphics card. So
    /// it takes a small part of the time only.
    fn rest_from_drawing(cx: &Context<Desk>) -> Task<()> {
        let began = Instant::now();
        cx.spawn(async move |desk, cx| {
            let drawing = began.elapsed();
            let pause = (drawing * 4).max(ROWS_PAUSE);
            cx.background_executor().timer(pause).await;
            let _ = desk.update(cx, |desk, cx| {
                if let Some(r) = &mut desk.remote {
                    r.rest = None;
                    if !r.rows_are_current() {
                        cx.notify();
                    }
                }
            });
        })
    }

    /// Whether the rows that the window shows itself are those of the last picture.
    fn rows_are_current(&self) -> bool {
        let rows = self.image.as_ref().and_then(|rows| rows.as_bytes(0));
        rows.zip(self.pixels.as_ref())
            .is_none_or(|(rows, pixels)| pixels.starts_with(rows))
    }

    /// Has the window show that many rows of the last picture itself.
    fn show_rows(&mut self, rows: u32, w: &mut Window, cx: &mut Context<Desk>) {
        let shown = self.image.as_ref().map_or(0, |i| i.size(0).height.0 as u32);
        if shown == rows && self.rows_are_current() {
            return;
        }
        let (width, height) = self.core.dimensions();
        let Some(pixels) = self.last_pixels() else {
            return;
        };
        if let Some(old) = self.image.take() {
            cx.drop_image(old, Some(w));
        }
        self.pixels = None;
        // A whole picture changes its owner. Nothing is copied unless something else holds it.
        let part = if rows == height {
            pixels.into()
        } else {
            let part = pixels[..(width * rows * 4) as usize].to_vec();
            self.pixels = Some(pixels);
            self.rest = Some(Self::rest_from_drawing(cx));
            part
        };
        if rows > 0
            && let Some(part) = image::RgbaImage::from_raw(width, rows, part)
        {
            self.image = Some(Arc::new(RenderImage::new(vec![image::Frame::new(part)])));
        }
    }

    fn send(&mut self, event: Input) {
        if self.core.is_ready()
            && (!matches!(event, Input::Move { .. }) || self.view.input.capacity() > 32)
        {
            let events = self.core.in_order(event);
            self.transmit(events);
        }
    }

    /// Sends all or nothing, so a full queue can never leave a key pressed.
    fn transmit(&self, events: Vec<Input>) {
        if let Ok(slots) = self.view.input.try_reserve_many(events.len()) {
            for (slot, event) in slots.zip(events) {
                slot.send(event);
            }
        }
    }

    pub(crate) fn schedule_wake(&mut self, now: Instant, cx: &mut Context<Desk>) {
        let Some(deadline) = self.core.next_wake_at(now) else {
            self.scheduled_wake = None;
            self.wake_timer = None;
            return;
        };
        if self.scheduled_wake == Some(deadline) {
            return;
        }
        self.scheduled_wake = Some(deadline);
        let delay = deadline.saturating_duration_since(now);
        self.wake_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |s, cx| {
                if let Some(r) = &mut s.remote {
                    let now = Instant::now();
                    if r.core.tick(now) {
                        cx.notify();
                    }
                    let keys = r.core.overdue_keys(now);
                    r.transmit(keys);
                    r.scheduled_wake = None;
                    r.schedule_wake(now, cx);
                }
            });
        }));
    }

    pub fn reset(&mut self) {
        if let Some(ev) = self.core.reset_inputs() {
            self.send(ev);
        }
    }

    pub fn modifiers(&mut self, next: Modifiers) {
        for ev in self.core.sync_modifiers(next.into()) {
            self.send(ev);
        }
    }

    fn send_combo(&mut self, codes: &[&str], label_name: &str, cx: &mut Context<Desk>) {
        if !self.core.is_ready() {
            return;
        }
        let now = Instant::now();
        let needed = 1 + codes.len() * 2;
        let Ok(mut slots) = self.view.input.try_reserve_many(needed) else {
            self.core.show_toast(t!("transfer.queue_busy"), true, now);
            self.schedule_wake(now, cx);
            return;
        };
        if let Some(slot) = slots.next() {
            slot.send(Input::Reset);
        }
        for &code in codes {
            if let Some(slot) = slots.next() {
                slot.send(Input::Key {
                    code: code.to_owned(),
                    down: true,
                });
            }
        }
        for &code in codes.iter().rev() {
            if let Some(slot) = slots.next() {
                slot.send(Input::Key {
                    code: code.to_owned(),
                    down: false,
                });
            }
        }
        drop(slots);
        self.core.complete_combo(label_name, now);
        self.schedule_wake(now, cx);
    }

    pub fn key_up(&mut self, k: &Keystroke) {
        for ev in self.core.release_key(&k.key, k.modifiers.into()) {
            self.send(ev);
        }
    }

    fn request(&mut self, op: Transfer, now: Instant, cx: &mut Context<Desk>) {
        if !self.core.is_ready() {
            return;
        }
        if self.view.files.try_send(op).is_err() {
            self.core.show_toast(t!("transfer.queue_full"), true, now);
            self.schedule_wake(now, cx);
        }
    }

    fn handle_pointer_button(
        &mut self,
        pos: Point<Pixels>,
        button: MouseButton,
        down: bool,
        w: &Window,
        cx: &mut Context<Desk>,
    ) {
        if self.core.is_fab_pressed() {
            return;
        }
        if down && self.core.dismiss_all() {
            cx.notify();
        }
        let Some(btn) = PointerButton::from_gpui(button) else {
            return;
        };
        if let Some(ev) = self.core.pointer_button(
            (f32::from(pos.x), f32::from(pos.y)),
            btn,
            down,
            Viewport::from_window(w),
        ) {
            self.send(ev);
        }
    }
}

/// Queues every file, waiting for room when there are more files than the queue holds.
async fn queue_uploads(files: mpsc::Sender<Transfer>, uploads: Vec<Transfer>) {
    for upload in uploads {
        if files.send(upload).await.is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{SessionCore, queue_uploads};
    use raydesk_client::viewer::Transfer;
    use std::{path::PathBuf, time::Instant};

    #[tokio::test]
    async fn every_dropped_file_is_queued_when_the_queue_is_shorter_than_the_drop() {
        let (files, mut queue) = tokio::sync::mpsc::channel(32);
        let paths: Vec<PathBuf> = (0..40).map(|n| format!("/tmp/{n}.dat").into()).collect();
        let now = Instant::now();
        let mut core = SessionCore::new("Studio Linux");
        assert!(core.on_file_drop(&paths, now).is_empty());
        assert_eq!(
            core.active_toast(now),
            Some(("Not connected yet, the files were not sent", true))
        );

        core.on_ready(false);
        tokio::spawn(queue_uploads(files, core.on_file_drop(&paths, now)));
        let mut queued = Vec::new();
        while let Some(op) = queue.recv().await {
            let Transfer::Upload(path) = op else {
                panic!("expected an upload");
            };
            queued.push(path);
        }
        assert_eq!(queued, paths);
    }
}
