use super::*;
use raydesk_client::{
    api::{Machine, machine_path},
    host::{HostEvent, HostOptions, serve_once},
};
use std::{path::PathBuf, sync::Arc, time::Instant};
use tokio::sync::{mpsc, oneshot};

pub(super) const CONSENT_COOLDOWN: Duration = Duration::from_millis(1000);
pub(super) const CONSENT_TIMEOUT: Duration = Duration::from_secs(60);

pub(super) fn consent_key_decision(key: &str, elapsed: Duration) -> Option<bool> {
    match key {
        "escape" => Some(false),
        "enter" | "space" | " " if elapsed >= CONSENT_COOLDOWN => Some(true),
        _ => None,
    }
}

pub(super) fn consent_remaining_seconds(elapsed: Duration) -> u64 {
    CONSENT_TIMEOUT
        .saturating_sub(elapsed)
        .as_millis()
        .div_ceil(1000) as u64
}

pub(crate) struct PendingConsent {
    pub user: String,
    pub requested_at: Instant,
    reply: oneshot::Sender<bool>,
}

pub(crate) struct ReceivedNotice {
    pub name: String,
    pub bytes: u64,
    pub path: PathBuf,
    pub at: Instant,
}

pub(crate) struct Sharing {
    name: Entity<Field>,
    code: Entity<Field>,
    machine: Option<Arc<Machine>>,
    options: HostOptions,
    status: String,
    controller: Option<String>,
    recent_file: Option<ReceivedNotice>,
    task: Option<Task<()>>,
    consent_timer: Option<Task<()>>,
    pub(crate) pending: Option<PendingConsent>,
    pub(crate) confirm_remove: bool,
    pill_window: Option<AnyWindowHandle>,
    consent_window: Option<AnyWindowHandle>,
}

impl Sharing {
    pub fn new(cx: &mut App) -> Self {
        let name = Field::new_styled(
            "本机名称",
            "例如：Studio Linux",
            String::new(),
            false,
            false,
            false,
            cx,
        );
        let code = Field::new_styled(
            "配对码",
            "粘贴主控端签发的一次性配对码",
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
            machine,
            options: HostOptions::default(),
            status,
            controller: None,
            recent_file: None,
            task: None,
            consent_timer: None,
            pending: None,
            confirm_remove: false,
            pill_window: None,
            consent_window: None,
        }
    }

    pub fn is_active(&self) -> bool {
        self.task.is_some()
    }

    pub fn rail_summary(&self) -> (u32, String, String) {
        if self.is_active() {
            if let Some(user) = &self.controller {
                (
                    STATUS_ONLINE,
                    format!("正在与 {user} 共享"),
                    format!("{} FPS · 点击管理浮条", self.options.fps),
                )
            } else if self.options.unattended {
                (
                    STATUS_WARNING,
                    format!("本机共享中 · {} FPS", self.options.fps),
                    "无人值守已启用".into(),
                )
            } else {
                (
                    STATUS_ONLINE,
                    format!("本机共享中 · {} FPS", self.options.fps),
                    "等待控制会话接入".into(),
                )
            }
        } else if let Some(m) = &self.machine {
            (
                ACCENT_HOVER,
                "本机共享 · 待机中".into(),
                m.enrollment.organization.clone(),
            )
        } else {
            (
                TEXT_MUTED,
                "本机共享 · 未登记".into(),
                "点击输入配对码登记".into(),
            )
        }
    }

    fn visible_file(&self) -> Option<&ReceivedNotice> {
        self.recent_file
            .as_ref()
            .filter(|f| f.at.elapsed() < Duration::from_secs(10))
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

fn close_aux_window(slot: &mut Option<AnyWindowHandle>, cx: &mut Context<Desk>) {
    if let Some(handle) = slot.take()
        && cx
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
        Self {
            desk,
            focus: cx.focus_handle(),
        }
    }
}

impl Render for SharingPillWindow {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let csd = matches!(w.window_decorations(), Decorations::Client { .. })
            || cfg!(target_os = "windows");
        let desk_state = self.desk.read(cx);
        let host = &desk_state.sharing;
        let controller = host.controller.clone();
        let unattended = host.options.unattended;
        let fps = host.options.fps;
        let org_name = host
            .machine
            .as_ref()
            .map(|m| m.enrollment.organization.clone())
            .unwrap_or_default();
        let file_notice = host
            .visible_file()
            .map(|f| (f.name.clone(), f.bytes, f.path.clone()));

