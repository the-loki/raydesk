//! The state of one control session: input rules, overlay geometry, transfers and notices.

use super::picture::{Picture, Setting};
use crate::{
    surface::{CanvasArea, FabOverlay, SurfacePlacement},
    ui::{MENU_LINE, MENU_PADDING, MENU_ROW},
};
use gpui::{Modifiers, MouseButton, NavigationDirection, Point, Window, point};
use raydesk_client::{
    codec::Room,
    platform::Input,
    settings::Fit,
    viewer::{FileInfo, Transfer},
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

pub(crate) const FAB_SIZE: f32 = 30.0;
/// Follows the corners of the logo.
pub(crate) const FAB_RADIUS: f32 = FAB_SIZE * 9.0 / 64.0;
pub(crate) const FAB_DEFAULT_ORIGIN: f32 = 12.0;
pub(crate) const EDGE_MARGIN: f32 = 8.0;
pub(crate) const PERF_BAR_TOP: f32 = 2.0;
pub(crate) const PERF_BAR_HEIGHT: f32 = 24.0;
pub(crate) const OVERLAY_GAP: f32 = 8.0;
pub(crate) const MENU_WIDTH: f32 = 212.0;
/// The border and the padding of a menu, above and below its lines.
const MENU_FRAME: f32 = 2.0 * (1.0 + MENU_PADDING);
pub(crate) const MENU_FOOT: f32 = 36.0;
/// How many lines of a list are in sight before it scrolls.
pub(crate) const LIST_ROWS: usize = 7;
const TOAST_TTL: Duration = Duration::from_millis(3500);
const DRAG_THRESHOLD_PX: f32 = 4.0;

/// A list that opens beside its line of the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionPopover {
    Picture(Setting),
    Files,
    Clipboard,
    Keys,
}

/// One line of the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    Fullscreen,
    Info,
    SendFiles,
    Opens(SessionPopover),
    Disconnect,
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
    Back,
    Forward,
}

impl PointerButton {
    pub(crate) fn from_gpui(button: MouseButton) -> Option<Self> {
        match button {
            MouseButton::Left => Some(Self::Left),
            MouseButton::Middle => Some(Self::Middle),
            MouseButton::Right => Some(Self::Right),
            MouseButton::Navigate(NavigationDirection::Back) => Some(Self::Back),
            MouseButton::Navigate(NavigationDirection::Forward) => Some(Self::Forward),
        }
    }

