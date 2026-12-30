use crate::{desk::Desk, theme::*, ui::*};
use gpui::{prelude::*, *};

fn short_server_label(raw: &str) -> String {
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

impl Desk {
    pub(crate) fn login(&self, cx: &Context<Self>) -> Div {
        let pal = palette();
        let sign = self.hub.is_registering();
        let busy = self.hub.is_busy();
        let status = self.hub.status();
        let sharing_live = self.sharing.is_active();
        let server_label = short_server_label(&self.server.read(cx).value);
        let hover_glass = pal.bg_surface_2_hover;
        let hover_border = pal.accent_border;
        let hover_link = pal.text_primary;

        let backdrop = linear_gradient(
            165.,
            linear_color_stop(rgb(0x313b54), 0.),
            linear_color_stop(rgb(0x262e42), 1.),
        );

        let corner = div()
            .id("host")
            .role(Role::Button)
            .aria_label(if sharing_live {
                "共享中"
            } else {
                "本机共享"
            })
            .absolute()
            .top(px(14.))
            .right(px(16.))
            .w(px(92.))
            .h(px(30.))
            .px(px(10.))
            .rounded(px(8.))
            .bg(rgba(pal.bg_hud_glass))
            .border_1()
            .border_color(rgba(pal.border_strong))
            .shadow(card_shadow())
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
            }));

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
                                .text_color(rgb(pal.text_muted))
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
                            .text_color(rgb(pal.text_muted))
                            .child(format!("服务器 · {server_label}")),
                    )
                    .child(icon("icon/edit.svg", 10.5, pal.text_muted)),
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
            .shadow(hud_shadow())
            .child(
                col()
                    .items_center()
                    .gap(px(6.))
                    .pb(px(2.))
                    .child(brand_emblem(44., 11.))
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
