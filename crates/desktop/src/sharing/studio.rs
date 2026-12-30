use super::{
    Sharing,
    core::{ConsentView, EnrolledPhase, EnrolledView},
};
use crate::{desk::Desk, theme::*, ui::*};
use gpui::{prelude::*, *};
use std::borrow::Cow;

impl Sharing {
    fn video_options(selected_fps: u32, locked: bool, pal: &Palette, cx: &Context<Desk>) -> Div {
        let mut choices = row()
            .w_full()
            .h(px(56.))
            .p(px(4.))
            .gap(px(4.))
            .rounded(px(10.))
            .overflow_hidden()
            .bg(rgb(pal.bg_track))
            .border_1()
            .border_color(rgba(pal.border_subtle))
            .when(locked, |el| el.opacity(0.62));

        for (id, fps, mbps) in [("low", 30, 5), ("balanced", 60, 15), ("fast", 120, 30)] {
            let selected = selected_fps == fps;
            let hover_bg = pal.bg_surface_2;
            let btn = div()
                .id(id)
                .role(Role::RadioButton)
                .aria_label(format!("{fps} FPS"))
                .flex_1()
                .h_full()
                .rounded(px(7.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(1.))
                .when(selected, |el| {
                    el.bg(brand_gradient())
                        .border_1()
                        .border_color(rgba(0xffffff24))
                        .shadow(vec![BoxShadow {
                            color: rgba(0xffffff2e).into(),
                            offset: point(px(0.), px(1.)),
                            blur_radius: px(0.),
                            spread_radius: px(0.),
                            inset: true,
                        }])
                })
                .when(!selected && !locked, |el| {
                    el.cursor_pointer().hover(move |s| s.bg(rgb(hover_bg)))
                })
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(if selected {
                            pal.text_on_accent
                        } else {
                            pal.text_primary
                        }))
                        .child(format!("{fps} FPS")),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(if selected {
                            rgba(0xffffffcc)
                        } else {
                            rgb(pal.text_muted)
                        })
                        .child(format!("{mbps} Mbps")),
                )
                .when(!locked, |el| {
                    el.on_click(cx.listener(move |s, _, _, cx| {
                        s.sharing.core.set_video_preset(fps, mbps);
                        cx.notify();
                    }))
                });
            choices = choices.child(btn);
        }
        choices
    }

    fn host_preview_stage(view: &EnrolledView) -> Div {
        let pal = palette();
        let active = view.is_live();
        let unattended = view.unattended;
        let controller = match &view.phase {
            EnrolledPhase::Live { controller, .. } => controller.as_deref(),
            _ => None,
        };
        let stage_bg = if active {
            linear_gradient(
                145.,
                linear_color_stop(rgb(0x1f3f42), 0.),
                linear_color_stop(rgb(0x1f2b40), 1.),
            )
        } else if unattended {
            linear_gradient(
                145.,
                linear_color_stop(rgb(0x3f3629), 0.),
                linear_color_stop(rgb(0x232b40), 1.),
            )
        } else {
            linear_gradient(
                145.,
                linear_color_stop(rgb(0x2a3b5e), 0.),
                linear_color_stop(rgb(0x1f2940), 1.),
            )
        };
        let (pill_label, dot_col, pill_bg, pill_border) = if let Some(user) = controller {
            (
                t!("sharing.controlled", user = user),
                pal.status_online_fg,
                (pal.status_online_bg << 8) | 0xe6,
                pal.status_online_border,
            )
        } else if active {
            (
                t!("sharing.live"),
                pal.status_online_fg,
                (pal.status_online_bg << 8) | 0xe6,
                pal.status_online_border,
            )
        } else if unattended {
            (
                t!("sharing.unattended_ready"),
                pal.status_warn_fg,
                (pal.status_warn_bg << 8) | 0xe6,
                pal.status_warn_border,
            )
        } else {
            (t!("sharing.ready"), pal.ring_focus, 0x253252e6, 0x3e5791)
        };
        let ring_color = if active {
            rgba(0x5eead43d)
        } else if unattended {
            rgba(0xfcd34d38)
        } else {
            rgba(0x6394ff38)
        };

        div()
            .relative()
            .w_full()
            .h(px(154.))
            .rounded(px(10.))
            .overflow_hidden()
            .bg(stage_bg)
            .border_1()
            .border_color(if active {
                rgba(0x5eead44d)
            } else {
                rgba(pal.border_subtle)
            })
            .flex()
            .items_center()
            .justify_center()
            .child(Self::stage_glyph(ring_color))
            .child(
                row()
                    .absolute()
                    .top(px(10.))
                    .left(px(10.))
                    .gap(px(5.))
                    .h(px(22.))
                    .px(px(8.))
                    .rounded_full()
                    .bg(rgba(pill_bg))
                    .border_1()
                    .border_color(rgb(pill_border))
                    .child(dot(5.5, dot_col))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if active {
                                pal.status_online_fg
                            } else {
                                pal.text_primary
                            }))
                            .child(pill_label),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(10.))
                    .left(px(10.))
                    .h(px(21.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .bg(rgba(0x212838d4))
                    .border_1()
                    .border_color(rgba(0xffffff1f))
                    .flex()
                    .items_center()
                    .font_family(FONT_MONO)
                    .text_size(px(10.5))
                    .text_color(rgb(pal.text_secondary))
                    .child(format!("{} FPS · {} Mbps", view.fps, view.mbps)),
            )
    }

    pub(super) fn render_enrolled_studio(
        &self,
        view: &EnrolledView,
        header: Div,
        cx: &Context<Desk>,
    ) -> Div {
        let pal = palette();
        col().size_full().bg(rgb(pal.bg_app)).child(header).child(
            div()
                .flex()
                .flex_1()
                .w_full()
                .items_center()
                .justify_center()
                .child(
                    row()
                        .w(px(690.))
                        .h(px(388.))
                        .gap(px(14.))
                        .items_stretch()
                        .child(Self::machine_panel(view, cx))
                        .child(self.settings_panel(view, cx)),
                ),
        )
    }

    fn stage_glyph(ring_color: Rgba) -> Div {
        div()
            .size(px(116.))
            .rounded_full()
            .border_1()
            .border_color(ring_color)
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .size(px(82.))
                    .rounded_full()
                    .border_1()
                    .border_color(ring_color)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        col()
                            .w(px(62.))
                            .h(px(44.))
                            .p(px(5.))
                            .gap(px(4.))
                            .rounded(px(7.))
                            .bg(rgba(0x252c3ed9))
                            .border_1()
                            .border_color(rgba(0xffffff26))
                            .child(
                                row()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .w(px(28.))
                                            .h(px(18.))
                                            .rounded(px(3.))
                                            .bg(rgba(0x416ce352)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .h(px(18.))
                                            .rounded(px(3.))
                                            .bg(rgba(0x5eead448)),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(10.))
                                    .rounded(px(3.))
                                    .bg(rgba(0xffffff1a)),
                            ),
                    ),
            )
    }

    fn machine_panel(view: &EnrolledView, cx: &Context<Desk>) -> Div {
        let pal = palette();
        let inbox_label = view
            .inbox
            .file_name()
            .and_then(|s| s.to_str())
            .map_or_else(|| t!("sharing.inbox"), |name| Cow::from(name.to_owned()));
        let inbox_reveal = view.inbox.clone();
        let inbox_hover = pal.bg_surface_2;
        col()
            .w(px(264.))
            .h_full()
            .p(px(16.))
            .rounded(px(14.))
            .bg(rgb(pal.bg_surface_1))
            .border_1()
            .border_color(rgba(pal.border_subtle))
            .shadow(card_shadow())
            .justify_between()
            .child(
                col()
                    .gap(px(12.))
                    .child(Self::host_preview_stage(view))
                    .child(
                        col()
                            .gap(px(4.))
                            .child(
                                row()
                                    .justify_between()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgb(pal.text_muted))
                                            .child(t!("sharing.organization")),
                                    )
                                    .child(
                                        div()
                                            .h(px(20.))
                                            .px(px(6.))
                                            .rounded(px(5.))
                                            .bg(rgb(pal.bg_surface_2))
                                            .border_1()
                                            .border_color(rgba(pal.border_subtle))
                                            .flex()
                                            .items_center()
                                            .font_family(FONT_MONO)
                                            .text_size(px(10.5))
                                            .text_color(rgb(pal.text_muted))
                                            .child(format!("#{}", view.id)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(pal.text_primary))
                                    .truncate()
                                    .child(view.organization.clone()),
                            ),
                    )
                    .child(
                        div()
                            .id("open-host-inbox")
                            .role(Role::Button)
                            .aria_label(t!("sharing.open_own_inbox"))
                            .w_full()
                            .h(px(34.))
                            .px(px(10.))
                            .rounded(px(8.))
                            .bg(rgb(pal.bg_input))
                            .border_1()
                            .border_color(rgba(pal.border_subtle))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(inbox_hover)))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.reveal_path(&inbox_reveal);
                            }))
                            .child(
                                row()
                                    .gap(px(6.))
                                    .child(icon("icon/folder.svg", 13., pal.text_secondary))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(pal.text_primary))
                                            .child(t!("sharing.open_own_inbox")),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.5))
                                    .text_color(rgb(pal.text_muted))
                                    .truncate()
                                    .child(inbox_label),
                            ),
                    ),
            )
            .child(Self::unpair_footer(&view.phase, cx))
    }

    fn unpair_footer(phase: &EnrolledPhase, cx: &Context<Desk>) -> Div {
        let pal = palette();
        let unlink_hover_bg = pal.danger_ghost_bg;
        let unlink_hover_fg = pal.danger_ghost_fg;
        match phase {
            EnrolledPhase::Live { .. } => div().h(px(1.)),
            EnrolledPhase::ConfirmUnpair => col()
                .gap(px(6.))
                .pt(px(8.))
                .border_t_1()
                .border_color(rgba(pal.border_subtle))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(pal.danger_ghost_fg))
                        .child(t!("sharing.unpair_note")),
                )
                .child(
                    row()
                        .h(px(30.))
                        .gap(px(6.))
                        .child(
                            studio_button(
                                "remove",
                                t!("sharing.confirm_unpair"),
                                None,
                                BtnKind::Danger,
                                cx,
                                Desk::remove_pairing,
                            )
                            .flex_1()
                            .h(px(30.))
                            .text_size(px(11.5)),
                        )
                        .child(
                            studio_button(
                                "cancel-remove",
                                t!("dialog.cancel"),
                                None,
                                BtnKind::Secondary,
                                cx,
                                |s, _, _| s.sharing.core.set_confirm_remove(false),
                            )
                            .w(px(58.))
                            .h(px(30.))
                            .text_size(px(11.5)),
                        ),
                ),
            EnrolledPhase::Standby => div()
                .pt(px(10.))
                .border_t_1()
                .border_color(rgba(pal.border_subtle))
                .child(
                    div()
                        .id("unlink")
                        .role(Role::Button)
                        .aria_label(t!("sharing.unpair"))
                        .w_full()
                        .h(px(28.))
                        .px(px(6.))
                        .rounded(px(7.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .cursor_pointer()
                        .text_size(px(12.))
                        .text_color(rgb(pal.text_muted))
                        .hover(move |s| s.bg(rgb(unlink_hover_bg)).text_color(rgb(unlink_hover_fg)))
                        .child(icon("icon/trash.svg", 13., pal.text_muted))
                        .child(t!("sharing.unpair"))
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.remove_pairing(w, cx);
                            cx.notify();
                        })),
                ),
        }
    }

    fn settings_panel(&self, view: &EnrolledView, cx: &Context<Desk>) -> Div {
        let pal = palette();
        let active = view.is_live();
        col()
            .flex_1()
            .min_w_0()
            .h_full()
            .p(px(16.))
            .rounded(px(14.))
            .bg(rgb(pal.bg_surface_1))
            .border_1()
            .border_color(rgba(pal.border_subtle))
            .shadow(card_shadow())
            .justify_between()
            .child(
                col()
                    .gap(px(18.))
                    .child(
                        col()
                            .gap(px(8.))
                            .child(
                                row()
                                    .h(px(18.))
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(pal.text_primary))
                                            .child(t!("sharing.video")),
                                    )
                                    .child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(px(11.))
                                            .text_color(rgb(pal.text_muted))
                                            .child(if active {
                                                t!("sharing.video_locked")
                                            } else {
                                                t!("sharing.video_codec")
                                            }),
                                    ),
                            )
                            .child(Self::video_options(view.fps, active, pal, cx)),
                    )
                    .child(
                        col()
                            .gap(px(8.))
                            .child(
                                div()
                                    .h(px(18.))
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(pal.text_primary))
                                    .child(t!("sharing.access")),
                            )
                            .child(Self::unattended_switch(view.unattended, active, cx))
                            .child(self.status_strip(view, cx)),
                    ),
            )
            .child(
                col()
                    .gap(px(6.))
                    .when(!view.status.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(pal.danger_ghost_fg))
                                .child(view.status.clone()),
                        )
                    })
                    .child(if active {
                        studio_button(
                            "stop",
                            t!("sharing.stop_key"),
                            Some("icon/power.svg"),
                            BtnKind::Danger,
                            cx,
                            Desk::stop_sharing,
                        )
                        .w_full()
                        .h(px(40.))
                        .rounded(px(10.))
                        .text_size(px(13.))
                    } else {
                        studio_button(
                            "start",
                            t!("sharing.start"),
                            Some("icon/cast.svg"),
                            BtnKind::Primary,
                            cx,
                            Desk::start_sharing,
                        )
                        .w_full()
                        .h(px(40.))
                        .rounded(px(10.))
                        .text_size(px(13.))
                    }),
            )
    }

    fn unattended_switch(unattended: bool, active: bool, cx: &Context<Desk>) -> Stateful<Div> {
        let pal = palette();
        let switch_hover = pal.bg_surface_2_hover;
        div()
            .id("unattended")
            .role(Role::Switch)
            .aria_label(t!("sharing.unattended"))
            .w_full()
            .h(px(56.))
            .px(px(12.))
            .rounded(px(10.))
            .bg(rgb(if unattended {
                pal.status_warn_bg
            } else {
                pal.bg_surface_2
            }))
            .border_1()
            .border_color(if unattended {
                rgb(pal.status_warn_border)
            } else {
                rgba(pal.border_subtle)
            })
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .when(active, |el| el.opacity(0.65))
            .when(!active, |el| {
                el.cursor_pointer()
                    .hover(move |s| s.bg(rgb(switch_hover)))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.sharing.core.toggle_unattended();
                        cx.notify();
                    }))
            })
            .child(
                row()
                    .gap(px(10.))
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .size(px(30.))
                            .rounded(px(8.))
                            .bg(rgb(pal.bg_input))
                            .border_1()
                            .border_color(if unattended {
                                rgb(pal.status_warn_border)
                            } else {
                                rgba(pal.border_subtle)
                            })
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .child(icon(
                                "icon/shield.svg",
                                14.,
                                if unattended {
                                    pal.status_warn_fg
                                } else {
                                    pal.text_secondary
                                },
                            )),
                    )
                    .child(
                        col()
                            .gap(px(1.))
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(pal.text_primary))
                                    .child(t!("sharing.unattended")),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(if unattended {
                                        pal.status_warn_fg
                                    } else {
                                        pal.text_secondary
                                    }))
                                    .truncate()
                                    .child(if unattended {
                                        t!("sharing.unattended_on")
                                    } else if active {
                                        t!("sharing.unattended_off")
                                    } else {
                                        t!("sharing.unattended_note")
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .w(px(36.))
                    .h(px(20.))
                    .flex_none()
                    .rounded_full()
                    .p(px(2.))
                    .flex()
                    .bg(if unattended {
                        rgb(pal.status_warn_fg)
                    } else {
                        rgba(pal.border_strong)
                    })
                    .when(unattended, |e| e.justify_end())
                    .child(
                        div()
                            .size(px(16.))
                            .bg(rgb(pal.text_on_accent))
                            .rounded_full(),
                    ),
            )
    }

    fn status_strip(&self, view: &EnrolledView, cx: &Context<Desk>) -> Div {
        match &view.phase {
            EnrolledPhase::Live {
                consent: Some(consent),
                ..
            } => self.consent_strip(consent, cx),
            EnrolledPhase::Live { summary, .. } => Self::live_strip(summary, view.mbps),
            _ => Self::standby_strip(view.unattended),
        }
    }

    fn consent_strip(&self, consent: &ConsentView, cx: &Context<Desk>) -> Div {
        let pal = palette();
        if self.consent_window.window().is_some() {
            let focus_hover = pal.bg_surface_2_hover;
            row()
                .w_full()
                .h(px(42.))
                .px(px(12.))
                .rounded(px(10.))
                .bg(rgb(pal.status_warn_bg))
                .border_1()
                .border_color(rgb(pal.status_warn_border))
                .justify_between()
                .gap(px(8.))
                .child(
                    row()
                        .gap(px(7.))
                        .min_w_0()
                        .flex_1()
                        .child(dot(6., pal.status_warn_fg))
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(pal.status_warn_fg))
                                .truncate()
                                .child(t!(
                                    "sharing.pending",
                                    user = consent.user,
                                    seconds = consent.remaining_secs
                                )),
                        ),
                )
                .child(
                    div()
                        .id("focus-consent")
                        .role(Role::Button)
                        .aria_label(t!("sharing.show_request"))
                        .h(px(26.))
                        .px(px(9.))
                        .rounded(px(7.))
                        .bg(rgb(pal.bg_surface_2))
                        .border_1()
                        .border_color(rgba(pal.border_strong))
                        .flex()
                        .flex_none()
                        .items_center()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(pal.text_primary))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(focus_hover)))
                        .child(t!("sharing.show_request"))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.focus_consent_window(cx);
                        })),
                )
        } else {
            // Fallback inline controls only when the floating consent window is absent.
            row()
                .w_full()
                .h(px(42.))
                .px(px(10.))
                .rounded(px(10.))
                .bg(rgb(pal.status_warn_bg))
                .border_1()
                .border_color(rgb(pal.status_warn_border))
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(pal.status_warn_fg))
                        .truncate()
                        .child(t!(
                            "consent.request",
                            user = consent.user,
                            seconds = consent.remaining_secs
                        )),
                )
                .child(
                    row()
                        .gap(px(6.))
                        .child(
                            studio_button(
                                "decline",
                                t!("consent.decline"),
                                None,
                                BtnKind::Secondary,
                                cx,
                                |s, _, cx| s.decide_consent_click(false, cx),
                            )
                            .h(px(26.))
                            .px(px(9.)),
                        )
                        .child(
                            studio_button(
                                "approve",
                                t!("consent.allow_short"),
                                None,
                                BtnKind::Primary,
                                cx,
                                |s, _, cx| s.decide_consent_click(true, cx),
                            )
                            .h(px(26.))
                            .px(px(9.)),
                        ),
                )
        }
    }

    fn live_strip(summary: &str, mbps: u32) -> Div {
        let pal = palette();
        row()
            .w_full()
            .h(px(42.))
            .px(px(12.))
            .rounded(px(10.))
            .bg(rgb(pal.bg_input))
            .border_1()
            .border_color(rgba(pal.border_subtle))
            .justify_between()
            .child(
                row()
                    .gap(px(7.))
                    .child(dot(6., pal.status_online_fg))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(pal.text_primary))
                            .child(summary.to_owned()),
                    ),
            )
            .child(
                div()
                    .font_family(FONT_MONO)
                    .text_size(px(11.))
                    .text_color(rgb(pal.text_muted))
                    .child(format!("{mbps} Mbps")),
            )
    }

    fn standby_strip(unattended: bool) -> Div {
        let pal = palette();
        row()
            .w_full()
            .h(px(42.))
            .px(px(12.))
            .rounded(px(10.))
            .bg(rgb(pal.bg_input))
            .border_1()
            .border_color(rgba(pal.border_subtle))
            .justify_between()
            .child(
                row()
                    .gap(px(7.))
                    .child(dot(
                        6.,
                        if unattended {
                            pal.status_warn_fg
                        } else {
                            pal.ring_focus
                        },
                    ))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(pal.text_secondary))
                            .child(if unattended {
                                t!("sharing.ready_unattended")
                            } else {
                                t!("sharing.ready_asks")
                            }),
                    ),
            )
            .child(
                pill(
                    21.,
                    8.,
                    if unattended {
                        Tone::warn()
                    } else {
                        Tone::neutral()
                    },
                )
                .text_size(px(11.))
                .child(if unattended {
                    t!("sharing.approval_none")
                } else {
                    t!("sharing.approval_each")
                }),
            )
    }
}
