#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod field;
mod management;
mod remote;
mod sharing;
mod surface;
mod theme;

use field::Field;
use gpui::{prelude::*, *};
use management::{DesktopHub, HubTab, Overlay, RailSection};
use raydesk_client::api::Server;
use remote::{Remote, format_bytes};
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
        .text_size(px(15.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(pal.text_primary))
        .child(text.into())
}

pub(crate) fn brand_emblem(size_px: f32, radius_px: f32, icon_px: f32, pal: &Palette) -> Div {
    div()
        .size(px(size_px))
        .rounded(px(radius_px))
        .bg(brand_gradient(pal))
        .border_1()
        .border_color(rgba(0xffffff29))
        .shadow(accent_shadow_for(pal.mode))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .child(icon("icon/logo.svg", icon_px, pal.text_on_accent))
}

pub(crate) fn theme_toggle_button(
    id: &'static str,
    pal: &Palette,
    size_px: f32,
    cx: &Context<Desk>,
) -> Stateful<Div> {
    let hover_bg = pal.bg_surface_2_hover;
    let hover_border = pal.accent_border;
    let fg = pal.text_secondary;
    div()
        .id(id)
        .role(Role::Button)
        .aria_label("切换主题")
        .size(px(size_px))
        .rounded(px(8.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(rgba(pal.bg_hud_glass))
        .border_1()
        .border_color(rgba(pal.border_strong))
        .shadow(card_shadow_for(pal.mode))
        .hover(move |s| s.bg(rgb(hover_bg)).border_color(rgba(hover_border)))
        .child(icon(pal.mode.toggle_icon(), 14., fg))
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
    let base = div()
        .id(id)
        .role(Role::Button)
        .aria_label(text_shared.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .px(px(11.))
        .h(px(28.))
        .rounded(px(8.))
        .text_size(px(12.))
        .cursor_pointer();

    let styled = match kind {
        BtnKind::Primary => {
            let hover_grad = brand_hover_gradient(&pal);
            base.bg(brand_gradient(&pal))
                .border_1()
                .border_color(rgba(0xffffff24))
                .shadow(accent_shadow_for(pal.mode))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(pal.text_on_accent))
                .hover(move |s| s.bg(hover_grad))
                .when_some(svg_icon, |el, ic| {
                    el.child(icon(ic, 12.5, pal.text_on_accent))
                })
        }
        BtnKind::Secondary => {
            let hover_bg = pal.bg_surface_2_hover;
            base.bg(rgb(pal.bg_surface_2))
                .border_1()
                .border_color(rgba(pal.border_strong))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(pal.text_primary))
                .hover(move |s| s.bg(rgb(hover_bg)))
                .when_some(svg_icon, |el, ic| {
                    el.child(icon(ic, 12.5, pal.text_secondary))
                })
        }
        BtnKind::Danger => {
            let hover_grad = danger_hover_gradient();
            base.bg(danger_gradient())
                .border_1()
                .border_color(rgba(0xffffff29))
                .shadow(danger_shadow())
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(pal.text_on_accent))
                .hover(move |s| s.bg(hover_grad))
                .when_some(svg_icon, |el, ic| {
                    el.child(icon(ic, 12.5, pal.text_on_accent))
                })
        }
        BtnKind::DangerSubtle => {
            let hover_bg = pal.danger_ghost_bg;
            let hover_fg = pal.danger_ghost_fg;
            let hover_border = pal.danger_ghost_border;
            base.bg(rgb(pal.bg_surface_1))
                .border_1()
                .border_color(rgba(pal.border_strong))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(pal.text_secondary))
                .hover(move |s| {
                    s.bg(rgb(hover_bg))
                        .border_color(rgb(hover_border))
                        .text_color(rgb(hover_fg))
                })
                .when_some(svg_icon, |el, ic| {
                    el.child(icon(ic, 12.5, pal.text_secondary))
                })
        }
    };

    styled
        .child(text_shared)
        .on_click(cx.listener(move |s, _, w, cx| {
            action(s, w, cx);
            cx.notify()
        }))
}

pub(crate) fn short_server_label(raw: &str) -> String {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed)
        .trim_end_matches('/');
    if stripped.is_empty() {
        "未配置".into()
    } else {
        stripped.to_owned()
    }
}

pub(crate) struct Desk {
    pub(crate) main_window: AnyWindowHandle,
    pub(crate) focus: FocusHandle,
    pub(crate) server: Entity<Field>,
    pub(crate) server_expanded: bool,
    pub(crate) user: Entity<Field>,
    pub(crate) password: Entity<Field>,
    pub(crate) signup: Entity<Field>,
    pub(crate) dialog_fields: Vec<Entity<Field>>,
    pub(crate) palette_query: Option<Entity<Field>>,
    pub(crate) hub: DesktopHub,
    pub(crate) remote: Option<Remote>,
    pub(crate) surface: surface::NativeSurface,
    pub(crate) clipboard: surface::NativeClipboard,
    pub(crate) sharing: sharing::Sharing,
    pub(crate) view_sharing: bool,
}