        let desired_h = if file_notice.is_some() { 90.0 } else { 58.0 };
        if (f32::from(w.viewport_size().height) - desired_h).abs() > 2.0 {
            w.resize(size(px(388.), px(desired_h)));
        }

        let (dot_color, border_col, title_str, sub_str) = if let Some(user) = &controller {
            (
                STATUS_ONLINE,
                STATUS_ONLINE,
                format!("{user} 正在控制本机"),
                format!("{org_name} · {fps} FPS"),
            )
        } else if unattended {
            (
                STATUS_WARNING,
                BORDER_HUD,
                "本机共享已上线".into(),
                format!("无人值守 · {fps} FPS"),
            )
        } else {
            (
                ACCENT_HOVER,
                BORDER_HUD,
                "本机共享已上线".into(),
                format!("等待连接 · {fps} FPS"),
            )
        };

        let desk_for_open = self.desk.clone();
        let desk_for_stop = self.desk.clone();
        let desk_for_key = self.desk.clone();

        let top_row = row()
            .w_full()
            .h(px(42.))
            .justify_between()
            .gap(px(8.))
            .child(
                drag_grip(
                    "pill-drag",
                    row()
                        .min_w_0()
                        .flex_1()
                        .gap(px(8.))
                        .child(icon("icon/grip.svg", 14., TEXT_MUTED))
                        .child(div().size(px(8.)).rounded_full().bg(rgb(dot_color)))
                        .child(
                            col()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .truncate()
                                        .child(title_str),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(11.))
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .truncate()
                                        .child(sub_str),
                                ),
                        ),
                )
                .min_w_0()
                .flex_1(),
            )
            .child(
                row()
                    .flex_none()
                    .gap(px(6.))
                    .child(
                        div()
                            .id("pill-main")
                            .role(Role::Button)
                            .aria_label("主窗口")
                            .h(px(28.))
                            .px(px(9.))
                            .rounded(px(6.))
                            .bg(rgb(BG_SURFACE_2))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .items_center()
                            .text_size(px(12.))
                            .text_color(rgb(TEXT_PRIMARY))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_SURFACE_3)))
                            .child("主窗口")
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
                            .h(px(28.))
                            .px(px(10.))
                            .rounded(px(6.))
                            .bg(rgb(STATUS_DANGER))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(STATUS_DANGER_HOVER)))
                            .child(icon("icon/power.svg", 12., TEXT_PRIMARY))
                            .child("停止共享")
                            .on_click(move |_, _, cx| {
                                desk_for_stop.update(cx, |d, cx| {
                                    d.stop_sharing_any(cx);
                                });
                            }),
                    ),
            );

        col()
            .size_full()
            .px(px(10.))
            .py(px(8.))
            .justify_center()
            .gap(px(6.))
            .font_family(FONT_UI)
            .track_focus(&self.focus)
            .when(csd, |el| el.rounded(px(14.)).bg(rgba(BG_HUD_GLASS)))
            .when(!csd, |el| el.bg(rgb(BG_SURFACE_1)))
            .border_1()
            .border_color(rgb(border_col))
            .on_key_down(move |e: &KeyDownEvent, _, cx| {
                if !e.is_held && e.keystroke.key == "escape" {
                    desk_for_key.update(cx, |d, cx| {
                        if d.sharing.pending.is_some() {
                            d.decide(false, cx);
                        } else {
                            d.stop_sharing_any(cx);
                        }
                    });
                }
            })
            .child(top_row)
            .when_some(file_notice, |el, (fname, fbytes, fpath)| {
                el.child(
                    row()
                        .h(px(26.))
                        .px(px(8.))
                        .rounded(px(6.))
                        .bg(rgb(STATUS_ONLINE_BG))
                        .justify_between()
                        .child(
                            row()
                                .min_w_0()
                                .flex_1()
                                .gap(px(6.))
                                .child(icon("icon/folder.svg", 13., STATUS_ONLINE))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .text_size(px(11.))
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .truncate()
                                        .child(format!(
                                            "已收到 {} ({})",
                                            fname,
                                            format_bytes(fbytes)
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .id("pill-reveal")
                                .role(Role::Button)
                                .aria_label("打开收件箱")
                                .px(px(8.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .bg(rgb(BG_SURFACE_2))
                                .text_size(px(11.))
                                .text_color(rgb(ACCENT_HOVER))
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
        Self { desk, focus }
    }
}

impl Render for ConsentCardWindow {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let csd = matches!(w.window_decorations(), Decorations::Client { .. })
            || cfg!(target_os = "windows");
        let desk_state = self.desk.read(cx);
        let host = &desk_state.sharing;
        let (user, remaining, cooled) = if let Some(p) = &host.pending {
            let elapsed = p.requested_at.elapsed();
            (
                p.user.clone(),
                consent_remaining_seconds(elapsed),
                elapsed >= CONSENT_COOLDOWN,
            )
        } else {
            (String::new(), 0, true)
        };
        let org_name = host
            .machine
            .as_ref()
            .map(|m| m.enrollment.organization.clone())
            .unwrap_or_else(|| "已授权组织".into());

        let desk_decline = self.desk.clone();
        let desk_approve = self.desk.clone();
        let desk_key = self.desk.clone();

        col()
            .size_full()
            .p(px(20.))
            .justify_between()
            .font_family(FONT_UI)
            .track_focus(&self.focus)
            .when(csd, |el| el.rounded(px(14.)).bg(rgba(BG_HUD_GLASS)))
            .when(!csd, |el| el.bg(rgb(BG_SURFACE_1)))
            .border_1()
            .border_color(rgb(BORDER_HUD))
            .on_key_down(move |e: &KeyDownEvent, _, cx| {
                if e.is_held {
                    return;
                }
                desk_key.update(cx, |d, cx| {
                    if let Some(p) = &d.sharing.pending
                        && let Some(allow) =
                            consent_key_decision(&e.keystroke.key, p.requested_at.elapsed())
                    {
                        d.decide(allow, cx);
                    }
                });
            })
            .child(drag_grip(
                "consent-drag",
                row()
                    .h(px(28.))
                    .justify_between()
                    .child(
                        row()
                            .gap(px(8.))
                            .child(icon("icon/shield.svg", 17., STATUS_WARNING))
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("收到远程控制会话请求"),
                            ),
                    )
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(2.))
                            .rounded_full()
                            .bg(rgb(STATUS_WARNING_BG))
                            .font_family(FONT_MONO)
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(STATUS_WARNING))
                            .child(format!("{remaining}s")),
                    ),
            ))
            .child(
                col()
                    .p(px(12.))
                    .gap(px(4.))
                    .rounded(px(9.))
                    .bg(rgb(BG_APP))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(
                        row()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("来访账号："),
                            )
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .truncate()
                                    .child(user),
                            ),
                    )
                    .child(
                        row()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("所属组织："),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(ACCENT_HOVER))
                                    .truncate()
                                    .child(org_name),
                            ),
                    ),
            )
            .child(
                col()
                    .gap(px(3.))
                    .text_size(px(12.))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child("• 查看当前屏幕画面并控制键盘与鼠标")
                    .child("• 读写剪贴板及向本机「收件箱」收发文件"),
            )
            .child(
                row()
                    .h(px(38.))
                    .gap(px(12.))
                    .child(
                        div()
                            .id("consent-decline")
                            .role(Role::Button)
                            .aria_label("拒绝")
                            .flex_1()
                            .h(px(38.))
                            .rounded(px(6.))
                            .bg(rgb(BG_SURFACE_2))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_PRIMARY))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_SURFACE_3)))
                            .child("拒绝 (Esc)")
                            .on_click(move |_, _, cx| {
                                desk_decline.update(cx, |d, cx| d.decide(false, cx));
                            }),
                    )
                    .child(
                        div()
                            .id("consent-approve")
                            .role(Role::Button)
                            .aria_label("允许本次连接")
                            .flex_1()
                            .h(px(38.))
                            .rounded(px(6.))
                            .bg(rgb(ACCENT_PRIMARY))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(ACCENT_HOVER)))
                            .child(if cooled {
                                "允许本次连接 (Enter)"
                            } else {
                                "允许本次连接"
                            })
                            .on_click(move |_, _, cx| {
                                desk_approve.update(cx, |d, cx| d.decide(true, cx));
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
        if self.busy {
            return;
        }
        self.dialog = None;
        self.palette = None;
        if self.sharing.machine.is_none() && !self.sharing.is_active() {
            let loaded = machine_path().and_then(|path| {
                if path.try_exists()? {
                    Ok(Some(Arc::new(Machine::load(&path)?)))
                } else {
                    Ok(None)
                }
            });
            if let Ok(Some(m)) = loaded {
                self.sharing.machine = Some(m);
            }
        }
        self.view_sharing = true;
        if self.sharing.machine.is_none() {
            self.sharing.name.read(cx).focus_handle().focus(w, cx);
        } else {
            self.focus.focus(w, cx);
        }
        if let Some(pill) = self.sharing.pill_window {
            let _ = cx.update_window(pill, |_, pw, _| pw.activate_window());
        }
    }

    fn leave_sharing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.view_sharing = false;
        if self.account.is_some() {
            self.focus.focus(w, cx)
        } else {
            self.user.read(cx).focus_handle().focus(w, cx)
        }
    }

    pub(super) fn sharing_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(pending) = &self.sharing.pending
            && let Some(allow) = consent_key_decision(&k.key, pending.requested_at.elapsed())
        {
            self.decide(allow, cx);
            return;
        }
        match k.key.as_str() {
            "escape" if self.sharing.is_active() => self.stop_sharing(w, cx),
            "escape" if self.sharing.confirm_remove => self.sharing.confirm_remove = false,
            "escape" => self.leave_sharing(w, cx),
            "tab" if self.sharing.machine.is_none() => {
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
            "enter" if self.sharing.machine.is_none() => self.pair(w, cx),
            "enter" if !self.sharing.is_active() && !self.sharing.confirm_remove => {
                self.start_sharing(w, cx)
            }
            _ => return,
        }
        cx.notify()
    }

    fn pair(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.sharing.machine.is_some() {
            return;
        }
        let server = self.server.read(cx).value.trim().to_owned();
        let name = self.sharing.name.read(cx).value.trim().to_owned();
        let code = self.sharing.code.read(cx).value.trim().to_owned();
        if name.is_empty() || code.is_empty() {
            self.sharing.status = "请填写本机名称和一次性配对码".into();
            return;
        }
        self.focus.focus(w, cx);
        self.busy = true;
        let pair = tokio::spawn(async move {
            Server::new(&server)?
                .pair(&name, &code, &machine_path()?)
                .await
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = pair.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                s.busy = false;
                match result {
                    Ok(machine) => {
                        s.sharing.code.update(cx, |f, cx| f.clear(cx));
                        s.sharing.machine = Some(Arc::new(machine));
                        s.sharing.status = "本机已完成登记，开始本机共享后主控端即可连接".into();
                        s.focus.focus(w, cx);
                    }
                    Err(e) => {
                        s.sharing.status = e.to_string();
                        s.sharing.code.read(cx).focus_handle().focus(w, cx);
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }

    fn ensure_pill_window(&mut self, cx: &mut Context<Self>) {
        if self.sharing.pill_window.is_some() {
            return;
        }
        let entity = cx.entity();
        cx.spawn(async move |this, cx| {
            let handle = open_floating_window_async(
                "Raydesk 共享",
                "raydesk-sharing",
                (388., 58.),
                (16., 16.),
                cx,
                move |_, cx| SharingPillWindow::new(entity.clone(), cx),
            )
            .await;
            let _ = this.update(cx, |s, cx| {
                if s.sharing.is_active() && s.sharing.pill_window.is_none() {
                    s.sharing.pill_window = handle;
                } else {
                    let mut orphan = handle;
                    close_aux_window(&mut orphan, cx);
                }
            });
        })
        .detach();
    }

    fn open_consent_window(&mut self, cx: &mut Context<Self>) {
        close_aux_window(&mut self.sharing.consent_window, cx);
        let entity = cx.entity();
        cx.spawn(async move |this, cx| {
            let handle = open_floating_window_async(
                "Raydesk 授权",
                "raydesk-consent",
                (408., 264.),
                (86., 16.),
                cx,
                move |w, cx| ConsentCardWindow::new(entity.clone(), w, cx),
            )
            .await;
            let _ = this.update(cx, |s, cx| {
                if s.sharing.pending.is_some() {
                    close_aux_window(&mut s.sharing.consent_window, cx);
                    s.sharing.consent_window = handle;
                } else {
                    let mut orphan = handle;
                    close_aux_window(&mut orphan, cx);
                }
            });
        })
        .detach();
        self.sharing.consent_timer = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let keep = this
                    .update(cx, |s, cx| {
                        let Some(p) = &s.sharing.pending else {
                            return false;
                        };
                        if p.requested_at.elapsed() >= CONSENT_TIMEOUT {
                            s.decide(false, cx);
                            false
                        } else {
                            cx.notify();
                            true
                        }
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    fn start_sharing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.sharing.is_active() || self.sharing.confirm_remove {
            return;
        }
        let Some(machine) = self.sharing.machine.clone() else {
            return;
        };
        let options = self.sharing.options.clone();
        self.focus.focus(w, cx);
        self.sharing.status = "正在连接信令服务…".into();
        self.sharing.controller = None;
        self.ensure_pill_window(cx);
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
                            match event {
                                HostEvent::Ready => {
                                    s.sharing.controller = None;
                                    s.sharing.status = "已上线，等待控制会话连接".into();
                                }
                                HostEvent::Request { user, reply } => {
                                    s.sharing.status = format!("「{user}」请求控制本机");
                                    s.sharing.pending = Some(PendingConsent {
                                        user,
                                        requested_at: Instant::now(),
                                        reply,
                                    });
                                    s.open_consent_window(cx);
                                }
                                HostEvent::Active(user) => {
                                    s.sharing.status = format!("「{user}」正在控制本机");
                                    s.sharing.controller = Some(user);
                                }
                                HostEvent::FileReceived { name, bytes, path } => {
                                    s.sharing.status = format!("已收到文件 {name}");
                                    s.sharing.recent_file = Some(ReceivedNotice {
                                        name,
                                        bytes,
                                        path,
                                        at: Instant::now(),
                                    });
                                }
                            }
                            cx.notify()
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                let result = connection.await.unwrap_or_else(|e| Err(e.into()));
                let retry = if result.is_ok() {
                    Duration::from_millis(350)
                } else {
                    Duration::from_secs(5)
                };
                if this
                    .update(cx, |s, cx| {
                        s.sharing.pending = None;
                        s.sharing.consent_timer = None;
                        s.sharing.controller = None;
                        close_aux_window(&mut s.sharing.consent_window, cx);
                        s.sharing.status = match result {
                            Ok(()) => "控制会话已结束，重新待命".into(),
                            Err(err) => format!("{err}。5 秒后重试"),
                        };
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
                cx.background_executor().timer(retry).await;
            }
        }));
    }

    pub(crate) fn stop_sharing_any(&mut self, cx: &mut Context<Self>) {
        self.sharing.pending = None;
        self.sharing.consent_timer = None;
        self.sharing.task = None;
        self.sharing.controller = None;
        self.sharing.recent_file = None;
        self.sharing.status = "本机共享已停止".into();
        self.sharing.options.unattended = false;
        close_aux_window(&mut self.sharing.consent_window, cx);
        close_aux_window(&mut self.sharing.pill_window, cx);
        self.activate_main_window(cx);
        cx.notify();
    }

    fn stop_sharing(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.stop_sharing_any(cx);
    }

    pub(crate) fn decide(&mut self, allow: bool, cx: &mut Context<Self>) {
        self.sharing.consent_timer = None;
        close_aux_window(&mut self.sharing.consent_window, cx);
        if let Some(pending) = self.sharing.pending.take() {
            self.sharing.status = if allow {
                "正在建立控制会话，请留意系统屏幕授权提示"
            } else {
                "已拒绝本次连接请求"
            }
            .into();
            let _ = pending.reply.send(allow);
        }
        self.activate_main_window(cx);
        cx.notify();
    }

    fn remove_pairing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sharing.is_active() || self.busy {
            return;
        }
        if !self.sharing.confirm_remove {
            self.sharing.confirm_remove = true;
            return;
        }
        let Some(machine) = self.sharing.machine.clone() else {
            return;
        };
        self.busy = true;
        self.sharing.status = "正在解除本机配对登记…".into();
        let task = tokio::spawn(async move { machine.unpair(&machine_path()?).await });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                s.busy = false;
                match result {
                    Ok(()) => {
                        s.sharing.machine = None;
                        s.sharing.status = "已解除配对".into();
                        s.sharing.name.read(cx).focus_handle().focus(w, cx);
                    }
                    Err(e) => s.sharing.status = format!("无法解除配对：{e}"),
                }
                s.sharing.confirm_remove = false;
                s.sharing.options = HostOptions::default();
                cx.notify();
            });
        })
        .detach();
    }
}

