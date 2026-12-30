use super::{core::ConsentView, floating::drag_grip};
use crate::{desk::Desk, theme::*, ui::*};
use gpui::{prelude::*, *};
use std::time::Instant;

pub(super) struct ConsentCardWindow {
    desk: Entity<Desk>,
    focus: FocusHandle,
}

impl ConsentCardWindow {
    pub(super) fn new(desk: Entity<Desk>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        cx.observe(&desk, |_, _, cx| cx.notify()).detach();
        Self { desk, focus }
    }

    fn requester(consent: &ConsentView) -> Div {
        let pal = palette();
        let avatar_char = consent
            .user
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "U".into());
        row()
            .h(px(44.))
            .px(px(10.))
            .rounded(px(9.))
            .bg(rgb(pal.bg_surface_2))
            .border_1()
            .border_color(rgba(pal.border_subtle))
            .justify_between()
            .gap(px(8.))
            .child(
                row()
                    .gap(px(8.))
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .size(px(26.))
                            .rounded_full()
                            .bg(rgb(pal.bg_surface_3))
                            .border_1()
                            .border_color(rgba(pal.accent_border))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(pal.accent_text))
                            .child(avatar_char),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(pal.text_primary))
                            .truncate()
                            .child(consent.user.clone()),
                    ),
            )
            .child(
                pill(20., 7., Tone::neutral())
                    .bg(rgb(pal.bg_surface_1))
                    .flex_none()
                    .text_size(px(10.5))
                    .child(consent.organization.clone()),
            )
    }

    fn decisions(&self, consent: &ConsentView) -> Div {
        let pal = palette();
        let desk_decline = self.desk.clone();
        let desk_approve = self.desk.clone();
        let decline_hover = pal.bg_surface_2_hover;
        let approve_hover = brand_hover_gradient();
        row()
            .h(px(32.))
            .gap(px(8.))
            .child(
                div()
                    .id("consent-decline")
                    .role(Role::Button)
                    .aria_label(t!("consent.decline"))
                    .flex_1()
                    .h(px(32.))
                    .rounded(px(8.))
                    .bg(rgb(pal.bg_surface_2))
                    .border_1()
                    .border_color(rgba(pal.border_strong))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(pal.text_primary))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(decline_hover)))
                    .child(consent.decline_label.clone())
                    .on_click(move |_, _, cx| {
                        desk_decline.update(cx, |d, cx| d.decide_consent_click(false, cx));
                    }),
            )
            .child(
                div()
                    .id("consent-approve")
                    .role(Role::Button)
                    .aria_label(t!("consent.allow"))
                    .flex_1()
                    .h(px(32.))
                    .rounded(px(8.))
                    .when(consent.cooldown_complete, |el| {
                        el.bg(brand_gradient())
                            .border_1()
                            .border_color(rgba(0xffffff24))
                            .hover(move |s| s.bg(approve_hover))
                    })
                    .when(!consent.cooldown_complete, |el| {
                        el.bg(rgb(0x3b4d7c))
                            .border_1()
                            .border_color(rgba(0xffffff1a))
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(pal.text_on_accent))
                    .cursor_pointer()
                    .child(consent.approve_label.clone())
                    .on_click(move |_, _, cx| {
                        desk_approve.update(cx, |d, cx| d.decide_consent_click(true, cx));
                    }),
            )
    }
}

impl Render for ConsentCardWindow {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = palette();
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
                title: t!("consent.window").into(),
                width: CONSENT_WIDTH,
                height: CONSENT_HEIGHT,
                user: String::new(),
                organization: t!("org.current").into(),
                remaining_secs: 0,
                cooldown_complete: true,
                approve_label: t!("consent.allow_key").into(),
                decline_label: t!("consent.decline_key").into(),
            });

        let desk_key = self.desk.clone();
        let ratio = (consent.remaining_secs as f32 / 60.0).clamp(0.0, 1.0);
        let urgent = consent.remaining_secs <= 15;
        let countdown_fg = if urgent {
            pal.danger_solid
        } else {
            pal.status_warn_fg
        };
        let border_col = rgba(0xfcd34d7a);

        col()
            .size_full()
            .p(px(14.))
            .justify_between()
            .font_family(FONT_UI)
            .track_focus(&self.focus)
            .when(csd, |el| el.rounded(px(14.)).bg(rgba(pal.bg_hud_glass)))
            .when(!csd, |el| el.bg(rgb(pal.bg_hud_solid)))
            .border_1()
            .border_color(border_col)
            .on_key_down(move |e: &KeyDownEvent, _, cx| {
                if !e.is_held {
                    desk_key.update(cx, |d, cx| {
                        d.decide_consent_key(&e.keystroke.key, cx);
                    });
                }
            })
            .child(
                col()
                    .gap(px(8.))
                    .child(drag_grip(
                        "consent-drag",
                        row()
                            .h(px(20.))
                            .justify_between()
                            .child(
                                row()
                                    .gap(px(6.))
                                    .child(icon("icon/grip.svg", 11., pal.text_muted))
                                    .child(icon("icon/shield.svg", 13.5, pal.status_warn_fg))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(pal.text_primary))
                                            .child(t!("consent.title")),
                                    ),
                            )
                            .child(
                                pill(20., 7., if urgent { Tone::danger() } else { Tone::warn() })
                                    .font_family(FONT_MONO)
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("{}s", consent.remaining_secs)),
                            ),
                    ))
                    .child(
                        div()
                            .w_full()
                            .h(px(3.))
                            .rounded_full()
                            .bg(rgb(pal.bg_surface_2))
                            .overflow_hidden()
                            .child(div().w(relative(ratio)).h_full().bg(rgb(countdown_fg))),
                    ),
            )
            .child(Self::requester(&consent))
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(pal.text_secondary))
                    .child(t!("consent.grants")),
            )
            .child(self.decisions(&consent))
    }
}