impl Desk {
    fn new(w: &mut Window, cx: &mut Context<Self>, platform: std::rc::Rc<dyn Platform>) -> Self {
        cx.observe_global::<ThemeState>(|_, cx| cx.notify())
            .detach();
        let endpoint =
            std::env::var("RAYDESK_SERVER").unwrap_or_else(|_| "http://127.0.0.1:9120".into());
        let user = Field::new_styled(
            "用户名",
            "输入账号用户名",
            String::new(),
            false,
            false,
            false,
            cx,
        );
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
                let Ok(poll_target) = this.update(cx, |s, _| {
                    s.clipboard.poll();
                    s.hub.begin_profile_poll(s.remote.is_some())
                }) else {
                    break;
                };
                if let Some((user, revision)) = poll_target
                    && let Ok(Ok(data)) =
                        tokio::spawn(DesktopHub::fetch_current_profile(user)).await
                {
                    let _ = this.update_in(cx, |s, w, cx| {
                        let hold = s.view_sharing || s.sharing.is_active() || s.remote.is_some();
                        if s.hub.apply_polled_profile(revision, data, hold) {
                            s.dialog_fields.clear();
                            s.palette_query = None;
                            s.password.read(cx).focus_handle().focus(w, cx);
                        }
                        cx.notify();
                    });
                }
            }
        })
        .detach();
        let sharing = sharing::Sharing::new(cx);
        let (surface, clipboard) = surface::connect_platform(w, platform);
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
            server_expanded: false,
            password: Field::new_styled(
                "密码",
                "输入账号密码",
                String::new(),
                true,
                false,
                false,
                cx,
            ),
            signup: Field::new_styled("注册码", "选填", String::new(), true, true, false, cx),
            dialog_fields: Vec::new(),
            palette_query: None,
            hub: DesktopHub::new(),
            remote: None,
            surface,
            clipboard,
            sharing,
            view_sharing: false,
        }
    }

    fn auth(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.hub.begin_auth() {
            return;
        }
        let url = self.server.read(cx).value.trim().to_owned();
        let name = self.user.read(cx).value.trim().to_owned();
        let password = self.password.read(cx).value.clone();
        let key = self
            .hub
            .is_registering()
            .then(|| self.signup.read(cx).value.clone());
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
                match result {
                    Ok((user, profile)) => {
                        s.hub.sign_in(user, profile);
                        s.server_expanded = false;
                        s.password.update(cx, |f, cx| f.clear(cx));
                        s.signup.update(cx, |f, cx| f.clear(cx));
                        s.focus.focus(w, cx);
                    }
                    Err(e) => {
                        s.hub.fail_auth(e.to_string());
                        s.password.read(cx).focus_handle().focus(w, cx);
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }

    pub(crate) fn logout(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.view_sharing = false;
        if let Some(user) = self.hub.take_client_for_logout() {
            tokio::spawn(DesktopHub::revoke_session(user));
        }
        self.signed_out("", w, cx);
    }

    pub(crate) fn signed_out(&mut self, message: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.hub.sign_out(message);
        self.dialog_fields.clear();
        self.palette_query = None;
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
            } else if !e.is_held
                && k.modifiers.control
                && k.modifiers.shift
                && !k.modifiers.alt
                && k.key.eq_ignore_ascii_case("m")
            {
                remote.core.toggle_perf_bar();
                w.prevent_default();
                cx.notify();
            } else if !e.is_held
                && k.modifiers.control
                && k.modifiers.shift
                && !k.modifiers.alt
                && k.key.eq_ignore_ascii_case("o")
            {
                remote.core.toggle_menu();
                w.prevent_default();
                cx.notify();
            } else if k.key == "escape" && remote.dismiss_overlay() {
                cx.notify();
            } else if remote.local_paste(k) {
                if !e.is_held {
                    self.push_clipboard(true, cx);
                    cx.notify()
                }
            } else {
                remote.key(k, true);
            }
            return;
        }
        if self.view_sharing {
            if !e.is_held {
                if self.hub.is_authenticated()
                    && (k.modifiers.control || k.modifiers.platform)
                    && k.key == "k"
                {
                    self.view_sharing = false;
                    self.open_palette(w, cx);
                    w.prevent_default();
                    cx.notify();
                    return;
                }
                self.sharing_key(k, w, cx)
            }
            return;
        }
        match self.hub.overlay() {
            Overlay::Palette(_) => {
                if !e.is_held {
                    self.palette_key(k, w, cx);
                }
                return;
            }
            Overlay::Dialog(_) => {
                if !e.is_held {
                    self.dialog_key(k, w, cx);
                }
                return;
            }
            Overlay::OrgMenu => {
                if !e.is_held && k.key == "escape" {
                    self.hub.close_overlay();
                    cx.notify();
                    return;
                }
            }
            Overlay::None => {}
        }
        if self.hub.is_authenticated()
            && !e.is_held
            && (k.modifiers.control || k.modifiers.platform)
            && k.key == "k"
        {
            self.open_palette(w, cx);
            w.prevent_default();
            cx.notify();
            return;
        }
        match (self.hub.is_authenticated(), k.key.as_str()) {
            (false, "tab") => {
                let mut fields = Vec::with_capacity(4);
                if self.server_expanded {
                    fields.push(&self.server);
                }
                fields.push(&self.user);
                fields.push(&self.password);
                if self.hub.is_registering() {
                    fields.push(&self.signup);
                }
                Self::tab(&fields, k.modifiers.shift, w, cx);
            }
            (false, "enter") => self.auth(w, cx),
            (true, "left" | "right" | "up" | "down")
                if !e.is_held && self.hub.tab() == HubTab::Devices =>
            {
                let cols = if f32::from(w.viewport_size().width) >= 1020.0 {
                    3
                } else {
                    2
                };
                let delta: isize = match k.key.as_str() {
                    "left" => -1,
                    "right" => 1,
                    "up" => -(cols as isize),
                    "down" => cols as isize,
                    _ => 0,
                };
                self.hub.move_device_selection(delta);
                w.prevent_default();
            }
            (true, "enter") if !e.is_held && self.hub.tab() == HubTab::Devices => {
                if let Some(device) = self.hub.request_quick_connect() {
                    self.connect(device, w, cx);
                }
            }
            _ => return,
        }
        cx.notify()
    }

    fn login(&self, cx: &Context<Self>) -> Div {
        let pal = palette(cx);
        let sign = self.hub.is_registering();
        let busy = self.hub.is_busy();
        let status = self.hub.status();
        let sharing_live = self.sharing.is_active();
        let server_label = short_server_label(&self.server.read(cx).value);
        let hover_glass = pal.bg_surface_2_hover;
        let hover_border = pal.accent_border;
        let hover_link = pal.text_primary;

        let backdrop = match pal.mode {
            ThemeMode::Dark => linear_gradient(
                165.,
                linear_color_stop(rgb(0x131a2f), 0.),
                linear_color_stop(rgb(0x090c14), 1.),
            ),
            ThemeMode::Light => rgb(pal.bg_app).into(),
        };

        let corner = row()
            .absolute()
            .top(px(14.))
            .right(px(16.))
            .gap(px(8.))
            .child(
                div()
                    .id("host")
                    .role(Role::Button)
                    .aria_label(if sharing_live {
                        "共享中"
                    } else {
                        "本机共享"
                    })
                    .w(px(92.))
                    .h(px(30.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .bg(rgba(pal.bg_hud_glass))
                    .border_1()
                    .border_color(rgba(pal.border_strong))
                    .shadow(card_shadow_for(pal.mode))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover_glass)).border_color(rgba(hover_border)))
                    .when(sharing_live, |el| {
                        el.child(
                            div()
                                .size(px(6.))
                                .rounded_full()
                                .bg(rgb(pal.status_online_fg)),
                        )
                    })
                    .child(icon(
                        "icon/cast.svg",
                        13.,
                        if sharing_live {
                            pal.status_online_fg
                        } else {
                            pal.text_secondary
                        },
                    ))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(pal.text_primary))
                            .child(if sharing_live {
                                "共享中"
                            } else {
                                "本机共享"
                            }),
                    )
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.open_sharing(w, cx);
                        cx.notify();
                    })),
            )
            .child(theme_toggle_button("auth-theme", &pal, 30., cx));

        let server_footer = if self.server_expanded {
            col()
                .w_full()
                .gap(px(6.))
                .child(
                    row()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(pal.text_muted_aa))
                                .child("服务器地址"),
                        )
                        .child(
                            div()
                                .id("server-collapse")
                                .role(Role::Button)
                                .aria_label("收起服务器地址")
                                .text_size(px(11.))
                                .text_color(rgb(pal.accent_text))
                                .cursor_pointer()
                                .child("收起")
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.server_expanded = false;
                                    s.user.read(cx).focus_handle().focus(w, cx);
                                    cx.notify();
                                })),
                        ),
                )
                .child(self.server.clone())
        } else {
            let pill_hover = pal.bg_surface_2;
            div().w_full().flex().justify_center().child(
                div()
                    .id("server-toggle")
                    .role(Role::Button)
                    .aria_label("修改服务器地址")
                    .h(px(26.))
                    .px(px(11.))
                    .rounded_full()
                    .bg(rgb(pal.bg_input))
                    .border_1()
                    .border_color(rgba(pal.border_subtle))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(pill_hover)))
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.server_expanded = true;
                        s.server.read(cx).focus_handle().focus(w, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(11.))
                            .text_color(rgb(pal.text_muted_aa))
                            .child(format!("服务器 · {server_label}")),
                    )
                    .child(icon("icon/edit.svg", 10.5, pal.text_muted_aa)),
            )
        };

        let card = col()
            .w(px(352.))
            .p(px(22.))
            .gap(px(12.))
            .rounded(px(14.))
            .bg(rgb(pal.bg_surface_1))
            .border_1()
            .border_color(rgba(pal.border_strong))
            .shadow(hud_shadow_for(pal.mode))
            .child(
                col()
                    .items_center()
                    .gap(px(6.))
                    .pb(px(2.))
                    .child(brand_emblem(40., 11., 20., &pal))
                    .child(
                        div()
                            .pt(px(2.))
                            .text_size(px(17.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(pal.text_primary))
                            .child("Raydesk"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(pal.text_secondary))
                            .child(if sign {
                                "创建新账号"
                            } else {
                                "登录到工作空间"
                            }),
                    ),
            )
            .child(self.user.clone())
            .child(self.password.clone())
            .when(sign, |el| el.child(self.signup.clone()))
            .when(!status.is_empty(), |el| {
                el.child(
                    div()
                        .id("auth-alert")
                        .role(Role::Alert)
                        .px(px(10.))
                        .py(px(7.))
                        .rounded(px(8.))
                        .bg(rgb(pal.danger_ghost_bg))
                        .border_1()
                        .border_color(rgb(pal.danger_ghost_border))
                        .text_size(px(11.5))
                        .text_color(rgb(pal.danger_ghost_fg))
                        .child(status.to_owned()),
                )
            })
            .child(
                studio_button(
                    "auth",
                    if busy {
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
                .h(px(36.))
                .rounded(px(8.))
                .text_size(px(13.)),
            )
            .child(
                row()
                    .w_full()
                    .justify_center()
                    .gap(px(5.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(pal.text_secondary))
                            .child(if sign {
                                "已有账号？"
                            } else {
                                "还没有账号？"
                            }),
                    )
                    .child(
                        div()
                            .id("switch")
                            .role(Role::Button)
                            .aria_label(if sign { "返回登录" } else { "注册账号" })
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(pal.accent_text))
                            .cursor_pointer()
                            .hover(move |s| s.text_color(rgb(hover_link)))
                            .child(if sign { "返回登录" } else { "注册账号" })
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.hub.toggle_registering();
                                cx.notify();
                            })),
                    ),
            )
            .child(div().w_full().h(px(1.)).bg(rgba(pal.border_subtle)))
            .child(server_footer);

        div()
            .size_full()
            .relative()
            .bg(backdrop)
            .flex()
            .items_center()
            .justify_center()
            .child(corner)
            .child(card)
    }
}

