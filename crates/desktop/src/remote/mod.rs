//! A control session in the main window: its connection, its inputs and its transfers.

mod core;
mod hud;
mod menu;
mod view;

use self::core::{KeyPress, PointerButton, SessionCore, StreamStats, Viewport};
use crate::{desk::Desk, theme::PICTURE_WIDTH};
use gpui::{prelude::*, *};
use raydesk_client::{
    api::default_inbox_dir,
    platform::Input,
    viewer::{self, Event, Transfer},
};
use raydesk_shared::Device;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

pub(crate) struct Remote {
    device: i64,
    _session: Task<()>,
    wake_timer: Option<Task<()>>,
    scheduled_wake: Option<Instant>,
    core: SessionCore,
    input: mpsc::Sender<Input>,
    files: mpsc::Sender<Transfer>,
    image: Option<Arc<RenderImage>>,
    pixels: Option<bytes::Bytes>,
}

impl Desk {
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
        let Some(user) = self.hub.client().or(self.guest.as_ref()).cloned() else {
            self.refusal = t!("home.no_number").into();
            return;
        };
        self.close_overlay();
        self.surface.ensure_attached(w);
        let mut view = viewer::connect(user, device.id, secret.clone(), default_inbox_dir());
        Remote::size_video(&view, w);
        let input = view.input.clone();
        let files = view.files.clone();
        self.hub.clear_status();
        self.refusal.clear();
        self.focus.focus(w, cx);
        let (number, name) = (device.id, device.name.clone());
        let task = cx.spawn_in(w, async move |this, cx| {
            while let Some(event) = view.events.recv().await {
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
                            }
                            Event::Frame => {
                                let Some(f) = view.take_frame() else { return };
                                if r.core.on_frame(f.width, f.height) {
                                    log::info!("First video surface {}x{}", f.width, f.height);
                                }
                                Remote::size_video(&view, w);
                                let placement = r
                                    .core
                                    .direct_surface_placement(Viewport::from_window(w), now);
                                let presented = s.surface.present_frame(placement, &f.bgra, &view);
                                r.pixels = Some(f.bgra);
                                if let Some(old) = r.image.take() {
                                    cx.drop_image(old, Some(w))
                                }
                                if presented {
                                    return;
                                }
                            }
                            Event::Stats {
                                decoder,
                                width,
                                height,
                                fps,
                                decode_ms,
                                bitrate_kbps,
                            } => {
                                let stats = StreamStats {
                                    decoder,
                                    fps,
                                    decode_ms,
                                    bitrate_kbps,
                                    rtt_ms: view.rtt_ms(),
                                };
                                r.core.on_stats(stats, (width, height));
                            }
                            Event::Closed(message) => {
                                s.disconnect(w, cx);
                                s.refusal = message;
                                return;
                            }
                            Event::ClipboardReady(id) => {
                                if r.core.on_clipboard_ready(id, w.is_window_active()) {
                                    let _ = r.synthesize_paste();
                                }
                                r.schedule_wake(now, cx);
                            }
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
                                    let _ = r.files.try_send(Transfer::List);
                                }
                                r.schedule_wake(now, cx);
                            }
                            Event::Items(items) => {
                                r.core.on_inbox_items(items);
                            }
                            Event::Error(e) => {
                                r.core.on_transfer_error(e, now);
                                r.schedule_wake(now, cx);
                            }
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
                if !view.events.is_empty() {
                    tokio::task::yield_now().await;
                }
            }
        });
        self.remote = Some(Remote {
            device: number,
            _session: task,
            wake_timer: None,
            scheduled_wake: None,
            core: SessionCore::new(name),
            input,
            files,
            image: None,
            pixels: None,
        });
    }

    pub fn push_clipboard(&mut self, paste: bool, cx: &mut Context<Self>) {
        let Some(r) = &mut self.remote else { return };
        let Some((id, resets)) = r.core.begin_clipboard_push(paste) else {
            return;
        };
        for ev in resets {
            r.send(ev);
        }
        let now = Instant::now();
        let op = self
            .clipboard
            .read_selection(id)
            .unwrap_or_else(|| id.map_or(Transfer::Push, Transfer::Paste));
        if paste {
            r.request_silent(op, now, cx);
        } else {
            r.core.dismiss_all();
            r.request(op, now, cx);
        }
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
            KeyPress::Paste => self.push_clipboard(true, cx),
            KeyPress::Handled => w.prevent_default(),
        }
        cx.notify();
    }

    pub fn disconnect(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut r) = self.remote.take() {
            self.surface.hide();
            r.reset();
            let last = r.last_picture();
            let outdated = last.and_then(|last| self.pictures.insert(r.device, last));
            for old in r.image.take().into_iter().chain(outdated) {
                cx.drop_image(old, Some(w))
            }
            if w.is_fullscreen() {
                w.toggle_fullscreen();
            }
            self.hub.clear_status();
            // The computer counts as busy until it has noticed that nobody is there.
            self.refresh = Some(self.refresh_profile(Duration::from_secs(1), w, cx));
            self.page_focus(cx).focus(w, cx);
            cx.notify();
        }
    }

    fn upload(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.remote else { return };
        r.core.dismiss_all();
        let files = r.files.clone();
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
    /// A small copy of the picture that was shown last, to recognize the computer by.
    fn last_picture(&self) -> Option<Arc<RenderImage>> {
        let (width, height) = self.core.dimensions();
        let pixels = &self.pixels.as_ref()?[..];
        let frame = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(width, height, pixels)?;
        let small_height = (PICTURE_WIDTH * height).div_ceil(width);
        let small = image::imageops::thumbnail(&frame, PICTURE_WIDTH, small_height);
        Some(Arc::new(RenderImage::new(vec![image::Frame::new(small)])))
    }

    fn send(&self, event: Input) {
        if self.core.is_ready()
            && (!matches!(event, Input::Move { .. }) || self.input.capacity() > 32)
        {
            let _ = self.input.try_send(event);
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
        let Ok(mut slots) = self.input.try_reserve_many(needed) else {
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

    fn synthesize_paste(&mut self) -> bool {
        // Reserve the whole shortcut so backpressure can never leave Ctrl pressed.
        let Ok(slots) = self.input.try_reserve_many(5) else {
            return false;
        };
        for (slot, event) in slots.zip(self.core.complete_synthetic_paste()) {
            slot.send(event);
        }
        true
    }

    pub fn key_up(&mut self, k: &Keystroke) {
        for ev in self.core.release_key(&k.key, k.modifiers.into()) {
            self.send(ev);
        }
    }

    fn size_video(view: &viewer::Viewer, w: &Window) {
        let (pw, ph) = SessionCore::video_viewport_pixels(Viewport::from_window(w));
        view.set_viewport(pw, ph);
    }

    fn request(&mut self, op: Transfer, now: Instant, cx: &mut Context<Desk>) {
        if !self.core.is_ready() {
            return;
        }
        if self.files.try_send(op).is_err() {
            self.core.show_toast(t!("transfer.queue_full"), true, now);
            self.schedule_wake(now, cx);
        }
    }

    fn request_silent(&mut self, op: Transfer, now: Instant, cx: &mut Context<Desk>) {
        if !self.core.is_ready() {
            return;
        }
        if self.files.try_send(op).is_err() {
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
