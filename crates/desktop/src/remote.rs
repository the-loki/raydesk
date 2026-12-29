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

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Rectangle {
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
    pub source: (u32, u32),
}

#[cfg(target_os = "linux")]
pub(super) trait Output {
    fn compositor_scales(&self) -> bool {
        false
    }
    fn frame(&mut self, bounds: Option<Rectangle>, image: &Bytes) -> bool;
    fn targets(&self) -> Option<[DisplayBuffer; 2]>;
    fn render(&mut self, bounds: Option<Rectangle>, image: Option<&Bytes>) -> bool;
}

pub(super) struct Remote {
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
    status: Option<(String, Instant)>,
    panel: bool,
    overlay: bool,
    items: Vec<FileInfo>,
}

impl Desk {
    pub fn connect(&mut self, device: Device, w: &mut Window, cx: &mut Context<Self>) {
        let Some((user, _)) = &self.account else {
            return;
        };
        if self.remote.is_some() {
            return;
        }
        #[cfg(target_os = "linux")]
        if self.video.is_none() {
            self.video = self
                .selection
                .as_ref()
                .and_then(|s| s.video(w))
                .or_else(|| x11::Output::new(w).map(|o| Box::new(o) as _));
        }
        let mut view = viewer::connect(user.clone(), device.id, HostOptions::default().inbox);
        Remote::size_video(&view, w, false);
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
                                Remote::size_video(&view, w, r.panel);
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
                            Event::Stats { fps, .. } => {
                                r.fps = fps;
                            }
                            Event::Closed(message) => {
                                s.disconnect(w, cx);
                                s.status = message
                            }
                            Event::ClipboardReady(id) => {
                                let message =
                                    if r.paste_id == id && w.is_window_active() && r.paste() {
                                        "已向远端发送粘贴快捷键".into()
                                    } else {
                                        "已更新远端剪贴板，请在远端手动粘贴".into()
                                    };
                                r.notice(message);
                            }
                            Event::Progress {
                                transferred, total, ..
                            } => {
                                let n = u128::from(transferred) * 100 / u128::from(total.max(1));
                                r.notice(format!("传输中  {n}%"));
                            }
                            Event::Complete(msg) => {
                                r.notice(msg);
                                if r.panel {
                                    let _ = r.files.try_send(Transfer::List);
                                }
                            }
                            Event::Items(items) => {
                                r.items = items;
                                if r.message() == Some("正在处理…") {
                                    r.status = None
                                }
                            }
                            Event::Error(e) => r.notice(e),
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
                // A frame can arrive while a slow display is still presenting
                // the previous one. Let the window process input before the next.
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
            status: None,
            panel: false,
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
            self.status = "远程连接已结束".into();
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
            prompt: Some("发送到远端".into()),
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
                        r.notice("打开文件选择器失败，可拖放文件到画面".into());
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

    fn size_video(view: &viewer::Viewer, w: &Window, panel: bool) {
        let (width, height, _) = Self::viewport(w, panel);
        let pixels = |v: f32| (v * w.scale_factor()).round() as u32;
        view.set_viewport(pixels(width), pixels(height));
    }

    fn viewport(w: &Window, panel: bool) -> (f32, f32, f32) {
        let window = w.viewport_size();
        let width = (f32::from(window.width) - if panel { 292. } else { 0. }).max(1.);
        let top = if w.is_fullscreen() { 0. } else { 58. };
        let h = (f32::from(window.height) - top).max(1.);
        (width, h, top)
    }

    fn area(&self, w: &Window) -> Bounds<Pixels> {
        let (width, h, top) = Self::viewport(w, self.panel);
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
            "正在处理…".into()
        } else {
            "传输队列已满".into()
        });
    }

    fn panel(&self, cx: &Context<Desk>) -> Div {
        let mut list = col().id("inbox").flex_1().gap_2().overflow_y_scroll();
        for (i, file) in self.items.iter().enumerate() {
            let name = file.name.clone();
            let short = if file.size < 1024 {
                format!("{} B", file.size)
            } else {
                format!("{:.1} KiB", file.size as f64 / 1024.)
            };
            list = list.child(
                row()
                    .justify_between()
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .child(div().truncate().child(name.clone()))
                            .child(label(short)),
                    )
                    .child(button(
                        ("download", i),
                        "下载",
                        false,
                        cx,
                        move |s, _, _| {
                            if let Some(r) = &mut s.remote {
                                r.request(Transfer::Download(name.clone()))
                            }
                        },
                    )),
            );
        }
        col()
            .w(px(292.))
            .flex_none()
            .h_full()
            .bg(white())
            .p_4()
            .gap_4()
            .child(heading("文件传输"))
            .child(label("拖入文件或选择要发送的文件"))
            .child(button("upload", "选择本机文件", true, cx, Desk::upload))
            .child(row().justify_between().child("远端收件箱").child(button(
                "list",
                "刷新",
                false,
                cx,
                |s, _, _| {
                    if let Some(r) = &mut s.remote {
                        r.request(Transfer::List)
                    }
                },
            )))
            .when(self.items.is_empty(), |el| el.child(label("暂无文件")))
            .child(list)
            .child(label(format!(
                "接收到 {}",
                HostOptions::default().inbox.display()
            )))
    }

    #[cfg(target_os = "linux")]
    fn native_rect(&self, w: &Window, compositor_scales: bool) -> Option<Rectangle> {
        if self.overlay
            || (self.panel && !compositor_scales)
            || (w.is_fullscreen() && self.message().is_some())
            || self.dimensions.0 == 0
        {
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

    pub fn render(
        &mut self,
        w: &Window,
        cx: &Context<Desk>,
        #[cfg(target_os = "linux")] video: &mut Option<Box<dyn Output>>,
    ) -> Div {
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
            && let Some(bytes) = self.pixels.take()
        {
            let (width, height) = self.dimensions;
            if let Some(pix) = image::RgbaImage::from_raw(width, height, bytes.into()) {
                self.image = Some(Arc::new(RenderImage::new(vec![image::Frame::new(pix)])));
            }
        }
        let route = if !self.ready {
            "连接中".into()
        } else {
            format!(
                "{}  ·  {} FPS",
                if self.relay { "中继" } else { "直连" },
                self.fps
            )
        };
        let message = self.message().map(str::to_owned);
        let bar = row()
            .w_full()
            .flex_none()
            .h(px(58.))
            .px_3()
            .bg(white())
            .child(img("logo.svg").size(px(30.)))
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .child(self.name.clone()),
                    )
                    .child(label(message.clone().unwrap_or(route)).truncate()),
            )
            .child(button("push", "发送剪贴板", false, cx, |s, _, _| {
                s.push_clipboard(false)
            }))
            .child(button("pull", "获取剪贴板", false, cx, |s, _, _| {
                if let Some(r) = &mut s.remote {
                    r.request(Transfer::Pull)
                }
            }))
            .child(button("files", "文件", self.panel, cx, |s, _, _| {
                if let Some(r) = &mut s.remote {
                    r.panel = !r.panel;
                    if r.panel {
                        r.request(Transfer::List)
                    }
                }
            }))
            .child(button(
                "full",
                if full { "退出全屏" } else { "全屏" },
                false,
                cx,
                |_, w, _| w.toggle_fullscreen(),
            ))
            .child(
                button("close", "断开", false, cx, Desk::disconnect)
                    .bg(rgb(0xffe9eb))
                    .text_color(rgb(0xc02e43)),
            );
        let area = self.area(w);
        let canvas = div()
            .size_full()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .justify_center()
            .bg(rgb(0x0d1628))
            .when(picture, |el| {
                el.child(
                    div()
                        .w(area.size.width)
                        .h(area.size.height)
                        .when_some(self.image.clone(), |el, pic| {
                            el.child(img(pic).size_full().object_fit(ObjectFit::Fill))
                        })
                        .on_any_mouse_down(cx.listener(|s, e: &MouseDownEvent, w, _| {
                            if let Some(r) = &mut s.remote {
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
                el.child(div().text_color(white()).child(if self.ready {
                    "等待远端画面…"
                } else {
                    "正在请求连接，请等待远端允许…"
                }))
            })
            .on_drop(cx.listener(|s, paths: &ExternalPaths, _, cx| {
                if let Some(r) = &mut s.remote {
                    for file in &paths.0 {
                        r.request(Transfer::Upload(file.clone()))
                    }
                    cx.notify()
                }
            }));
        let mut view = col().size_full().relative().on_mouse_move(cx.listener(
            |s, e: &MouseMoveEvent, w, cx| {
                if w.is_fullscreen()
                    && let Some(r) = &mut s.remote
                {
                    let near_top = e.position.y <= px(3.)
                        && (e.position.x - w.viewport_size().width * 0.5).abs() < px(160.);
                    let visible =
                        (near_top && r.held == 0) || (r.overlay && e.position.y < px(76.));
                    if r.overlay != visible {
                        r.overlay = visible;
                        cx.notify();
                    }
                }
            },
        ));
        let mut overlay = None;
        if !full {
            view = view.child(bar);
        } else if self.overlay {
            overlay = Some(bar.absolute().left_0().top_0().occlude());
        }
        view.child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(canvas)
                .when(self.panel, |el| el.child(self.panel(cx))),
        )
        .children(overlay)
        .when_some(message.filter(|_| full && !self.overlay), |el, text| {
            el.child(
                div()
                    .absolute()
                    .bottom_4()
                    .left_4()
                    .rounded_md()
                    .bg(rgb(INK))
                    .text_color(white())
                    .text_sm()
                    .px_3()
                    .py_2()
                    .child(text),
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
    use super::wheel_steps;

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
}
