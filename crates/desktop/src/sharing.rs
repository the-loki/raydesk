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

    pub fn rail_dot(&self, pal: &Palette) -> Option<u32> {
        if self.is_active() {
            Some(if self.options.unattended && self.controller.is_none() {
                pal.status_warn_fg
            } else {
                pal.status_online_fg
            })
        } else if self.machine.is_some() {
            Some(pal.accent_primary)
        } else {
            None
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
        let desk_state = self.desk.read(cx);
        let host = &desk_state.sharing;
        let controller = host.controller.clone();
        let unattended = host.options.unattended;
        let fps = host.options.fps;
        let file_notice = host
            .visible_file()
            .map(|f| (f.name.clone(), f.bytes, f.path.clone()));

        let desired_h = if file_notice.is_some() {
            PILL_EXPANDED_HEIGHT
        } else {
            PILL_HEIGHT
        };
        if (f32::from(w.viewport_size().height) - desired_h).abs() > 1.5 {
            w.resize(size(px(PILL_WIDTH), px(desired_h)));
        }

        let (dot_color, border_col, status_str) = if let Some(user) = &controller {
            (
                pal.status_online_fg,
                pal.status_online_fg,
                format!("{user} 控制中"),
            )
        } else if unattended {
            (
                pal.status_warn_fg,
                pal.border_strong,
                format!("无值守 · {fps}fps"),
            )
        } else {
            (
                pal.accent_primary,
                pal.border_strong,
                format!("共享待命 · {fps}fps"),
            )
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
                                .child(status_str),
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

        let expanded = file_notice.is_some();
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
                                        .child(format!("{} ({})", fname, format_bytes(fbytes))),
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
            .unwrap_or_else(|| "当前组织".into());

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
                            .child(format!("{remaining}s")),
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
                            .child(user),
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
                            .child(org_name),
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
                            .child("拒绝 Esc")
                            .on_click(move |_, _, cx| {
                                desk_decline.update(cx, |d, cx| d.decide(false, cx));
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
                            .child(if cooled {
                                "允许 Enter"
                            } else {
                                "允许连接"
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
        self.org_menu = false;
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
                        s.sharing.status.clear();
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
                (PILL_WIDTH, PILL_HEIGHT),
                (12., 12.),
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
                (CONSENT_WIDTH, CONSENT_HEIGHT),
                (56., 12.),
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
        self.sharing.status.clear();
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
                                    s.sharing.status.clear();
                                }
                                HostEvent::Request { user, reply } => {
                                    s.sharing.pending = Some(PendingConsent {
                                        user,
                                        requested_at: Instant::now(),
                                        reply,
                                    });
                                    s.open_consent_window(cx);
                                }
                                HostEvent::Active(user) => {
                                    s.sharing.controller = Some(user);
                                }
                                HostEvent::FileReceived { name, bytes, path } => {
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
                            Ok(()) => String::new(),
                            Err(err) => format!("{err} · 5s 后重试"),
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
        self.sharing.status.clear();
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
        self.sharing.status.clear();
        let task = tokio::spawn(async move { machine.unpair(&machine_path()?).await });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                s.busy = false;
                match result {
                    Ok(()) => {
                        s.sharing.machine = None;
                        s.sharing.status.clear();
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
    fn video_options(&self, pal: &Palette, cx: &Context<Desk>) -> Div {
        let mut choices = row()
            .h(px(26.))
            .p(px(2.))
            .gap(px(3.))
            .rounded(px(6.))
            .bg(rgb(pal.bg_surface_2))
            .border_1()
            .border_color(rgb(pal.border_subtle));
        for (id, fps, mbps) in [("low", 30, 5), ("balanced", 60, 15), ("fast", 120, 30)] {
            let selected = self.options.fps == fps;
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
                        s.sharing.options.fps = fps;
                        s.sharing.options.mbps = mbps;
                        cx.notify();
                    })),
            );
        }
        choices
    }

    pub(super) fn render(&self, server: &Entity<Field>, busy: bool, cx: &Context<Desk>) -> Div {
        let pal = palette(cx);
        let active = self.is_active();
        let inbox_dir = self.options.inbox.clone();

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

        if let Some(machine) = &self.machine {
            let id = machine.enrollment.id;
            let org = machine.enrollment.organization.clone();
            let switch_hover = pal.bg_surface_2_hover;
            let mut card = col()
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
                            &pal,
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
                );

            if self.confirm_remove {
                card = card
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
                            |s, _, _| s.sharing.confirm_remove = false,
                        )
                        .w_full()
                        .h(px(26.)),
                    );
            } else if active {
                if let Some(p) = &self.pending {
                    let rem = consent_remaining_seconds(p.requested_at.elapsed());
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
                                            .child(format!("{} 请求连接", p.user)),
                                    )
                                    .child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(px(11.))
                                            .text_color(rgb(pal.status_warn_fg))
                                            .child(format!("{rem}s")),
                                    ),
                            )
                            .child(
                                row()
                                    .gap(px(8.))
                                    .child(
                                        studio_button(
                                            "decline",
                                            "拒绝 Esc",
                                            None,
                                            BtnKind::Secondary,
                                            cx,
                                            |s, _, cx| s.decide(false, cx),
                                        )
                                        .flex_1()
                                        .h(px(26.)),
                                    )
                                    .child(
                                        studio_button(
                                            "approve",
                                            "允许连接",
                                            None,
                                            BtnKind::Primary,
                                            cx,
                                            |s, _, cx| s.decide(true, cx),
                                        )
                                        .flex_1()
                                        .h(px(26.)),
                                    ),
                            ),
                    );
                } else {
                    let live_text = if let Some(u) = &self.controller {
                        format!("{u} 控制中 · {} FPS", self.options.fps)
                    } else {
                        format!("等待接入 · {} FPS", self.options.fps)
                    };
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
                                    .child(live_text),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.5))
                                    .text_color(rgb(pal.text_muted))
                                    .child(format!("{} Mbps", self.options.mbps)),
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
            } else {
                card = card
                    .child(self.video_options(&pal, cx))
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
                            .border_color(rgb(if self.options.unattended {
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
                                s.sharing.options.unattended = !s.sharing.options.unattended;
                                cx.notify();
                            }))
                            .child(
                                row()
                                    .gap(px(6.))
                                    .child(icon(
                                        "icon/shield.svg",
                                        13.,
                                        if self.options.unattended {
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
                                    .bg(rgb(if self.options.unattended {
                                        pal.status_warn_fg
                                    } else {
                                        pal.border_strong
                                    }))
                                    .when(self.options.unattended, |e| e.justify_end())
                                    .child(
                                        div()
                                            .size(px(12.))
                                            .bg(rgb(pal.text_on_accent))
                                            .rounded_full(),
                                    ),
                            ),
                    )
                    .when(self.options.unattended, |el| {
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
                    .when(!self.status.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(pal.danger_ghost_fg))
                                .child(self.status.clone()),
                        )
                    });
            }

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
        } else {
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
                .when(!self.status.is_empty(), |e| {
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
                            .child(self.status.clone()),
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
