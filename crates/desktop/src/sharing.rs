use super::*;
use raydesk_client::{
    api::{Machine, machine_path},
    host::{HostEvent, HostOptions, serve_once},
};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};

pub(super) const CONSENT_COOLDOWN: Duration = Duration::from_millis(1000);
pub(super) const CONSENT_TIMEOUT: Duration = Duration::from_secs(60);
pub(super) const FILE_NOTICE_TTL: Duration = Duration::from_secs(10);
const CLEAN_RECONNECT_DELAY: Duration = Duration::from_millis(350);
const ERROR_RECONNECT_DELAY: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RailDotTone {
    Enrolled,
    SharingOnline,
    SharingUnattendedIdle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PillTone {
    ActiveController,
    UnattendedStandby,
    ManualStandby,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FileToastView {
    pub name: String,
    pub formatted_size: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PillView {
    pub title: &'static str,
    pub width: f32,
    pub height: f32,
    pub tone: PillTone,
    pub label: String,
    pub file_toast: Option<FileToastView>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ConsentView {
    pub id: u64,
    pub title: &'static str,
    pub width: f32,
    pub height: f32,
    pub user: String,
    pub organization: String,
    pub remaining_secs: u64,
    pub cooldown_complete: bool,
    pub approve_label: &'static str,
    pub decline_label: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum MainSharingView {
    Unenrolled {
        status: String,
    },
    ConfirmUnpair {
        id: i64,
        organization: String,
        inbox: PathBuf,
    },
    Standby {
        id: i64,
        organization: String,
        fps: u32,
        mbps: u32,
        unattended: bool,
        inbox: PathBuf,
        status: String,
    },
    Live {
        id: i64,
        organization: String,
        fps: u32,
        mbps: u32,
        inbox: PathBuf,
        live_summary: String,
        consent: Option<ConsentView>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SharingProjection {
    pub rail_dot: Option<RailDotTone>,
    pub main_page: MainSharingView,
    pub pill_window: Option<PillView>,
    pub consent_window: Option<ConsentView>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ConsentDecision {
    pub id: u64,
    pub allow: bool,
}

#[derive(Clone, Debug)]
struct PendingRequest {
    id: u64,
    user: String,
    requested_at: Instant,
}

#[derive(Clone, Debug)]
struct ReceivedFileNotice {
    name: String,
    bytes: u64,
    path: PathBuf,
    expires_at: Instant,
}

pub(crate) struct HostSharingCore {
    machine: Option<Arc<Machine>>,
    options: HostOptions,
    active: bool,
    confirm_remove: bool,
    status: String,
    controller: Option<String>,
    pending: Option<PendingRequest>,
    recent_file: Option<ReceivedFileNotice>,
    next_request_id: u64,
}

impl HostSharingCore {
    pub(crate) fn new(machine: Option<Arc<Machine>>, status: String) -> Self {
        Self {
            machine,
            options: HostOptions::default(),
            active: false,
            confirm_remove: false,
            status,
            controller: None,
            pending: None,
            recent_file: None,
            next_request_id: 0,
        }
    }

    pub(crate) fn machine(&self) -> Option<&Arc<Machine>> {
        self.machine.as_ref()
    }

    pub(crate) fn set_machine(&mut self, machine: Option<Arc<Machine>>) {
        self.machine = machine;
    }

    pub(crate) fn options(&self) -> &HostOptions {
        &self.options
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active
    }

    pub(crate) fn is_confirming_remove(&self) -> bool {
        self.confirm_remove
    }

    pub(crate) fn has_pending_consent(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn set_status(&mut self, status: impl Into<String>) {
        self.status = status.into();
    }

    pub(crate) fn clear_status(&mut self) {
        self.status.clear();
    }

    pub(crate) fn set_video_preset(&mut self, fps: u32, mbps: u32) {
        if !self.active {
            self.options.fps = fps;
            self.options.mbps = mbps;
        }
    }

    pub(crate) fn toggle_unattended(&mut self) {
        if !self.active {
            self.options.unattended = !self.options.unattended;
        }
    }

    pub(crate) fn set_confirm_remove(&mut self, confirm: bool) {
        if !self.active {
            self.confirm_remove = confirm;
        }
    }

    pub(crate) fn finish_unpair(&mut self, error: Option<String>) {
        if let Some(err) = error {
            self.status = format!("无法解除配对：{err}");
        } else {
            self.machine = None;
            self.status.clear();
        }
        self.confirm_remove = false;
        self.options = HostOptions::default();
    }

    pub(crate) fn start_sharing(&mut self) -> bool {
        if self.active || self.confirm_remove || self.machine.is_none() {
            return false;
        }
        self.active = true;
        self.status.clear();
        self.controller = None;
        self.pending = None;
        true
    }

    pub(crate) fn stop_sharing(&mut self) -> Option<ConsentDecision> {
        let canceled = self.pending.take().map(|p| ConsentDecision {
            id: p.id,
            allow: false,
        });
        self.active = false;
        self.controller = None;
        self.recent_file = None;
        self.status.clear();
        self.options.unattended = false;
        canceled
    }

    pub(crate) fn on_host_ready(&mut self) {
        self.controller = None;
        self.status.clear();
    }

    pub(crate) fn on_consent_requested(&mut self, user: String, now: Instant) -> u64 {
        self.next_request_id = self.next_request_id.wrapping_add(1);
        let id = self.next_request_id;
        self.pending = Some(PendingRequest {
            id,
            user,
            requested_at: now,
        });
        id
    }

    pub(crate) fn on_session_active(&mut self, user: String) {
        self.pending = None;
        self.controller = Some(user);
    }

    pub(crate) fn on_file_received(
        &mut self,
        name: String,
        bytes: u64,
        path: PathBuf,
        now: Instant,
    ) {
        self.recent_file = Some(ReceivedFileNotice {
            name,
            bytes,
            path,
            expires_at: now + FILE_NOTICE_TTL,
        });
    }

    pub(crate) fn on_connection_ended(&mut self, error: Option<String>) -> Duration {
        self.pending = None;
        self.controller = None;
        match error {
            None => {
                self.status.clear();
                CLEAN_RECONNECT_DELAY
            }
            Some(err) => {
                self.status = format!("{err} · 5s 后重试");
                ERROR_RECONNECT_DELAY
            }
        }
    }

    pub(crate) fn decide_click(&mut self, allow: bool) -> Option<ConsentDecision> {
        let pending = self.pending.take()?;
        Some(ConsentDecision {
            id: pending.id,
            allow,
        })
    }

    pub(crate) fn decide_key(&mut self, key: &str, now: Instant) -> Option<ConsentDecision> {
        let pending = self.pending.as_ref()?;
        let elapsed = now.saturating_duration_since(pending.requested_at);
        let allow = match key {
            "escape" => false,
            "enter" | "space" | " " if elapsed >= CONSENT_COOLDOWN => true,
            _ => return None,
        };
        let id = pending.id;
        self.pending = None;
        Some(ConsentDecision { id, allow })
    }

    pub(crate) fn tick(&mut self, now: Instant) -> Option<ConsentDecision> {
        if self
            .recent_file
            .as_ref()
            .is_some_and(|f| now >= f.expires_at)
        {
            self.recent_file = None;
        }
        if let Some(pending) = &self.pending
            && now.saturating_duration_since(pending.requested_at) >= CONSENT_TIMEOUT
        {
            let id = pending.id;
            self.pending = None;
            return Some(ConsentDecision { id, allow: false });
        }
        None
    }

    pub(crate) fn next_wake_at(&self, now: Instant) -> Option<Instant> {
        let mut earliest: Option<Instant> = None;
        let mut consider = |candidate: Instant| {
            earliest = Some(match earliest {
                Some(prev) => prev.min(candidate),
                None => candidate,
            });
        };
        if self.active {
            if let Some(file) = &self.recent_file
                && now < file.expires_at
            {
                consider(file.expires_at);
            }
            if let Some(pending) = &self.pending {
                let timeout_at = pending.requested_at + CONSENT_TIMEOUT;
                if now >= timeout_at {
                    consider(now);
                } else {
                    consider(timeout_at);
                    let cooldown_at = pending.requested_at + CONSENT_COOLDOWN;
                    if now < cooldown_at {
                        consider(cooldown_at);
                    }
                    let elapsed_secs = now
                        .saturating_duration_since(pending.requested_at)
                        .as_secs();
                    let next_second =
                        pending.requested_at + Duration::from_secs(elapsed_secs.saturating_add(1));
                    consider(next_second);
                }
            }
        }
        earliest
    }

    fn build_consent_view(&self, now: Instant) -> Option<ConsentView> {
        if !self.active {
            return None;
        }
        let pending = self.pending.as_ref()?;
        let elapsed = now.saturating_duration_since(pending.requested_at);
        let remaining_secs = CONSENT_TIMEOUT
            .saturating_sub(elapsed)
            .as_millis()
            .div_ceil(1000) as u64;
        let cooldown_complete = elapsed >= CONSENT_COOLDOWN;
        let organization = self
            .machine
            .as_ref()
            .map(|m| m.enrollment.organization.clone())
            .unwrap_or_else(|| "当前组织".into());
        Some(ConsentView {
            id: pending.id,
            title: "Raydesk 授权",
            width: CONSENT_WIDTH,
            height: CONSENT_HEIGHT,
            user: pending.user.clone(),
            organization,
            remaining_secs,
            cooldown_complete,
            approve_label: if cooldown_complete {
                "允许 Enter"
            } else {
                "允许连接"
            },
            decline_label: "拒绝 Esc",
        })
    }

    fn build_pill_view(&self, now: Instant) -> Option<PillView> {
        if !self.active {
            return None;
        }
        let file_toast = self
            .recent_file
            .as_ref()
            .filter(|f| now < f.expires_at)
            .map(|f| FileToastView {
                name: f.name.clone(),
                formatted_size: format_bytes(f.bytes),
                path: f.path.clone(),
            });
        let (tone, label) = if let Some(user) = &self.controller {
            (PillTone::ActiveController, format!("{user} 控制中"))
        } else if self.options.unattended {
            (
                PillTone::UnattendedStandby,
                format!("无值守 · {}fps", self.options.fps),
            )
        } else {
            (
                PillTone::ManualStandby,
                format!("共享待命 · {}fps", self.options.fps),
            )
        };
        let height = if file_toast.is_some() {
            PILL_EXPANDED_HEIGHT
        } else {
            PILL_HEIGHT
        };
        Some(PillView {
            title: "Raydesk 共享",
            width: PILL_WIDTH,
            height,
            tone,
            label,
            file_toast,
        })
    }

    pub(crate) fn projection(&self, now: Instant) -> SharingProjection {
        let rail_dot = if self.active {
            Some(if self.options.unattended && self.controller.is_none() {
                RailDotTone::SharingUnattendedIdle
            } else {
                RailDotTone::SharingOnline
            })
        } else if self.machine.is_some() {
            Some(RailDotTone::Enrolled)
        } else {
            None
        };

        let consent = self.build_consent_view(now);
        let pill_window = self.build_pill_view(now);

        let main_page = match &self.machine {
            None => MainSharingView::Unenrolled {
                status: self.status.clone(),
            },
            Some(machine) => {
                let id = machine.enrollment.id;
                let organization = machine.enrollment.organization.clone();
                let inbox = self.options.inbox.clone();
                if self.confirm_remove {
                    MainSharingView::ConfirmUnpair {
                        id,
                        organization,
                        inbox,
                    }
                } else if self.active {
                    let live_summary = if let Some(user) = &self.controller {
                        format!("{user} 控制中 · {} FPS", self.options.fps)
                    } else {
                        format!("等待接入 · {} FPS", self.options.fps)
                    };
                    MainSharingView::Live {
                        id,
                        organization,
                        fps: self.options.fps,
                        mbps: self.options.mbps,
                        inbox,
                        live_summary,
                        consent: consent.clone(),
                    }
                } else {
                    MainSharingView::Standby {
                        id,
                        organization,
                        fps: self.options.fps,
                        mbps: self.options.mbps,
                        unattended: self.options.unattended,
                        inbox,
                        status: self.status.clone(),
                    }
                }
            }
        };

        SharingProjection {
            rail_dot,
            main_page,
            pill_window,
            consent_window: consent,
        }
    }
}

pub(crate) struct Sharing {
    name: Entity<Field>,
    code: Entity<Field>,
    pub(crate) core: HostSharingCore,
    pending_reply: Option<(u64, oneshot::Sender<bool>)>,
    task: Option<Task<()>>,
    wake_timer: Option<Task<()>>,
    scheduled_wake: Option<Instant>,
    pill_window: Option<AnyWindowHandle>,
    consent_window: Option<(u64, AnyWindowHandle)>,
}

impl Sharing {
    pub fn new(cx: &mut App) -> Self {
        let name = Field::new_styled(
            "本机名称",
            "Studio Linux",
            String::new(),
            false,
            false,
            false,
            cx,
        );
        let code = Field::new_styled(
            "配对码",
            "一次性配对码",
            String::new(),
            false,
            true,
            false,
            cx,
        );
        let result = machine_path().and_then(|path| {
            if path.try_exists()? {
                Ok(Some(Arc::new(Machine::load(&path)?)))
            } else {
                Ok(None)
            }
        });
        let (machine, status) = match result {
            Ok(machine) => (machine, String::new()),
            Err(e) => (None, e.to_string()),
        };
        Self {
            name,
            code,
            core: HostSharingCore::new(machine, status),
            pending_reply: None,
            task: None,
            wake_timer: None,
            scheduled_wake: None,
            pill_window: None,
            consent_window: None,
        }
    }

    pub fn is_active(&self) -> bool {
        self.core.is_active()
    }

    pub fn rail_dot(&self, pal: &Palette) -> Option<u32> {
        match self.core.projection(Instant::now()).rail_dot {
            Some(RailDotTone::SharingUnattendedIdle) => Some(pal.status_warn_fg),
            Some(RailDotTone::SharingOnline) => Some(pal.status_online_fg),
            Some(RailDotTone::Enrolled) => Some(pal.accent_primary),
            None => None,
        }
    }

    fn deliver_decision(&mut self, decision: ConsentDecision) {
        if self
            .pending_reply
            .as_ref()
            .is_some_and(|(id, _)| *id == decision.id)
            && let Some((_, reply)) = self.pending_reply.take()
        {
            let _ = reply.send(decision.allow);
        }
    }
}

fn floating_bounds(
    width: f32,
    height: f32,
    top_margin: f32,
    right_margin: f32,
    cx: &App,
) -> Bounds<Pixels> {
    if let Some(display) = cx.primary_display() {
        let b = display.bounds();
        let x = (b.right() - px(width + right_margin)).max(b.left());
        let y = b.top() + px(top_margin);
        Bounds::new(point(x, y), size(px(width), px(height)))
    } else {
        Bounds::centered(None, size(px(width), px(height)), cx)
    }
}

async fn open_floating_window_async<V: Render + 'static>(
    title: &'static str,
    _namespace: &'static str,
    (width, height): (f32, f32),
    (top_margin, right_margin): (f32, f32),
    cx: &mut AsyncApp,
    build: impl Fn(&mut Window, &mut Context<V>) -> V + Clone + 'static,
) -> Option<AnyWindowHandle> {
    let bounds = cx.update(|cx| floating_bounds(width, height, top_margin, right_margin, cx));
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        let layer_opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            kind: WindowKind::LayerShell(layer_shell::LayerShellOptions {
                namespace: _namespace.into(),
                layer: layer_shell::Layer::Overlay,
                anchor: layer_shell::Anchor::TOP | layer_shell::Anchor::RIGHT,
                exclusive_zone: Some(px(0.)),
                exclusive_edge: None,
                margin: Some((px(top_margin), px(right_margin), px(0.), px(0.))),
                keyboard_interactivity: layer_shell::KeyboardInteractivity::OnDemand,
            }),
            window_background: WindowBackgroundAppearance::Transparent,
            window_decorations: Some(WindowDecorations::Client),
            app_id: Some("org.raydesk.Raydesk".into()),
            is_resizable: false,
            ..Default::default()
        };
        let build_clone = build.clone();
        let task = cx.update(|cx| {
            cx.open_window(layer_opts, move |w, cx| {
                w.set_window_title(title);
                cx.new(|cx| build_clone(w, cx))
            })
        });
        if let Ok(handle) = task.await {
            return Some(handle.into());
        }
    }

    #[cfg(target_os = "windows")]
    let kind = WindowKind::PopUp;
    #[cfg(not(target_os = "windows"))]
    let kind = WindowKind::Floating;

    let fallback_opts = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        kind,
        window_background: WindowBackgroundAppearance::Transparent,
        window_decorations: Some(WindowDecorations::Client),
        app_id: Some("org.raydesk.Raydesk".into()),
        is_resizable: false,
        ..Default::default()
    };
    let task = cx.update(|cx| {
        cx.open_window(fallback_opts, move |w, cx| {
            w.set_window_title(title);
            cx.new(|cx| build(w, cx))
        })
    });
    task.await.ok().map(Into::into)
}

fn close_window_handle(handle: AnyWindowHandle, cx: &mut Context<Desk>) {
    if cx
        .update_window(handle, |_, w, _| {
            w.remove_window();
        })
        .is_err()
    {
        cx.spawn(async move |_, cx| {
            let _ = cx.update_window(handle, |_, w, _| {
                w.remove_window();
            });
        })
        .detach();
    }
}

fn close_aux_window(slot: &mut Option<AnyWindowHandle>, cx: &mut Context<Desk>) {
    if let Some(handle) = slot.take() {
        close_window_handle(handle, cx);
    }
}

fn close_consent_slot(slot: &mut Option<(u64, AnyWindowHandle)>, cx: &mut Context<Desk>) {
    if let Some((_, handle)) = slot.take() {
        close_window_handle(handle, cx);
    }
}

fn drag_grip(id: &'static str, child: impl IntoElement) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_move()
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(MouseButton::Left, |_, w, _| {
            w.start_window_move();
        })
        .child(child)
}

struct SharingPillWindow {
    desk: Entity<Desk>,
    focus: FocusHandle,
}

impl SharingPillWindow {
    fn new(desk: Entity<Desk>, cx: &mut Context<Self>) -> Self {
        cx.observe(&desk, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify())
            .detach();
        Self {
            desk,
            focus: cx.focus_handle(),
        }
    }
}

impl Render for SharingPillWindow {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = palette(cx);
        let csd = matches!(w.window_decorations(), Decorations::Client { .. })
            || cfg!(target_os = "windows");
        let pill = self
            .desk
            .read(cx)
            .sharing
            .core
            .projection(Instant::now())
            .pill_window
            .unwrap_or(PillView {
                title: "Raydesk 共享",
                width: PILL_WIDTH,
                height: PILL_HEIGHT,
                tone: PillTone::ManualStandby,
                label: String::new(),
                file_toast: None,
            });

        if (f32::from(w.viewport_size().height) - pill.height).abs() > 1.5 {
            w.resize(size(px(pill.width), px(pill.height)));
        }

        let (dot_color, border_col) = match pill.tone {
            PillTone::ActiveController => (pal.status_online_fg, pal.status_online_fg),
            PillTone::UnattendedStandby => (pal.status_warn_fg, pal.border_strong),
            PillTone::ManualStandby => (pal.accent_primary, pal.border_strong),
        };

        let desk_for_open = self.desk.clone();
        let desk_for_stop = self.desk.clone();
        let desk_for_key = self.desk.clone();
        let main_hover = pal.bg_surface_2_hover;
        let stop_hover = pal.danger_solid_hover;

        let top_row = row()
            .w_full()
            .h(px(24.))
            .justify_between()
            .gap(px(5.))
            .child(
                drag_grip(
                    "pill-drag",
                    row()
                        .min_w_0()
                        .flex_1()
                        .gap(px(5.))
                        .child(icon("icon/grip.svg", 11., pal.text_muted))
                        .child(div().size(px(6.)).rounded_full().bg(rgb(dot_color)))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(pal.text_primary))
                                .truncate()
                                .child(pill.label),
                        ),
                )
                .min_w_0()
                .flex_1(),
            )
            .child(
                row()
                    .flex_none()
                    .gap(px(4.))
                    .child(
                        div()
                            .id("pill-main")
                            .role(Role::Button)
                            .aria_label("主窗口")
                            .w(px(38.))
                            .h(px(21.))
                            .rounded(px(5.))
                            .bg(rgb(pal.bg_surface_2))
                            .border_1()
                            .border_color(rgb(pal.border_subtle))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.))
                            .text_color(rgb(pal.text_primary))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(main_hover)))
                            .child("主窗")
                            .on_click(move |_, _, cx| {
                                desk_for_open.update(cx, |d, cx| {
                                    d.view_sharing = true;
                                    d.activate_main_window(cx);
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        div()
                            .id("pill-stop")
                            .role(Role::Button)
                            .aria_label("停止共享")
                            .w(px(46.))
                            .h(px(21.))
                            .rounded(px(5.))
                            .bg(rgb(STATUS_DANGER))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(2.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(pal.text_on_accent))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(stop_hover)))
                            .child(icon("icon/power.svg", 10.5, pal.text_on_accent))
                            .child("停止")
                            .on_click(move |_, _, cx| {
                                desk_for_stop.update(cx, |d, cx| {
                                    d.stop_sharing_any(cx);
                                });
                            }),
                    ),
            );

        let expanded = pill.file_toast.is_some();
        col()
            .size_full()
            .px(px(8.))
            .py(px(5.))
            .justify_start()
            .gap(px(3.))
            .font_family(FONT_UI)
            .track_focus(&self.focus)
            .when(csd, |el| {
                el.rounded(px(if expanded { 11. } else { 18. }))
                    .bg(rgba(pal.bg_hud_glass))
            })
            .when(!csd, |el| el.bg(rgb(pal.bg_hud_solid)))
            .border_1()
            .border_color(rgb(border_col))
            .on_key_down(move |e: &KeyDownEvent, _, cx| {
                if !e.is_held && e.keystroke.key == "escape" {
                    desk_for_key.update(cx, |d, cx| {
                        if d.sharing.core.has_pending_consent() {
                            d.decide_consent_key("escape", cx);
                        } else {
                            d.stop_sharing_any(cx);
                        }
                    });
                }
            })
            .child(top_row)
            .when_some(pill.file_toast, |el, toast| {
                let fpath = toast.path;
                el.child(
                    row()
                        .h(px(19.))
                        .px(px(6.))
                        .rounded(px(4.))
                        .bg(rgb(pal.status_online_bg))
                        .border_1()
                        .border_color(rgb(pal.status_online_border))
                        .justify_between()
                        .child(
                            row()
                                .min_w_0()
                                .flex_1()
                                .gap(px(4.))
                                .child(icon("icon/folder.svg", 11., pal.status_online_fg))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .text_size(px(10.5))
                                        .text_color(rgb(pal.text_primary))
                                        .truncate()
                                        .child(format!(
                                            "{} ({})",
                                            toast.name, toast.formatted_size
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .id("pill-reveal")
                                .role(Role::Button)
                                .aria_label("打开收件箱")
                                .px(px(5.))
                                .rounded(px(3.))
                                .text_size(px(10.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(pal.accent_text))
                                .cursor_pointer()
                                .child("打开")
                                .on_click(move |_, _, cx| {
                                    cx.reveal_path(&fpath);
                                }),
                        ),
                )
            })
    }
}

struct ConsentCardWindow {
    desk: Entity<Desk>,
    focus: FocusHandle,
}

impl ConsentCardWindow {
    fn new(desk: Entity<Desk>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        cx.observe(&desk, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify())
            .detach();
        Self { desk, focus }
    }
}

impl Render for ConsentCardWindow {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = palette(cx);
        let csd = matches!(w.window_decorations(), Decorations::Client { .. })
            || cfg!(target_os = "windows");
        let consent = self
            .desk
            .read(cx)
            .sharing
            .core
            .projection(Instant::now())
            .consent_window
            .unwrap_or(ConsentView {
                id: 0,
                title: "Raydesk 授权",
                width: CONSENT_WIDTH,
                height: CONSENT_HEIGHT,
                user: String::new(),
                organization: "当前组织".into(),
                remaining_secs: 0,
                cooldown_complete: true,
                approve_label: "允许 Enter",
                decline_label: "拒绝 Esc",
            });

        let desk_decline = self.desk.clone();
        let desk_approve = self.desk.clone();
        let desk_key = self.desk.clone();
        let decline_hover = pal.bg_surface_2_hover;
        let approve_hover = pal.accent_hover;

        col()
            .size_full()
            .p(px(12.))
            .justify_between()
            .font_family(FONT_UI)
            .track_focus(&self.focus)
            .when(csd, |el| el.rounded(px(10.)).bg(rgba(pal.bg_hud_glass)))
            .when(!csd, |el| el.bg(rgb(pal.bg_hud_solid)))
            .border_1()
            .border_color(rgb(pal.border_strong))
            .on_key_down(move |e: &KeyDownEvent, _, cx| {
                if !e.is_held {
                    desk_key.update(cx, |d, cx| {
                        d.decide_consent_key(&e.keystroke.key, cx);
                    });
                }
            })
            .child(drag_grip(
                "consent-drag",
                row()
                    .h(px(20.))
                    .justify_between()
                    .child(
                        row()
                            .gap(px(6.))
                            .child(icon("icon/shield.svg", 13., pal.status_warn_fg))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(pal.text_primary))
                                    .child("请求控制本机"),
                            ),
                    )
                    .child(
                        div()
                            .h(px(17.))
                            .px(px(6.))
                            .rounded_full()
                            .bg(rgb(pal.status_warn_bg))
                            .border_1()
                            .border_color(rgb(pal.status_warn_border))
                            .flex()
                            .items_center()
                            .font_family(FONT_MONO)
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(pal.status_warn_fg))
                            .child(format!("{}s", consent.remaining_secs)),
                    ),
            ))
            .child(
                row()
                    .h(px(32.))
                    .px(px(9.))
                    .rounded(px(6.))
                    .bg(rgb(pal.bg_surface_2))
                    .border_1()
                    .border_color(rgb(pal.border_subtle))
                    .gap(px(6.))
                    .child(icon("icon/users.svg", 12., pal.accent_text))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(pal.text_primary))
                            .truncate()
                            .child(consent.user),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(pal.text_muted))
                            .child("·"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(pal.accent_text))
                            .truncate()
                            .child(consent.organization),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(pal.text_secondary))
                    .child("屏幕 · 键鼠 · 剪贴板 · 收件箱"),
            )
            .child(
                row()
                    .h(px(26.))
                    .gap(px(8.))
                    .child(
                        div()
                            .id("consent-decline")
                            .role(Role::Button)
                            .aria_label("拒绝")
                            .flex_1()
                            .h(px(26.))
                            .rounded(px(5.))
                            .bg(rgb(pal.bg_surface_2))
                            .border_1()
                            .border_color(rgb(pal.border_subtle))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(pal.text_primary))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(decline_hover)))
                            .child(consent.decline_label)
                            .on_click(move |_, _, cx| {
                                desk_decline.update(cx, |d, cx| d.decide_consent_click(false, cx));
                            }),
                    )
                    .child(
                        div()
                            .id("consent-approve")
                            .role(Role::Button)
                            .aria_label("允许连接")
                            .flex_1()
                            .h(px(26.))
                            .rounded(px(5.))
                            .bg(rgb(pal.accent_primary))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(pal.text_on_accent))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(approve_hover)))
                            .child(consent.approve_label)
                            .on_click(move |_, _, cx| {
                                desk_approve.update(cx, |d, cx| d.decide_consent_click(true, cx));
                            }),
                    ),
            )
    }
}

