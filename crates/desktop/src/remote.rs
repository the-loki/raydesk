use super::*;
use raydesk_client::{
    host::HostOptions,
    platform::Input,
    viewer::{self, Event, FileInfo, Transfer},
};
use raydesk_shared::Device;
use std::{sync::Arc, time::Instant};
use tokio::sync::mpsc;

#[cfg(target_os = "linux")]
use {bytes::Bytes, raydesk_client::codec::DisplayBuffer};

pub(crate) const BAR_HEIGHT: f32 = 26.0;

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct Rectangle {
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
    pub source: (u32, u32),
}

#[cfg(target_os = "linux")]
pub(crate) trait Output {
    fn compositor_scales(&self) -> bool {
        false
    }
    fn frame(&mut self, bounds: Option<Rectangle>, image: &Bytes) -> bool;
    fn targets(&self) -> Option<[DisplayBuffer; 2]>;
    fn render(&mut self, bounds: Option<Rectangle>, image: Option<&Bytes>) -> bool;
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Popover {
    Telemetry,
    Keys,
}

#[derive(Clone)]
pub(crate) struct TransferProgress {
    pub name: String,
    pub transferred: u64,
    pub total: u64,
    pub upload: bool,
}

pub(crate) struct Remote {
    _session: Task<()>,
    name: String,
    input: mpsc::Sender<Input>,
    files: mpsc::Sender<Transfer>,
    image: Option<Arc<RenderImage>>,
    pixels: Option<bytes::Bytes>,
    dimensions: (u32, u32),
    modifiers: Modifiers,
    seq: u32,
    scroll: Point<f32>,
    paste_id: u64,
    remote_copy: bool,
    held: u8,
    ready: bool,
    relay: bool,
    fps: u32,
    decoder: &'static str,
    decode_ms: f32,
    bitrate_kbps: u32,
    progress: Option<TransferProgress>,
    status: Option<(String, Instant)>,
    pub(crate) panel: bool,
    pub(crate) popover: Option<Popover>,
    pub(crate) drag_active: bool,
    overlay: bool,
    items: Vec<FileInfo>,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) fn allows_direct_surface(
    dimensions: (u32, u32),
    overlay: bool,
    panel: bool,
    has_popover: bool,
    drag_active: bool,
    fullscreen: bool,
    has_message: bool,
) -> bool {
    if dimensions.0 == 0 {
        return false;
    }
    let has_canvas_overlay =
        overlay || panel || has_popover || drag_active || (fullscreen && has_message);
    !has_canvas_overlay
}

impl Desk {
    pub fn connect(&mut self, device: Device, w: &mut Window, cx: &mut Context<Self>) {
        let Some((user, _)) = &self.account else {
            return;
        };
        if self.remote.is_some() {
            return;
        }
        self.dialog = None;
        self.palette = None;
        self.org_menu = false;
        #[cfg(target_os = "linux")]
        if self.video.is_none() {
            self.video = self
                .selection
                .as_ref()
                .and_then(|s| s.video(w))
                .or_else(|| x11::Output::new(w).map(|o| Box::new(o) as _));
        }
        let mut view = viewer::connect(user.clone(), device.id, HostOptions::default().inbox);
        Remote::size_video(&view, w);
        let input = view.input.clone();
        let files = view.files.clone();
        self.status.clear();
        self.focus.focus(w, cx);
        let task = cx.spawn_in(w, async move |this, cx| {
            let mut start = Instant::now();
            let mut frames = 0;
            while let Some(event) = view.events.recv().await {
                if this
                    .update_in(cx, |s, w, cx| {
                        let Some(r) = &mut s.remote else { return };
                        match event {
                            Event::Ready { relay } => {
                                r.ready = true;
                                r.relay = relay;
                                r.status = None;
                            }
                            Event::Frame => {
                                let Some(f) = view.take_frame() else { return };
                                if r.dimensions.0 == 0 {
                                    log::info!("First video surface {}x{}", f.width, f.height);
                                }
                                r.dimensions = (f.width, f.height);
                                Remote::size_video(&view, w);
                                #[cfg(target_os = "linux")]
                                let presented = {
                                    s.video.as_mut().is_some_and(|o| {
                                        let bounds = r.native_rect(w, o.compositor_scales());
                                        let shown = o.frame(bounds, &f.bgra);
                                        view.set_targets(o.targets());
                                        shown
                                    })
                                };
                                r.pixels = Some(f.bgra);
                                if let Some(old) = r.image.take() {
                                    cx.drop_image(old, Some(w))
                                }
                                frames += 1;
                                #[cfg(target_os = "linux")]
                                if presented && start.elapsed() < Duration::from_secs(1) {
                                    return;
                                }
                                if start.elapsed() >= Duration::from_secs(1) {
                                    r.fps = (frames as f64 / start.elapsed().as_secs_f64()).round()
                                        as u32;
                                    start = Instant::now();
                                    frames = 0;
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
                                r.decoder = decoder;
                                if width > 0 && height > 0 && r.dimensions.0 == 0 {
                                    r.dimensions = (width, height);
                                }
                                r.fps = fps;
                                r.decode_ms = decode_ms;
                                r.bitrate_kbps = bitrate_kbps;
                            }
                            Event::Closed(message) => {
                                s.disconnect(w, cx);
                                s.status = message
                            }
                            Event::ClipboardReady(id) => {
                                let message =
                                    if r.paste_id == id && w.is_window_active() && r.paste() {
                                        "已发送剪贴板".into()
                                    } else {
                                        "已更新远端剪贴板".into()
                                    };
                                r.notice(message);
                            }
                            Event::Progress {
                                name,
                                transferred,
                                total,
                                upload,
                            } => {
                                let pct = u128::from(transferred) * 100 / u128::from(total.max(1));
                                let verb = if upload { "上传" } else { "下载" };
                                r.progress = Some(TransferProgress {
                                    name,
                                    transferred,
                                    total,
                                    upload,
                                });
                                r.notice(format!("{verb} {pct}%"));
                            }
                            Event::Complete(msg) => {
                                r.progress = None;
                                r.notice(msg);
                                if r.panel {
                                    let _ = r.files.try_send(Transfer::List);
                                }
                            }
                            Event::Items(items) => {
                                r.items = items;
                                if r.message() == Some("处理中…") {
                                    r.status = None
                                }
                            }
                            Event::Error(e) => {
                                r.progress = None;
                                r.notice(e);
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
            _session: task,
            name: device.name,
            input,
            files,
            image: None,
            pixels: None,
            dimensions: (0, 0),
            modifiers: Modifiers::default(),
            seq: 0,
            scroll: point(0., 0.),
            paste_id: 0,
            remote_copy: false,
            held: 0,
            ready: false,
            relay: false,
            fps: 0,
            decoder: "",
            decode_ms: 0.,
            bitrate_kbps: 0,
            progress: None,
            status: None,
            panel: false,
            popover: None,
            drag_active: false,
            overlay: false,
            items: vec![],
        });
    }

    pub fn push_clipboard(&mut self, paste: bool) {
        let Some(r) = &mut self.remote else { return };
        if !r.ready {
            return;
        }
        let id = paste.then(|| {
            r.reset();
            r.paste_id
        });
        #[cfg(target_os = "linux")]
        if let Some(op) = self.selection.as_mut().and_then(|s| s.read(id)) {
            r.request(op);
            return;
        }
        r.request(id.map_or(Transfer::Push, Transfer::Paste));
    }

    pub fn disconnect(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut r) = self.remote.take() {
            #[cfg(target_os = "linux")]
            if let Some(o) = &mut self.video {
                o.render(None, None);
            }
            r.reset();
            if let Some(old) = r.image.take() {
                cx.drop_image(old, Some(w))
            }
            self.status.clear();
            self.focus.focus(w, cx);
            cx.notify();
        }
    }

    fn upload(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &self.remote else { return };
        let files = r.files.clone();
        let request = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("发送到远端收件箱".into()),
        });
        cx.spawn(async move |this, cx| match request.await {
            Ok(Ok(Some(paths))) => {
                for path in paths {
                    if files.send(Transfer::Upload(path)).await.is_err() {
                        break;
                    }
                }
            }
            Ok(Ok(None)) => {}
            _ => {
                let _ = this.update(cx, |s, cx| {
                    if let Some(r) = &mut s.remote {
                        r.notice("无法打开文件选择器".into());
                        cx.notify()
                    }
                });
            }
        })
        .detach();
    }
}

impl Remote {
    fn send(&self, event: Input) {
        if self.ready && (!matches!(event, Input::Move { .. }) || self.input.capacity() > 32) {
            let _ = self.input.try_send(event);
        }
    }

    pub fn reset(&mut self) {
        self.scroll = point(0., 0.);
        self.paste_id = self.paste_id.wrapping_add(1);
        self.remote_copy = false;
        self.held = 0;
        self.modifiers = Modifiers::default();
        self.send(Input::Reset);
    }

    pub fn modifiers(&mut self, next: Modifiers) {
        let old = self.modifiers;
        for (key, a, b) in [
            ("ControlLeft", old.control, next.control),
            ("ShiftLeft", old.shift, next.shift),
            ("AltLeft", old.alt, next.alt),
            ("MetaLeft", old.platform, next.platform),
        ] {
            if a != b {
                self.send(Input::Key {
                    code: key.to_owned(),
                    down: b,
                })
            }
        }
        self.modifiers = next;
    }

    fn send_combo(&mut self, codes: &[&str], label_name: &str) {
        if !self.ready {
            return;
        }
        let needed = 1 + codes.len() * 2;
        let Ok(mut slots) = self.input.try_reserve_many(needed) else {
            self.notice("队列繁忙".into());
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
        self.modifiers = Modifiers::default();
        self.popover = None;
        self.notice(format!("已发送 {label_name}"));
    }

    fn paste(&mut self) -> bool {
        // Reserve the whole shortcut so backpressure can never leave Ctrl pressed.
        let Ok(slots) = self.input.try_reserve_many(5) else {
            return false;
        };
        let key = |code: &str, down| Input::Key {
            code: code.to_owned(),
            down,
        };
        for (slot, event) in slots.zip([
            Input::Reset,
            key("ControlLeft", true),
            key("KeyV", true),
            key("KeyV", false),
            key("ControlLeft", false),
        ]) {
            slot.send(event);
        }
        self.modifiers = Modifiers::default();
        true
    }

    pub fn local_paste(&self, k: &Keystroke) -> bool {
        !self.remote_copy
            && k.modifiers.control
            && !k.modifiers.shift
            && !k.modifiers.alt
            && k.key == "v"
    }

    pub fn key(&mut self, k: &Keystroke, down: bool) {
        if self.local_paste(k) {
            return;
        }
        if down {
            self.paste_id = self.paste_id.wrapping_add(1);
            if k.modifiers.control
                && !k.modifiers.shift
                && !k.modifiers.alt
                && matches!(k.key.as_str(), "c" | "x")
            {
                self.remote_copy = true;
            }
        }
        self.modifiers(k.modifiers);
        if let Some(code) = key_code(&k.key) {
            self.send(Input::Key { code, down })
        }
    }

    fn size_video(view: &viewer::Viewer, w: &Window) {
        let (width, height, _) = Self::viewport(w);
        let pixels = |v: f32| (v * w.scale_factor()).round() as u32;
        view.set_viewport(pixels(width), pixels(height));
    }

    fn viewport(w: &Window) -> (f32, f32, f32) {
        let window = w.viewport_size();
        let width = f32::from(window.width).max(1.);
        let top = if w.is_fullscreen() { 0. } else { BAR_HEIGHT };
        let h = (f32::from(window.height) - top).max(1.);
        (width, h, top)
    }

    fn area(&self, w: &Window) -> Bounds<Pixels> {
        let (width, h, top) = Self::viewport(w);
        let (x, y) = self.dimensions;
        let ratio = (width / x.max(1) as f32).min(h / y.max(1) as f32);
        let (a, b) = (x as f32 * ratio, y as f32 * ratio);
        Bounds::new(
            point(px((width - a) * 0.5), px(top + (h - b) * 0.5)),
            size(px(a), px(b)),
        )
    }

    fn coords(&mut self, p: Point<Pixels>, w: &Window) -> Option<(u16, u16, u32)> {
        if self.dimensions.0 == 0 {
            return None;
        }
        let area = self.area(w);
        let coord = |v: Pixels, max: Pixels| {
            ((f32::from(v) / f32::from(max)).clamp(0., 1.) * 65535.).round() as u16
        };
        let x = coord(p.x - area.left(), area.size.width);
        let y = coord(p.y - area.top(), area.size.height);
        self.seq = self.seq.wrapping_add(1);
        Some((x, y, self.seq))
    }

    fn point(&mut self, p: Point<Pixels>, button: Option<(MouseButton, bool)>, w: &Window) {
        let Some((x, y, seq)) = self.coords(p, w) else {
            return;
        };
        if let Some((button, down)) = button {
            let button = match button {
                MouseButton::Left => 0,
                MouseButton::Middle => 1,
                MouseButton::Right => 2,
                _ => return,
            };
            let bit = 1 << button;
            if down {
                self.paste_id = self.paste_id.wrapping_add(1);
                self.held |= bit;
            } else if self.held & bit == 0 {
                return;
            } else {
                self.held &= !bit
            }
            self.send(Input::Button {
                x,
                y,
                button,
                down,
                seq,
            });
        } else {
            self.send(Input::Move { x, y, seq })
        }
    }

    fn notice(&mut self, text: String) {
        self.status = Some((text, Instant::now()));
    }

    fn message(&self) -> Option<&str> {
        let (text, since) = self.status.as_ref()?;
        (since.elapsed() < Duration::from_secs(4)).then_some(text)
    }

    fn request(&mut self, op: Transfer) {
        if !self.ready {
            return;
        }
        self.notice(if self.files.try_send(op).is_ok() {
            "处理中…".into()
        } else {
            "传输队列已满".into()
        });
    }

    fn floating_drawer(&self, full: bool, pal: &Palette, cx: &Context<Desk>) -> Stateful<Div> {
        let inbox_dir = HostOptions::default().inbox;
        let reveal_dir = inbox_dir.clone();
        let top_px = if full { 38.0 } else { 32.0 };
        let hover_close = pal.bg_surface_2_hover;
        let mut list = col().id("inbox").flex_1().gap(px(5.)).overflow_y_scroll();
        for (i, file) in self.items.iter().enumerate() {
            let name = file.name.clone();
            let short = format_bytes(file.size);
            list = list.child(
                row()
                    .h(px(30.))
                    .px(px(7.))
                    .rounded(px(6.))
                    .bg(rgb(pal.bg_surface_2))
                    .border_1()
                    .border_color(rgb(pal.border_subtle))
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        row()
                            .min_w_0()
                            .flex_1()
                            .gap(px(5.))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(pal.text_primary))
                                    .truncate()
                                    .child(name.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.))
                                    .text_color(rgb(pal.text_muted))
                                    .child(short),
                            ),
                    )
                    .child(
                        studio_button(
                            ("download", i),
                            "下载",
                            None,
                            BtnKind::Secondary,
                            cx,
                            move |s, _, _| {
                                if let Some(r) = &mut s.remote {
                                    r.request(Transfer::Download(name.clone()))
                                }
                            },
                        )
                        .w(px(42.))
                        .h(px(20.))
                        .px(px(5.))
                        .rounded(px(4.))
                        .text_size(px(10.5)),
                    ),
            );
        }

        col()
            .id("file-drawer")
            .occlude()
            .absolute()
            .top(px(top_px))
            .right(px(8.))
            .bottom(px(8.))
            .w(px(268.))
            .p(px(10.))
            .gap(px(8.))
            .rounded(px(9.))
            .bg(rgb(pal.bg_hud_solid))
            .border_1()
            .border_color(rgb(pal.border_strong))
            .shadow(hud_shadow_for(pal.mode))
            .child(
                row()
                    .h(px(20.))
                    .justify_between()
                    .child(
                        row()
                            .gap(px(6.))
                            .child(icon("icon/folder.svg", 13., pal.accent_primary))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(pal.text_primary))
                                    .child("文件与收件箱"),
                            ),
                    )
                    .child(
                        row()
                            .gap(px(4.))
                            .child(
                                div()
                                    .id("list")
                                    .role(Role::Button)
                                    .aria_label("刷新收件箱")
                                    .size(px(20.))
                                    .rounded(px(4.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(hover_close)))
                                    .child(icon("icon/refresh.svg", 11.5, pal.text_secondary))
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        if let Some(r) = &mut s.remote {
                                            r.request(Transfer::List);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("close-drawer")
                                    .role(Role::Button)
                                    .aria_label("关闭文件面板")
                                    .size(px(20.))
                                    .rounded(px(4.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(hover_close)))
                                    .child(icon("icon/close.svg", 11.5, pal.text_secondary))
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        if let Some(r) = &mut s.remote {
                                            r.panel = false;
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                studio_button(
                    "upload",
                    "选择本机文件",
                    Some("icon/upload.svg"),
                    BtnKind::Primary,
                    cx,
                    Desk::upload,
                )
                .w_full()
                .h(px(24.)),
            )
            .child(div().w_full().h(px(1.)).bg(rgb(pal.border_subtle)))
            .when(self.items.is_empty(), |el| {
                el.child(
                    div()
                        .py(px(10.))
                        .text_size(px(11.))
                        .text_color(rgb(pal.text_muted))
                        .child("收件箱为空"),
                )
            })
            .child(list)
            .when_some(self.progress.as_ref(), |el, prog| {
                let ratio = (prog.transferred as f32 / prog.total.max(1) as f32).clamp(0., 1.);
                el.child(
                    col()
                        .gap(px(4.))
                        .p(px(7.))
                        .rounded(px(6.))
                        .bg(rgb(pal.bg_surface_2))
                        .border_1()
                        .border_color(rgb(pal.border_subtle))
                        .child(
                            row()
                                .justify_between()
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .text_size(px(11.))
                                        .text_color(rgb(pal.text_primary))
                                        .truncate()
                                        .child(format!(
                                            "{} {}",
                                            if prog.upload { "↑" } else { "↓" },
                                            prog.name
                                        )),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(10.))
                                        .text_color(rgb(pal.text_secondary))
                                        .child(format_bytes(prog.transferred)),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(4.))
                                .rounded_full()
                                .bg(rgb(pal.border_subtle))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .w(relative(ratio))
                                        .h_full()
                                        .bg(rgb(pal.accent_primary)),
                                ),
                        ),
                )
            })
            .child(
                row()
                    .pt(px(6.))
                    .border_t_1()
                    .border_color(rgb(pal.border_subtle))
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .font_family(FONT_MONO)
                            .text_size(px(10.))
                            .text_color(rgb(pal.text_muted))
                            .truncate()
                            .child(inbox_dir.display().to_string()),
                    )
                    .child(
                        studio_button(
                            "open-local-inbox",
                            "打开本机收件箱",
                            Some("icon/folder.svg"),
                            BtnKind::Secondary,
                            cx,
                            move |_, _, cx| {
                                cx.reveal_path(&reveal_dir);
                            },
                        )
                        .h(px(22.))
                        .px(px(7.))
                        .text_size(px(10.5)),
                    ),
            )
    }

    fn telemetry_popover(&self, full: bool, pal: &Palette, cx: &Context<Desk>) -> Stateful<Div> {
        let top_px = if full { 38.0 } else { 30.0 };
        let hover_close = pal.bg_surface_2_hover;
        let metric_row = |k: &'static str, v: String| {
            row()
                .justify_between()
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(pal.text_secondary))
                        .child(k),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(pal.text_primary))
                        .child(v),
                )
        };
        col()
            .id("telemetry-popover")
            .occlude()
            .absolute()
            .top(px(top_px))
            .left(px(8.))
            .w(px(228.))
            .p(px(10.))
            .gap(px(6.))
            .rounded(px(9.))
            .bg(rgb(pal.bg_hud_solid))
            .border_1()
            .border_color(rgb(pal.border_strong))
            .shadow(hud_shadow_for(pal.mode))
            .child(
                row()
                    .h(px(18.))
                    .justify_between()
                    .child(
                        row()
                            .gap(px(5.))
                            .child(icon("icon/gauge.svg", 13., pal.accent_primary))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(pal.text_primary))
                                    .child("实时遥测"),
                            ),
                    )
                    .child(
                        div()
                            .id("close-telemetry")
                            .role(Role::Button)
                            .aria_label("关闭遥测卡片")
                            .size(px(18.))
                            .rounded(px(4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(hover_close)))
                            .child(icon("icon/close.svg", 11., pal.text_secondary))
                            .on_click(cx.listener(|s, _, _, cx| {
                                if let Some(r) = &mut s.remote {
                                    r.popover = None;
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(div().w_full().h(px(1.)).bg(rgb(pal.border_subtle)))
            .child(metric_row(
                "传输路径",
                if self.relay {
                    "TURN 中继".into()
                } else {
                    "ICE 直连".into()
                },
            ))
            .child(metric_row(
                "分辨率",
                format!("{}×{}", self.dimensions.0, self.dimensions.1),
            ))
            .child(metric_row("实时帧率", format!("{} FPS", self.fps)))
            .child(metric_row(
                "解码后端",
                if self.decoder.is_empty() {
                    "—".into()
                } else {
                    self.decoder.into()
                },
            ))
            .child(metric_row("解码耗时", format!("{:.2} ms", self.decode_ms)))
            .child(metric_row("媒体码率", format_mbps(self.bitrate_kbps)))
    }

    fn keys_popover(&self, full: bool, pal: &Palette, cx: &Context<Desk>) -> Stateful<Div> {
        let top_px = if full { 38.0 } else { 30.0 };
        let hover_bg = pal.bg_surface_2_hover;
        let combos: &[(&'static str, &'static str, &'static [&'static str])] = &[
            (
                "key-cad",
                "Ctrl + Alt + Del",
                &["ControlLeft", "AltLeft", "Delete"],
            ),
            ("key-win", "Win / Super", &["MetaLeft"]),
            ("key-alttab", "Alt + Tab", &["AltLeft", "Tab"]),
            ("key-prtsc", "PrintScreen", &["PrintScreen"]),
        ];
        let mut card = col()
            .id("keys-popover")
            .occlude()
            .absolute()
            .top(px(top_px))
            .right(px(210.))
            .w(px(186.))
            .p(px(6.))
            .gap(px(2.))
            .rounded(px(9.))
            .bg(rgb(pal.bg_hud_solid))
            .border_1()
            .border_color(rgb(pal.border_strong))
            .shadow(hud_shadow_for(pal.mode));

        for &(id, title, seq) in combos {
            card = card.child(
                div()
                    .id(id)
                    .role(Role::MenuItem)
                    .aria_label(title)
                    .h(px(26.))
                    .px(px(8.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover_bg)))
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(11.))
                            .text_color(rgb(pal.text_primary))
                            .child(title),
                    )
                    .child(icon("icon/keyboard.svg", 11.5, pal.text_muted))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(r) = &mut s.remote {
                            r.send_combo(seq, title);
                        }
                        cx.notify();
                    })),
            );
        }
        card
    }

    #[cfg(target_os = "linux")]
    fn native_rect(&self, w: &Window, compositor_scales: bool) -> Option<Rectangle> {
        if !allows_direct_surface(
            self.dimensions,
            self.overlay,
            self.panel,
            self.popover.is_some(),
            self.drag_active,
            w.is_fullscreen(),
            self.message().is_some(),
        ) {
            return None;
        }
        let area = self.area(w);
        let scale = if compositor_scales {
            1.
        } else {
            w.scale_factor()
        };
        let pixels = |p: Pixels| (f32::from(p) * scale).round();
        let width = pixels(area.size.width) as u32;
        let height = pixels(area.size.height) as u32;
        let (src_w, src_h) = self.dimensions;
        if width == 0 || height == 0 {
            return None;
        }
        if !compositor_scales
            && (width, height) != self.dimensions
            && ((width, height) != (2 * src_w, 2 * src_h)
                || raydesk_client::codec::frame_len(width, height).is_err())
        {
            return None;
        }
        Some(Rectangle {
            x: pixels(area.left()) as i16,
            y: pixels(area.top()) as i16,
            width: width.try_into().ok()?,
            height: height.try_into().ok()?,
            source: self.dimensions,
        })
    }

    fn hud_controls(&self, full: bool, pal: &Palette, cx: &Context<Desk>) -> Div {
        let hud_btn =
            |id: &'static str,
             text: &'static str,
             aria: &'static str,
             ic: &'static str,
             width_px: f32,
             active: bool,
             action: fn(&mut Desk, &mut Window, &mut Context<Desk>)| {
                let bg_col = if active {
                    pal.accent_primary
                } else {
                    pal.bg_surface_2
                };
                let hover_col = if active {
                    pal.accent_hover
                } else {
                    pal.bg_surface_2_hover
                };
                let fg_col = if active {
                    pal.text_on_accent
                } else {
                    pal.text_primary
                };
                let border_col = if active {
                    pal.accent_hover
                } else {
                    pal.border_subtle
                };
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(aria)
                    .w(px(width_px))
                    .h(px(20.))
                    .rounded(px(4.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .gap(px(3.))
                    .cursor_pointer()
                    .bg(rgb(bg_col))
                    .border_1()
                    .border_color(rgb(border_col))
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(fg_col))
                    .hover(move |s| s.bg(rgb(hover_col)))
                    .child(icon(ic, 11.5, fg_col))
                    .when(!text.is_empty(), |el| el.child(text))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        action(s, w, cx);
                        cx.notify();
                    }))
            };

        let danger_hover = pal.danger_solid_hover;
        row()
            .flex_none()
            .gap(px(4.))
            .child(hud_btn(
                "session-theme",
                "",
                "切换主题",
                pal.mode.toggle_icon(),
                22.,
                false,
                |_, _, cx| {
                    toggle_theme(cx);
                },
            ))
            .child(hud_btn(
                "keys",
                "按键",
                "按键",
                "icon/keyboard.svg",
                50.,
                self.popover == Some(Popover::Keys),
                |s, _, _| {
                    if let Some(r) = &mut s.remote {
                        r.popover = if r.popover == Some(Popover::Keys) {
                            None
                        } else {
                            Some(Popover::Keys)
                        };
                    }
                },
            ))
            .child(hud_btn(
                "push",
                "发剪贴板",
                "发送剪贴板",
                "icon/upload.svg",
                72.,
                false,
                |s, _, _| s.push_clipboard(false),
            ))
            .child(hud_btn(
                "pull",
                "取剪贴板",
                "获取剪贴板",
                "icon/download.svg",
                72.,
                false,
                |s, _, _| {
                    if let Some(r) = &mut s.remote {
                        r.request(Transfer::Pull)
                    }
                },
            ))
            .child(hud_btn(
                "files",
                "文件",
                "文件",
                "icon/folder.svg",
                50.,
                self.panel,
                |s, _, _| {
                    if let Some(r) = &mut s.remote {
                        r.panel = !r.panel;
                        if r.panel {
                            r.request(Transfer::List)
                        }
                    }
                },
            ))
            .child(hud_btn(
                "full",
                if full { "退出" } else { "全屏" },
                if full { "退出全屏" } else { "全屏" },
                if full {
                    "icon/minimize.svg"
                } else {
                    "icon/maximize.svg"
                },
                52.,
                false,
                |_, w, _| w.toggle_fullscreen(),
            ))
            .child(div().w(px(1.)).h(px(12.)).bg(rgb(pal.border_subtle)))
            .child(
                div()
                    .id("close")
                    .role(Role::Button)
                    .aria_label("断开")
                    .w(px(52.))
                    .h(px(20.))
                    .rounded(px(4.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .gap(px(3.))
                    .cursor_pointer()
                    .bg(rgb(STATUS_DANGER))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(pal.text_on_accent))
                    .hover(move |s| s.bg(rgb(danger_hover)))
                    .child(icon("icon/power.svg", 11.5, pal.text_on_accent))
                    .child("断开")
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.disconnect(w, cx);
                    })),
            )
    }

    fn hud_status_left(&self, message: Option<&str>, pal: &Palette, cx: &Context<Desk>) -> Div {
        let telemetry = format_telemetry(
            self.ready,
            self.relay,
            self.dimensions.0,
            self.dimensions.1,
            self.fps,
            self.decoder,
        );
        let dot_color = if !self.ready {
            pal.text_muted
        } else if self.relay {
            pal.status_warn_fg
        } else {
            pal.status_online_fg
        };
        let diag_open = self.popover == Some(Popover::Telemetry);
        let chip_hover = pal.bg_surface_2_hover;

        row()
            .min_w_0()
            .flex_1()
            .overflow_hidden()
            .gap(px(6.))
            .child(icon("icon/logo.svg", 13., pal.accent_primary))
            .child(
                div()
                    .max_w(px(108.))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(pal.text_primary))
                    .truncate()
                    .child(self.name.clone()),
            )
            .child(
                div()
                    .id("telemetry-chip")
                    .role(Role::Button)
                    .aria_label("实时遥测")
                    .h(px(19.))
                    .px(px(7.))
                    .rounded_full()
                    .bg(rgb(if diag_open {
                        pal.bg_surface_3
                    } else {
                        pal.bg_surface_1
                    }))
                    .border_1()
                    .border_color(rgb(if diag_open {
                        pal.accent_primary
                    } else {
                        pal.border_subtle
                    }))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(chip_hover)))
                    .on_click(cx.listener(|s, _, _, cx| {
                        if let Some(r) = &mut s.remote {
                            r.popover = if r.popover == Some(Popover::Telemetry) {
                                None
                            } else {
                                Some(Popover::Telemetry)
                            };
                        }
                        cx.notify();
                    }))
                    .child(div().size(px(5.)).rounded_full().bg(rgb(dot_color)))
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(10.5))
                            .text_color(rgb(pal.text_secondary))
                            .truncate()
                            .child(telemetry),
                    ),
            )
            .when_some(message, |el, msg| {
                el.child(
                    div()
                        .h(px(18.))
                        .px(px(6.))
                        .rounded_full()
                        .bg(rgb(pal.bg_surface_2))
                        .border_1()
                        .border_color(rgb(pal.border_strong))
                        .flex()
                        .items_center()
                        .text_size(px(10.5))
                        .text_color(rgb(pal.text_primary))
                        .truncate()
                        .child(msg.to_owned()),
                )
            })
    }

    pub fn render(
        &mut self,
        w: &Window,
        cx: &Context<Desk>,
        #[cfg(target_os = "linux")] video: &mut Option<Box<dyn Output>>,
    ) -> Div {
        let pal = palette(cx);
        let full = w.is_fullscreen();
        self.overlay &= full;
        let picture = self.ready && self.dimensions.0 > 0;
        #[cfg(target_os = "linux")]
        let direct = picture
            && video.as_mut().is_some_and(|o| {
                let bounds = self.native_rect(w, o.compositor_scales());
                o.render(bounds, self.pixels.as_ref())
            });
        #[cfg(not(target_os = "linux"))]
        let direct = false;
        if picture
            && !direct
            && self.image.is_none()
            && let Some(bytes) = &self.pixels
        {
            let (width, height) = self.dimensions;
            if let Some(pix) = image::RgbaImage::from_raw(width, height, bytes.to_vec()) {
                self.image = Some(Arc::new(RenderImage::new(vec![image::Frame::new(pix)])));
            }
        }

        let message = self.message().map(str::to_owned);
        let stealth_bar = row()
            .w_full()
            .flex_none()
            .h(px(BAR_HEIGHT))
            .pl(px(8.))
            .pr(px(8.))
            .justify_between()
            .gap(px(6.))
            .bg(rgb(pal.bg_rail))
            .border_b_1()
            .border_color(rgb(pal.border_subtle))
            .child(self.hud_status_left(message.as_deref(), &pal, cx))
            .child(self.hud_controls(full, &pal, cx));

        let area = self.area(w);
        let accent_border = pal.accent_primary;
        let canvas_el = div()
            .size_full()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .justify_center()
            .bg(rgb(pal.bg_canvas))
            .drag_over::<ExternalPaths>(move |style, _, _, _| {
                style.border_2().border_color(rgb(accent_border))
            })
            .when(picture, |el| {
                el.child(
                    div()
                        .w(area.size.width)
                        .h(area.size.height)
                        .when_some(self.image.clone(), |el, pic| {
                            el.child(img(pic).size_full().object_fit(ObjectFit::Fill))
                        })
                        .on_any_mouse_down(cx.listener(|s, e: &MouseDownEvent, w, cx| {
                            if let Some(r) = &mut s.remote {
                                if r.popover.is_some() {
                                    r.popover = None;
                                    cx.notify();
                                }
                                r.point(e.position, Some((e.button, true)), w)
                            }
                        }))
                        .capture_any_mouse_up(cx.listener(|s, e: &MouseUpEvent, w, _| {
                            if let Some(r) = &mut s.remote {
                                r.point(e.position, Some((e.button, false)), w)
                            }
                        }))
                        .map(|mut el| {
                            for button in
                                [MouseButton::Left, MouseButton::Middle, MouseButton::Right]
                            {
                                el = el.on_mouse_up_out(
                                    button,
                                    cx.listener(|s, e: &MouseUpEvent, w, _| {
                                        if let Some(r) = &mut s.remote {
                                            r.point(e.position, Some((e.button, false)), w)
                                        }
                                    }),
                                );
                            }
                            el
                        })
                        .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, w, _| {
                            if let Some(r) = &mut s.remote {
                                r.drag_active = false;
                                r.point(e.position, None, w)
                            }
                        }))
                        .on_scroll(cx.listener(|s, e: &ScrollEvent, w, _| {
                            let Some(r) = &mut s.remote else { return };
                            // GPUI reports three lines per wheel detent on Linux.
                            let delta = match e.delta {
                                ScrollDelta::Lines(p) => point(p.x / 3., p.y / 3.),
                                ScrollDelta::Pixels(p) => {
                                    point(f32::from(p.x) / 60., f32::from(p.y) / 60.)
                                }
                            };
                            let dx = wheel_steps(&mut r.scroll.x, delta.x);
                            let dy = wheel_steps(&mut r.scroll.y, delta.y);
                            if (dx != 0 || dy != 0)
                                && let Some((x, y, seq)) = r.coords(e.position, w)
                            {
                                r.send(Input::WheelAt { x, y, seq, dx, dy });
                            }
                        })),
                )
            })
            .when(!picture, |el| {
                el.child(
                    col()
                        .p(px(16.))
                        .rounded(px(10.))
                        .bg(rgb(pal.bg_hud_solid))
                        .border_1()
                        .border_color(rgb(pal.border_strong))
                        .shadow(hud_shadow_for(pal.mode))
                        .items_center()
                        .gap(px(10.))
                        .child(icon("icon/monitor.svg", 18., pal.accent_primary))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(pal.text_primary))
                                .child(if self.ready {
                                    "等待远端首帧…"
                                } else {
                                    "等待被控机授权…"
                                }),
                        )
                        .child(
                            studio_button(
                                "cancel-session",
                                "取消",
                                None,
                                BtnKind::Secondary,
                                cx,
                                Desk::disconnect,
                            )
                            .h(px(26.)),
                        ),
                )
            })
            .on_drop(cx.listener(|s, paths: &ExternalPaths, _, cx| {
                if let Some(r) = &mut s.remote {
                    r.drag_active = false;
                    for file in &paths.0 {
                        r.request(Transfer::Upload(file.clone()))
                    }
                    cx.notify()
                }
            }));

        let mut view = col()
            .size_full()
            .relative()
            .bg(rgb(pal.bg_canvas))
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, w, cx| {
                if w.is_fullscreen()
                    && let Some(r) = &mut s.remote
                {
                    let near_top = e.position.y <= px(3.)
                        && (e.position.x - w.viewport_size().width * 0.5).abs() < px(180.);
                    let visible =
                        (near_top && r.held == 0) || (r.overlay && e.position.y < px(48.));
                    if r.overlay != visible {
                        r.overlay = visible;
                        cx.notify();
                    }
                }
            }));

        if !full {
            view = view.child(stealth_bar);
        }

        view = view.child(div().flex().flex_1().min_h_0().child(canvas_el));

        if full && self.overlay {
            let capsule = div()
                .id("fullscreen-capsule-wrap")
                .absolute()
                .top(px(6.))
                .left_0()
                .w_full()
                .flex()
                .justify_center()
                .child(
                    row()
                        .id("fullscreen-capsule")
                        .occlude()
                        .w(px(680.))
                        .h(px(28.))
                        .px(px(10.))
                        .rounded_full()
                        .bg(rgb(pal.bg_hud_solid))
                        .border_1()
                        .border_color(rgb(pal.border_strong))
                        .shadow(hud_shadow_for(pal.mode))
                        .justify_between()
                        .gap(px(8.))
                        .child(self.hud_status_left(message.as_deref(), &pal, cx))
                        .child(self.hud_controls(true, &pal, cx)),
                );
            view = view.child(deferred(capsule).with_priority(60));
        }

        if let Some(pop) = self.popover {
            let pop_el = match pop {
                Popover::Telemetry => self.telemetry_popover(full, &pal, cx),
                Popover::Keys => self.keys_popover(full, &pal, cx),
            };
            view = view.child(deferred(pop_el).with_priority(55));
        }

        if self.panel {
            view = view.child(deferred(self.floating_drawer(full, &pal, cx)).with_priority(50));
        }

        view.when_some(message.filter(|_| full && !self.overlay), |el, text| {
            el.child(
                deferred(
                    div()
                        .occlude()
                        .absolute()
                        .bottom(px(12.))
                        .left(px(12.))
                        .rounded_full()
                        .bg(rgb(pal.bg_hud_solid))
                        .border_1()
                        .border_color(rgb(pal.border_strong))
                        .shadow(hud_shadow_for(pal.mode))
                        .text_color(rgb(pal.text_primary))
                        .text_size(px(11.))
                        .px(px(10.))
                        .py(px(5.))
                        .child(text),
                )
                .with_priority(45),
            )
        })
    }
}

