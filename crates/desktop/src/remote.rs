use super::*;
use crate::surface::{CanvasArea, NativeSurface, SurfacePlacement};
use raydesk_client::{
    api::default_inbox_dir,
    platform::Input,
    viewer::{self, Event, FileInfo, Transfer},
};
use raydesk_shared::Device;
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

pub(crate) const BAR_HEIGHT: f32 = 26.0;
const STATUS_TTL: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Popover {
    Telemetry,
    Keys,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SessionOverlay {
    #[default]
    None,
    Files,
    Telemetry,
    Keys,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct KeyModifiers {
    pub control: bool,
    pub shift: bool,
    pub alt: bool,
    pub platform: bool,
}

impl From<Modifiers> for KeyModifiers {
    fn from(m: Modifiers) -> Self {
        Self {
            control: m.control,
            shift: m.shift,
            alt: m.alt,
            platform: m.platform,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointerButton {
    Left,
    Middle,
    Right,
}

impl PointerButton {
    fn from_gpui(button: MouseButton) -> Option<Self> {
        match button {
            MouseButton::Left => Some(Self::Left),
            MouseButton::Middle => Some(Self::Middle),
            MouseButton::Right => Some(Self::Right),
            _ => None,
        }
    }

    fn wire_code(self) -> u8 {
        match self {
            Self::Left => 0,
            Self::Middle => 1,
            Self::Right => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Viewport {
    pub width: f32,
    pub height: f32,
    pub scale_factor: f32,
    pub fullscreen: bool,
    pub window_active: bool,
}

impl Viewport {
    fn from_window(w: &Window) -> Self {
        let size = w.viewport_size();
        Self {
            width: f32::from(size.width),
            height: f32::from(size.height),
            scale_factor: w.scale_factor(),
            fullscreen: w.is_fullscreen(),
            window_active: w.is_window_active(),
        }
    }

    fn video_region(self) -> (f32, f32, f32) {
        let width = self.width.max(1.0);
        let top = if self.fullscreen { 0.0 } else { BAR_HEIGHT };
        let height = (self.height - top).max(1.0);
        (width, height, top)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct TransferProgress {
    pub name: String,
    pub transferred: u64,
    pub total: u64,
    pub upload: bool,
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MIB {
        format!("{:.1} KiB", b / KIB)
    } else if b < GIB {
        format!("{:.1} MiB", b / MIB)
    } else {
        format!("{:.2} GiB", b / GIB)
    }
}

pub(crate) fn format_mbps(bitrate_kbps: u32) -> String {
    format!("{:.1} Mbps", f64::from(bitrate_kbps) / 1000.0)
}

pub(crate) fn format_telemetry(
    ready: bool,
    relay: bool,
    width: u32,
    height: u32,
    fps: u32,
    decoder: &str,
) -> String {
    if !ready {
        return "连接中…".into();
    }
    let route = if relay { "中继" } else { "直连" };
    let mut out = if width > 0 && height > 0 {
        format!("{route} · {width}×{height} · {fps} FPS")
    } else {
        format!("{route} · {fps} FPS")
    };
    if !decoder.is_empty() {
        out.push_str(" · ");
        out.push_str(decoder);
    }
    out
}

pub(crate) struct SessionCore {
    name: String,
    dimensions: (u32, u32),
    modifiers: KeyModifiers,
    seq: u32,
    scroll: (f32, f32),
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
    overlay: SessionOverlay,
    drag_active: bool,
    fullscreen_capsule: bool,
    items: Vec<FileInfo>,
}

impl SessionCore {
    pub(crate) fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            dimensions: (0, 0),
            modifiers: KeyModifiers::default(),
            seq: 0,
            scroll: (0.0, 0.0),
            paste_id: 0,
            remote_copy: false,
            held: 0,
            ready: false,
            relay: false,
            fps: 0,
            decoder: "",
            decode_ms: 0.0,
            bitrate_kbps: 0,
            progress: None,
            status: None,
            overlay: SessionOverlay::None,
            drag_active: false,
            fullscreen_capsule: false,
            items: Vec::new(),
        }
    }

    pub(crate) fn is_ready(&self) -> bool {
        self.ready
    }

    pub(crate) fn has_picture(&self) -> bool {
        self.ready && self.dimensions.0 > 0 && self.dimensions.1 > 0
    }

    pub(crate) fn dimensions(&self) -> (u32, u32) {
        self.dimensions
    }

    pub(crate) fn overlay(&self) -> SessionOverlay {
        self.overlay
    }

    pub(crate) fn is_drag_active(&self) -> bool {
        self.drag_active
    }

    pub(crate) fn on_ready(&mut self, relay: bool) {
        self.ready = true;
        self.relay = relay;
        self.status = None;
    }

    pub(crate) fn on_frame(&mut self, width: u32, height: u32) -> bool {
        let first = self.dimensions.0 == 0 && width > 0 && height > 0;
        self.dimensions = (width, height);
        first
    }

    pub(crate) fn on_stats(
        &mut self,
        decoder: &'static str,
        width: u32,
        height: u32,
        fps: u32,
        decode_ms: f32,
        bitrate_kbps: u32,
    ) {
        self.decoder = decoder;
        if width > 0 && height > 0 && self.dimensions.0 == 0 {
            self.dimensions = (width, height);
        }
        self.fps = fps;
        self.decode_ms = decode_ms;
        self.bitrate_kbps = bitrate_kbps;
    }

    pub(crate) fn set_measured_fps(&mut self, fps: u32) {
        self.fps = fps;
    }

    pub(crate) fn notice(&mut self, text: impl Into<String>, now: Instant) {
        self.status = Some((text.into(), now + STATUS_TTL));
    }

    pub(crate) fn status_message(&self, now: Instant) -> Option<&str> {
        let (text, expires_at) = self.status.as_ref()?;
        (now < *expires_at).then_some(text.as_str())
    }

    pub(crate) fn next_wake_at(&self, now: Instant) -> Option<Instant> {
        let (_, expires_at) = self.status.as_ref()?;
        (now < *expires_at).then_some(*expires_at)
    }

    pub(crate) fn tick(&mut self, now: Instant) -> bool {
        if self
            .status
            .as_ref()
            .is_some_and(|(_, expires_at)| now >= *expires_at)
        {
            self.status = None;
            return true;
        }
        false
    }

    pub(crate) fn on_transfer_progress(
        &mut self,
        name: String,
        transferred: u64,
        total: u64,
        upload: bool,
        now: Instant,
    ) {
        let pct = u128::from(transferred) * 100 / u128::from(total.max(1));
        let verb = if upload { "上传" } else { "下载" };
        self.progress = Some(TransferProgress {
            name,
            transferred,
            total,
            upload,
        });
        self.notice(format!("{verb} {pct}%"), now);
    }

    pub(crate) fn on_transfer_complete(&mut self, msg: String, now: Instant) -> bool {
        self.progress = None;
        self.notice(msg, now);
        self.overlay == SessionOverlay::Files
    }

    pub(crate) fn on_inbox_items(&mut self, items: Vec<FileInfo>, now: Instant) {
        self.items = items;
        if self.status_message(now) == Some("处理中…") {
            self.status = None;
        }
    }

    pub(crate) fn on_transfer_error(&mut self, err: String, now: Instant) {
        self.progress = None;
        self.notice(err, now);
    }

    pub(crate) fn sync_fullscreen(&mut self, fullscreen: bool) {
        self.fullscreen_capsule &= fullscreen;
    }

    pub(crate) fn fullscreen_capsule_visible(&self, fullscreen: bool) -> bool {
        fullscreen && self.fullscreen_capsule
    }

    pub(crate) fn update_fullscreen_hover(&mut self, pos: (f32, f32), viewport: Viewport) -> bool {
        if !viewport.fullscreen {
            let changed = self.fullscreen_capsule;
            self.fullscreen_capsule = false;
            return changed;
        }
        let near_top = pos.1 <= 3.0 && (pos.0 - viewport.width * 0.5).abs() < 180.0;
        let visible = (near_top && self.held == 0) || (self.fullscreen_capsule && pos.1 < 48.0);
        if self.fullscreen_capsule != visible {
            self.fullscreen_capsule = visible;
            return true;
        }
        false
    }

    pub(crate) fn toggle_files(&mut self) -> bool {
        if self.overlay == SessionOverlay::Files {
            self.overlay = SessionOverlay::None;
            false
        } else {
            self.overlay = SessionOverlay::Files;
            true
        }
    }

    pub(crate) fn close_files(&mut self) {
        if self.overlay == SessionOverlay::Files {
            self.overlay = SessionOverlay::None;
        }
    }

    pub(crate) fn toggle_popover(&mut self, target: Popover) {
        let desired = match target {
            Popover::Telemetry => SessionOverlay::Telemetry,
            Popover::Keys => SessionOverlay::Keys,
        };
        self.overlay = if self.overlay == desired {
            SessionOverlay::None
        } else {
            desired
        };
    }

    pub(crate) fn close_popover(&mut self) -> bool {
        if matches!(
            self.overlay,
            SessionOverlay::Telemetry | SessionOverlay::Keys
        ) {
            self.overlay = SessionOverlay::None;
            true
        } else {
            false
        }
    }

    pub(crate) fn dismiss_overlay(&mut self) -> bool {
        if self.overlay != SessionOverlay::None {
            self.overlay = SessionOverlay::None;
            true
        } else {
            false
        }
    }

    pub(crate) fn on_file_drag_hover(&mut self) -> bool {
        if !self.drag_active {
            self.drag_active = true;
            true
        } else {
            false
        }
    }

    pub(crate) fn on_file_drag_leave(&mut self) -> bool {
        if self.drag_active {
            self.drag_active = false;
            true
        } else {
            false
        }
    }

    pub(crate) fn on_file_drop(&mut self, paths: &[PathBuf]) -> Vec<Transfer> {
        self.drag_active = false;
        paths.iter().cloned().map(Transfer::Upload).collect()
    }

    pub(crate) fn video_viewport_pixels(viewport: Viewport) -> (u32, u32) {
        let (width, height, _) = viewport.video_region();
        let pixels = |v: f32| (v * viewport.scale_factor).round() as u32;
        (pixels(width), pixels(height))
    }

    pub(crate) fn canvas_area(&self, viewport: Viewport) -> CanvasArea {
        let (width, height, top) = viewport.video_region();
        let (x, y) = self.dimensions;
        let ratio = (width / x.max(1) as f32).min(height / y.max(1) as f32);
        let (a, b) = (x as f32 * ratio, y as f32 * ratio);
        CanvasArea {
            x: (width - a) * 0.5,
            y: top + (height - b) * 0.5,
            width: a,
            height: b,
        }
    }

    pub(crate) fn direct_surface_placement(
        &self,
        viewport: Viewport,
        now: Instant,
    ) -> Option<SurfacePlacement> {
        if !self.has_picture() {
            return None;
        }
        let occluded = self.fullscreen_capsule_visible(viewport.fullscreen)
            || self.overlay != SessionOverlay::None
            || self.drag_active
            || (viewport.fullscreen && self.status_message(now).is_some());
        if occluded {
            return None;
        }
        Some(SurfacePlacement {
            area: self.canvas_area(viewport),
            scale_factor: viewport.scale_factor,
            source: self.dimensions,
        })
    }

    pub(crate) fn map_coords(
        &mut self,
        pos: (f32, f32),
        viewport: Viewport,
    ) -> Option<(u16, u16, u32)> {
        if self.dimensions.0 == 0 || self.dimensions.1 == 0 {
            return None;
        }
        let area = self.canvas_area(viewport);
        let coord =
            |v: f32, max: f32| ((v / max.max(1.0)).clamp(0.0, 1.0) * 65535.0).round() as u16;
        let x = coord(pos.0 - area.x, area.width);
        let y = coord(pos.1 - area.y, area.height);
        self.seq = self.seq.wrapping_add(1);
        Some((x, y, self.seq))
    }

    pub(crate) fn pointer_move(&mut self, pos: (f32, f32), viewport: Viewport) -> Option<Input> {
        let (x, y, seq) = self.map_coords(pos, viewport)?;
        self.ready.then_some(Input::Move { x, y, seq })
    }

    pub(crate) fn pointer_button(
        &mut self,
        pos: (f32, f32),
        button: PointerButton,
        down: bool,
        viewport: Viewport,
    ) -> Option<Input> {
        let (x, y, seq) = self.map_coords(pos, viewport)?;
        let code = button.wire_code();
        let bit = 1 << code;
        if down {
            self.paste_id = self.paste_id.wrapping_add(1);
            self.held |= bit;
        } else if self.held & bit == 0 {
            return None;
        } else {
            self.held &= !bit;
        }
        self.ready.then_some(Input::Button {
            x,
            y,
            button: code,
            down,
            seq,
        })
    }

    pub(crate) fn pointer_wheel(
        &mut self,
        pos: (f32, f32),
        delta: (f32, f32),
        viewport: Viewport,
    ) -> Option<Input> {
        let dx = wheel_steps(&mut self.scroll.0, delta.0);
        let dy = wheel_steps(&mut self.scroll.1, delta.1);
        if dx == 0 && dy == 0 {
            return None;
        }
        let (x, y, seq) = self.map_coords(pos, viewport)?;
        self.ready.then_some(Input::WheelAt { x, y, seq, dx, dy })
    }

    pub(crate) fn reset_inputs(&mut self) -> Option<Input> {
        self.scroll = (0.0, 0.0);
        self.paste_id = self.paste_id.wrapping_add(1);
        self.remote_copy = false;
        self.held = 0;
        self.modifiers = KeyModifiers::default();
        self.ready.then_some(Input::Reset)
    }

    pub(crate) fn sync_modifiers(&mut self, next: KeyModifiers) -> Vec<Input> {
        let old = self.modifiers;
        self.modifiers = next;
        if !self.ready {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (key, a, b) in [
            ("ControlLeft", old.control, next.control),
            ("ShiftLeft", old.shift, next.shift),
            ("AltLeft", old.alt, next.alt),
            ("MetaLeft", old.platform, next.platform),
        ] {
            if a != b {
                out.push(Input::Key {
                    code: key.to_owned(),
                    down: b,
                });
            }
        }
        out
    }

    pub(crate) fn is_local_paste(&self, key: &str, mods: KeyModifiers) -> bool {
        !self.remote_copy && mods.control && !mods.shift && !mods.alt && key == "v"
    }

    pub(crate) fn key_event(&mut self, key: &str, mods: KeyModifiers, down: bool) -> Vec<Input> {
        if self.is_local_paste(key, mods) {
            return Vec::new();
        }
        if down {
            self.paste_id = self.paste_id.wrapping_add(1);
            if mods.control && !mods.shift && !mods.alt && matches!(key, "c" | "x") {
                self.remote_copy = true;
            }
        }
        let mut out = self.sync_modifiers(mods);
        if self.ready
            && let Some(code) = key_code(key)
        {
            out.push(Input::Key { code, down });
        }
        out
    }

    pub(crate) fn begin_clipboard_push(
        &mut self,
        paste: bool,
    ) -> Option<(Option<u64>, Vec<Input>)> {
        if !self.ready {
            return None;
        }
        if paste {
            let reset = self.reset_inputs().into_iter().collect();
            Some((Some(self.paste_id), reset))
        } else {
            Some((None, Vec::new()))
        }
    }

    pub(crate) fn should_synthesize_paste(&self, id: u64, window_active: bool) -> bool {
        self.paste_id == id && window_active
    }

    pub(crate) fn complete_synthetic_paste(&mut self) -> [Input; 5] {
        self.modifiers = KeyModifiers::default();
        let key = |code: &str, down| Input::Key {
            code: code.to_owned(),
            down,
        };
        [
            Input::Reset,
            key("ControlLeft", true),
            key("KeyV", true),
            key("KeyV", false),
            key("ControlLeft", false),
        ]
    }

    pub(crate) fn complete_combo(&mut self, label_name: &str, now: Instant) {
        self.modifiers = KeyModifiers::default();
        self.overlay = SessionOverlay::None;
        self.notice(format!("已发送 {label_name}"), now);
    }

    pub(crate) fn telemetry_summary(&self) -> String {
        format_telemetry(
            self.ready,
            self.relay,
            self.dimensions.0,
            self.dimensions.1,
            self.fps,
            self.decoder,
        )
    }
}

pub(crate) struct Remote {
    _session: Task<()>,
    wake_timer: Option<Task<()>>,
    scheduled_wake: Option<Instant>,
    pub(crate) core: SessionCore,
    input: mpsc::Sender<Input>,
    files: mpsc::Sender<Transfer>,
    image: Option<Arc<RenderImage>>,
    pixels: Option<bytes::Bytes>,
}

impl Desk {
    pub fn connect(&mut self, device: Device, w: &mut Window, cx: &mut Context<Self>) {
        let Some(user) = self.hub.client().cloned() else {
            return;
        };
        if self.remote.is_some() {
            return;
        }
        self.hub.close_overlay();
        self.dialog_fields.clear();
        self.palette_query = None;
        self.surface.ensure_attached(w);
        let mut view = viewer::connect(user, device.id, default_inbox_dir());
        Remote::size_video(&view, w);
        let input = view.input.clone();
        let files = view.files.clone();
        self.hub.clear_status();
        self.focus.focus(w, cx);
        let task = cx.spawn_in(w, async move |this, cx| {
            let mut start = Instant::now();
            let mut frames = 0;
            while let Some(event) = view.events.recv().await {
                if this
                    .update_in(cx, |s, w, cx| {
                        let Some(r) = &mut s.remote else { return };
                        let now = Instant::now();
                        match event {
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
                                frames += 1;
                                if presented && start.elapsed() < Duration::from_secs(1) {
                                    return;
                                }
                                if start.elapsed() >= Duration::from_secs(1) {
                                    let fps = (frames as f64 / start.elapsed().as_secs_f64())
                                        .round()
                                        as u32;
                                    r.core.set_measured_fps(fps);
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
                                r.core.on_stats(
                                    decoder,
                                    width,
                                    height,
                                    fps,
                                    decode_ms,
                                    bitrate_kbps,
                                );
                            }
                            Event::Closed(message) => {
                                s.disconnect(w, cx);
                                s.hub.set_status(message);
                                return;
                            }
                            Event::ClipboardReady(id) => {
                                let message =
                                    if r.core.should_synthesize_paste(id, w.is_window_active())
                                        && r.synthesize_paste()
                                    {
                                        "已发送剪贴板"
                                    } else {
                                        "已更新远端剪贴板"
                                    };
                                r.core.notice(message, now);
                                r.schedule_wake(now, cx);
                            }
                            Event::Progress {
                                name,
                                transferred,
                                total,
                                upload,
                            } => {
                                r.core
                                    .on_transfer_progress(name, transferred, total, upload, now);
                                r.schedule_wake(now, cx);
                            }
                            Event::Complete(msg) => {
                                if r.core.on_transfer_complete(msg, now) {
                                    let _ = r.files.try_send(Transfer::List);
                                }
                                r.schedule_wake(now, cx);
                            }
                            Event::Items(items) => {
                                r.core.on_inbox_items(items, now);
                                r.schedule_wake(now, cx);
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
            _session: task,
            wake_timer: None,
            scheduled_wake: None,
            core: SessionCore::new(device.name),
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
        if let Some(op) = self.clipboard.read_selection(id) {
            r.request(op, now, cx);
            return;
        }
        r.request(id.map_or(Transfer::Push, Transfer::Paste), now, cx);
    }

    pub fn disconnect(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut r) = self.remote.take() {
            self.surface.hide();
            r.reset();
            if let Some(old) = r.image.take() {
                cx.drop_image(old, Some(w))
            }
            self.hub.clear_status();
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
                        let now = Instant::now();
                        r.core.notice("无法打开文件选择器", now);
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
            self.core.notice("队列繁忙", now);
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

    pub fn local_paste(&self, k: &Keystroke) -> bool {
        self.core.is_local_paste(&k.key, k.modifiers.into())
    }

    pub fn dismiss_overlay(&mut self) -> bool {
        self.core.dismiss_overlay()
    }

    pub fn key(&mut self, k: &Keystroke, down: bool) {
        for ev in self.core.key_event(&k.key, k.modifiers.into(), down) {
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
        let msg = if self.files.try_send(op).is_ok() {
            "处理中…"
        } else {
            "传输队列已满"
        };
        self.core.notice(msg, now);
        self.schedule_wake(now, cx);
    }

    fn floating_drawer(&self, full: bool, pal: &Palette, cx: &Context<Desk>) -> Stateful<Div> {
        let inbox_dir = default_inbox_dir();
        let reveal_dir = inbox_dir.clone();
        let top_px = if full { 38.0 } else { 32.0 };
        let hover_close = pal.bg_surface_2_hover;
        let mut list = col().id("inbox").flex_1().gap(px(5.)).overflow_y_scroll();
        for (i, file) in self.core.items.iter().enumerate() {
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
                            move |s, _, cx| {
                                if let Some(r) = &mut s.remote {
                                    r.request(Transfer::Download(name.clone()), Instant::now(), cx);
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
                                            r.request(Transfer::List, Instant::now(), cx);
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
                                            r.core.close_files();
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
            .when(self.core.items.is_empty(), |el| {
                el.child(
                    div()
                        .py(px(10.))
                        .text_size(px(11.))
                        .text_color(rgb(pal.text_muted))
                        .child("收件箱为空"),
                )
            })
            .child(list)
            .when_some(self.core.progress.as_ref(), |el, prog| {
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
        let (w, h) = self.core.dimensions();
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
                                    r.core.close_popover();
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(div().w_full().h(px(1.)).bg(rgb(pal.border_subtle)))
            .child(metric_row(
                "传输路径",
                if self.core.relay {
                    "TURN 中继".into()
                } else {
                    "ICE 直连".into()
                },
            ))
            .child(metric_row("分辨率", format!("{w}×{h}")))
            .child(metric_row("实时帧率", format!("{} FPS", self.core.fps)))
            .child(metric_row(
                "解码后端",
                if self.core.decoder.is_empty() {
                    "—".into()
                } else {
                    self.core.decoder.into()
                },
            ))
            .child(metric_row(
                "解码耗时",
                format!("{:.2} ms", self.core.decode_ms),
            ))
            .child(metric_row("媒体码率", format_mbps(self.core.bitrate_kbps)))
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
                            r.send_combo(seq, title, cx);
                        }
                        cx.notify();
                    })),
            );
        }
        card
    }

    fn hud_controls(&self, full: bool, pal: &Palette, cx: &Context<Desk>) -> Div {
        let overlay = self.core.overlay();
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
                overlay == SessionOverlay::Keys,
                |s, _, _| {
                    if let Some(r) = &mut s.remote {
                        r.core.toggle_popover(Popover::Keys);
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
                |s, _, cx| s.push_clipboard(false, cx),
            ))
            .child(hud_btn(
                "pull",
                "取剪贴板",
                "获取剪贴板",
                "icon/download.svg",
                72.,
                false,
                |s, _, cx| {
                    if let Some(r) = &mut s.remote {
                        r.request(Transfer::Pull, Instant::now(), cx);
                    }
                },
            ))
            .child(hud_btn(
                "files",
                "文件",
                "文件",
                "icon/folder.svg",
                50.,
                overlay == SessionOverlay::Files,
                |s, _, cx| {
                    if let Some(r) = &mut s.remote
                        && r.core.toggle_files()
                    {
                        r.request(Transfer::List, Instant::now(), cx);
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
        let telemetry = self.core.telemetry_summary();
        let dot_color = if !self.core.is_ready() {
            pal.text_muted
        } else if self.core.relay {
            pal.status_warn_fg
        } else {
            pal.status_online_fg
        };
        let diag_open = self.core.overlay() == SessionOverlay::Telemetry;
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
                    .child(self.core.name.clone()),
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
                            r.core.toggle_popover(Popover::Telemetry);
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

    fn handle_pointer_button(
        &mut self,
        pos: Point<Pixels>,
        button: MouseButton,
        down: bool,
        w: &Window,
        cx: &mut Context<Desk>,
    ) {
        if down && self.core.close_popover() {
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

    pub fn render(&mut self, w: &Window, cx: &Context<Desk>, surface: &mut NativeSurface) -> Div {
        let pal = palette(cx);
        let now = Instant::now();
        let viewport = Viewport::from_window(w);
        let full = viewport.fullscreen;
        self.core.sync_fullscreen(full);
        if self.core.is_drag_active() && !cx.has_active_drag() {
            self.core.on_file_drag_leave();
        }
        let picture = self.core.has_picture();
        let placement = self.core.direct_surface_placement(viewport, now);
        let direct = picture && surface.sync_render(placement, self.pixels.as_ref());
        if picture
            && !direct
            && self.image.is_none()
            && let Some(bytes) = &self.pixels
        {
            let (width, height) = self.core.dimensions();
            if let Some(pix) = image::RgbaImage::from_raw(width, height, bytes.to_vec()) {
                self.image = Some(Arc::new(RenderImage::new(vec![image::Frame::new(pix)])));
            }
        }

        let message = self.core.status_message(now).map(str::to_owned);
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

        let area = self.core.canvas_area(viewport);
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
                        .w(px(area.width))
                        .h(px(area.height))
                        .when_some(self.image.clone(), |el, pic| {
                            el.child(img(pic).size_full().object_fit(ObjectFit::Fill))
                        })
                        .on_any_mouse_down(cx.listener(|s, e: &MouseDownEvent, w, cx| {
                            if let Some(r) = &mut s.remote {
                                r.handle_pointer_button(e.position, e.button, true, w, cx);
                            }
                        }))
                        .capture_any_mouse_up(cx.listener(|s, e: &MouseUpEvent, w, cx| {
                            if let Some(r) = &mut s.remote {
                                r.handle_pointer_button(e.position, e.button, false, w, cx);
                            }
                        }))
                        .map(|mut el| {
                            for button in
                                [MouseButton::Left, MouseButton::Middle, MouseButton::Right]
                            {
                                el = el.on_mouse_up_out(
                                    button,
                                    cx.listener(|s, e: &MouseUpEvent, w, cx| {
                                        if let Some(r) = &mut s.remote {
                                            r.handle_pointer_button(
                                                e.position, e.button, false, w, cx,
                                            );
                                        }
                                    }),
                                );
                            }
                            el
                        })
                        .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, w, cx| {
                            if cx.has_active_drag() {
                                if let Some(r) = &mut s.remote
                                    && r.core.on_file_drag_hover()
                                {
                                    cx.notify();
                                }
                                return;
                            }
                            if let Some(r) = &mut s.remote {
                                if r.core.on_file_drag_leave() {
                                    cx.notify();
                                }
                                if let Some(ev) = r.core.pointer_move(
                                    (f32::from(e.position.x), f32::from(e.position.y)),
                                    Viewport::from_window(w),
                                ) {
                                    r.send(ev);
                                }
                            }
                        }))
                        .on_scroll(cx.listener(|s, e: &ScrollEvent, w, _| {
                            let Some(r) = &mut s.remote else { return };
                            // GPUI reports three lines per wheel detent on Linux.
                            let delta = match e.delta {
                                ScrollDelta::Lines(p) => (p.x / 3.0, p.y / 3.0),
                                ScrollDelta::Pixels(p) => {
                                    (f32::from(p.x) / 60.0, f32::from(p.y) / 60.0)
                                }
                            };
                            if let Some(ev) = r.core.pointer_wheel(
                                (f32::from(e.position.x), f32::from(e.position.y)),
                                delta,
                                Viewport::from_window(w),
                            ) {
                                r.send(ev);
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
                                .child(if self.core.is_ready() {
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
                    let now = Instant::now();
                    for op in r.core.on_file_drop(&paths.0) {
                        r.request(op, now, cx);
                    }
                    cx.notify();
                }
            }));

        let mut view = col()
            .size_full()
            .relative()
            .bg(rgb(pal.bg_canvas))
            .on_drag_move::<ExternalPaths>(cx.listener(|s, _, _, cx| {
                if let Some(r) = &mut s.remote
                    && r.core.on_file_drag_hover()
                {
                    cx.notify();
                }
            }))
            .on_file_drop_exit(cx.listener(|s, _, _, cx| {
                if let Some(r) = &mut s.remote
                    && r.core.on_file_drag_leave()
                {
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, w, cx| {
                if let Some(r) = &mut s.remote
                    && r.core.update_fullscreen_hover(
                        (f32::from(e.position.x), f32::from(e.position.y)),
                        Viewport::from_window(w),
                    )
                {
                    cx.notify();
                }
            }));

        if !full {
            view = view.child(stealth_bar);
        }

        view = view.child(div().flex().flex_1().min_h_0().child(canvas_el));

        let capsule_open = self.core.fullscreen_capsule_visible(full);
        if capsule_open {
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

        match self.core.overlay() {
            SessionOverlay::Telemetry => {
                view =
                    view.child(deferred(self.telemetry_popover(full, &pal, cx)).with_priority(55));
            }
            SessionOverlay::Keys => {
                view = view.child(deferred(self.keys_popover(full, &pal, cx)).with_priority(55));
            }
            SessionOverlay::Files => {
                view = view.child(deferred(self.floating_drawer(full, &pal, cx)).with_priority(50));
            }
            SessionOverlay::None => {}
        }

        view.when_some(message.filter(|_| full && !capsule_open), |el, text| {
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
    use super::{
        BAR_HEIGHT, KeyModifiers, PointerButton, Popover, SessionCore, SessionOverlay, Viewport,
        format_bytes, format_mbps, format_telemetry, key_code, wheel_steps,
    };
    use crate::surface::CanvasArea;
    use raydesk_client::{platform::Input, viewer::Transfer};
    use std::{
        path::PathBuf,
        time::{Duration, Instant},
    };

    fn windowed_viewport() -> Viewport {
        Viewport {
            width: 800.0,
            height: 626.0,
            scale_factor: 1.0,
            fullscreen: false,
            window_active: true,
        }
    }

    fn fullscreen_viewport() -> Viewport {
        Viewport {
            width: 1920.0,
            height: 1080.0,
            scale_factor: 1.0,
            fullscreen: true,
            window_active: true,
        }
    }

    #[test]
    fn external_file_drag_yields_direct_surface_and_restores_on_leave_or_drop() {
        let now = Instant::now();
        let vp = windowed_viewport();
        let mut core = SessionCore::new("Studio Linux");
        assert!(core.direct_surface_placement(vp, now).is_none());

        core.on_ready(false);
        assert!(core.on_frame(800, 600));
        assert!(!core.on_frame(800, 600));
        assert!(core.direct_surface_placement(vp, now).is_some());

        assert!(core.on_file_drag_hover());
        assert!(!core.on_file_drag_hover());
        assert!(core.direct_surface_placement(vp, now).is_none());

        assert!(core.on_file_drag_leave());
        assert!(core.direct_surface_placement(vp, now).is_some());

        assert!(core.on_file_drag_hover());
        assert!(core.direct_surface_placement(vp, now).is_none());
        let expected = PathBuf::from("/tmp/report.pdf");
        let uploads = core.on_file_drop(std::slice::from_ref(&expected));
        assert!(matches!(uploads.as_slice(), [Transfer::Upload(p)] if p == &expected));
        assert!(core.direct_surface_placement(vp, now).is_some());
    }

    #[test]
    fn fullscreen_status_banner_schedules_four_second_wakeup_and_restores_direct_surface() {
        let t0 = Instant::now();
        let full = fullscreen_viewport();
        let win = windowed_viewport();
        let mut core = SessionCore::new("Studio Linux");
        core.on_ready(false);
        core.on_frame(1920, 1080);

        core.notice("已发送剪贴板", t0);
        let deadline = t0 + Duration::from_secs(4);
        assert_eq!(core.next_wake_at(t0), Some(deadline));
        assert_eq!(core.status_message(t0), Some("已发送剪贴板"));

        // Windowed mode renders status inside the 26px top bar without occluding the direct surface.
        assert!(core.direct_surface_placement(win, t0).is_some());
        // Fullscreen mode renders a floating status toast over the canvas, so direct surface yields.
        assert!(core.direct_surface_placement(full, t0).is_none());
        assert!(
            core.direct_surface_placement(full, t0 + Duration::from_millis(3999))
                .is_none()
        );

        // When the 4s wakeup timer fires on a static screen, status expires and direct surface restores.
        assert!(core.tick(deadline));
        assert_eq!(core.next_wake_at(deadline), None);
        assert_eq!(core.status_message(deadline), None);
        assert!(core.direct_surface_placement(full, deadline).is_some());
    }

    #[test]
    fn fullscreen_capsule_hysteresis_and_mutually_exclusive_overlays_arbitrate_direct_surface() {
        let t0 = Instant::now();
        let full = fullscreen_viewport();
        let win = windowed_viewport();
        let mut core = SessionCore::new("Studio Linux");
        core.on_ready(false);
        core.on_frame(1920, 1080);

        // Hover near top-center (y <= 3, within 180px of center 960) reveals fullscreen capsule.
        assert!(core.update_fullscreen_hover((960.0, 2.0), full));
        assert!(core.fullscreen_capsule_visible(true));
        assert!(core.direct_surface_placement(full, t0).is_none());

        // Moving inside the 48px retention band (even away from horizontal center) keeps capsule open.
        assert!(!core.update_fullscreen_hover((420.0, 36.0), full));
        assert!(core.fullscreen_capsule_visible(true));

        // Moving below 48px hides the capsule and restores direct surface.
        assert!(core.update_fullscreen_hover((420.0, 52.0), full));
        assert!(!core.fullscreen_capsule_visible(true));
        assert!(core.direct_surface_placement(full, t0).is_some());

        // Opening telemetry popover yields direct surface; opening files drawer closes telemetry popover.
        core.toggle_popover(Popover::Telemetry);
        assert_eq!(core.overlay(), SessionOverlay::Telemetry);
        assert!(core.direct_surface_placement(win, t0).is_none());

        assert!(core.toggle_files());
        assert_eq!(core.overlay(), SessionOverlay::Files);
        assert!(core.direct_surface_placement(win, t0).is_none());

        // Opening keys popover closes files drawer; Escape dismisses the active overlay.
        core.toggle_popover(Popover::Keys);
        assert_eq!(core.overlay(), SessionOverlay::Keys);
        assert!(core.dismiss_overlay());
        assert_eq!(core.overlay(), SessionOverlay::None);
        assert!(core.direct_surface_placement(win, t0).is_some());
    }

    #[test]
    fn letterbox_canvas_clamps_pointer_coordinates_and_tracks_held_buttons() {
        let mut core = SessionCore::new("Studio Linux");
        core.on_ready(false);
        core.on_frame(800, 400);

        // Window 800x626 -> 26px bar leaves 800x600 viewport -> 800x400 centered at y = 26 + 100 = 126.
        let vp = windowed_viewport();
        assert_eq!(
            core.canvas_area(vp),
            CanvasArea {
                x: 0.0,
                y: 126.0,
                width: 800.0,
                height: 400.0,
            }
        );

        assert!(matches!(
            core.pointer_move((-25.0, 40.0), vp),
            Some(Input::Move { x: 0, y: 0, seq: 1 })
        ));
        assert!(matches!(
            core.pointer_move((400.0, 326.0), vp),
            Some(Input::Move {
                x: 32768,
                y: 32768,
                seq: 2
            })
        ));
        assert!(matches!(
            core.pointer_move((950.0, 620.0), vp),
            Some(Input::Move {
                x: 65535,
                y: 65535,
                seq: 3
            })
        ));

        assert!(
            core.pointer_button((400.0, 326.0), PointerButton::Left, false, vp)
                .is_none()
        );
        assert!(matches!(
            core.pointer_button((400.0, 326.0), PointerButton::Left, true, vp),
            Some(Input::Button {
                button: 0,
                down: true,
                ..
            })
        ));
        assert!(matches!(
            core.pointer_button((400.0, 326.0), PointerButton::Left, false, vp),
            Some(Input::Button {
                button: 0,
                down: false,
                ..
            })
        ));
    }

    #[test]
    fn smart_paste_distinguishes_remote_copy_and_cancels_delayed_paste_on_focus_loss() {
        let mut core = SessionCore::new("Studio Linux");
        core.on_ready(false);
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };

        assert!(core.is_local_paste("v", ctrl));
        let (Some(paste_token), _) = core.begin_clipboard_push(true).unwrap() else {
            panic!("expected paste token");
        };
        assert!(core.should_synthesize_paste(paste_token, true));

        assert!(matches!(core.reset_inputs(), Some(Input::Reset)));
        assert!(!core.should_synthesize_paste(paste_token, true));

        let _ = core.key_event("c", ctrl, true);
        assert!(!core.is_local_paste("v", ctrl));
        let _ = core.reset_inputs();
        assert!(core.is_local_paste("v", ctrl));
    }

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
    fn telemetry_and_byte_formatting_render_tabular_units() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KiB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MiB");
        assert_eq!(format_bytes(3 * 1024 * 1024 * 1024), "3.00 GiB");
        assert_eq!(format_mbps(14_800), "14.8 Mbps");
        assert_eq!(format_telemetry(false, false, 0, 0, 0, ""), "连接中…");
        assert_eq!(
            format_telemetry(true, false, 1920, 1080, 120, "NVDEC"),
            "直连 · 1920×1080 · 120 FPS · NVDEC"
        );
        assert_eq!(
            format_telemetry(true, true, 1280, 720, 60, ""),
            "中继 · 1280×720 · 60 FPS"
        );
    }

    #[test]
    fn key_mapping_includes_system_and_navigation_keys() {
        assert_eq!(key_code("printscreen").as_deref(), Some("PrintScreen"));
        assert_eq!(key_code("capslock").as_deref(), Some("CapsLock"));
        assert_eq!(key_code("contextmenu").as_deref(), Some("ContextMenu"));
        assert_eq!(key_code("f12").as_deref(), Some("F12"));
    }
}