    fn wire_code(self) -> u8 {
        match self {
            Self::Left => 0,
            Self::Middle => 1,
            Self::Right => 2,
            Self::Back => 3,
            Self::Forward => 4,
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
    /// From the first packet of a picture until its decoding starts.
    pub receive_ms: f32,
    pub decode_ms: f32,
    pub bitrate_kbps: u32,
    pub rtt_ms: Option<f32>,
}

/// How long keys wait behind a paste whose contents are still on their way.
const PASTE_WAIT: Duration = Duration::from_secs(2);
/// How long an application gets to fetch what it pastes before the next key.
const PASTE_PAUSE: Duration = Duration::from_millis(150);

/// A paste on its way, and the keys that come after it.
struct Paste {
    id: u64,
    state: PasteState,
    /// When its state ends.
    until: Instant,
    keys: Vec<Input>,
}

impl Paste {
    fn has_typed_keys(&self) -> bool {
        self.keys.iter().any(
            |event| matches!(event, Input::Key { code, .. } if !MODIFIERS.contains(&code.as_str())),
        )
    }
}

const MODIFIERS: [&str; 4] = ["ControlLeft", "ShiftLeft", "AltLeft", "MetaLeft"];

#[derive(PartialEq)]
enum PasteState {
    /// The contents may arrive any moment, so keys wait.
    Soon,
    /// The contents take long. Anything typed now goes ahead and ends the paste.
    Late,
    /// The application fetches the contents.
    Arrived,
}

pub(crate) struct SessionCore {
    name: String,
    pub(super) picture: Picture,
    dimensions: (u32, u32),
    /// Where the pointer was last.
    pointer: (f32, f32),
    /// Whether the mouse is captured, and how far it has moved that way since the session began.
    captured: bool,
    moved: (f64, f64),
    modifiers: KeyModifiers,
    seq: u32,
    scroll: (f32, f32),
    paste_id: u64,
    paste: Option<Paste>,
    /// Terminals paste with Shift held too.
    paste_shift: bool,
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
            picture: Picture::default(),
            dimensions: (0, 0),
            pointer: (0.0, 0.0),
            captured: false,
            moved: (0.0, 0.0),
            modifiers: KeyModifiers::default(),
            seq: 0,
            scroll: (0.0, 0.0),
            paste_id: 0,
            paste: None,
            paste_shift: false,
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

    /// From the capture on the host until the picture is decoded here, in milliseconds. Nothing
    /// while a part of it is unknown.
    pub(crate) fn total_delay(&self) -> Option<f32> {
        let StreamStats {
            receive_ms,
            decode_ms,
            rtt_ms,
            ..
        } = self.stats;
        Some(self.picture.report()?.delay_ms + rtt_ms? / 2.0 + receive_ms + decode_ms)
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

    /// The button steps back in full screen until someone reaches for it.
    pub(crate) fn fab_opacity(&self, viewport: Viewport) -> f32 {
        let wanted = self.is_menu_open() || self.fab_hovered || self.fab_dragging;
        if viewport.fullscreen && !wanted {
            0.42
        } else {
            1.0
        }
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
        let toast = self.toast.as_ref().map(|(_, _, expires_at)| *expires_at);
        let paste = self.paste.as_ref().map(|paste| paste.until);
        toast.into_iter().chain(paste).filter(|at| now < *at).min()
    }

    pub(crate) fn tick(&mut self, now: Instant) -> bool {
        self.toast
            .take_if(|(_, _, expires_at)| now >= *expires_at)
            .is_some()
    }

    pub(crate) fn on_transfer_progress(
        &mut self,
        name: String,
        transferred: u64,
        total: u64,
        upload: bool,
    ) {
        if self.silent_paste_pending && upload && total <= 256 * 1024 {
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

    /// Returns the keys that paste what has arrived.
    pub(crate) fn on_clipboard_ready(
        &mut self,
        id: u64,
        window_active: bool,
        now: Instant,
    ) -> Vec<Input> {
        self.silent_paste_pending = false;
        self.progress = None;
        self.toast = None;
        let Some(paste) = self.paste.as_mut().filter(|paste| paste.id == id) else {
            return Vec::new();
        };
        if !window_active {
            self.paste = None;
            return Vec::new();
        }
        paste.state = PasteState::Arrived;
        paste.until = now + PASTE_PAUSE;
        let shift = self.paste_shift.then_some("ShiftLeft");
        let held = || std::iter::once("ControlLeft").chain(shift);
        let mut out = vec![Input::Reset];
        out.extend(held().map(|code| key_input(code, true)));
        out.extend([key_input("KeyV", true), key_input("KeyV", false)]);
        out.extend(held().rev().map(|code| key_input(code, false)));
        out
    }

    /// What was copied there is newer than what is here, until the focus was elsewhere.
    pub(crate) fn on_remote_copied(&mut self, window_active: bool) {
        self.remote_copy |= window_active;
    }

    pub(crate) fn on_remote_emptied(&mut self) {
        self.remote_copy = false;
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

    /// Returns the keys that waited for a paste.
    pub(crate) fn on_transfer_error(&mut self, err: String, now: Instant) -> Vec<Input> {
        self.silent_paste_pending = false;
        self.progress = None;
        self.show_toast(err, true, now);
        self.give_up_paste()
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

    /// The lines of the menu, in groups with a hairline between them.
    pub(crate) fn menu(&self) -> [Vec<Entry>; 4] {
        let settings = self.picture.settings().into_iter();
        [
            vec![Entry::Fullscreen, Entry::Info],
            settings
                .map(|setting| Entry::Opens(SessionPopover::Picture(setting)))
                .collect(),
            vec![
                Entry::SendFiles,
                Entry::Opens(SessionPopover::Files),
                Entry::Opens(SessionPopover::Clipboard),
                Entry::Opens(SessionPopover::Keys),
            ],
            vec![Entry::Disconnect],
        ]
    }

    pub(crate) fn menu_height(&self) -> f32 {
        let groups = self.menu();
        let rows = groups.iter().map(Vec::len).sum::<usize>() as f32;
        MENU_FRAME + rows * MENU_ROW + groups.len() as f32 * MENU_LINE + MENU_FOOT
    }

    /// How far down the menu the line is that opens a list.
    fn offset(&self, popover: SessionPopover) -> f32 {
        let mut above = 0.0;
        for group in self.menu() {
            let found = group
                .iter()
                .position(|entry| *entry == Entry::Opens(popover));
            if let Some(row) = found {
                return above + row as f32 * MENU_ROW;
            }
            above += group.len() as f32 * MENU_ROW + MENU_LINE;
        }
        above
    }

    pub(crate) fn popover_size(&self, popover: SessionPopover) -> (f32, f32) {
        let rows = |count: usize| MENU_FRAME + count.min(LIST_ROWS) as f32 * MENU_ROW;
        match popover {
            SessionPopover::Picture(setting) => {
                let (choices, _) = self.picture.choices(setting);
                let width = if setting == Setting::Screen {
                    188.0
                } else {
                    136.0
                };
                (width, rows(choices.len()))
            }
            // The folder stands below the files.
            SessionPopover::Files => {
                let height = rows(self.items.len().max(1)) + MENU_LINE + MENU_ROW;
                (252.0, height)
            }
            SessionPopover::Clipboard => (176.0, rows(2)),
            SessionPopover::Keys => (152.0, rows(4)),
        }
    }

    /// Puts the menu beside its button and a list beside the line that opened it, on the right
    /// while there is room.
    pub(crate) fn compute_overlay_layout(&self, viewport: Viewport) -> OverlayLayout {
        let beside = |left: f32, width: f32, needed: f32| {
            let right = left + width + OVERLAY_GAP;
            let furthest = viewport.width - needed - EDGE_MARGIN;
            let x = if right <= furthest {
                right
            } else {
                left - OVERLAY_GAP - needed
            };
            x.clamp(EDGE_MARGIN, furthest.max(EDGE_MARGIN)).round()
        };
        let level = |top: f32, height: f32| {
            let lowest = viewport.height - height - EDGE_MARGIN;
            top.clamp(EDGE_MARGIN, lowest.max(EDGE_MARGIN)).round()
        };
        let fab = self.fab_origin(viewport);
        let menu = point(
            beside(fab.x, FAB_SIZE, MENU_WIDTH),
            level(fab.y, self.menu_height()),
        );
        let popover = self.active_popover().map_or(menu, |popover| {
            let (width, height) = self.popover_size(popover);
            point(
                beside(menu.x, MENU_WIDTH, width),
                level(menu.y + self.offset(popover), height),
            )
        });
        OverlayLayout { menu, popover }
    }

    pub(crate) fn fab_overlay(&self, viewport: Viewport) -> FabOverlay {
        let fab = self.fab_origin(viewport);
        FabOverlay {
            x: fab.x,
            y: fab.y,
            size: FAB_SIZE,
            radius: FAB_RADIUS,
            opacity: self.fab_opacity(viewport),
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

    /// What a picture needs to have at most to show as well as it can.
    pub(crate) fn room(&self, viewport: Viewport) -> Room {
        let fit = self.picture.kept().fit;
        if fit == Fit::Original {
            return Room::default();
        }
        let (width, height) = viewport.video_region();
        let pixels = |v: f32| (v * viewport.scale_factor).round() as u32;
        Room {
            width: pixels(width),
            height: pixels(height),
            stretch: fit == Fit::Stretch,
        }
    }

    pub(crate) fn canvas_area(&self, viewport: Viewport) -> CanvasArea {
        let (width, height) = viewport.video_region();
        let (x, y) = (
            self.dimensions.0.max(1) as f32,
            self.dimensions.1.max(1) as f32,
        );
        let (a, b) = match self.picture.kept().fit {
            Fit::Contain => {
                let ratio = (width / x).min(height / y);
                ((x * ratio).min(width), (y * ratio).min(height))
            }
            Fit::Stretch => (width, height),
            Fit::Original => (x / viewport.scale_factor, y / viewport.scale_factor),
        };
        // The edges of a larger picture come into sight where the pointer reaches those of the
        // window.
        let place = |room: f32, length: f32, pointer: f32| {
            let part = if length <= room {
                0.5
            } else {
                (pointer / room).clamp(0.0, 1.0)
            };
            (room - length) * part
        };
        CanvasArea {
            x: place(width, a, self.pointer.0),
            y: place(height, b, self.pointer.1),
            width: a,
            height: b,
        }
    }

    /// Whether the picture is larger than the window and moves with the pointer.
    pub(crate) fn follows_pointer(&self, viewport: Viewport) -> bool {
        let (width, height) = viewport.video_region();
        let area = self.canvas_area(viewport);
        area.width > width || area.height > height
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
            || self.drag_active
            || self.has_active_toast(now)
            || self.is_dragging_fab()
            || self.follows_pointer(viewport);
        if occluded {
            return None;
        }
        Some(SurfacePlacement {
            area: self.canvas_area(viewport),
            scale_factor: viewport.scale_factor,
            source: self.dimensions,
            fab_overlay: self.fab_overlay(viewport),
            reserved: self.reserved(),
        })
    }

    /// The height at the top that the window keeps for its performance bar.
    pub(crate) fn reserved(&self) -> f32 {
        if self.perf_bar_visible {
            PERF_BAR_TOP + PERF_BAR_HEIGHT
        } else {
            0.0
        }
    }

    /// How many rows of the picture the window shows itself. Of a direct picture, only those
    /// under the performance bar.
    pub(crate) fn window_rows(&self, viewport: Viewport, direct: bool) -> u32 {
        let rows = self.dimensions.1;
        if !direct {
            return rows;
        }
        let area = self.canvas_area(viewport);
        let part = (self.reserved() - area.y) / area.height.max(1.0);
        (part.clamp(0.0, 1.0) * rows as f32).ceil() as u32
    }

    pub(crate) fn map_coords(
        &mut self,
        pos: (f32, f32),
        viewport: Viewport,
    ) -> Option<(u16, u16, u32)> {
        if self.dimensions.0 == 0 || self.dimensions.1 == 0 {
            return None;
        }
        self.pointer = pos;
        let area = self.canvas_area(viewport);
        let coord =
            |v: f32, max: f32| ((v / max.max(1.0)).clamp(0.0, 1.0) * 65535.0).round() as u16;
        let x = coord(pos.0 - area.x, area.width);
        let y = coord(pos.1 - area.y, area.height);
        self.seq = self.seq.wrapping_add(1);
        Some((x, y, self.seq))
    }

    pub(crate) fn pointer_move(&mut self, pos: (f32, f32), viewport: Viewport) -> Option<Input> {
        // A game would turn its view after the pointer on its way to the menu.
        if self.captured || self.is_menu_open() && self.picture.captures_mouse() {
            return None;
        }
        let (x, y, seq) = self.map_coords(pos, viewport)?;
        self.ready.then_some(Input::Move { x, y, seq })
    }

    /// Whether the mouse has to be captured, as far as the session goes.
    pub(crate) fn wants_mouse(&self) -> bool {
        // The logo moves with the pointer while it is pressed.
        let is_free = self.is_menu_open() || self.is_fab_pressed();
        self.has_picture() && !is_free && self.picture.captures_mouse()
    }

    pub(crate) fn is_captured(&self) -> bool {
        self.captured
    }

    pub(crate) fn set_captured(&mut self, captured: bool) {
        self.captured = captured;
    }

    /// The sum of all movements of the captured mouse, which wraps around.
    fn steps(&self) -> (i32, i32) {
        (self.moved.0 as i64 as i32, self.moved.1 as i64 as i32)
    }

    pub(crate) fn mouse_moved(&mut self, by: (f64, f64)) -> Option<Input> {
        if !self.captured || !self.ready {
            return None;
        }
        let before = self.steps();
        self.moved.0 += by.0;
        self.moved.1 += by.1;
        let (x, y) = self.steps();
        if (x, y) == before {
            return None;
        }
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        Some(Input::MoveBy { x, y, seq })
    }

    pub(crate) fn pointer_button(
        &mut self,
        pos: (f32, f32),
        button: PointerButton,
        down: bool,
        viewport: Viewport,
    ) -> Option<Input> {
        let side = matches!(button, PointerButton::Back | PointerButton::Forward);
        if side && !self.picture.takes_full_mouse() {
            return None;
        }
        let (x, y, seq) = self.map_coords(pos, viewport)?;
        let code = button.wire_code();
        let bit = 1 << code;
        if down {
            self.held |= bit;
        } else if self.held & bit == 0 {
            return None;
        } else {
            self.held &= !bit;
        }
        if self.captured {
            let (x, y) = self.steps();
            return self.ready.then_some(Input::ButtonBy {
                x,
                y,
                seq,
                button: code,
                down,
            });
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
        if self.captured {
            return self.ready.then_some(Input::Wheel { dx, dy });
        }
        let (x, y, seq) = self.map_coords(pos, viewport)?;
        self.ready.then_some(Input::WheelAt { x, y, seq, dx, dy })
    }

    pub(crate) fn reset_inputs(&mut self) -> Option<Input> {
        self.scroll = (0.0, 0.0);
        self.paste = None;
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
        let pressed = [
            (old.control, next.control),
            (old.shift, next.shift),
            (old.alt, next.alt),
            (old.platform, next.platform),
        ];
        for (key, (a, b)) in MODIFIERS.into_iter().zip(pressed) {
            if a != b {
                out.push(key_input(key, b));
            }
        }
        out
    }

    pub(crate) fn is_local_paste(&self, key: &str, mods: KeyModifiers) -> bool {
        !self.remote_copy && mods.control && !mods.alt && key.eq_ignore_ascii_case("v")
    }

    pub(crate) fn key_event(&mut self, key: &str, mods: KeyModifiers, down: bool) -> Vec<Input> {
        if self.is_local_paste(key, mods) {
            return Vec::new();
        }
        if down && mods.control && !mods.alt && matches!(key, "c" | "C" | "x") {
            self.remote_copy = true;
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
        if !self.is_local_paste(key, mods) {
            return KeyPress::Remote(self.key_event(key, mods, true));
        }
        match &self.paste {
            Some(paste) if paste.state == PasteState::Late => KeyPress::Handled,
            // These are still the newest contents, so only the shortcut comes again.
            Some(paste) if paste.state == PasteState::Soon || paste.has_typed_keys() => {
                let mut out = self.sync_modifiers(mods);
                out.extend([key_input("KeyV", true), key_input("KeyV", false)]);
                KeyPress::Remote(out)
            }
            _ if held => KeyPress::Handled,
            _ => {
                self.paste_shift = mods.shift;
                KeyPress::Paste
            }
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

    pub(crate) fn begin_paste(&mut self, now: Instant) -> Option<(u64, Vec<Input>)> {
        if !self.ready {
            return None;
        }
        self.silent_paste_pending = true;
        let reset = self.reset_inputs().into_iter().collect();
        self.paste_id = self.paste_id.wrapping_add(1);
        self.paste = Some(Paste {
            id: self.paste_id,
            state: PasteState::Soon,
            until: now + PASTE_WAIT,
            keys: Vec::new(),
        });
        Some((self.paste_id, reset))
    }

    /// Keeps keys behind a paste that is still on its way. A click may change where the paste would
    /// go, so it goes ahead instead of it.
    pub(crate) fn in_order(&mut self, event: Input) -> Vec<Input> {
        let Some(paste) = &mut self.paste else {
            return vec![event];
        };
        let mut out = match event {
            Input::Key { down, .. } if down || !paste.keys.is_empty() => {
                if paste.state != PasteState::Late {
                    paste.keys.push(event);
                    return Vec::new();
                }
                self.give_up_paste()
            }
            Input::Button { down: true, .. } | Input::ButtonBy { down: true, .. } => {
                self.give_up_paste()
            }
            _ => Vec::new(),
        };
        out.push(event);
        out
    }

    /// The keys that waited long enough. Another paste among them makes the rest wait again.
    pub(crate) fn overdue_keys(&mut self, now: Instant) -> Vec<Input> {
        let Some(paste) = self.paste.as_mut().filter(|paste| now >= paste.until) else {
            return Vec::new();
        };
        if paste.state != PasteState::Arrived {
            paste.state = PasteState::Late;
            return match paste.keys.is_empty() {
                true => Vec::new(),
                false => self.give_up_paste(),
            };
        }
        let again = paste
            .keys
            .iter()
            .position(|event| matches!(event, Input::Key { code, down: false } if code == "KeyV"));
        match again {
            Some(at) if at + 1 < paste.keys.len() => {
                paste.until = now + PASTE_PAUSE;
                paste.keys.drain(..=at).collect()
            }
            _ => self.give_up_paste(),
        }
    }

    /// Returns the keys behind the paste. If its contents have not arrived, its repetitions would
    /// paste old ones and are left out.
    fn give_up_paste(&mut self) -> Vec<Input> {
        let Some(mut paste) = self.paste.take() else {
            return Vec::new();
        };
        if paste.state != PasteState::Arrived {
            let mut control = false;
            paste.keys.retain(|event| match event {
                Input::Key { code, down } if code == "ControlLeft" => {
                    control = *down;
                    true
                }
                Input::Key { code, .. } => !(control && code == "KeyV"),
                _ => true,
            });
        }
        paste.keys
    }

    pub(crate) fn complete_combo(&mut self, label_name: &str, now: Instant) {
        self.modifiers = KeyModifiers::default();
        self.paste = None;
        self.overlay = SessionOverlay::None;
        self.show_toast(t!("transfer.sent", name = label_name), false, now);
    }
}

fn key_input(code: &str, down: bool) -> Input {
    Input::Key {
        code: code.to_owned(),
        down,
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