fn key_code(key: &str) -> Option<String> {
    if key.len() == 1 {
        let ch = key.as_bytes()[0];
        if ch.is_ascii_alphabetic() {
            return Some(format!("Key{}", (ch as char).to_ascii_uppercase()));
        }
        if ch.is_ascii_digit() {
            return Some(format!("Digit{key}"));
        }
    }
    if let Some(f) = key.strip_prefix('f').and_then(|k| k.parse::<u8>().ok())
        && (1..=12).contains(&f)
    {
        return Some(key.to_ascii_uppercase());
    }
    let name = match key {
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "space" | " " => "Space",
        "enter" => "Enter",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "escape" => "Escape",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "home" => "Home",
        "end" => "End",
        "insert" => "Insert",
        "printscreen" | "print" => "PrintScreen",
        "capslock" => "CapsLock",
        "contextmenu" | "menu" => "ContextMenu",
        "-" | "_" => "Minus",
        "=" | "+" => "Equal",
        "[" | "{" => "BracketLeft",
        "]" | "}" => "BracketRight",
        "\\" | "|" => "Backslash",
        ";" | ":" => "Semicolon",
        "'" | "\"" => "Quote",
        "," | "<" => "Comma",
        "." | ">" => "Period",
        "/" | "?" => "Slash",
        "`" | "~" => "Backquote",
        _ => {
            return "!@#$%^&*()"
                .find(key)
                .map(|i| format!("Digit{}", (i + 1) % 10));
        }
    };
    Some(name.into())
}

