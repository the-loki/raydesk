#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod field;
mod management;
mod remote;
#[cfg(target_os = "linux")]
mod selection;
mod sharing;
mod theme;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "linux")]
mod x11;

use field::Field;
use gpui::{prelude::*, *};
use raydesk_client::api::{Server, User};
use raydesk_shared::Profile;
use remote::Remote;
use std::{borrow::Cow, time::Duration};
use theme::*;

struct Assets;
impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = theme::svg_asset(path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        let bytes: &[u8] = match path {
            "logo.svg" => include_bytes!("../../../web/logo.svg"),
            "desks.svg" => include_bytes!("../../../web/desks.svg"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(bytes)))
    }
    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(vec![])
    }
}

#[derive(Clone, Copy)]
pub(crate) enum BtnKind {
    Primary,
    Secondary,
    Ghost,
    Danger,
    DangerSubtle,
}

pub(crate) fn row() -> Div {
    div().flex().items_center().gap(px(6.))
}

pub(crate) fn col() -> Div {
    div().flex().flex_col()
}

pub(crate) fn heading(text: impl Into<SharedString>, pal: &Palette) -> Div {
    div()
        .text_size(px(14.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(pal.text_primary))
        .child(text.into())
}

pub(crate) fn brand_mark(pal: &Palette) -> Div {
    row()
        .gap(px(7.))
        .child(
            div()
                .size(px(20.))
                .rounded(px(5.))
                .bg(rgb(pal.accent_primary))
                .flex()
                .items_center()
                .justify_center()
                .child(icon("icon/logo.svg", 12., pal.text_on_accent)),
        )
        .child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(pal.text_primary))
                .child("Raydesk"),
        )
}