impl Desk {
    pub(crate) fn activate_main_window(&self, cx: &mut App) {
        let _ = cx.update_window(self.main_window, |_, w, _| {
            w.activate_window();
        });
    }

    pub(super) fn open_sharing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.hub.is_busy() {
            return;
        }
        self.hub.close_overlay();
        self.dialog_fields.clear();
        self.palette_query = None;
        if self.sharing.core.machine().is_none() && !self.sharing.is_active() {
            let loaded = machine_path().and_then(|path| {
                if path.try_exists()? {
                    Ok(Some(Arc::new(Machine::load(&path)?)))
                } else {
                    Ok(None)
                }
            });
            if let Ok(Some(m)) = loaded {
                self.sharing.core.set_machine(Some(m));
            }
        }
        self.view_sharing = true;
        if self.sharing.core.machine().is_none() {
            self.sharing.name.read(cx).focus_handle().focus(w, cx);
        } else {
            self.focus.focus(w, cx);
        }
        if let Some(pill) = self.sharing.pill_window {
            let _ = cx.update_window(pill, |_, pw, _| pw.activate_window());
        }
    }

    fn leave_sharing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.hub.is_busy() {
            return;
        }
        self.view_sharing = false;
        if self.hub.is_authenticated() {
            self.focus.focus(w, cx);
        } else {
            self.user.read(cx).focus_handle().focus(w, cx);
        }
    }

    pub(super) fn sharing_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        if self.hub.is_busy() {
            return;
        }
        if self.sharing.core.has_pending_consent() && self.decide_consent_key(&k.key, cx) {
            return;
        }
        match k.key.as_str() {
            "escape" if self.sharing.is_active() => self.stop_sharing(w, cx),
            "escape" if self.sharing.core.is_confirming_remove() => {
                self.sharing.core.set_confirm_remove(false);
            }
            "escape" => self.leave_sharing(w, cx),
            "tab" if self.sharing.core.machine().is_none() => {
                let fields = [&self.server, &self.sharing.name, &self.sharing.code];
                let n = fields
                    .iter()
                    .position(|f| f.read(cx).active(w))
                    .unwrap_or(0);
                fields[(n + if k.modifiers.shift { 2 } else { 1 }) % 3]
                    .read(cx)
                    .focus_handle()
                    .focus(w, cx);
                w.prevent_default();
            }
            "enter" if self.sharing.core.machine().is_none() => self.pair(w, cx),
            "enter" if !self.sharing.is_active() && !self.sharing.core.is_confirming_remove() => {
                self.start_sharing(w, cx)
            }
            _ => return,
        }
        cx.notify();
    }

    fn pair(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.hub.is_busy() || self.sharing.core.machine().is_some() {
            return;
        }
        let server = self.server.read(cx).value.trim().to_owned();
        let name = self.sharing.name.read(cx).value.trim().to_owned();
        let code = self.sharing.code.read(cx).value.trim().to_owned();
        if name.is_empty() || code.is_empty() {
            self.sharing.core.set_status("请填写本机名称和一次性配对码");
            return;
        }
        self.focus.focus(w, cx);
        self.hub.set_busy(true);
        let pair = tokio::spawn(async move {
            Server::new(&server)?
                .pair(&name, &code, &machine_path()?)
                .await
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = pair.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                s.hub.set_busy(false);
                match result {
                    Ok(machine) => {
                        s.sharing.code.update(cx, |f, cx| f.clear(cx));
                        s.sharing.core.set_machine(Some(Arc::new(machine)));
                        s.sharing.core.clear_status();
                        s.focus.focus(w, cx);
                    }
                    Err(e) => {
                        s.sharing.core.set_status(e.to_string());
                        s.sharing.code.read(cx).focus_handle().focus(w, cx);
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }

    fn sync_sharing_windows(&mut self, now: Instant, cx: &mut Context<Self>) {
        let proj = self.sharing.core.projection(now);

        if let Some(pill) = proj.pill_window {
            if self.sharing.pill_window.is_none() {
                let entity = cx.entity();
                cx.spawn(async move |this, cx| {
                    let handle = open_floating_window_async(
                        pill.title,
                        "raydesk-sharing",
                        (pill.width, pill.height),
                        (12., 12.),
                        cx,
                        move |_, cx| SharingPillWindow::new(entity.clone(), cx),
                    )
                    .await;
                    let _ = this.update(cx, |s, cx| {
                        if s.sharing.is_active() && s.sharing.pill_window.is_none() {
                            s.sharing.pill_window = handle;
                        } else if let Some(orphan) = handle {
                            close_window_handle(orphan, cx);
                        }
                    });
                })
                .detach();
            }
        } else {
            close_aux_window(&mut self.sharing.pill_window, cx);
        }

        if let Some(consent) = proj.consent_window {
            let matches_current = self
                .sharing
                .consent_window
                .as_ref()
                .is_some_and(|(id, _)| *id == consent.id);
            if !matches_current {
                close_consent_slot(&mut self.sharing.consent_window, cx);
                let req_id = consent.id;
                let entity = cx.entity();
                cx.spawn(async move |this, cx| {
                    let handle = open_floating_window_async(
                        consent.title,
                        "raydesk-consent",
                        (consent.width, consent.height),
                        (56., 12.),
                        cx,
                        move |w, cx| ConsentCardWindow::new(entity.clone(), w, cx),
                    )
                    .await;
                    let _ = this.update(cx, |s, cx| {
                        let still_pending = s
                            .sharing
                            .core
                            .projection(Instant::now())
                            .consent_window
                            .is_some_and(|c| c.id == req_id);
                        if still_pending && let Some(h) = handle {
                            close_consent_slot(&mut s.sharing.consent_window, cx);
                            s.sharing.consent_window = Some((req_id, h));
                        } else if let Some(orphan) = handle {
                            close_window_handle(orphan, cx);
                        }
                    });
                })
                .detach();
            }
        } else {
            close_consent_slot(&mut self.sharing.consent_window, cx);
        }

        self.schedule_sharing_wake(now, cx);
    }

    fn schedule_sharing_wake(&mut self, now: Instant, cx: &mut Context<Self>) {
        let Some(deadline) = self.sharing.core.next_wake_at(now) else {
            self.sharing.scheduled_wake = None;
            self.sharing.wake_timer = None;
            return;
        };
        if self.sharing.scheduled_wake == Some(deadline) {
            return;
        }
        self.sharing.scheduled_wake = Some(deadline);
        let delay = deadline.saturating_duration_since(now);
        self.sharing.wake_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |s, cx| {
                let now = Instant::now();
                s.sharing.scheduled_wake = None;
                if let Some(decision) = s.sharing.core.tick(now) {
                    s.sharing.deliver_decision(decision);
                }
                s.sync_sharing_windows(now, cx);
                cx.notify();
            });
        }));
    }

    fn start_sharing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.hub.is_busy() || !self.sharing.core.start_sharing() {
            return;
        }
        let Some(machine) = self.sharing.core.machine().cloned() else {
            return;
        };
        let options = self.sharing.core.options().clone();
        self.focus.focus(w, cx);
        self.sync_sharing_windows(Instant::now(), cx);
        self.sharing.task = Some(cx.spawn_in(w, async move |this, cx| {
            loop {
                let (tx, mut rx) = mpsc::unbounded_channel();
                let m = machine.clone();
                let opt = options.clone();
                let connection = tokio::spawn(async move {
                    tokio::select! {
                        biased;
                        _=tx.closed()=>Ok(()),
                        result=serve_once(&m,opt,tx.clone())=>result,
                    }
                });
                while let Some(event) = rx.recv().await {
                    if this
                        .update_in(cx, |s, _, cx| {
                            let now = Instant::now();
                            match event {
                                HostEvent::Ready => {
                                    s.sharing.core.on_host_ready();
                                }
                                HostEvent::Request { user, reply } => {
                                    let id = s.sharing.core.on_consent_requested(user, now);
                                    s.sharing.pending_reply = Some((id, reply));
                                }
                                HostEvent::Active(user) => {
                                    s.sharing.pending_reply = None;
                                    s.sharing.core.on_session_active(user);
                                }
                                HostEvent::FileReceived { name, bytes, path } => {
                                    s.sharing.core.on_file_received(name, bytes, path, now);
                                }
                            }
                            s.sync_sharing_windows(now, cx);
                            cx.notify();
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                let result = connection.await.unwrap_or_else(|e| Err(e.into()));
                let Ok(retry) = this.update(cx, |s, cx| {
                    let now = Instant::now();
                    s.sharing.pending_reply = None;
                    let delay = s
                        .sharing
                        .core
                        .on_connection_ended(result.err().map(|e| e.to_string()));
                    s.sync_sharing_windows(now, cx);
                    cx.notify();
                    delay
                }) else {
                    return;
                };
                cx.background_executor().timer(retry).await;
            }
        }));
    }

    pub(crate) fn stop_sharing_any(&mut self, cx: &mut Context<Self>) {
        if let Some(decision) = self.sharing.core.stop_sharing() {
            self.sharing.deliver_decision(decision);
        }
        self.sharing.pending_reply = None;
        self.sharing.task = None;
        self.sync_sharing_windows(Instant::now(), cx);
        self.activate_main_window(cx);
        cx.notify();
    }

    fn stop_sharing(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.stop_sharing_any(cx);
    }

    pub(crate) fn decide_consent_click(&mut self, allow: bool, cx: &mut Context<Self>) {
        if let Some(decision) = self.sharing.core.decide_click(allow) {
            self.sharing.deliver_decision(decision);
            self.sync_sharing_windows(Instant::now(), cx);
            self.activate_main_window(cx);
            cx.notify();
        }
    }

    pub(crate) fn decide_consent_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let now = Instant::now();
        if let Some(decision) = self.sharing.core.decide_key(key, now) {
            self.sharing.deliver_decision(decision);
            self.sync_sharing_windows(now, cx);
            self.activate_main_window(cx);
            cx.notify();
            true
        } else {
            false
        }
    }

    fn remove_pairing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sharing.is_active() || self.hub.is_busy() {
            return;
        }
        if !self.sharing.core.is_confirming_remove() {
            self.sharing.core.set_confirm_remove(true);
            return;
        }
        let Some(machine) = self.sharing.core.machine().cloned() else {
            return;
        };
        self.hub.set_busy(true);
        self.sharing.core.clear_status();
        let task = tokio::spawn(async move { machine.unpair(&machine_path()?).await });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                s.hub.set_busy(false);
                let err = result.err().map(|e| e.to_string());
                let unpaired = err.is_none();
                s.sharing.core.finish_unpair(err);
                if unpaired {
                    s.sharing.name.read(cx).focus_handle().focus(w, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Sharing {
    fn video_options(selected_fps: u32, pal: &Palette, cx: &Context<Desk>) -> Div {
        let mut choices = row()
            .h(px(26.))
            .p(px(2.))
            .gap(px(3.))
            .rounded(px(6.))
            .bg(rgb(pal.bg_surface_2))
            .border_1()
            .border_color(rgb(pal.border_subtle));
        for (id, fps, mbps) in [("low", 30, 5), ("balanced", 60, 15), ("fast", 120, 30)] {
            let selected = selected_fps == fps;
            let bg_col = if selected {
                pal.accent_primary
            } else {
                pal.bg_surface_2
            };
            let hover_col = if selected {
                pal.accent_hover
            } else {
                pal.bg_surface_2_hover
            };
            let fg_col = if selected {
                pal.text_on_accent
            } else {
                pal.text_secondary
            };
            choices = choices.child(
                div()
                    .id(id)
                    .role(Role::RadioButton)
                    .aria_label(format!("{fps} FPS"))
                    .flex_1()
                    .h(px(20.))
                    .rounded(px(4.))
                    .bg(rgb(bg_col))
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(FONT_MONO)
                    .text_size(px(11.))
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(fg_col))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover_col)))
                    .child(format!("{fps} FPS"))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.sharing.core.set_video_preset(fps, mbps);
                        cx.notify();
                    })),
            );
        }
        choices
    }

    fn enrolled_shell(
        active: bool,
        id: i64,
        org: String,
        inbox_dir: PathBuf,
        pal: &Palette,
        cx: &Context<Desk>,
    ) -> Div {
        col()
            .w(px(348.))
            .p(px(16.))
            .gap(px(10.))
            .rounded(px(10.))
            .bg(rgb(pal.bg_surface_1))
            .border_1()
            .border_color(rgb(pal.border_strong))
            .shadow(hud_shadow_for(pal.mode))
            .child(
                row()
                    .h(px(22.))
                    .justify_between()
                    .child(heading(
                        if active {
                            "本机正在共享"
                        } else {
                            "本机共享"
                        },
                        pal,
                    ))
                    .child(
                        row()
                            .gap(px(4.))
                            .h(px(19.))
                            .px(px(7.))
                            .rounded_full()
                            .bg(rgb(if active {
                                pal.status_online_bg
                            } else {
                                pal.bg_surface_2
                            }))
                            .border_1()
                            .border_color(rgb(if active {
                                pal.status_online_border
                            } else {
                                pal.border_subtle
                            }))
                            .child(div().size(px(4.5)).rounded_full().bg(rgb(if active {
                                pal.status_online_fg
                            } else {
                                pal.accent_primary
                            })))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(if active {
                                        pal.status_online_fg
                                    } else {
                                        pal.text_secondary
                                    }))
                                    .child(if active { "已上线" } else { "待机" }),
                            ),
                    ),
            )
            .child(
                row()
                    .h(px(36.))
                    .px(px(10.))
                    .rounded(px(7.))
                    .bg(rgb(pal.bg_surface_2))
                    .border_1()
                    .border_color(rgb(pal.border_subtle))
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        row()
                            .min_w_0()
                            .flex_1()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(pal.text_primary))
                                    .truncate()
                                    .child(org),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.5))
                                    .text_color(rgb(pal.text_muted))
                                    .child(format!("#{id}")),
                            ),
                    )
                    .child(
                        studio_button(
                            "open-host-inbox",
                            "收件箱",
                            Some("icon/folder.svg"),
                            BtnKind::Secondary,
                            cx,
                            move |_, _, cx| cx.reveal_path(&inbox_dir),
                        )
                        .h(px(22.))
                        .px(px(7.))
                        .text_size(px(10.5)),
                    ),
            )
    }

    pub(super) fn render(&self, server: &Entity<Field>, busy: bool, cx: &Context<Desk>) -> Div {
        let pal = palette(cx);
        let proj = self.core.projection(Instant::now());

        let top_bar = row()
            .w_full()
            .h(px(32.))
            .px(px(12.))
            .justify_between()
            .border_b_1()
            .border_color(rgb(pal.border_subtle))
            .bg(rgb(pal.bg_rail))
            .child(brand_mark(&pal))
            .child(
                row()
                    .gap(px(6.))
                    .child(theme_toggle_button("sharing-theme", &pal, 24., cx))
                    .child(
                        studio_button(
                            "back",
                            "返回主控",
                            None,
                            BtnKind::Secondary,
                            cx,
                            Desk::leave_sharing,
                        )
                        .w(px(74.))
                        .h(px(24.)),
                    ),
            );

        match proj.main_page {
            MainSharingView::Unenrolled { status } => {
                let pair_card = col()
                    .w(px(348.))
                    .p(px(16.))
                    .gap(px(10.))
                    .rounded(px(10.))
                    .bg(rgb(pal.bg_surface_1))
                    .border_1()
                    .border_color(rgb(pal.border_strong))
                    .shadow(hud_shadow_for(pal.mode))
                    .child(
                        row()
                            .gap(px(7.))
                            .child(icon("icon/cast.svg", 13.5, pal.accent_primary))
                            .child(heading("登记本机", &pal)),
                    )
                    .child(
                        col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(pal.text_secondary))
                                    .child("服务器地址"),
                            )
                            .child(server.clone()),
                    )
                    .child(self.name.clone())
                    .child(self.code.clone())
                    .when(!status.is_empty(), |e| {
                        e.child(
                            div()
                                .id("pair-alert")
                                .role(Role::Alert)
                                .px(px(8.))
                                .py(px(5.))
                                .rounded(px(5.))
                                .bg(rgb(pal.danger_ghost_bg))
                                .border_1()
                                .border_color(rgb(pal.danger_ghost_border))
                                .text_size(px(11.5))
                                .text_color(rgb(pal.danger_ghost_fg))
                                .child(status),
                        )
                    })
                    .child(
                        studio_button(
                            "pair",
                            if busy { "登记中…" } else { "登记本机" },
                            Some("icon/check.svg"),
                            BtnKind::Primary,
                            cx,
                            Desk::pair,
                        )
                        .w_full()
                        .h(px(30.))
                        .rounded(px(6.)),
                    );

                col().size_full().bg(rgb(pal.bg_app)).child(top_bar).child(
                    div()
                        .flex()
                        .flex_1()
                        .w_full()
                        .items_center()
                        .justify_center()
                        .child(pair_card),
                )
            }
            MainSharingView::ConfirmUnpair {
                id,
                organization,
                inbox,
            } => {
                let card = Self::enrolled_shell(false, id, organization, inbox, &pal, cx)
                    .child(
                        div()
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .text_size(px(11.5))
                            .text_color(rgb(pal.danger_ghost_fg))
                            .child("从所属组织移除本机登记并清除本地凭据？"),
                    )
                    .child(
                        studio_button(
                            "remove",
                            "确认解除配对",
                            None,
                            BtnKind::Danger,
                            cx,
                            Desk::remove_pairing,
                        )
                        .w_full()
                        .h(px(30.)),
                    )
                    .child(
                        studio_button(
                            "cancel-remove",
                            "取消",
                            None,
                            BtnKind::Secondary,
                            cx,
                            |s, _, _| s.sharing.core.set_confirm_remove(false),
                        )
                        .w_full()
                        .h(px(26.)),
                    );

                col().size_full().bg(rgb(pal.bg_app)).child(top_bar).child(
                    div()
                        .flex()
                        .flex_1()
                        .w_full()
                        .pt(px(32.))
                        .items_start()
                        .justify_center()
                        .child(card),
                )
            }
            MainSharingView::Live {
                id,
                organization,
                mbps,
                inbox,
                live_summary,
                consent,
                ..
            } => {
                let mut card = Self::enrolled_shell(true, id, organization, inbox, &pal, cx);
                if let Some(c) = consent {
                    card = card.child(
                        col()
                            .p(px(10.))
                            .gap(px(8.))
                            .rounded(px(7.))
                            .bg(rgb(pal.bg_surface_2))
                            .border_1()
                            .border_color(rgb(pal.status_warn_border))
                            .child(
                                row()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(pal.text_primary))
                                            .child(format!("{} 请求连接", c.user)),
                                    )
                                    .child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(px(11.))
                                            .text_color(rgb(pal.status_warn_fg))
                                            .child(format!("{}s", c.remaining_secs)),
                                    ),
                            )
                            .child(
                                row()
                                    .gap(px(8.))
                                    .child(
                                        studio_button(
                                            "decline",
                                            c.decline_label,
                                            None,
                                            BtnKind::Secondary,
                                            cx,
                                            |s, _, cx| s.decide_consent_click(false, cx),
                                        )
                                        .flex_1()
                                        .h(px(26.)),
                                    )
                                    .child(
                                        studio_button(
                                            "approve",
                                            c.approve_label,
                                            None,
                                            BtnKind::Primary,
                                            cx,
                                            |s, _, cx| s.decide_consent_click(true, cx),
                                        )
                                        .flex_1()
                                        .h(px(26.)),
                                    ),
                            ),
                    );
                } else {
                    card = card.child(
                        row()
                            .h(px(28.))
                            .px(px(10.))
                            .rounded(px(6.))
                            .bg(rgb(pal.bg_surface_2))
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(pal.text_primary))
                                    .child(live_summary),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.5))
                                    .text_color(rgb(pal.text_muted))
                                    .child(format!("{mbps} Mbps")),
                            ),
                    );
                }
                card = card.child(
                    studio_button(
                        "stop",
                        "停止共享 (Esc)",
                        Some("icon/power.svg"),
                        BtnKind::Danger,
                        cx,
                        Desk::stop_sharing,
                    )
                    .w_full()
                    .h(px(30.)),
                );

                col().size_full().bg(rgb(pal.bg_app)).child(top_bar).child(
                    div()
                        .flex()
                        .flex_1()
                        .w_full()
                        .pt(px(32.))
                        .items_start()
                        .justify_center()
                        .child(card),
                )
            }
            MainSharingView::Standby {
                id,
                organization,
                fps,
                unattended,
                inbox,
                status,
                ..
            } => {
                let switch_hover = pal.bg_surface_2_hover;
                let card = Self::enrolled_shell(false, id, organization, inbox, &pal, cx)
                    .child(Self::video_options(fps, &pal, cx))
                    .child(
                        div()
                            .id("unattended")
                            .role(Role::Switch)
                            .aria_label("无人值守")
                            .h(px(28.))
                            .px(px(10.))
                            .rounded(px(6.))
                            .bg(rgb(pal.bg_surface_2))
                            .border_1()
                            .border_color(rgb(if unattended {
                                pal.status_warn_border
                            } else {
                                pal.border_subtle
                            }))
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(switch_hover)))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.sharing.core.toggle_unattended();
                                cx.notify();
                            }))
                            .child(
                                row()
                                    .gap(px(6.))
                                    .child(icon(
                                        "icon/shield.svg",
                                        13.,
                                        if unattended {
                                            pal.status_warn_fg
                                        } else {
                                            pal.text_secondary
                                        },
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(pal.text_primary))
                                            .child("无人值守"),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(30.))
                                    .h(px(16.))
                                    .rounded_full()
                                    .p(px(2.))
                                    .flex()
                                    .bg(rgb(if unattended {
                                        pal.status_warn_fg
                                    } else {
                                        pal.border_strong
                                    }))
                                    .when(unattended, |e| e.justify_end())
                                    .child(
                                        div()
                                            .size(px(12.))
                                            .bg(rgb(pal.text_on_accent))
                                            .rounded_full(),
                                    ),
                            ),
                    )
                    .when(unattended, |el| {
                        el.child(
                            row()
                                .h(px(22.))
                                .px(px(8.))
                                .rounded(px(5.))
                                .bg(rgb(pal.status_warn_bg))
                                .border_1()
                                .border_color(rgb(pal.status_warn_border))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgb(pal.status_warn_fg))
                                        .child("免确认接入 · 停止后自动关闭"),
                                ),
                        )
                    })
                    .child(
                        studio_button(
                            "start",
                            "开始本机共享",
                            Some("icon/cast.svg"),
                            BtnKind::Primary,
                            cx,
                            Desk::start_sharing,
                        )
                        .w_full()
                        .h(px(30.))
                        .rounded(px(6.)),
                    )
                    .child(
                        studio_button(
                            "unlink",
                            "解除配对",
                            None,
                            BtnKind::DangerSubtle,
                            cx,
                            Desk::remove_pairing,
                        )
                        .w_full()
                        .h(px(24.)),
                    )
                    .when(!status.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(pal.danger_ghost_fg))
                                .child(status),
                        )
                    });

                col().size_full().bg(rgb(pal.bg_app)).child(top_bar).child(
                    div()
                        .flex()
                        .flex_1()
                        .w_full()
                        .pt(px(32.))
                        .items_start()
                        .justify_center()
                        .child(card),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CONSENT_COOLDOWN, CONSENT_TIMEOUT, FILE_NOTICE_TTL, HostSharingCore, MainSharingView,
        PillTone, RailDotTone,
    };
    use crate::theme::{
        CONSENT_HEIGHT, CONSENT_WIDTH, PILL_EXPANDED_HEIGHT, PILL_HEIGHT, PILL_WIDTH,
    };
    use raydesk_client::api::Machine;
    use raydesk_shared::Enrollment;
    use std::{
        path::PathBuf,
        sync::Arc,
        time::{Duration, Instant},
    };

    fn enrolled_machine() -> Arc<Machine> {
        Arc::new(Machine {
            server: "http://127.0.0.1:9120".into(),
            enrollment: Enrollment {
                id: 7,
                token: "host-secret-token".into(),
                organization: "4K 渲染集群".into(),
            },
        })
    }

    #[test]
    fn three_window_projections_enforce_cooldown_and_sixty_second_timeout_consistently() {
        let t0 = Instant::now();
        let mut core = HostSharingCore::new(Some(enrolled_machine()), String::new());
        let initial = core.projection(t0);
        assert_eq!(initial.rail_dot, Some(RailDotTone::Enrolled));
        assert!(initial.pill_window.is_none());
        assert!(initial.consent_window.is_none());

        core.set_video_preset(120, 30);
        assert!(core.start_sharing());
        let standby = core.projection(t0);
        let pill = standby.pill_window.expect("pill window while sharing");
        assert_eq!(
            (pill.title, pill.width, pill.height),
            ("Raydesk 共享", PILL_WIDTH, PILL_HEIGHT)
        );
        assert_eq!(pill.tone, PillTone::ManualStandby);
        assert_eq!(pill.label, "共享待命 · 120fps");
        assert!(standby.consent_window.is_none());

        let req_id = core.on_consent_requested("alice".into(), t0);
        let during_cooldown = core.projection(t0 + Duration::from_millis(400));
        let card = during_cooldown
            .consent_window
            .expect("consent window while request pending");
        assert_eq!(
            (card.title, card.width, card.height),
            ("Raydesk 授权", CONSENT_WIDTH, CONSENT_HEIGHT)
        );
        assert_eq!(card.user, "alice");
        assert_eq!(card.organization, "4K 渲染集群");
        assert_eq!(card.remaining_secs, 60);
        assert!(!card.cooldown_complete);
        assert_eq!(card.approve_label, "允许连接");
        let MainSharingView::Live {
            consent: Some(main_consent),
            ..
        } = during_cooldown.main_page
        else {
            panic!("expected live main view with pending consent");
        };
        assert_eq!(main_consent, card);

        assert!(
            core.decide_key("enter", t0 + Duration::from_millis(999))
                .is_none()
        );
        assert!(
            core.decide_key("space", t0 + Duration::from_millis(500))
                .is_none()
        );

        let after_cooldown = core.projection(t0 + CONSENT_COOLDOWN);
        let cooled_card = after_cooldown.consent_window.unwrap();
        assert!(cooled_card.cooldown_complete);
        assert_eq!(cooled_card.approve_label, "允许 Enter");
        if let MainSharingView::Live {
            consent: Some(main_after),
            ..
        } = after_cooldown.main_page
        {
            assert_eq!(main_after, cooled_card);
        } else {
            panic!("expected live main consent after cooldown");
        }

        let approved = core.decide_key("enter", t0 + CONSENT_COOLDOWN).unwrap();
        assert_eq!((approved.id, approved.allow), (req_id, true));
        assert!(
            core.projection(t0 + CONSENT_COOLDOWN)
                .consent_window
                .is_none()
        );

        let req2 = core.on_consent_requested("bobby".into(), t0);
        let declined = core
            .decide_key("escape", t0 + Duration::from_millis(50))
            .unwrap();
        assert_eq!((declined.id, declined.allow), (req2, false));

        let req3 = core.on_consent_requested("carol".into(), t0);
        assert!(core.tick(t0 + Duration::from_secs(59)).is_none());
        assert_eq!(
            core.projection(t0 + Duration::from_secs(59))
                .consent_window
                .unwrap()
                .remaining_secs,
            1
        );
        let timed_out = core.tick(t0 + CONSENT_TIMEOUT).unwrap();
        assert_eq!((timed_out.id, timed_out.allow), (req3, false));
        assert!(
            core.projection(t0 + CONSENT_TIMEOUT)
                .consent_window
                .is_none()
        );
    }

    #[test]
    fn inbox_file_expands_pill_for_ten_seconds_and_stopping_resets_unattended_mode() {
        let t0 = Instant::now();
        let mut core = HostSharingCore::new(Some(enrolled_machine()), String::new());
        core.toggle_unattended();
        assert!(core.options().unattended);
        assert!(core.start_sharing());

        let idle_unattended = core.projection(t0);
        assert_eq!(
            idle_unattended.rail_dot,
            Some(RailDotTone::SharingUnattendedIdle)
        );
        assert_eq!(idle_unattended.pill_window.unwrap().label, "无值守 · 60fps");

        core.on_session_active("alice".into());
        core.on_file_received(
            "设计稿.pdf".into(),
            2048,
            PathBuf::from("/tmp/Raydesk/设计稿.pdf"),
            t0,
        );
        assert_eq!(core.next_wake_at(t0), Some(t0 + FILE_NOTICE_TTL));

        let expanded = core
            .projection(t0 + Duration::from_secs(3))
            .pill_window
            .unwrap();
        assert_eq!(
            (expanded.width, expanded.height),
            (PILL_WIDTH, PILL_EXPANDED_HEIGHT)
        );
        assert_eq!(expanded.tone, PillTone::ActiveController);
        assert_eq!(expanded.label, "alice 控制中");
        let toast = expanded.file_toast.expect("expanded inbox file toast");
        assert_eq!(toast.name, "设计稿.pdf");
        assert_eq!(toast.formatted_size, "2.0 KiB");

        assert!(core.tick(t0 + FILE_NOTICE_TTL).is_none());
        let collapsed = core.projection(t0 + FILE_NOTICE_TTL).pill_window.unwrap();
        assert_eq!(
            (collapsed.width, collapsed.height),
            (PILL_WIDTH, PILL_HEIGHT)
        );
        assert!(collapsed.file_toast.is_none());
        assert_eq!(core.next_wake_at(t0 + FILE_NOTICE_TTL), None);

        assert_eq!(
            core.on_connection_ended(Some("信令中断".into())),
            Duration::from_secs(5)
        );
        assert_eq!(core.on_connection_ended(None), Duration::from_millis(350));

        let pending_id = core.on_consent_requested("dave".into(), t0);
        let canceled = core.stop_sharing().unwrap();
        assert_eq!((canceled.id, canceled.allow), (pending_id, false));
        assert!(!core.is_active());
        assert!(!core.options().unattended);
        let stopped = core.projection(t0 + FILE_NOTICE_TTL);
        assert!(stopped.pill_window.is_none());
        assert!(stopped.consent_window.is_none());
        assert_eq!(stopped.rail_dot, Some(RailDotTone::Enrolled));
    }
}
