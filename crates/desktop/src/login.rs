use crate::{desk::Desk, theme::*, ui::*};
use gpui::{prelude::*, *};
use raydesk_client::settings::other_languages;

fn short_server_label(raw: &str) -> String {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed)
        .trim_end_matches('/');
    if stripped.is_empty() {
        t!("server.not_set").into()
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

        let backdrop = linear_gradient(
            165.,
            linear_color_stop(rgb(0x313b54), 0.),
            linear_color_stop(rgb(0x262e42), 1.),
        );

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
                    // The lowest window has no room for both the emblem and the server settings.
                    .when(!self.server_expanded, |el| el.child(brand_emblem(44., 11.)))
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
                                t!("auth.create_title")
                            } else {
                                t!("auth.sign_in_title")
                            }),
                    ),
            )
            .child(self.user.clone())
            .child(self.password.clone())
            .when(!status.is_empty(), |el| {
                el.child(alert("auth-alert", status.to_owned()))
            })
            .child(
                studio_button(
                    "auth",
                    if busy {
                        t!("auth.connecting")
                    } else if sign {
                        t!("auth.create_account")
                    } else {
                        t!("auth.sign_in")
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
            .child(Self::login_switch(sign, pal, cx))
            .child(div().w_full().h(px(1.)).bg(rgba(pal.border_subtle)))
            .child(self.server_footer(pal, cx));

        div()
            .size_full()
            .bg(backdrop)
            .flex()
            .items_center()
            .justify_center()
            .child(card)
    }

    fn login_switch(sign: bool, pal: &Palette, cx: &Context<Self>) -> Div {
        let hover_link = pal.text_primary;
        row()
            .w_full()
            .justify_center()
            .gap(px(5.))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(pal.text_secondary))
                    .child(if sign {
                        t!("auth.have_account")
                    } else {
                        t!("auth.no_account")
                    }),
            )
            .child(
                div()
                    .id("switch")
                    .role(Role::Button)
                    .aria_label(if sign {
                        t!("auth.back_to_sign_in")
                    } else {
                        t!("auth.register")
                    })
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(pal.accent_text))
                    .cursor_pointer()
                    .hover(move |s| s.text_color(rgb(hover_link)))
                    .child(if sign {
                        t!("auth.back_to_sign_in")
                    } else {
                        t!("auth.register")
                    })
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.hub.toggle_registering();
                        cx.notify();
                    })),
            )
    }

    fn server_footer(&self, pal: &Palette, cx: &Context<Self>) -> Div {
        let server_label = short_server_label(&self.server.read(cx).value);
        if self.server_expanded {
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
                                .child(t!("server.address")),
                        )
                        .child(
                            div()
                                .id("server-collapse")
                                .role(Role::Button)
                                .aria_label(t!("server.hide_settings"))
                                .text_size(px(11.))
                                .text_color(rgb(pal.accent_text))
                                .cursor_pointer()
                                .child(t!("server.hide"))
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.server_expanded = false;
                                    s.user.read(cx).focus_handle().focus(w, cx);
                                    cx.notify();
                                })),
                        ),
                )
                .child(self.server.clone())
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(pal.text_muted))
                        .child(t!("server.key")),
                )
                .child(self.server_key.clone())
        } else {
            let pill_hover = pal.bg_surface_2;
            let link_hover = pal.text_primary;
            row()
                .w_full()
                .justify_center()
                .gap(px(12.))
                .child(
                    row()
                        .id("server-toggle")
                        .role(Role::Button)
                        .aria_label(t!("server.change_settings"))
                        .min_w_0()
                        .h(px(26.))
                        .px(px(11.))
                        .rounded_full()
                        .bg(rgb(pal.bg_input))
                        .border_1()
                        .border_color(rgba(pal.border_subtle))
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
                                .min_w_0()
                                .truncate()
                                .font_family(FONT_MONO)
                                .text_size(px(11.))
                                .text_color(rgb(pal.text_muted))
                                .child(t!("server.current", address = server_label)),
                        )
                        .child(icon("icon/edit.svg", 10.5, pal.text_muted)),
                )
                .children(other_languages().into_iter().map(|locale| {
                    div()
                        .id(SharedString::from(format!("language-{locale}")))
                        .role(Role::Button)
                        .aria_label(t!("language.switch", locale = locale))
                        .flex_none()
                        .text_size(px(11.))
                        .text_color(rgb(pal.accent_text))
                        .cursor_pointer()
                        .hover(move |s| s.text_color(rgb(link_hover)))
                        .child(t!("language.name", locale = locale))
                        .on_click(cx.listener(move |s, _, _, cx| s.switch_language(&locale, cx)))
                }))
        }
    }
}
