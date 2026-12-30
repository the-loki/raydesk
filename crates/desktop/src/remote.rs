use super::*;
use crate::surface::{CanvasArea, FabOverlay, NativeSurface, SurfacePlacement};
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

pub(crate) const BAR_HEIGHT: f32 = 0.0;
pub(crate) const FAB_SIZE: f32 = 36.0;
pub(crate) const FAB_RADIUS: f32 = 10.0;
pub(crate) const FAB_DEFAULT_ORIGIN: f32 = 12.0;
pub(crate) const EDGE_MARGIN: f32 = 8.0;
pub(crate) const OVERLAY_GAP: f32 = 8.0;
pub(crate) const MENU_WIDTH: f32 = 188.0;
pub(crate) const MENU_EST_HEIGHT: f32 = 250.0;
pub(crate) const POPOVER_KEYS_SIZE: (f32, f32) = (216.0, 106.0);
pub(crate) const POPOVER_CLIP_SIZE: (f32, f32) = (232.0, 82.0);
pub(crate) const POPOVER_FILES_WIDTH: f32 = 256.0;
const TOAST_TTL: Duration = Duration::from_millis(3500);
const PASTE_PULSE_TTL: Duration = Duration::from_millis(1500);
const DRAG_THRESHOLD_PX: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionPopover {
    Keys,
    Clipboard,
    Files,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SessionOverlay {
    #[default]
    None,
    Menu {
        popover: Option<SessionPopover>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct OverlayLayout {
    pub fab: Point<f32>,
    pub menu: Point<f32>,
    pub popover: Point<f32>,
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

#[derive(Debug)]
pub(crate) enum KeyPress {
    Disconnect,
    Handled,
    Paste,
    Remote(Vec<Input>),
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
        (self.width.max(1.0), self.height.max(1.0), BAR_HEIGHT)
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

pub(crate) fn decode_health_color(decode_ms: f32) -> u32 {
    if decode_ms <= 8.0 {
        PALETTE.status_online_fg
    } else if decode_ms <= 16.0 {
        PALETTE.status_warn_fg
    } else {
        PALETTE.danger_ghost_fg
    }
}

pub(crate) fn rtt_health_color(rtt_ms: Option<f32>) -> u32 {
    match rtt_ms {
        None => PALETTE.text_muted,
        Some(ms) if ms < 25.0 => PALETTE.status_online_fg,
        Some(ms) if ms <= 60.0 => PALETTE.status_warn_fg,
        Some(_) => PALETTE.danger_ghost_fg,
    }
}

pub(crate) struct SessionCore {
    name: String,
    dimensions: (u32, u32),
    modifiers: KeyModifiers,
    seq: u32,
    scroll: (f32, f32),
    paste_id: u64,
    silent_paste_pending: bool,
    remote_copy: bool,
    held: u8,
    ready: bool,
    relay: bool,
    fps: u32,
    decoder: &'static str,
    decode_ms: f32,
    bitrate_kbps: u32,
    rtt_ms: Option<f32>,
    perf_bar_visible: bool,
    fab_pos: Point<f32>,
    fab_hovered: bool,
    fab_drag_origin: Option<(Point<f32>, Point<f32>)>,
    fab_dragging: bool,
    fab_pulse_until: Option<Instant>,
    progress: Option<TransferProgress>,
    toast: Option<(String, bool, Instant)>,
    overlay: SessionOverlay,
    drag_active: bool,
    items: Vec<FileInfo>,
    /// The key whose press was handled here. Its repeats stay local until it is released.
    local_key: Option<String>,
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
            silent_paste_pending: false,
            remote_copy: false,
            held: 0,
            ready: false,
            relay: false,
            fps: 0,
            decoder: "",
            decode_ms: 0.0,
            bitrate_kbps: 0,
            rtt_ms: None,
            perf_bar_visible: false,
            fab_pos: point(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN),
            fab_hovered: false,
            fab_drag_origin: None,
            fab_dragging: false,
            fab_pulse_until: None,
            progress: None,
            toast: None,
            overlay: SessionOverlay::None,
            drag_active: false,
            items: Vec::new(),
            local_key: None,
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

    #[cfg(test)]
    pub(crate) fn overlay(&self) -> SessionOverlay {
        self.overlay
    }

    pub(crate) fn is_menu_open(&self) -> bool {
        matches!(self.overlay, SessionOverlay::Menu { .. })
    }

    pub(crate) fn active_popover(&self) -> Option<SessionPopover> {
        match self.overlay {
            SessionOverlay::Menu { popover } => popover,
            SessionOverlay::None => None,
        }
    }

    pub(crate) fn is_files_popover_open(&self) -> bool {
        self.active_popover() == Some(SessionPopover::Files)
    }

    pub(crate) fn is_perf_bar_visible(&self) -> bool {
        self.perf_bar_visible
    }

    pub(crate) fn is_fab_pressed(&self) -> bool {
        self.fab_drag_origin.is_some()
    }

    pub(crate) fn is_dragging_fab(&self) -> bool {
        self.fab_dragging
    }

    pub(crate) fn is_drag_active(&self) -> bool {
        self.drag_active
    }

    pub(crate) fn on_ready(&mut self, relay: bool) {
        self.ready = true;
        self.relay = relay;
        self.toast = None;
    }

    pub(crate) fn on_frame(&mut self, width: u32, height: u32) -> bool {
        let first = self.dimensions.0 == 0 && width > 0 && height > 0;
        self.dimensions = (width, height);
        first
    }

    pub(crate) fn on_stats(
        &mut self,
        decoder: &'static str,
        dimensions: (u32, u32),
        fps: u32,
        decode_ms: f32,
        bitrate_kbps: u32,
        rtt_ms: Option<f32>,
    ) {
        self.decoder = decoder;
        if dimensions.0 > 0 && dimensions.1 > 0 && self.dimensions.0 == 0 {
            self.dimensions = dimensions;
        }
        self.fps = fps;
        self.decode_ms = decode_ms;
        self.bitrate_kbps = bitrate_kbps;
        self.rtt_ms = rtt_ms;
    }

    pub(crate) fn set_measured_fps(&mut self, fps: u32, rtt_ms: Option<f32>) {
        self.fps = fps;
        if rtt_ms.is_some() {
            self.rtt_ms = rtt_ms;
        }
    }

    pub(crate) fn pulse_fab_dot(&mut self, now: Instant) {
        self.fab_pulse_until = Some(now + PASTE_PULSE_TTL);
    }

    pub(crate) fn show_toast(&mut self, text: impl Into<String>, error: bool, now: Instant) {
        self.toast = Some((text.into(), error, now + TOAST_TTL));
    }

    pub(crate) fn active_toast(&self, now: Instant) -> Option<(&str, bool)> {
        let (text, error, expires_at) = self.toast.as_ref()?;
        (now < *expires_at).then_some((text.as_str(), *error))
    }

    pub(crate) fn has_active_toast(&self, now: Instant) -> bool {
        self.progress.is_some() || self.active_toast(now).is_some()
    }

    pub(crate) fn next_wake_at(&self, now: Instant) -> Option<Instant> {
        let mut earliest: Option<Instant> = None;
        for candidate in [
            self.toast.as_ref().map(|(_, _, exp)| *exp),
            self.fab_pulse_until,
        ]
        .into_iter()
        .flatten()
        {
            if now < candidate {
                earliest = Some(match earliest {
                    Some(prev) => prev.min(candidate),
                    None => candidate,
                });
            }
        }
        earliest
    }

    pub(crate) fn tick(&mut self, now: Instant) -> bool {
        let mut changed = false;
        if self
            .toast
            .as_ref()
            .is_some_and(|(_, _, expires_at)| now >= *expires_at)
        {
            self.toast = None;
            changed = true;
        }
        if self.fab_pulse_until.is_some_and(|exp| now >= exp) {
            self.fab_pulse_until = None;
            changed = true;
        }
        changed
    }

    pub(crate) fn on_transfer_progress(
        &mut self,
        name: String,
        transferred: u64,
        total: u64,
        upload: bool,
        now: Instant,
    ) {
        if self.silent_paste_pending && upload && total <= 256 * 1024 {
            self.pulse_fab_dot(now);
            return;
        }
        self.progress = Some(TransferProgress {
            name,
            transferred,
            total,
            upload,
        });
    }

    /// The transfer to show. An error stays readable while the next file is already moving.
    pub(crate) fn visible_progress(&self, now: Instant) -> Option<&TransferProgress> {
        let failed = self.active_toast(now).is_some_and(|(_, error)| error);
        self.progress.as_ref().filter(|_| !failed)
    }

    pub(crate) fn on_clipboard_ready(
        &mut self,
        id: u64,
        window_active: bool,
        now: Instant,
    ) -> bool {
        self.silent_paste_pending = false;
        self.progress = None;
        self.toast = None;
        self.pulse_fab_dot(now);
        self.should_synthesize_paste(id, window_active)
    }

    pub(crate) fn on_transfer_complete(&mut self, msg: String, now: Instant) -> bool {
        self.silent_paste_pending = false;
        self.progress = None;
        self.show_toast(msg, false, now);
        self.is_files_popover_open()
    }

    pub(crate) fn on_inbox_items(&mut self, items: Vec<FileInfo>, now: Instant) {
        self.items = items;
        if self.active_toast(now).is_some_and(|(t, _)| t == "处理中…") {
            self.toast = None;
        }
    }

    pub(crate) fn on_transfer_error(&mut self, err: String, now: Instant) {
        self.silent_paste_pending = false;
        self.progress = None;
        self.show_toast(err, true, now);
    }

    pub(crate) fn toggle_perf_bar(&mut self) {
        self.perf_bar_visible = !self.perf_bar_visible;
    }

    pub(crate) fn toggle_menu(&mut self) {
        self.overlay = match self.overlay {
            SessionOverlay::None => SessionOverlay::Menu { popover: None },
            SessionOverlay::Menu { .. } => SessionOverlay::None,
        };
    }

    pub(crate) fn toggle_popover(&mut self, target: SessionPopover) -> bool {
        match self.overlay {
            SessionOverlay::Menu { popover: Some(cur) } if cur == target => {
                self.overlay = SessionOverlay::Menu { popover: None };
                false
            }
            SessionOverlay::Menu { .. } | SessionOverlay::None => {
                self.overlay = SessionOverlay::Menu {
                    popover: Some(target),
                };
                target == SessionPopover::Files
            }
        }
    }

    pub(crate) fn close_popover(&mut self) -> bool {
        if matches!(self.overlay, SessionOverlay::Menu { popover: Some(_) }) {
            self.overlay = SessionOverlay::Menu { popover: None };
            true
        } else {
            false
        }
    }

    pub(crate) fn dismiss_step(&mut self) -> bool {
        match self.overlay {
            SessionOverlay::Menu { popover: Some(_) } => {
                self.overlay = SessionOverlay::Menu { popover: None };
                true
            }
            SessionOverlay::Menu { popover: None } => {
                self.overlay = SessionOverlay::None;
                true
            }
            SessionOverlay::None => false,
        }
    }

    pub(crate) fn dismiss_all(&mut self) -> bool {
        if self.overlay != SessionOverlay::None {
            self.overlay = SessionOverlay::None;
            true
        } else {
            false
        }
    }

    pub(crate) fn clamp_fab_pos(pos: Point<f32>, viewport: Viewport) -> Point<f32> {
        let max_x = (viewport.width - FAB_SIZE - EDGE_MARGIN).max(EDGE_MARGIN);
        let max_y = (viewport.height - FAB_SIZE - EDGE_MARGIN).max(EDGE_MARGIN);
        point(
            pos.x.clamp(EDGE_MARGIN, max_x).round(),
            pos.y.clamp(EDGE_MARGIN, max_y).round(),
        )
    }

    pub(crate) fn fab_origin(&self, viewport: Viewport) -> Point<f32> {
        Self::clamp_fab_pos(self.fab_pos, viewport)
    }

    pub(crate) fn begin_fab_press(&mut self, pointer: Point<f32>, viewport: Viewport) {
        self.fab_pos = Self::clamp_fab_pos(self.fab_pos, viewport);
        self.fab_drag_origin = Some((pointer, self.fab_pos));
        self.fab_dragging = false;
    }

    pub(crate) fn update_fab_drag(&mut self, pointer: Point<f32>, viewport: Viewport) -> bool {
        let Some((start, origin)) = self.fab_drag_origin else {
            return false;
        };
        let dx = pointer.x - start.x;
        let dy = pointer.y - start.y;
        if !self.fab_dragging && dx.hypot(dy) > DRAG_THRESHOLD_PX {
            self.fab_dragging = true;
            self.overlay = SessionOverlay::None;
        }
        if self.fab_dragging {
            self.fab_pos = Self::clamp_fab_pos(point(origin.x + dx, origin.y + dy), viewport);
            return true;
        }
        false
    }

    pub(crate) fn end_fab_press(&mut self, pointer: Point<f32>, viewport: Viewport) -> bool {
        let Some((start, origin)) = self.fab_drag_origin.take() else {
            return false;
        };
        if self.fab_dragging {
            let dx = pointer.x - start.x;
            let dy = pointer.y - start.y;
            self.fab_pos = Self::clamp_fab_pos(point(origin.x + dx, origin.y + dy), viewport);
            self.fab_dragging = false;
        } else {
            self.toggle_menu();
        }
        true
    }

    pub(crate) fn popover_estimated_size(&self, popover: Option<SessionPopover>) -> (f32, f32) {
        match popover {
            Some(SessionPopover::Keys) | None => POPOVER_KEYS_SIZE,
            Some(SessionPopover::Clipboard) => POPOVER_CLIP_SIZE,
            Some(SessionPopover::Files) => {
                let rows = self.items.len().clamp(1, 4) as f32;
                let height = (106.0 + rows * 29.0).clamp(148.0, 236.0);
                (POPOVER_FILES_WIDTH, height)
            }
        }
    }

    pub(crate) fn compute_overlay_layout(&self, viewport: Viewport) -> OverlayLayout {
        let vw = viewport.width.max(1.0);
        let vh = viewport.height.max(1.0);
        let clamp = |v: f32, lo: f32, hi: f32| v.clamp(lo, hi.max(lo));
        let fab = self.fab_origin(viewport);
        let (pop_w, pop_h) = self.popover_estimated_size(self.active_popover());

        let menu_raw_x = if fab.x + MENU_WIDTH + EDGE_MARGIN <= vw {
            fab.x
        } else {
            fab.x + FAB_SIZE - MENU_WIDTH
        };
        let menu_x = clamp(menu_raw_x, EDGE_MARGIN, vw - MENU_WIDTH - EDGE_MARGIN).round();

        let menu_raw_y = if fab.y + FAB_SIZE + OVERLAY_GAP + MENU_EST_HEIGHT + EDGE_MARGIN <= vh {
            fab.y + FAB_SIZE + OVERLAY_GAP
        } else {
            fab.y - OVERLAY_GAP - MENU_EST_HEIGHT
        };
        let menu_y = clamp(menu_raw_y, EDGE_MARGIN, vh - MENU_EST_HEIGHT - EDGE_MARGIN).round();

        let (pop_raw_x, pop_raw_y) =
            if menu_x + MENU_WIDTH + OVERLAY_GAP + pop_w + EDGE_MARGIN <= vw {
                (menu_x + MENU_WIDTH + OVERLAY_GAP, menu_y)
            } else if menu_x - OVERLAY_GAP - pop_w >= EDGE_MARGIN {
                (menu_x - OVERLAY_GAP - pop_w, menu_y)
            } else {
                let fx = clamp(fab.x, EDGE_MARGIN, vw - pop_w - EDGE_MARGIN);
                let fy = if fab.y + FAB_SIZE + OVERLAY_GAP + pop_h + EDGE_MARGIN <= vh {
                    fab.y + FAB_SIZE + OVERLAY_GAP
                } else {
                    fab.y - OVERLAY_GAP - pop_h
                };
                (fx, fy)
            };
        let pop_x = clamp(pop_raw_x, EDGE_MARGIN, vw - pop_w - EDGE_MARGIN).round();
        let pop_y = clamp(pop_raw_y, EDGE_MARGIN, vh - pop_h - EDGE_MARGIN).round();

        OverlayLayout {
            fab,
            menu: point(menu_x, menu_y),
            popover: point(pop_x, pop_y),
        }
    }

    pub(crate) fn fab_status_rgb(&self, now: Instant) -> u32 {
        if self.fab_pulse_until.is_some_and(|exp| now < exp) {
            return PALETTE.status_online_fg;
        }
        if !self.ready || self.progress.is_some() {
            PALETTE.ring_focus
        } else if self.relay {
            PALETTE.status_warn_fg
        } else {
            PALETTE.status_online_fg
        }
    }

    pub(crate) fn fab_overlay(&self, viewport: Viewport, now: Instant) -> FabOverlay {
        let fab = self.fab_origin(viewport);
        FabOverlay {
            x: fab.x,
            y: fab.y,
            size: FAB_SIZE,
            radius: FAB_RADIUS,
            status_rgb: self.fab_status_rgb(now),
            hovered: self.fab_hovered || self.is_menu_open(),
            fullscreen_quiet: viewport.fullscreen && !self.is_menu_open() && !self.fab_hovered,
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

    pub(crate) fn on_file_drop(&mut self, paths: &[PathBuf], now: Instant) -> Vec<Transfer> {
        self.drag_active = false;
        if !self.ready {
            self.show_toast("会话尚未建立，文件未发送", true, now);
            return Vec::new();
        }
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
        let occluded = self.overlay != SessionOverlay::None
            || self.perf_bar_visible
            || self.drag_active
            || self.has_active_toast(now)
            || self.is_dragging_fab();
        if occluded {
            return None;
        }
        Some(SurfacePlacement {
            area: self.canvas_area(viewport),
            scale_factor: viewport.scale_factor,
            source: self.dimensions,
            fab_overlay: Some(self.fab_overlay(viewport, now)),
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
        self.local_key = None;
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

    /// Decides what a key press does while a session is open. Session shortcuts and `Esc` on an
    /// open menu stay local; everything else becomes remote input.
    pub(crate) fn press_key(&mut self, key: &str, mods: KeyModifiers, held: bool) -> KeyPress {
        if mods.control
            && ((mods.alt && key == "escape") || (mods.shift && !mods.alt && key == "f12"))
        {
            return KeyPress::Disconnect;
        }
        // X11 does not mark repeats: there a second press without a release is one.
        if self.is_local_key(key) {
            return KeyPress::Handled;
        }
        let chord = mods.control && mods.shift && !mods.alt;
        let handled = if held {
            false
        } else if chord && key.eq_ignore_ascii_case("m") {
            self.toggle_perf_bar();
            true
        } else if chord && key.eq_ignore_ascii_case("o") {
            self.toggle_menu();
            true
        } else {
            key == "escape" && self.dismiss_step()
        };
        if handled {
            self.local_key = Some(key.to_owned());
            return KeyPress::Handled;
        }
        match self.is_local_paste(key, mods) {
            true if held => KeyPress::Handled,
            true => KeyPress::Paste,
            false => KeyPress::Remote(self.key_event(key, mods, true)),
        }
    }

    fn is_local_key(&self, key: &str) -> bool {
        self.local_key
            .as_deref()
            .is_some_and(|k| k.eq_ignore_ascii_case(key))
    }

    pub(crate) fn release_key(&mut self, key: &str, mods: KeyModifiers) -> Vec<Input> {
        self.local_key = None;
        self.key_event(key, mods, false)
    }

    pub(crate) fn begin_clipboard_push(
        &mut self,
        paste: bool,
    ) -> Option<(Option<u64>, Vec<Input>)> {
        if !self.ready {
            return None;
        }
        if paste {
            self.silent_paste_pending = true;
            let reset = self.reset_inputs().into_iter().collect();
            Some((Some(self.paste_id), reset))
        } else {
            self.silent_paste_pending = false;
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
        self.show_toast(format!("已发送 {label_name}"), false, now);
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
                                    r.core.set_measured_fps(fps, view.rtt_ms());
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
                                    (width, height),
                                    fps,
                                    decode_ms,
                                    bitrate_kbps,
                                    view.rtt_ms(),
                                );
                            }
                            Event::Closed(message) => {
                                s.disconnect(w, cx);
                                s.hub.set_status(message);
                                return;
                            }
                            Event::ClipboardReady(id) => {
                                if r.core.on_clipboard_ready(id, w.is_window_active(), now) {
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
            if let Some(old) = r.image.take() {
                cx.drop_image(old, Some(w))
            }
            if w.is_fullscreen() {
                w.toggle_fullscreen();
            }
            self.hub.clear_status();
            self.focus.focus(w, cx);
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
            prompt: Some("发送到远端收件箱".into()),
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
                        r.core.show_toast("无法打开文件选择器", true, now);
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
            self.core.show_toast("队列繁忙", true, now);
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
            self.core.show_toast("传输队列已满", true, now);
            self.schedule_wake(now, cx);
        }
    }

    fn request_silent(&mut self, op: Transfer, now: Instant, cx: &mut Context<Desk>) {
        if !self.core.is_ready() {
            return;
        }
        if self.files.try_send(op).is_ok() {
            self.core.pulse_fab_dot(now);
            self.schedule_wake(now, cx);
        } else {
            self.core.show_toast("传输队列已满", true, now);
            self.schedule_wake(now, cx);
        }
    }

    fn render_perf_bar(&self, pal: &Palette) -> Stateful<Div> {
        let route_label = if self.core.relay {
            "TURN 中继"
        } else {
            "ICE 直连"
        };
        let route_col = if self.core.relay {
            pal.status_warn_fg
        } else {
            pal.status_online_fg
        };
        let codec_label = if self.core.decoder.is_empty() {
            "H.264".to_owned()
        } else {
            format!("H.264 · {}", self.core.decoder)
        };
        let decode_text = format!("{:.1}ms", self.core.decode_ms);
        let decode_col = decode_health_color(self.core.decode_ms);
        let rtt_text = match self.core.rtt_ms {
            Some(ms) if ms >= 10.0 => format!("{:.0}ms", ms),
            Some(ms) => format!("{:.1}ms", ms),
            None => "—".into(),
        };
        let rtt_col = rtt_health_color(self.core.rtt_ms);
        let (w, h) = self.core.dimensions();
        let res_text = if w > 0 && h > 0 {
            format!("{w}×{h}")
        } else {
            "—".into()
        };

        let sep = || div().w(px(1.)).h(px(11.)).bg(rgba(0xffffff24));
        let seg = |label: &'static str, value: String, color: u32| {
            row()
                .gap(px(4.))
                .when(!label.is_empty(), |el| {
                    el.child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(11.))
                            .text_color(rgb(pal.text_muted))
                            .child(label),
                    )
                })
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(color))
                        .child(value),
                )
        };

        div()
            .id("session-perf-wrap")
            .absolute()
            .top(px(10.))
            .left_0()
            .w_full()
            .flex()
            .justify_center()
            .child(
                row()
                    .id("session-perf-bar")
                    .h(px(26.))
                    .px(px(12.))
                    .gap(px(8.))
                    .rounded_full()
                    .bg(rgba(pal.bg_hud_glass))
                    .border_1()
                    .border_color(rgba(pal.border_strong))
                    .shadow(hud_shadow())
                    .child(
                        row()
                            .gap(px(5.))
                            .child(div().size(px(5.5)).rounded_full().bg(rgb(route_col)))
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(route_col))
                                    .child(route_label),
                            ),
                    )
                    .child(sep())
                    .child(seg("", codec_label, pal.text_primary))
                    .child(sep())
                    .child(seg("解码", decode_text, decode_col))
                    .child(sep())
                    .child(seg("网络", rtt_text, rtt_col))
                    .child(sep())
                    .child(seg("", res_text, pal.text_primary))
                    .child(sep())
                    .child(seg("", format!("{} FPS", self.core.fps), pal.text_primary))
                    .child(sep())
                    .child(seg(
                        "",
                        format_mbps(self.core.bitrate_kbps),
                        pal.text_primary,
                    )),
            )
    }

    fn render_fab(
        &self,
        viewport: Viewport,
        now: Instant,
        direct: bool,
        pal: &Palette,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let fab = self.core.fab_origin(viewport);
        let open = self.core.is_menu_open();
        let hovered = self.core.fab_hovered;
        let dragging = self.core.is_dragging_fab();
        let quiet = viewport.fullscreen && !open && !hovered && !dragging;
        let status_rgb = self.core.fab_status_rgb(now);
        let active_ring = open || hovered || dragging;

        let mut btn = div()
            .id("session-fab")
            .role(Role::Button)
            .aria_label("会话菜单")
            .occlude()
            .absolute()
            .left(px(fab.x))
            .top(px(fab.y))
            .size(px(FAB_SIZE))
            .rounded(px(FAB_RADIUS))
            .border_1()
            .border_color(if active_ring {
                rgb(pal.ring_focus)
            } else {
                rgba(0xffffff38)
            })
            .when(quiet, |el| el.opacity(0.42))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer();

        // When X11 direct surface punches a rounded cutout for the FAB, paint opaque
        // Twilight Slate inside the hole so there is zero translucent border fringe.
        btn = if direct {
            btn.bg(rgb(pal.bg_hud_solid))
        } else {
            btn.bg(rgba(if active_ring {
                pal.bg_hud_glass
            } else {
                pal.bg_fab_glass
            }))
            .shadow(fab_shadow())
        };

        btn.on_hover(cx.listener(|s, over: &bool, _, cx| {
            if let Some(r) = &mut s.remote
                && r.core.fab_hovered != *over
            {
                r.core.fab_hovered = *over;
                cx.notify();
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|s, e: &MouseDownEvent, w, cx| {
                if let Some(r) = &mut s.remote {
                    r.core.begin_fab_press(
                        point(f32::from(e.position.x), f32::from(e.position.y)),
                        Viewport::from_window(w),
                    );
                }
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|s, e: &MouseUpEvent, w, cx| {
                if let Some(r) = &mut s.remote
                    && r.core.end_fab_press(
                        point(f32::from(e.position.x), f32::from(e.position.y)),
                        Viewport::from_window(w),
                    )
                {
                    cx.stop_propagation();
                    cx.notify();
                }
            }),
        )
        .child(
            img("logo.png")
                .size(px(30.))
                .rounded(px(7.))
                .object_fit(ObjectFit::Contain),
        )
        .child(
            div()
                .absolute()
                .right(px(3.))
                .bottom(px(3.))
                .size(px(6.5))
                .rounded_full()
                .bg(rgb(status_rgb))
                .border_1()
                .border_color(rgb(pal.bg_hud_solid)),
        )
    }

    fn render_popup_menu(
        &self,
        viewport: Viewport,
        layout: OverlayLayout,
        pal: &Palette,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let active_popover = self.core.active_popover();
        let perf_on = self.core.is_perf_bar_visible();
        let full = viewport.fullscreen;

        let route_label = if !self.core.is_ready() {
            "连接中"
        } else if self.core.relay {
            "TURN 中继"
        } else {
            "ICE 直连"
        };
        let (route_fg, route_bg, route_border) = if !self.core.is_ready() {
            (pal.accent_text, pal.bg_surface_3, pal.ring_focus)
        } else if self.core.relay {
            (
                pal.status_warn_fg,
                pal.status_warn_bg,
                pal.status_warn_border,
            )
        } else {
            (
                pal.status_online_fg,
                pal.status_online_bg,
                pal.status_online_border,
            )
        };

        let row_hover = pal.bg_surface_2_hover;
        let active_bg = pal.bg_surface_3;
        let danger_bg = pal.danger_ghost_bg;
        let danger_hover_fg = pal.danger_ghost_hover_fg;

        let divider = || {
            div()
                .w_full()
                .h(px(5.))
                .px(px(4.))
                .flex()
                .items_center()
                .child(div().w_full().h(px(1.)).bg(rgba(pal.border_subtle)))
        };

        let inbox_count = self.core.items.len();
        let files_label: SharedString = if inbox_count > 0 {
            format!("文件与收件箱 ({inbox_count})").into()
        } else {
            "文件与收件箱".into()
        };

        let submenu_row =
            |id: &'static str, ic: &'static str, label: SharedString, target: SessionPopover| {
                let is_open = active_popover == Some(target);
                let aria = label.clone();
                div()
                    .id(id)
                    .role(Role::MenuItem)
                    .aria_label(aria)
                    .w_full()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .cursor_pointer()
                    .when(is_open, |el| el.bg(rgb(active_bg)))
                    .hover(move |s| s.bg(rgb(if is_open { active_bg } else { row_hover })))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(r) = &mut s.remote
                            && r.core.toggle_popover(target)
                        {
                            r.request(Transfer::List, Instant::now(), cx);
                        }
                        cx.notify();
                    }))
                    .child(
                        row()
                            .min_w_0()
                            .flex_1()
                            .gap(px(7.))
                            .child(icon(
                                ic,
                                13.,
                                if is_open {
                                    pal.accent_text
                                } else {
                                    pal.text_secondary
                                },
                            ))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(if is_open {
                                        pal.accent_text
                                    } else {
                                        pal.text_primary
                                    }))
                                    .truncate()
                                    .child(label),
                            ),
                    )
                    .child(icon(
                        "icon/chevron-right.svg",
                        11.,
                        if is_open {
                            pal.accent_text
                        } else {
                            pal.text_muted
                        },
                    ))
            };

        col()
            .id("session-menu")
            .role(Role::Menu)
            .aria_label("控制会话菜单")
            .occlude()
            .absolute()
            .left(px(layout.menu.x))
            .top(px(layout.menu.y))
            .w(px(MENU_WIDTH))
            .p(px(6.))
            .gap(px(2.))
            .rounded(px(11.))
            .bg(rgba(pal.bg_hud_glass))
            .border_1()
            .border_color(rgba(pal.border_strong))
            .shadow(hud_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                row()
                    .w_full()
                    .h(px(30.))
                    .px(px(8.))
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        row()
                            .min_w_0()
                            .flex_1()
                            .gap(px(6.))
                            .child(div().size(px(6.5)).rounded_full().bg(rgb(route_fg)))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(pal.text_primary))
                                    .truncate()
                                    .child(self.core.name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .h(px(18.))
                            .px(px(5.))
                            .rounded_full()
                            .bg(rgb(route_bg))
                            .border_1()
                            .border_color(rgb(route_border))
                            .flex()
                            .flex_none()
                            .items_center()
                            .font_family(FONT_MONO)
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(route_fg))
                            .child(route_label),
                    ),
            )
            .child(divider())
            .child(
                div()
                    .id("perf-toggle")
                    .role(Role::Switch)
                    .aria_label("性能指标")
                    .w_full()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(row_hover)))
                    .on_click(cx.listener(|s, _, _, cx| {
                        if let Some(r) = &mut s.remote {
                            r.core.toggle_perf_bar();
                        }
                        cx.notify();
                    }))
                    .child(
                        row()
                            .gap(px(7.))
                            .child(icon("icon/activity.svg", 13., pal.text_secondary))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(pal.text_primary))
                                    .child("性能指标条"),
                            ),
                    )
                    .child(
                        div()
                            .w(px(28.))
                            .h(px(16.))
                            .rounded_full()
                            .p(px(2.))
                            .flex()
                            .bg(if perf_on {
                                rgb(pal.accent_primary)
                            } else {
                                rgba(pal.border_strong)
                            })
                            .when(perf_on, |el| el.justify_end())
                            .child(
                                div()
                                    .size(px(12.))
                                    .rounded_full()
                                    .bg(rgb(pal.text_on_accent)),
                            ),
                    ),
            )
            .child(submenu_row(
                "menu-keys",
                "icon/keyboard.svg",
                "组合键".into(),
                SessionPopover::Keys,
            ))
            .child(submenu_row(
                "menu-clipboard",
                "icon/clipboard.svg",
                "剪贴板".into(),
                SessionPopover::Clipboard,
            ))
            .child(submenu_row(
                "menu-files",
                "icon/folder.svg",
                files_label,
                SessionPopover::Files,
            ))
            .child(
                div()
                    .id("full")
                    .role(Role::MenuItem)
                    .aria_label(if full { "退出全屏" } else { "全屏模式" })
                    .w_full()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(row_hover)))
                    .child(icon(
                        if full {
                            "icon/minimize.svg"
                        } else {
                            "icon/maximize.svg"
                        },
                        13.,
                        pal.text_secondary,
                    ))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(pal.text_primary))
                            .child(if full { "退出全屏" } else { "全屏模式" }),
                    )
                    .on_click(cx.listener(|s, _, w, cx| {
                        if let Some(r) = &mut s.remote {
                            r.core.dismiss_all();
                        }
                        w.toggle_fullscreen();
                        cx.notify();
                    })),
            )
            .child(divider())
            .child(
                div()
                    .id("close")
                    .role(Role::MenuItem)
                    .aria_label("断开")
                    .w_full()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .text_color(rgb(pal.danger_ghost_fg))
                    .hover(move |s| s.bg(rgb(danger_bg)).text_color(rgb(danger_hover_fg)))
                    .child(
                        row()
                            .gap(px(7.))
                            .child(icon("icon/power.svg", 13., pal.danger_ghost_fg))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("断开会话"),
                            ),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(9.5))
                            .text_color(rgb(pal.text_muted))
                            .child("Ctrl+Alt+Esc"),
                    )
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.disconnect(w, cx);
                    })),
            )
    }

    fn render_active_popover(
        &self,
        popover: SessionPopover,
        layout: OverlayLayout,
        pal: &Palette,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let chip_hover = pal.bg_surface_2_hover;
        let close_btn = || {
            div()
                .id("popover-close")
                .role(Role::Button)
                .aria_label("关闭")
                .size(px(18.))
                .rounded(px(5.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(chip_hover)))
                .child(icon("icon/close.svg", 10.5, pal.text_muted))
                .on_click(cx.listener(|s, _, _, cx| {
                    if let Some(r) = &mut s.remote {
                        r.core.close_popover();
                    }
                    cx.notify();
                }))
        };

        let frame = |id: &'static str, aria: &'static str, width: f32, gap_px: f32| {
            col()
                .id(id)
                .role(Role::Dialog)
                .aria_label(aria)
                .occlude()
                .absolute()
                .left(px(layout.popover.x))
                .top(px(layout.popover.y))
                .w(px(width))
                .p(px(8.))
                .gap(px(gap_px))
                .rounded(px(11.))
                .bg(rgba(pal.bg_hud_glass))
                .border_1()
                .border_color(rgba(pal.border_strong))
                .shadow(hud_shadow())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };

        match popover {
            SessionPopover::Keys => {
                let combos: &[(&'static str, &'static str, &'static [&'static str])] = &[
                    (
                        "key-cad",
                        "Ctrl+Alt+Del",
                        &["ControlLeft", "AltLeft", "Delete"],
                    ),
                    ("key-win", "Win / Super", &["MetaLeft"]),
                    ("key-alttab", "Alt + Tab", &["AltLeft", "Tab"]),
                    ("key-prtsc", "PrintScreen", &["PrintScreen"]),
                ];
                let mut grid = div().w_full().grid().grid_cols(2).gap(px(5.));
                for &(id, title, seq) in combos {
                    grid = grid.child(
                        div()
                            .id(id)
                            .role(Role::Button)
                            .aria_label(title)
                            .h(px(28.))
                            .rounded(px(7.))
                            .bg(rgb(pal.bg_surface_2))
                            .border_1()
                            .border_color(rgba(pal.border_subtle))
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family(FONT_MONO)
                            .text_size(px(11.))
                            .text_color(rgb(pal.text_primary))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(chip_hover)))
                            .child(title)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(r) = &mut s.remote {
                                    r.send_combo(seq, title, cx);
                                }
                                cx.notify();
                            })),
                    );
                }
                frame("popover-keys", "组合键", POPOVER_KEYS_SIZE.0, 6.)
                    .child(
                        row()
                            .h(px(20.))
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(pal.text_primary))
                                    .child("组合键"),
                            )
                            .child(close_btn()),
                    )
                    .child(grid)
            }
            SessionPopover::Clipboard => {
                frame("popover-clipboard", "剪贴板", POPOVER_CLIP_SIZE.0, 8.)
                    .child(
                        row()
                            .h(px(20.))
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(pal.text_primary))
                                    .child("剪贴板"),
                            )
                            .child(close_btn()),
                    )
                    .child(
                        div()
                            .w_full()
                            .grid()
                            .grid_cols(2)
                            .gap(px(6.))
                            .child(
                                div()
                                    .id("push")
                                    .role(Role::Button)
                                    .aria_label("发送剪贴板")
                                    .h(px(32.))
                                    .rounded(px(7.))
                                    .bg(rgb(pal.bg_surface_2))
                                    .border_1()
                                    .border_color(rgba(pal.border_subtle))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(5.))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(pal.text_primary))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(chip_hover)))
                                    .child(icon("icon/upload.svg", 12., pal.text_secondary))
                                    .child("发送剪贴板")
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.push_clipboard(false, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("pull")
                                    .role(Role::Button)
                                    .aria_label("取回剪贴板")
                                    .h(px(32.))
                                    .rounded(px(7.))
                                    .bg(rgb(pal.bg_surface_2))
                                    .border_1()
                                    .border_color(rgba(pal.border_subtle))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(5.))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(pal.text_primary))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(chip_hover)))
                                    .child(icon("icon/download.svg", 12., pal.text_secondary))
                                    .child("取回剪贴板")
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        if let Some(r) = &mut s.remote {
                                            r.core.dismiss_all();
                                            r.request(Transfer::Pull, Instant::now(), cx);
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
            }
            SessionPopover::Files => {
                let reveal_dir = default_inbox_dir();
                let foot_hover = pal.text_primary;
                let upload_hover = brand_hover_gradient();

                let mut well = col()
                    .p(px(5.))
                    .rounded(px(8.))
                    .bg(rgb(pal.bg_code_well))
                    .border_1()
                    .border_color(rgba(pal.border_subtle));

                if self.core.items.is_empty() {
                    well = well.child(
                        div()
                            .h(px(26.))
                            .px(px(6.))
                            .flex()
                            .items_center()
                            .text_size(px(11.))
                            .text_color(rgb(pal.text_muted))
                            .child("收件箱为空"),
                    );
                } else {
                    let mut rows_box = col()
                        .id("inbox")
                        .max_h(px(132.))
                        .overflow_y_scroll()
                        .gap(px(3.));
                    for (i, file) in self.core.items.iter().enumerate() {
                        let name = file.name.clone();
                        let short = format_bytes(file.size);
                        rows_box = rows_box.child(
                            row()
                                .h(px(26.))
                                .px(px(6.))
                                .rounded(px(6.))
                                .bg(rgb(pal.bg_surface_1))
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .text_size(px(11.))
                                        .text_color(rgb(pal.text_primary))
                                        .truncate()
                                        .child(name.clone()),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .font_family(FONT_MONO)
                                        .text_size(px(10.5))
                                        .text_color(rgb(pal.text_muted))
                                        .child(short),
                                )
                                .child(
                                    div()
                                        .id(("download", i))
                                        .role(Role::Button)
                                        .aria_label(format!("下载 {}", file.name))
                                        .size(px(20.))
                                        .rounded(px(5.))
                                        .bg(rgb(pal.bg_surface_2))
                                        .border_1()
                                        .border_color(rgba(pal.border_subtle))
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(rgb(chip_hover)))
                                        .child(icon("icon/download.svg", 11., pal.accent_text))
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            if let Some(r) = &mut s.remote {
                                                r.request(
                                                    Transfer::Download(name.clone()),
                                                    Instant::now(),
                                                    cx,
                                                );
                                            }
                                            cx.notify();
                                        })),
                                ),
                        );
                    }
                    well = well.child(rows_box);
                }

                frame("popover-files", "文件与收件箱", POPOVER_FILES_WIDTH, 6.)
                    .child(
                        row()
                            .h(px(26.))
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(pal.text_primary))
                                    .child("文件与收件箱"),
                            )
                            .child(
                                div()
                                    .id("upload")
                                    .role(Role::Button)
                                    .aria_label("发送文件")
                                    .h(px(24.))
                                    .px(px(8.))
                                    .rounded(px(6.))
                                    .bg(brand_gradient())
                                    .border_1()
                                    .border_color(rgba(0xffffff24))
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(pal.text_on_accent))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(upload_hover))
                                    .child(icon("icon/upload.svg", 11., pal.text_on_accent))
                                    .child("发送文件")
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        s.upload(w, cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(well)
                    .child(
                        row()
                            .h(px(20.))
                            .px(px(2.))
                            .justify_between()
                            .child(
                                div()
                                    .id("list")
                                    .role(Role::Button)
                                    .aria_label("刷新收件箱")
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_size(px(11.))
                                    .text_color(rgb(pal.text_muted))
                                    .cursor_pointer()
                                    .hover(move |s| s.text_color(rgb(foot_hover)))
                                    .child(icon("icon/refresh.svg", 11., pal.text_muted))
                                    .child("刷新")
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        if let Some(r) = &mut s.remote {
                                            r.request(Transfer::List, Instant::now(), cx);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("open-local-inbox")
                                    .role(Role::Button)
                                    .aria_label("打开本机目录")
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_size(px(11.))
                                    .text_color(rgb(pal.text_muted))
                                    .cursor_pointer()
                                    .hover(move |s| s.text_color(rgb(foot_hover)))
                                    .child(icon("icon/folder.svg", 11., pal.text_muted))
                                    .child("打开本机目录")
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.reveal_path(&reveal_dir);
                                    })),
                            ),
                    )
            }
        }
    }

    fn render_transfer_toast(
        &self,
        viewport: Viewport,
        now: Instant,
        pal: &Palette,
    ) -> Option<Stateful<Div>> {
        let fab = self.core.fab_origin(viewport);
        let anchor_left = fab.x > viewport.width - 280.0 && fab.y > viewport.height - 120.0;

        if let Some(prog) = self.core.visible_progress(now) {
            let ratio = (prog.transferred as f32 / prog.total.max(1) as f32).clamp(0.0, 1.0);
            let pct = (ratio * 100.0).round() as u32;
            let mut card = col()
                .id("transfer-toast")
                .occlude()
                .absolute()
                .bottom(px(14.))
                .w(px(248.))
                .p(px(10.))
                .gap(px(6.))
                .rounded(px(10.))
                .bg(rgba(pal.bg_hud_glass))
                .border_1()
                .border_color(rgba(pal.border_strong))
                .shadow(hud_shadow());
            card = if anchor_left {
                card.left(px(14.))
            } else {
                card.right(px(14.))
            };
            return Some(
                card.child(
                    row()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            row()
                                .min_w_0()
                                .flex_1()
                                .gap(px(5.))
                                .child(icon(
                                    if prog.upload {
                                        "icon/upload.svg"
                                    } else {
                                        "icon/download.svg"
                                    },
                                    11.5,
                                    pal.accent_text,
                                ))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(pal.text_primary))
                                        .truncate()
                                        .child(prog.name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.))
                                .text_color(rgb(pal.text_secondary))
                                .child(format!("{pct}%")),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(3.))
                        .rounded_full()
                        .bg(rgb(pal.bg_surface_2))
                        .overflow_hidden()
                        .child(div().w(relative(ratio)).h_full().bg(brand_gradient())),
                ),
            );
        }
        let (text, is_error) = self.core.active_toast(now)?;
        let mut toast = row()
            .id("transfer-toast")
            .occlude()
            .absolute()
            .bottom(px(14.))
            .max_w(px(264.))
            .h(px(34.))
            .px(px(12.))
            .gap(px(7.))
            .rounded(px(9.))
            .bg(rgba(pal.bg_hud_glass))
            .border_1()
            .border_color(if is_error {
                rgb(pal.danger_ghost_border)
            } else {
                rgba(pal.border_strong)
            })
            .shadow(hud_shadow())
            .child(div().size(px(6.)).rounded_full().bg(rgb(if is_error {
                pal.danger_solid
            } else {
                pal.status_online_fg
            })))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(pal.text_primary))
                    .truncate()
                    .child(text.to_owned()),
            );
        toast = if anchor_left {
            toast.left(px(14.))
        } else {
            toast.right(px(14.))
        };
        Some(toast)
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

    pub fn render(&mut self, w: &Window, cx: &Context<Desk>, surface: &mut NativeSurface) -> Div {
        let pal = palette();
        let now = Instant::now();
        let viewport = Viewport::from_window(w);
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

        let area = self.core.canvas_area(viewport);
        let canvas_el = div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(pal.bg_canvas))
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
                                if r.core.is_fab_pressed() {
                                    return;
                                }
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
                        .w(px(268.))
                        .p(px(20.))
                        .rounded(px(14.))
                        .bg(rgb(pal.bg_hud_solid))
                        .border_1()
                        .border_color(rgba(pal.border_strong))
                        .shadow(hud_shadow())
                        .items_center()
                        .gap(px(10.))
                        .child(brand_emblem(40., 10.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(pal.text_primary))
                                .child(if self.core.is_ready() {
                                    "等待远端首帧…"
                                } else {
                                    "等待被控机授权…"
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(pal.text_secondary))
                                .child(self.core.name.clone()),
                        )
                        .child(
                            studio_button(
                                "cancel-session",
                                "取消连接",
                                None,
                                BtnKind::Secondary,
                                cx,
                                Desk::disconnect,
                            )
                            .mt(px(4.))
                            .h(px(30.)),
                        ),
                )
            })
            .on_drop(cx.listener(|s, paths: &ExternalPaths, _, cx| {
                if let Some(r) = &mut s.remote {
                    let now = Instant::now();
                    let uploads = r.core.on_file_drop(&paths.0, now);
                    let files = r.files.clone();
                    cx.spawn(async move |_, _| queue_uploads(files, uploads).await)
                        .detach();
                    r.schedule_wake(now, cx);
                    cx.notify();
                }
            }));

        let mut view = div()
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
                    && r.core.update_fab_drag(
                        point(f32::from(e.position.x), f32::from(e.position.y)),
                        Viewport::from_window(w),
                    )
                {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, e: &MouseUpEvent, w, cx| {
                    if let Some(r) = &mut s.remote
                        && r.core.end_fab_press(
                            point(f32::from(e.position.x), f32::from(e.position.y)),
                            Viewport::from_window(w),
                        )
                    {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, e: &MouseUpEvent, w, cx| {
                    if let Some(r) = &mut s.remote
                        && r.core.end_fab_press(
                            point(f32::from(e.position.x), f32::from(e.position.y)),
                            Viewport::from_window(w),
                        )
                    {
                        cx.notify();
                    }
                }),
            )
            .child(canvas_el);

        if self.core.is_drag_active() {
            view = view.child(
                deferred(
                    div()
                        .id("drop-overlay")
                        .absolute()
                        .inset(px(10.))
                        .rounded(px(12.))
                        .border_2()
                        .border_color(rgb(pal.ring_focus))
                        .bg(rgba(0x1e24338f))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            row()
                                .h(px(36.))
                                .px(px(14.))
                                .gap(px(8.))
                                .rounded_full()
                                .bg(rgba(pal.bg_hud_glass))
                                .border_1()
                                .border_color(rgba(pal.accent_border))
                                .shadow(hud_shadow())
                                .child(icon("icon/upload.svg", 14., pal.accent_text))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(pal.text_primary))
                                        .child("松开以发送至远端收件箱"),
                                ),
                        ),
                )
                .with_priority(75),
            );
        }

        if self.core.is_perf_bar_visible() {
            view = view.child(deferred(self.render_perf_bar(pal)).with_priority(50));
        }

        if picture {
            view = view
                .child(deferred(self.render_fab(viewport, now, direct, pal, cx)).with_priority(65));
        }

        if self.core.is_menu_open() {
            let layout = self.core.compute_overlay_layout(viewport);
            view = view.child(
                deferred(self.render_popup_menu(viewport, layout, pal, cx)).with_priority(70),
            );
            if let Some(popover) = self.core.active_popover() {
                view = view.child(
                    deferred(self.render_active_popover(popover, layout, pal, cx))
                        .with_priority(72),
                );
            }
        }

        if let Some(toast) = self.render_transfer_toast(viewport, now, pal) {
            view = view.child(deferred(toast).with_priority(60));
        }

        view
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
        BAR_HEIGHT, EDGE_MARGIN, FAB_DEFAULT_ORIGIN, FAB_SIZE, KeyModifiers, KeyPress,
        MENU_EST_HEIGHT,
        MENU_WIDTH, PointerButton, SessionCore, SessionOverlay, SessionPopover, Viewport,
        decode_health_color, format_bytes, format_mbps, key_code, queue_uploads, rtt_health_color,
        wheel_steps,
    };
    use crate::{surface::CanvasArea, theme::PALETTE};
    use gpui::point;
    use raydesk_client::{platform::Input, viewer::Transfer};
    use std::{
        path::PathBuf,
        time::{Duration, Instant},
    };

    fn windowed_viewport() -> Viewport {
        Viewport {
            width: 800.0,
            height: 600.0,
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
        let placement = core.direct_surface_placement(vp, now).unwrap();
        assert_eq!(
            placement.area,
            CanvasArea {
                x: 0.0,
                y: 0.0,
                width: 800.0,
                height: 600.0
            }
        );
        let fab = placement.fab_overlay.expect("floating emblem overlay");
        assert_eq!(
            (fab.x, fab.y, fab.size),
            (FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN, FAB_SIZE)
        );

        assert!(core.on_file_drag_hover());
        assert!(!core.on_file_drag_hover());
        assert!(core.direct_surface_placement(vp, now).is_none());

        assert!(core.on_file_drag_leave());
        assert!(core.direct_surface_placement(vp, now).is_some());

        assert!(core.on_file_drag_hover());
        assert!(core.direct_surface_placement(vp, now).is_none());
        let expected = PathBuf::from("/tmp/report.pdf");
        let uploads = core.on_file_drop(std::slice::from_ref(&expected), now);
        assert!(matches!(uploads.as_slice(), [Transfer::Upload(p)] if p == &expected));
        assert!(core.direct_surface_placement(vp, now).is_some());
    }

    #[tokio::test]
    async fn every_dropped_file_is_queued_when_the_queue_is_shorter_than_the_drop() {
        let (files, mut queue) = tokio::sync::mpsc::channel(32);
        let paths: Vec<PathBuf> = (0..40).map(|n| format!("/tmp/{n}.dat").into()).collect();
        let now = Instant::now();
        let mut core = SessionCore::new("Studio Linux");
        assert!(core.on_file_drop(&paths, now).is_empty());
        assert_eq!(
            core.active_toast(now),
            Some(("会话尚未建立，文件未发送", true))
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

    #[test]
    fn silent_paste_pulses_fab_without_yielding_direct_surface_while_toasts_yield_and_expire() {
        let t0 = Instant::now();
        let win = windowed_viewport();
        let mut core = SessionCore::new("Studio Linux");
        core.on_ready(false);
        core.on_frame(800, 600);

        // Silent Ctrl+V progress and completion pulse the FAB dot without yielding direct video.
        let (Some(paste_id), _) = core.begin_clipboard_push(true).unwrap() else {
            panic!("expected paste token");
        };
        core.on_transfer_progress("clipboard.txt".into(), 15, 15, true, t0);
        let p = core.direct_surface_placement(win, t0).unwrap();
        assert_eq!(p.fab_overlay.unwrap().status_rgb, PALETTE.status_online_fg);
        assert!(core.on_clipboard_ready(paste_id, true, t0));
        assert!(core.direct_surface_placement(win, t0).is_some());
        assert_eq!(
            core.next_wake_at(t0),
            Some(t0 + Duration::from_millis(1500))
        );

        // Large silent clipboard payloads yield during transfer and immediately resume on ready.
        let (Some(big_id), _) = core.begin_clipboard_push(true).unwrap() else {
            panic!("expected paste token");
        };
        core.on_transfer_progress("image.png".into(), 512 * 1024, 512 * 1024, true, t0);
        assert!(core.direct_surface_placement(win, t0).is_none());
        assert!(core.on_clipboard_ready(big_id, true, t0));
        assert!(core.direct_surface_placement(win, t0).is_some());

        // Explicit corner toast yields direct surface until its 3.5s TTL expires.
        core.show_toast("传输完成", false, t0);
        assert!(core.direct_surface_placement(win, t0).is_none());
        assert!(
            core.direct_surface_placement(win, t0 + Duration::from_millis(3499))
                .is_none()
        );

        let deadline = t0 + Duration::from_millis(3500);
        assert!(core.tick(deadline));
        assert_eq!(core.active_toast(deadline), None);
        assert!(core.direct_surface_placement(win, deadline).is_some());
    }

    #[test]
    fn a_failed_transfer_stays_readable_while_the_next_file_is_already_moving() {
        let t0 = Instant::now();
        let mut core = SessionCore::new("Studio Linux");
        core.on_ready(false);
        core.on_transfer_progress("a.pdf".into(), 5, 10, true, t0);
        assert_eq!(core.visible_progress(t0).unwrap().name, "a.pdf");

        core.on_transfer_error("无法读取 a.pdf".into(), t0);
        core.on_transfer_progress("b.pdf".into(), 1, 10, true, t0);
        assert_eq!(core.active_toast(t0), Some(("无法读取 a.pdf", true)));
        assert!(core.visible_progress(t0).is_none());

        let later = t0 + Duration::from_secs(4);
        core.tick(later);
        assert_eq!(core.visible_progress(later).unwrap().name, "b.pdf");
    }

    #[test]
    fn free_form_fab_drag_clamps_across_resizes_and_stepped_popovers_arbitrate_direct_surface() {
        let t0 = Instant::now();
        let full = fullscreen_viewport();
        let win = windowed_viewport();
        let mut core = SessionCore::new("Studio Linux");
        core.on_ready(false);
        core.on_frame(1920, 1080);

        // Performance bar defaults OFF; toggling it yields direct surface cleanly.
        assert!(!core.is_perf_bar_visible());
        assert!(
            core.direct_surface_placement(full, t0)
                .unwrap()
                .fab_overlay
                .unwrap()
                .fullscreen_quiet
        );
        core.toggle_perf_bar();
        assert!(core.is_perf_bar_visible());
        assert!(core.direct_surface_placement(full, t0).is_none());
        core.toggle_perf_bar();
        assert!(core.direct_surface_placement(full, t0).is_some());

        // Clicking FAB opens ONLY the compact menu; feature popovers are mutually exclusive.
        core.toggle_menu();
        assert_eq!(core.overlay(), SessionOverlay::Menu { popover: None });
        assert!(core.direct_surface_placement(win, t0).is_none());
        assert!(!core.toggle_popover(SessionPopover::Keys));
        assert_eq!(
            core.overlay(),
            SessionOverlay::Menu {
                popover: Some(SessionPopover::Keys)
            }
        );
        assert!(!core.toggle_popover(SessionPopover::Clipboard));
        assert_eq!(
            core.overlay(),
            SessionOverlay::Menu {
                popover: Some(SessionPopover::Clipboard)
            }
        );
        assert!(core.toggle_popover(SessionPopover::Files));
        assert_eq!(
            core.overlay(),
            SessionOverlay::Menu {
                popover: Some(SessionPopover::Files)
            }
        );

        // Stepped Escape closes active feature popover first, then compact menu.
        assert!(core.dismiss_step());
        assert_eq!(core.overlay(), SessionOverlay::Menu { popover: None });
        assert!(core.dismiss_step());
        assert_eq!(core.overlay(), SessionOverlay::None);
        assert!(!core.dismiss_step());
        assert!(core.direct_surface_placement(win, t0).is_some());

        // Movement <= 4px is treated as a click (toggles menu, does not move FAB).
        core.begin_fab_press(point(25.0, 25.0), win);
        assert!(!core.update_fab_drag(point(28.0, 27.0), win));
        assert!(!core.is_dragging_fab());
        assert!(core.end_fab_press(point(28.0, 27.0), win));
        assert!(core.is_menu_open());
        assert_eq!(
            core.fab_origin(win),
            point(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN)
        );

        // Movement > 4px enters free-form drag, closes menu, preserves pointer offset, and clamps.
        core.begin_fab_press(point(25.0, 25.0), win);
        assert!(core.update_fab_drag(point(425.0, 285.0), win));
        assert!(core.is_dragging_fab());
        assert_eq!(core.overlay(), SessionOverlay::None);
        assert!(core.direct_surface_placement(win, t0).is_none());
        assert!(core.end_fab_press(point(425.0, 285.0), win));
        assert!(!core.is_dragging_fab());
        assert_eq!(core.fab_origin(win), point(412.0, 272.0));
        let moved = core
            .direct_surface_placement(win, t0)
            .unwrap()
            .fab_overlay
            .unwrap();
        assert_eq!((moved.x, moved.y), (412.0, 272.0));

        // Dragging past bottom-right corner clamps cleanly inside 8px margin.
        core.begin_fab_press(point(420.0, 280.0), win);
        assert!(core.update_fab_drag(point(1400.0, 1200.0), win));
        assert!(core.end_fab_press(point(1400.0, 1200.0), win));
        assert_eq!(
            core.fab_origin(win),
            point(
                800.0 - FAB_SIZE - EDGE_MARGIN,
                600.0 - FAB_SIZE - EDGE_MARGIN
            )
        );

        // Viewport shrink clamps fab_origin dynamically without losing bounds safety.
        let small = Viewport {
            width: 500.0,
            height: 400.0,
            ..win
        };
        assert_eq!(
            core.fab_origin(small),
            point(
                500.0 - FAB_SIZE - EDGE_MARGIN,
                400.0 - FAB_SIZE - EDGE_MARGIN
            )
        );
    }

    #[test]
    fn overlay_layout_flips_menu_and_popover_cleanly_across_corners_and_narrow_viewports() {
        let mut core = SessionCore::new("Studio Linux");
        core.toggle_menu();
        core.toggle_popover(SessionPopover::Files);

        for (vw, vh) in [(1280.0, 800.0), (780.0, 520.0), (420.0, 380.0)] {
            let vp = Viewport {
                width: vw,
                height: vh,
                scale_factor: 1.0,
                fullscreen: false,
                window_active: true,
            };
            let (pop_w, pop_h) = core.popover_estimated_size(Some(SessionPopover::Files));
            for (fx, fy) in [
                (8.0, 8.0),
                (vw * 0.5, 8.0),
                (vw - 20.0, 8.0),
                (8.0, vh - 20.0),
                (vw * 0.5, vh * 0.5),
                (vw - 20.0, vh - 20.0),
            ] {
                core.fab_pos = point(fx, fy);
                let layout = core.compute_overlay_layout(vp);
                assert!(layout.fab.x >= EDGE_MARGIN && layout.fab.x + FAB_SIZE <= vw - EDGE_MARGIN);
                assert!(layout.fab.y >= EDGE_MARGIN && layout.fab.y + FAB_SIZE <= vh - EDGE_MARGIN);
                assert!(
                    layout.menu.x >= EDGE_MARGIN && layout.menu.x + MENU_WIDTH <= vw - EDGE_MARGIN
                );
                assert!(
                    layout.menu.y >= EDGE_MARGIN
                        && layout.menu.y + MENU_EST_HEIGHT <= vh - EDGE_MARGIN
                );
                assert!(
                    layout.popover.x >= EDGE_MARGIN && layout.popover.x + pop_w <= vw - EDGE_MARGIN
                );
                assert!(
                    layout.popover.y >= EDGE_MARGIN && layout.popover.y + pop_h <= vh - EDGE_MARGIN
                );
            }
        }
    }

    #[test]
    fn zero_chrome_canvas_clamps_pointer_coordinates_and_tracks_held_buttons() {
        let mut core = SessionCore::new("Studio Linux");
        core.on_ready(false);
        core.on_frame(800, 400);

        // Full 800x600 zero-bar canvas centers 800x400 video at y = 100.
        let vp = windowed_viewport();
        assert_eq!(BAR_HEIGHT, 0.0);
        assert_eq!(
            core.canvas_area(vp),
            CanvasArea {
                x: 0.0,
                y: 100.0,
                width: 800.0,
                height: 400.0,
            }
        );

        assert!(matches!(
            core.pointer_move((-25.0, 40.0), vp),
            Some(Input::Move { x: 0, y: 0, seq: 1 })
        ));
        assert!(matches!(
            core.pointer_move((400.0, 300.0), vp),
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
            core.pointer_button((400.0, 300.0), PointerButton::Left, false, vp)
                .is_none()
        );
        assert!(matches!(
            core.pointer_button((400.0, 300.0), PointerButton::Left, true, vp),
            Some(Input::Button {
                button: 0,
                down: true,
                ..
            })
        ));
        assert!(matches!(
            core.pointer_button((400.0, 300.0), PointerButton::Left, false, vp),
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
    fn holding_a_key_the_session_menu_handled_does_not_repeat_into_the_remote() {
        let plain = KeyModifiers::default();
        let chord = KeyModifiers {
            control: true,
            shift: true,
            ..plain
        };
        let mut core = SessionCore::new("Studio Linux");
        core.on_ready(false);
        core.toggle_popover(SessionPopover::Keys);

        // X11 repeats arrive as fresh presses, Wayland repeats are marked as held.
        assert!(matches!(
            core.press_key("escape", plain, false),
            KeyPress::Handled
        ));
        assert_eq!(core.overlay(), SessionOverlay::Menu { popover: None });
        for held in [false, true, false, true] {
            assert!(matches!(
                core.press_key("escape", plain, held),
                KeyPress::Handled
            ));
        }
        assert_eq!(core.overlay(), SessionOverlay::Menu { popover: None });
        core.release_key("escape", plain);

        assert!(matches!(
            core.press_key("escape", plain, false),
            KeyPress::Handled
        ));
        assert_eq!(core.overlay(), SessionOverlay::None);
        core.release_key("escape", plain);
        let KeyPress::Remote(sent) = core.press_key("escape", plain, false) else {
            panic!("a new press with no menu open belongs to the remote");
        };
        assert!(matches!(sent.as_slice(), [Input::Key { code, down: true }] if code == "Escape"));
        let released = core.release_key("escape", plain);
        assert!(
            matches!(released.as_slice(), [Input::Key { code, down: false }] if code == "Escape")
        );

        assert!(matches!(
            core.press_key("m", chord, false),
            KeyPress::Handled
        ));
        assert!(matches!(
            core.press_key("m", chord, true),
            KeyPress::Handled
        ));
        assert!(matches!(
            core.press_key("m", chord, false),
            KeyPress::Handled
        ));
        assert!(core.is_perf_bar_visible());

        // Losing focus hides the release, so the next press counts as new.
        core.reset_inputs();
        core.press_key("m", chord, false);
        assert!(!core.is_perf_bar_visible());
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
    fn telemetry_health_thresholds_and_byte_formatting_render_tabular_units() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KiB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MiB");
        assert_eq!(format_bytes(3 * 1024 * 1024 * 1024), "3.00 GiB");
        assert_eq!(format_mbps(14_800), "14.8 Mbps");
        assert_eq!(decode_health_color(2.5), PALETTE.status_online_fg);
        assert_eq!(decode_health_color(12.0), PALETTE.status_warn_fg);
        assert_eq!(decode_health_color(22.0), PALETTE.danger_ghost_fg);
        assert_eq!(rtt_health_color(None), PALETTE.text_muted);
        assert_eq!(rtt_health_color(Some(8.0)), PALETTE.status_online_fg);
        assert_eq!(rtt_health_color(Some(42.0)), PALETTE.status_warn_fg);
        assert_eq!(rtt_health_color(Some(90.0)), PALETTE.danger_ghost_fg);
    }

    #[test]
    fn key_mapping_includes_system_and_navigation_keys() {
        assert_eq!(key_code("printscreen").as_deref(), Some("PrintScreen"));
        assert_eq!(key_code("capslock").as_deref(), Some("CapsLock"));
        assert_eq!(key_code("contextmenu").as_deref(), Some("ContextMenu"));
        assert_eq!(key_code("f12").as_deref(), Some("F12"));
    }
}