pub(crate) fn theme_toggle_button(
    id: &'static str,
    pal: &Palette,
    size_px: f32,
    cx: &Context<Desk>,
) -> Stateful<Div> {
    let hover_bg = pal.bg_surface_2_hover;
    let fg = pal.text_secondary;
    div()
        .id(id)
        .role(Role::Button)
        .aria_label("切换主题")
        .size(px(size_px))
        .rounded(px(5.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(rgb(pal.bg_surface_1))
        .border_1()
        .border_color(rgb(pal.border_subtle))
        .hover(move |s| s.bg(rgb(hover_bg)))
        .child(icon(pal.mode.toggle_icon(), 13., fg))
        .on_click(cx.listener(|_, _, _, cx| {
            toggle_theme(cx);
            cx.notify();
        }))
}

pub(crate) fn studio_button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    svg_icon: Option<&'static str>,
    kind: BtnKind,
    cx: &Context<Desk>,
    action: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
) -> Stateful<Div> {
    let pal = palette(cx);
    let text_shared: SharedString = text.into();
    let (bg_color, hover_bg, fg_color, hover_fg, border_opt) = match kind {
        BtnKind::Primary => (
            pal.accent_primary,
            pal.accent_hover,
            pal.text_on_accent,
            pal.text_on_accent,
            None,
        ),
        BtnKind::Secondary => (
            pal.bg_surface_2,
            pal.bg_surface_2_hover,
            pal.text_primary,
            pal.text_primary,
            Some(pal.border_subtle),
        ),
        BtnKind::Ghost => (
            pal.bg_surface_1,
            pal.bg_surface_2,
            pal.text_secondary,
            pal.text_primary,
            None,
        ),
        BtnKind::Danger => (
            pal.danger_solid,
            pal.danger_solid_hover,
            pal.text_on_accent,
            pal.text_on_accent,
            None,
        ),
        BtnKind::DangerSubtle => (
            pal.danger_ghost_bg,
            pal.danger_ghost_hover,
            pal.danger_ghost_fg,
            pal.danger_ghost_fg,
            Some(pal.danger_ghost_border),
        ),
    };
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(text_shared.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .px(px(9.))
        .h(px(26.))
        .rounded(px(5.))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .bg(rgb(bg_color))
        .text_color(rgb(fg_color))
        .when_some(border_opt, |el, b| el.border_1().border_color(rgb(b)))
        .hover(move |s| s.bg(rgb(hover_bg)).text_color(rgb(hover_fg)))
        .when_some(svg_icon, |el, ic| el.child(icon(ic, 12.5, fg_color)))
        .child(text_shared)
        .on_click(cx.listener(move |s, _, w, cx| {
            action(s, w, cx);
            cx.notify()
        }))
}

pub(crate) struct Desk {
    pub(crate) main_window: AnyWindowHandle,
    pub(crate) focus: FocusHandle,
    pub(crate) server: Entity<Field>,
    pub(crate) user: Entity<Field>,
    pub(crate) password: Entity<Field>,
    pub(crate) signup: Entity<Field>,
    pub(crate) registering: bool,
    pub(crate) busy: bool,
    pub(crate) status: String,
    pub(crate) account: Option<(User, Profile)>,
    pub(crate) org: usize,
    pub(crate) org_menu: bool,
    pub(crate) management: bool,
    pub(crate) dialog: Option<management::Dialog>,
    pub(crate) palette: Option<management::CommandPalette>,
    pub(crate) revision: u64,
    pub(crate) remote: Option<Remote>,
    #[cfg(target_os = "linux")]
    pub(crate) video: Option<Box<dyn remote::Output>>,
    #[cfg(target_os = "linux")]
    pub(crate) selection: Option<selection::Selection>,
    pub(crate) sharing: sharing::Sharing,
    pub(crate) view_sharing: bool,
}

impl Desk {
    fn new(w: &mut Window, cx: &mut Context<Self>, _platform: std::rc::Rc<dyn Platform>) -> Self {
        cx.observe_global::<ThemeState>(|_, cx| cx.notify())
            .detach();
        let endpoint =
            std::env::var("RAYDESK_SERVER").unwrap_or_else(|_| "http://127.0.0.1:9120".into());
        let user = Field::new_styled("用户名", "用户名", String::new(), false, false, false, cx);
        user.read(cx).focus_handle().focus(w, cx);
        cx.observe_window_activation(w, |s, w, cx| {
            if !w.is_window_active()
                && let Some(remote) = &mut s.remote
            {
                remote.reset()
            }
            cx.notify()
        })
        .detach();
        cx.spawn_in(w, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let Ok(account) = this.update(cx, |s, _| {
                    #[cfg(target_os = "linux")]
                    if let Some(selection) = &mut s.selection {
                        selection.dispatch();
                    }
                    if s.busy
                        || s.remote.is_some()
                        || s.dialog.is_some()
                        || s.palette.is_some()
                        || s.org_menu
                    {
                        return None;
                    }
                    s.account
                        .as_ref()
                        .map(|(user, _)| (user.clone(), s.revision))
                }) else {
                    break;
                };
                if let Some((user, revision)) = account
                    && let Ok(Ok(data)) =
                        tokio::spawn(async move { user.current_profile().await }).await
                {
                    let _ = this.update_in(cx, |s, w, cx| {
                        if s.revision == revision {
                            if let Some(data) = data {
                                s.update_profile(data, None);
                            } else if !s.busy
                                && !s.view_sharing
                                && !s.sharing.is_active()
                                && s.remote.is_none()
                            {
                                s.signed_out("登录已失效，请重新登录", w, cx);
                            }
                            cx.notify()
                        }
                    });
                }
            }
        })
        .detach();
        let sharing = sharing::Sharing::new(cx);
        Self {
            main_window: w.window_handle(),
            focus: cx.focus_handle(),
            user,
            server: Field::new_styled(
                "服务器地址",
                "http://127.0.0.1:9120",
                endpoint,
                false,
                true,
                true,
                cx,
            ),
            password: Field::new_styled(
                "密码",
                "至少 12 位",
                String::new(),
                true,
                false,
                false,
                cx,
            ),
            signup: Field::new_styled("注册码", "选填", String::new(), true, true, false, cx),
            registering: false,
            busy: false,
            status: String::new(),
            account: None,
            org: 0,
            org_menu: false,
            management: false,
            dialog: None,
            palette: None,
            revision: 0,
            remote: None,
            #[cfg(target_os = "linux")]
            video: None,
            #[cfg(target_os = "linux")]
            selection: selection::Selection::new(w, _platform).ok().flatten(),
            sharing,
            view_sharing: false,
        }
    }

    fn auth(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let url = self.server.read(cx).value.trim().to_owned();
        let name = self.user.read(cx).value.trim().to_owned();
        let password = self.password.read(cx).value.clone();
        let key = self.registering.then(|| self.signup.read(cx).value.clone());
        self.busy = true;
        self.status.clear();
        self.focus.focus(w, cx);
        let task = tokio::spawn(async move {
            let user = Server::new(&url)?
                .auth(&name, &password, key.as_deref())
                .await?;
            let profile = user.profile().await?;
            Ok::<_, anyhow::Error>((user, profile))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                s.busy = false;
                match result {
                    Ok(pair) => {
                        s.account = Some(pair);
                        s.password.update(cx, |f, cx| f.clear(cx));
                        s.signup.update(cx, |f, cx| f.clear(cx));
                        s.focus.focus(w, cx);
                    }
                    Err(e) => {
                        s.status = e.to_string();
                        s.password.read(cx).focus_handle().focus(w, cx)
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }

    pub(crate) fn logout(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((user, _)) = self.account.take() {
            tokio::spawn(async move {
                let _ = user.logout().await;
            });
        }
        self.signed_out("", w, cx);
    }

    pub(crate) fn signed_out(&mut self, message: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.account = None;
        self.status = message.into();
        self.org = 0;
        self.org_menu = false;
        self.management = false;
        self.dialog = None;
        self.palette = None;
        self.revision += 1;
        self.registering = false;
        let focus = if message.is_empty() {
            &self.user
        } else {
            &self.password
        };
        focus.read(cx).focus_handle().focus(w, cx);
    }

    pub(crate) fn tab(
        fields: &[&Entity<Field>],
        reverse: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = fields
            .iter()
            .position(|f| f.read(cx).active(w))
            .unwrap_or(0);
        let next = (here + if reverse { fields.len() - 1 } else { 1 }) % fields.len();
        fields[next].read(cx).focus_handle().focus(w, cx);
        w.prevent_default();
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        if let Some(remote) = &mut self.remote {
            if k.modifiers.control
                && ((k.modifiers.alt && k.key == "escape")
                    || (k.modifiers.shift && !k.modifiers.alt && k.key == "f12"))
            {
                self.disconnect(w, cx);
            } else if k.key == "escape" && (remote.popover.is_some() || remote.panel) {
                remote.popover = None;
                remote.panel = false;
                cx.notify();
            } else if remote.local_paste(k) {
                if !e.is_held {
                    self.push_clipboard(true);
                    cx.notify()
                }
            } else {
                remote.key(k, true);
            }
            return;
        }
        if self.view_sharing {
            if !e.is_held {
                self.sharing_key(k, w, cx)
            }
            return;
        }
        if self.palette.is_some() {
            if !e.is_held {
                self.palette_key(k, w, cx);
            }
            return;
        }
        if self.dialog.is_some() {
            if !e.is_held {
                self.dialog_key(k, w, cx)
            }
            return;
        }
        if self.org_menu && !e.is_held && k.key == "escape" {
            self.org_menu = false;
            cx.notify();
            return;
        }
        if self.account.is_some()
            && !e.is_held
            && (k.modifiers.control || k.modifiers.platform)
            && k.key == "k"
        {
            self.org_menu = false;
            self.open_palette(w, cx);
            w.prevent_default();
            cx.notify();
            return;
        }
        match (&self.account, k.key.as_str()) {
            (None, "tab") => {
                let mut fields = vec![&self.server, &self.user, &self.password];
                if self.registering {
                    fields.push(&self.signup)
                }
                Self::tab(&fields, k.modifiers.shift, w, cx);
            }
            (None, "enter") => self.auth(w, cx),
            (Some((_, p)), "enter") if !e.is_held && !self.management => {
                if let Some(device) = p
                    .orgs
                    .get(self.org)
                    .and_then(|o| management::first_available_device(&o.devices))
                {
                    self.connect(device, w, cx)
                }
            }
            _ => return,
        }
        cx.notify()
    }

    fn login(&self, cx: &Context<Self>) -> Div {
        let pal = palette(cx);
        let sign = self.registering;
        let sharing_live = self.sharing.is_active();
        let top_bar = row()
            .w_full()
            .h(px(32.))
            .px(px(12.))
            .justify_between()
            .border_b_1()
            .border_color(rgb(pal.border_subtle))
            .bg(rgb(pal.bg_rail))
            .child(
                row()
                    .gap(px(10.))
                    .child(brand_mark(&pal))
                    .child(div().w(px(1.)).h(px(14.)).bg(rgb(pal.border_strong)))
                    .child(div().w(px(214.)).child(self.server.clone())),
            )
            .child(
                row()
                    .gap(px(6.))
                    .child(theme_toggle_button("auth-theme", &pal, 24., cx))
                    .child(
                        studio_button(
                            "host",
                            if sharing_live {
                                "共享中"
                            } else {
                                "本机共享"
                            },
                            Some("icon/cast.svg"),
                            BtnKind::Secondary,
                            cx,
                            Self::open_sharing,
                        )
                        .w(px(82.))
                        .h(px(24.)),
                    ),
            );

        let card = col()
            .w(px(316.))
            .p(px(18.))
            .gap(px(10.))
            .rounded(px(10.))
            .bg(rgb(pal.bg_surface_1))
            .border_1()
            .border_color(rgb(pal.border_strong))
            .shadow(hud_shadow_for(pal.mode))
            .child(
                row()
                    .gap(px(7.))
                    .child(icon("icon/shield.svg", 13.5, pal.accent_primary))
                    .child(heading(if sign { "创建账号" } else { "登录" }, &pal)),
            )
            .child(self.user.clone())
            .child(self.password.clone())
            .when(sign, |el| el.child(self.signup.clone()))
            .when(!self.status.is_empty(), |el| {
                el.child(
                    div()
                        .id("auth-alert")
                        .role(Role::Alert)
                        .px(px(9.))
                        .py(px(6.))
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
                    "auth",
                    if self.busy {
                        "连接中…"
                    } else if sign {
                        "创建账号"
                    } else {
                        "登录"
                    },
                    None,
                    BtnKind::Primary,
                    cx,
                    Self::auth,
                )
                .w_full()
                .h(px(30.))
                .rounded(px(6.))
                .text_size(px(12.)),
            )
            .child(
                studio_button(
                    "switch",
                    if sign { "返回登录" } else { "注册账号" },
                    None,
                    BtnKind::Ghost,
                    cx,
                    |s, _, _| {
                        if !s.busy {
                            s.registering = !s.registering;
                            s.status.clear()
                        }
                    },
                )
                .w_full()
                .h(px(26.)),
            );

        col().size_full().bg(rgb(pal.bg_app)).child(top_bar).child(
            div()
                .flex()
                .flex_1()
                .w_full()
                .items_center()
                .justify_center()
                .child(card),
        )
    }
}

impl Render for Desk {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = palette(cx);
        let in_hub = self.remote.is_none() && !self.view_sharing && self.account.is_some();
        let body = if let Some(remote) = &mut self.remote {
            remote.render(
                w,
                cx,
                #[cfg(target_os = "linux")]
                &mut self.video,
            )
        } else if self.view_sharing {
            self.sharing.render(&self.server, self.busy, cx)
        } else if let Some((_, p)) = &self.account {
            self.devices(p, cx)
        } else {
            self.login(cx)
        }
        .into_any_element();

        let org_popover = if in_hub && self.org_menu {
            Some(deferred(self.render_org_menu(cx)).with_priority(95))
        } else {
            None
        };

        let modal_overlay = if in_hub {
            self.dialog.as_ref().map(|dialog| {
                let org_name = self
                    .account
                    .as_ref()
                    .and_then(|(_, p)| p.orgs.get(self.org))
                    .map(|o| o.name.as_str())
                    .unwrap_or("当前组织");
                deferred(dialog.render(&self.status, self.busy, org_name, cx)).with_priority(100)
            })
        } else {
            None
        };

        let palette_overlay = if in_hub && self.palette.is_some() {
            Some(deferred(self.render_palette(cx)).with_priority(110))
        } else {
            None
        };

        div()
            .size_full()
            .relative()
            .bg(rgb(pal.bg_app))
            .text_color(rgb(pal.text_primary))
            .text_size(px(12.))
            .font_family(FONT_UI)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_key_up(cx.listener(|s, e: &KeyUpEvent, _, _| {
                if let Some(r) = &mut s.remote {
                    r.key(&e.keystroke, false)
                }
            }))
            .on_modifiers_changed(cx.listener(|s, e: &ModifiersChangedEvent, _, _| {
                if let Some(r) = &mut s.remote {
                    r.modifiers(e.modifiers)
                }
            }))
            .child(body)
            .children(org_popover)
            .children(modal_overlay)
            .children(palette_overlay)
    }
}

struct Diagnostics;
impl log::Log for Diagnostics {
    fn enabled(&self, meta: &log::Metadata) -> bool {
        ["gpui", "wgpu", "raydesk"]
            .iter()
            .any(|prefix| meta.target().starts_with(prefix))
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            eprintln!("{} {}", r.target(), r.args())
        }
    }
    fn flush(&self) {}
}

fn main() {
    // SAFETY: the runtime and desktop have not been started yet.
    unsafe { raydesk_client::configure_video_memory() };
    if std::env::var_os("RAYDESK_RENDER_LOG").is_some() {
        let _ = log::set_logger(&Diagnostics);
        log::set_max_level(log::LevelFilter::Info);
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let _guard = runtime.enter();
    let platform = gpui_platform::current_platform(false);
    Application::with_platform(platform.clone())
        .with_assets(Assets)
        .run(move |cx| {
            cx.set_global(ThemeState(ThemeMode::from_env()));
            let bounds = Bounds::centered(None, size(px(LAUNCHER_WIDTH), px(LAUNCHER_HEIGHT)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(LAUNCHER_MIN_WIDTH), px(LAUNCHER_MIN_HEIGHT))),
                app_id: Some("org.raydesk.Raydesk".into()),
                ..Default::default()
            };
            let main_id = std::rc::Rc::new(std::cell::Cell::new(None));
            let main_id_closed = main_id.clone();
            cx.on_window_closed(move |cx, closed| {
                if Some(closed) == main_id_closed.get() || cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            cx.open_window(options, move |w, cx| {
                main_id.set(Some(w.window_handle().window_id()));
                w.set_window_title("Raydesk");
                cx.new(|cx| Desk::new(w, cx, platform))
            })
            .detach_and_log_err(cx);
            cx.activate(true)
        });
    drop(_guard);
    runtime.shutdown_timeout(Duration::from_secs(2));
}