fn wheel_steps(remainder: &mut f32, delta: f32) -> i16 {
    let total = *remainder - delta;
    *remainder = total.fract();
    total.clamp(-8., 8.) as i16
}

#[cfg(test)]
mod tests {
    use super::{BAR_HEIGHT, allows_direct_surface, key_code, wheel_steps};

    #[test]
    fn session_bar_height_uses_featherweight_twenty_six_pixel_strip() {
        assert_eq!(BAR_HEIGHT, 26.0);
    }

    #[test]
    fn fine_scroll_accumulates_into_wheel_ticks() {
        let mut remainder = 0.;
        for _ in 0..7 {
            assert_eq!(wheel_steps(&mut remainder, -0.125), 0);
        }
        assert_eq!(wheel_steps(&mut remainder, -0.125), 1);
        assert_eq!(wheel_steps(&mut remainder, 2.25), -2);
        assert_eq!(wheel_steps(&mut remainder, 0.75), -1);
        assert_eq!(wheel_steps(&mut remainder, 99.), -8);
        assert_eq!(wheel_steps(&mut remainder, 0.), 0);
    }

    #[test]
    fn direct_video_surface_yields_to_canvas_overlays_and_restores_when_clear() {
        assert!(!allows_direct_surface(
            (0, 0),
            false,
            false,
            false,
            false,
            false,
            false
        ));
        assert!(allows_direct_surface(
            (1920, 1080),
            false,
            false,
            false,
            false,
            false,
            false
        ));
        assert!(allows_direct_surface(
            (1920, 1080),
            false,
            false,
            false,
            false,
            false,
            true
        ));
        assert!(!allows_direct_surface(
            (1920, 1080),
            true,
            false,
            false,
            false,
            true,
            false
        ));
        assert!(!allows_direct_surface(
            (1920, 1080),
            false,
            true,
            false,
            false,
            false,
            false
        ));
        assert!(!allows_direct_surface(
            (1920, 1080),
            false,
            false,
            true,
            false,
            false,
            false
        ));
        assert!(!allows_direct_surface(
            (1920, 1080),
            false,
            false,
            false,
            true,
            false,
            false
        ));
        assert!(!allows_direct_surface(
            (1920, 1080),
            false,
            false,
            false,
            false,
            true,
            true
        ));
    }

    #[test]
    fn key_mapping_includes_system_and_navigation_keys() {
        assert_eq!(key_code("printscreen").as_deref(), Some("PrintScreen"));
        assert_eq!(key_code("capslock").as_deref(), Some("CapsLock"));
        assert_eq!(key_code("contextmenu").as_deref(), Some("ContextMenu"));
        assert_eq!(key_code("f12").as_deref(), Some("F12"));
    }
}