impl Sharing {
    fn video_options(&self, cx: &Context<Desk>) -> Div {
        let mut choices = row().h(px(40.)).gap(px(8.));
        for (id, fps, mbps) in [("low", 30, 5), ("balanced", 60, 15), ("fast", 120, 30)] {
            let selected = self.options.fps == fps;
            choices = choices.child(
                div()
                    .id(id)
                    .role(Role::RadioButton)
                    .aria_label(format!("{fps} FPS"))
                    .flex_1()
                    .h(px(40.))
                    .rounded(px(7.))
                    .bg(rgb(if selected {
                        ACCENT_PRIMARY
                    } else {
                        BG_SURFACE_2
                    }))
                    .border_1()
                    .border_color(rgb(if selected {
                        ACCENT_HOVER
                    } else {
                        BORDER_SUBTLE
                    }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(FONT_MONO)
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_PRIMARY))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(if selected { ACCENT_HOVER } else { BG_SURFACE_3 })))
                    .child(format!("{fps} FPS · {mbps}M"))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.sharing.options.fps = fps;
                        s.sharing.options.mbps = mbps;
                        cx.notify();
                    })),
            );
        }
        col()
            .h(px(64.))
            .justify_between()
            .child(
                row()
                    .h(px(18.))
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("画面帧率与码率上限"),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(11.))
                            .text_color(rgb(TEXT_MUTED))
                            .child(format!(
                                "{} FPS · {} Mbit/s",
                                self.options.fps, self.options.mbps
                            )),
                    ),
            )
            .child(choices)
    }

    pub(super) fn render(&self, server: &Entity<Field>, busy: bool, cx: &Context<Desk>) -> Div {
        let active = self.is_active();
        let inbox_dir = self.options.inbox.clone();

        let top_bar = row()
            .w_full()
            .h(px(56.))
            .px(px(24.))
            .justify_between()
            .border_b_1()
            .border_color(rgb(BORDER_SUBTLE))
            .bg(rgb(BG_APP))
            .child(brand_mark())
            .child(
                studio_button(
                    "back",
                    "返回主控",
                    None,
                    BtnKind::Secondary,
                    cx,
                    Desk::leave_sharing,
                )
                .w(px(108.))
                .h(px(34.)),
            );

        if let Some(machine) = &self.machine {
            let id = machine.enrollment.id;
            let org = machine.enrollment.organization.clone();
            let mut card = col()
                .w(px(460.))
                .p(px(24.))
                .gap(px(16.))
                .rounded(px(14.))
                .bg(rgb(BG_SURFACE_1))
                .border_1()
                .border_color(rgb(BORDER_HUD))
                .shadow(hud_shadow())
                .child(
                    row()
                        .h(px(28.))
                        .justify_between()
                        .child(heading(if active {
                            "本机正在共享"
                        } else {
                            "本机共享"
                        }))
                        .child(
                            row()
                                .gap(px(6.))
                                .px(px(9.))
                                .py(px(3.))
                                .rounded_full()
                                .bg(rgb(if active {
                                    STATUS_ONLINE_BG
                                } else {
                                    BG_SURFACE_2
                                }))
                                .child(div().size(px(6.)).rounded_full().bg(rgb(if active {
                                    STATUS_ONLINE
                                } else {
                                    ACCENT_HOVER
                                })))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(if active {
                                            STATUS_ONLINE
                                        } else {
                                            TEXT_SECONDARY
                                        }))
                                        .child(if active { "已上线" } else { "待机中" }),
                                ),
                        ),
                )
                .child(
                    row()
                        .h(px(64.))
                        .px(px(14.))
                        .rounded(px(10.))
                        .bg(rgb(BG_APP))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .justify_between()
                        .gap(px(10.))
                        .child(
                            col()
                                .min_w_0()
                                .flex_1()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .text_size(px(14.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .truncate()
                                        .child(org),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(11.))
                                        .text_color(rgb(TEXT_MUTED))
                                        .truncate()
                                        .child(format!("#{id} · {}", machine.server)),
                                ),
                        )
                        .child(
                            studio_button(
                                "open-host-inbox",
                                "打开收件箱",
                                Some("icon/folder.svg"),
                                BtnKind::Secondary,
                                cx,
                                move |_, _, cx| cx.reveal_path(&inbox_dir),
                            )
                            .h(px(32.)),
                        ),
                );

            if self.confirm_remove {
                card = card
                    .child(
                        div()
                            .h(px(44.))
                            .text_size(px(13.))
                            .text_color(rgb(STATUS_DANGER_TEXT))
                            .child("这将从所属组织移除本机登记并清除本地凭据。再次共享需重新签发配对码。"),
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
                        .h(px(40.)),
                    )
                    .child(
                        studio_button(
                            "cancel-remove",
                            "取消",
                            None,
                            BtnKind::Secondary,
                            cx,
                            |s, _, _| s.sharing.confirm_remove = false,
                        )
                        .w_full()
                        .h(px(36.)),
                    );
            } else if active {
                if let Some(p) = &self.pending {
                    let rem = consent_remaining_seconds(p.requested_at.elapsed());
                    card = card.child(
                        col()
                            .p(px(14.))
                            .gap(px(10.))
                            .rounded(px(10.))
                            .bg(rgb(BG_APP))
                            .border_1()
                            .border_color(rgb(STATUS_WARNING))
                            .child(
                                row()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(14.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(format!("「{}」请求发起控制会话", p.user)),
                                    )
                                    .child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(px(12.))
                                            .text_color(rgb(STATUS_WARNING))
                                            .child(format!("{rem}s")),
                                    ),
                            )
                            .child(label(
                                "独立置顶授权浮窗已同步弹出；授权仅对本次控制会话有效。",
                            ))
                            .child(
                                row()
                                    .gap(px(10.))
                                    .child(
                                        studio_button(
                                            "decline",
                                            "拒绝 (Esc)",
                                            None,
                                            BtnKind::Secondary,
                                            cx,
                                            |s, _, cx| s.decide(false, cx),
                                        )
                                        .flex_1()
                                        .h(px(38.)),
                                    )
                                    .child(
                                        studio_button(
                                            "approve",
                                            "允许本次连接",
                                            None,
                                            BtnKind::Primary,
                                            cx,
                                            |s, _, cx| s.decide(true, cx),
                                        )
                                        .flex_1()
                                        .h(px(38.)),
                                    ),
                            ),
                    );
                } else {
                    card = card.child(
                        col()
                            .p(px(12.))
                            .gap(px(4.))
                            .rounded(px(9.))
                            .bg(rgb(BG_SURFACE_2))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(if self.status.is_empty() {
                                        "本机共享已上线".into()
                                    } else {
                                        self.status.clone()
                                    }),
                            )
                            .child(label(format!(
                                "右上角「Raydesk 共享」迷你浮窗已就绪 · 上限 {} FPS / {} Mbit/s",
                                self.options.fps, self.options.mbps
                            ))),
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
                    .h(px(42.)),
                );
            } else {
                card = card
                    .child(self.video_options(cx))
                    .child(
                        div()
                            .id("unattended")
                            .role(Role::Switch)
                            .aria_label("无人值守")
                            .h(px(48.))
                            .px(px(12.))
                            .rounded(px(9.))
                            .bg(rgb(BG_SURFACE_2))
                            .border_1()
                            .border_color(rgb(if self.options.unattended {
                                STATUS_WARNING
                            } else {
                                BORDER_SUBTLE
                            }))
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_SURFACE_3)))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.sharing.options.unattended = !s.sharing.options.unattended;
                                cx.notify();
                            }))
                            .child(
                                row()
                                    .gap(px(9.))
                                    .child(icon(
                                        "icon/shield.svg",
                                        16.,
                                        if self.options.unattended {
                                            STATUS_WARNING
                                        } else {
                                            TEXT_SECONDARY
                                        },
                                    ))
                                    .child(
                                        col()
                                            .child(
                                                div()
                                                    .text_size(px(13.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child("无人值守"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child("默认每次连接需在本机弹窗确认"),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(36.))
                                    .h(px(20.))
                                    .rounded_full()
                                    .p(px(3.))
                                    .flex()
                                    .bg(rgb(if self.options.unattended {
                                        STATUS_WARNING
                                    } else {
                                        BG_APP
                                    }))
                                    .when(self.options.unattended, |e| e.justify_end())
                                    .child(div().size(px(14.)).bg(rgb(TEXT_PRIMARY)).rounded_full()),
                            ),
                    )
                    .when(self.options.unattended, |el| {
                        el.child(
                            div()
                                .p(px(10.))
                                .rounded(px(8.))
                                .bg(rgb(STATUS_WARNING_BG))
                                .border_1()
                                .border_color(rgb(STATUS_WARNING))
                                .text_size(px(12.))
                                .text_color(rgb(STATUS_WARNING))
                                .child("仅对本次共享有效：该组织内的所有成员均可直接连接并操作屏幕、键鼠、剪贴板与收件箱。停止共享后自动关闭。"),
                        )
                    })
                    .child(
                        studio_button(
                            "start",
                            "开始本机共享",
                            Some("icon/monitor.svg"),
                            BtnKind::Primary,
                            cx,
                            Desk::start_sharing,
                        )
                        .w_full()
                        .h(px(44.)),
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
                        .h(px(34.)),
                    )
                    .when(!self.status.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(self.status.clone()),
                        )
                    });
            }

            col().size_full().bg(rgb(BG_APP)).child(top_bar).child(
                div()
                    .flex()
                    .flex_1()
                    .w_full()
                    .pt(px(56.))
                    .items_start()
                    .justify_center()
                    .child(card),
            )
        } else {
            let pair_card = col()
                .w(px(460.))
                .p(px(26.))
                .gap(px(15.))
                .rounded(px(14.))
                .bg(rgb(BG_SURFACE_1))
                .border_1()
                .border_color(rgb(BORDER_HUD))
                .shadow(hud_shadow())
                .child(
                    col()
                        .gap(px(5.))
                        .child(
                            row()
                                .gap(px(8.))
                                .child(icon("icon/monitor.svg", 18., ACCENT_HOVER))
                                .child(heading("登记本机为被控机")),
                        )
                        .child(label(
                            "在主控端选择「添加设备」签发一次性配对码，填入下方完成本机登记",
                        )),
                )
                .child(
                    col()
                        .gap(px(5.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(TEXT_SECONDARY))
                                .child("服务器地址"),
                        )
                        .child(server.clone()),
                )
                .child(self.name.clone())
                .child(self.code.clone())
                .when(!self.status.is_empty(), |e| {
                    e.child(
                        div()
                            .id("pair-alert")
                            .role(Role::Alert)
                            .px(px(10.))
                            .py(px(7.))
                            .rounded(px(6.))
                            .bg(rgb(STATUS_DANGER_BG))
                            .text_size(px(12.))
                            .text_color(rgb(STATUS_DANGER_TEXT))
                            .child(self.status.clone()),
                    )
                })
                .child(
                    studio_button(
                        "pair",
                        if busy {
                            "正在登记…"
                        } else {
                            "登记本机"
                        },
                        Some("icon/check.svg"),
                        BtnKind::Primary,
                        cx,
                        Desk::pair,
                    )
                    .w_full()
                    .h(px(42.)),
                );

            col().size_full().bg(rgb(BG_APP)).child(top_bar).child(
                div()
                    .flex()
                    .flex_1()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .child(pair_card),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CONSENT_COOLDOWN, CONSENT_TIMEOUT, consent_key_decision, consent_remaining_seconds,
    };
    use std::time::Duration;

    #[test]
    fn incoming_consent_blocks_enter_during_initial_cooldown_while_allowing_immediate_escape() {
        assert_eq!(consent_key_decision("escape", Duration::ZERO), Some(false));
        assert_eq!(
            consent_key_decision("escape", Duration::from_millis(200)),
            Some(false)
        );
        assert_eq!(consent_key_decision("enter", Duration::ZERO), None);
        assert_eq!(
            consent_key_decision("enter", Duration::from_millis(999)),
            None
        );
        assert_eq!(
            consent_key_decision("space", Duration::from_millis(500)),
            None
        );
        assert_eq!(consent_key_decision("enter", CONSENT_COOLDOWN), Some(true));
        assert_eq!(
            consent_key_decision(" ", Duration::from_millis(1200)),
            Some(true)
        );
    }

    #[test]
    fn incoming_consent_countdown_expires_after_sixty_seconds() {
        assert_eq!(consent_remaining_seconds(Duration::ZERO), 60);
        assert_eq!(consent_remaining_seconds(Duration::from_millis(100)), 60);
        assert_eq!(consent_remaining_seconds(Duration::from_secs(1)), 59);
        assert_eq!(consent_remaining_seconds(Duration::from_secs(59)), 1);
        assert_eq!(consent_remaining_seconds(CONSENT_TIMEOUT), 0);
        assert_eq!(consent_remaining_seconds(Duration::from_secs(75)), 0);
    }
}