impl Render for Desk {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = palette(cx);
        let in_hub = self.remote.is_none() && !self.view_sharing && self.hub.is_authenticated();
        let body = if let Some(remote) = &mut self.remote {
            remote.render(w, cx, &mut self.surface)
        } else if self.view_sharing {
            let signed_in = self.hub.profile().cloned();
            let sharing_content =
                self.sharing
                    .render(&self.server, self.hub.is_busy(), signed_in.is_some(), cx);
            if let Some(p) = signed_in {
                row()
                    .size_full()
                    .gap(px(0.))
                    .bg(rgb(pal.bg_app))
                    .child(self.render_rail(RailSection::Sharing, &p, &pal, cx))
                    .child(div().flex_1().min_w_0().h_full().child(sharing_content))
            } else {
                sharing_content
            }
        } else if let Some(p) = self.hub.profile().cloned() {
            self.devices(&p, w, cx)
        } else {
            self.login(cx)
        }
        .into_any_element();

        let overlay_el = if in_hub {
            match self.hub.overlay().clone() {
                Overlay::None => None,
                Overlay::OrgMenu => Some(deferred(self.render_org_menu(cx)).with_priority(95)),
                Overlay::Dialog(dialog) => {
                    Some(deferred(self.render_dialog(&dialog, cx)).with_priority(100))
                }
                Overlay::Palette(_) => Some(deferred(self.render_palette(cx)).with_priority(110)),
            }
        } else {
            None
        };

        div()
            .size_full()
            .relative()
            .bg(rgb(pal.bg_app))
            .text_color(rgb(pal.text_primary))
            .text_size(px(12.5))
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
            .children(overlay_el)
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
