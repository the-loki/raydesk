//! The state of one control session: input rules, overlay geometry, transfers and notices.

use crate::{
    surface::{CanvasArea, FabOverlay, SurfacePlacement},
    theme::PALETTE,
};
use gpui::{Modifiers, MouseButton, Point, Window, point};
use raydesk_client::{
    platform::Input,
    viewer::{FileInfo, Transfer},
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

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
    pub(crate) fn from_gpui(button: MouseButton) -> Option<Self> {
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
}

impl Viewport {
    pub(crate) fn from_window(w: &Window) -> Self {
        let size = w.viewport_size();
        Self {
            width: f32::from(size.width),
            height: f32::from(size.height),
            scale_factor: w.scale_factor(),
            fullscreen: w.is_fullscreen(),
        }
    }

    fn video_region(self) -> (f32, f32) {
        (self.width.max(1.0), self.height.max(1.0))
    }
}

#[derive(Clone, Debug)]
pub(crate) struct TransferProgress {
    pub name: String,
    pub transferred: u64,
    pub total: u64,
    pub upload: bool,
}

/// One second of picture statistics as shown in the performance bar.
#[derive(Clone, Debug, Default)]
pub(crate) struct StreamStats {
    pub decoder: &'static str,
    pub fps: u32,
    pub decode_ms: f32,
    pub bitrate_kbps: u32,
    pub rtt_ms: Option<f32>,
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
    stats: StreamStats,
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
            stats: StreamStats::default(),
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

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn is_ready(&self) -> bool {
        self.ready
    }

    pub(crate) fn is_relayed(&self) -> bool {
        self.relay
    }

    pub(crate) fn has_picture(&self) -> bool {
        self.ready && self.dimensions.0 > 0 && self.dimensions.1 > 0
    }

    pub(crate) fn dimensions(&self) -> (u32, u32) {
        self.dimensions
    }

    pub(crate) fn stats(&self) -> &StreamStats {
        &self.stats
    }

    pub(crate) fn inbox(&self) -> &[FileInfo] {
        &self.items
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

    pub(crate) fn is_fab_hovered(&self) -> bool {
        self.fab_hovered
    }

    pub(crate) fn set_fab_hovered(&mut self, hovered: bool) -> bool {
        std::mem::replace(&mut self.fab_hovered, hovered) != hovered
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

    pub(crate) fn on_stats(&mut self, stats: StreamStats, dimensions: (u32, u32)) {
        self.stats = stats;
        if dimensions.0 > 0 && dimensions.1 > 0 && self.dimensions.0 == 0 {
            self.dimensions = dimensions;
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

    pub(crate) fn on_inbox_items(&mut self, items: Vec<FileInfo>) {
        self.items = items;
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
            self.show_toast(t!("transfer.not_connected"), true, now);
            return Vec::new();
        }
        paths.iter().cloned().map(Transfer::Upload).collect()
    }

    pub(crate) fn video_viewport_pixels(viewport: Viewport) -> (u32, u32) {
        let (width, height) = viewport.video_region();
        let pixels = |v: f32| (v * viewport.scale_factor).round() as u32;
        (pixels(width), pixels(height))
    }

    pub(crate) fn canvas_area(&self, viewport: Viewport) -> CanvasArea {
        let (width, height) = viewport.video_region();
        let (x, y) = self.dimensions;
        let ratio = (width / x.max(1) as f32).min(height / y.max(1) as f32);
        let (a, b) = (x as f32 * ratio, y as f32 * ratio);
        CanvasArea {
            x: (width - a) * 0.5,
            y: (height - b) * 0.5,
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
        self.show_toast(t!("transfer.sent", name = label_name), false, now);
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
mod tests;
