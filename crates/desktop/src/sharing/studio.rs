use super::{
    Sharing,
    core::{EnrolledPhase, EnrolledView},
};
use crate::{desk::Desk, hub::Action, theme::*, ui::*};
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
                        s.remember_sharing();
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
        let controller = match &view.phase {
            EnrolledPhase::Live { controller } => controller.as_deref(),
            _ => None,
        };
        let stage_bg = if active {
            linear_gradient(
                145.,
                linear_color_stop(rgb(0x1f3f42), 0.),
                linear_color_stop(rgb(0x1f2b40), 1.),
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
        } else {
            (t!("tray.not_shared"), pal.ring_focus, 0x253252e6, 0x3e5791)
        };
        let ring_color = if active {
            rgba(0x5eead43d)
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
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(pal.text_secondary))
                                    .child(if view.account.is_empty() {
                                        t!("access.others")
                                    } else {
                                        t!("access.others_than", account = view.account)
                                    }),
                            )
                            .child(self.code_row(view, cx))
                            .child(Self::password_row(view, cx)),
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
                    .child(Self::share_switch(view, cx)),
            )
    }

    /// One way in for callers from other accounts: what it is, its state and its buttons.
    fn way_in(
        glyph: &'static str,
        label: Cow<'static, str>,
        note: Cow<'static, str>,
        side: Div,
    ) -> Div {
        let pal = palette();
        row()
            .w_full()
            .h(px(50.))
            .px(px(12.))
            .gap(px(10.))
            .rounded(px(10.))
            .bg(rgb(pal.bg_input))
            .border_1()
            .border_color(rgba(pal.border_subtle))
            .child(icon(glyph, 14., pal.text_secondary))
            .child(
                col()
                    .gap(px(1.))
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(pal.text_primary))
                            .child(label),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(pal.text_secondary))
                            .truncate()
                            .child(note),
                    ),
            )
            .child(side)
    }

    fn code_row(&self, view: &EnrolledView, cx: &Context<Desk>) -> Div {
        let pal = palette();
        let mut side = row().flex_none().gap(px(6.)).child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(pal.text_primary))
                .child(match &view.code {
                    Some(code) => format!("{} {}", &code[..4], &code[4..]),
                    None => "•••• ••••".into(),
                }),
        );
        if let Some(code) = view.code.clone() {
            side = side
                .child(
                    studio_button(
                        "copy-connection-code",
                        t!("access.copy_code"),
                        None,
                        BtnKind::Secondary,
                        cx,
                        move |s, _, cx| s.copy_connection_code(code.clone(), cx),
                    )
                    .h(px(26.)),
                )
                .child(
                    studio_button(
                        "renew-connection-code",
                        t!("access.renew_code"),
                        None,
                        BtnKind::Secondary,
                        cx,
                        |s, _, _| s.sharing.core.renew_code(),
                    )
                    .h(px(26.)),
                );
        }
        let note = if view.code.is_none() {
            t!("access.hidden")
        } else if view.code == self.copied {
            t!("code.copied_short")
        } else {
            t!("access.code_note")
        };
        Self::way_in("icon/key.svg", t!("access.code"), note, side)
    }

    fn password_row(view: &EnrolledView, cx: &Context<Desk>) -> Div {
        let mut side = row().flex_none();
        if view.code.is_some() {
            side = side.child(
                studio_button(
                    "access-password",
                    if view.has_password {
                        t!("access.change_password")
                    } else {
                        t!("access.set_password")
                    },
                    None,
                    BtnKind::Secondary,
                    cx,
                    |s, w, cx| s.edit(Action::AccessPassword, w, cx),
                )
                .h(px(26.)),
            );
        }
        let note = if view.has_password {
            t!("access.password_on")
        } else {
            t!("access.password_off")
        };
        Self::way_in("icon/shield.svg", t!("access.password"), note, side)
    }

    fn share_switch(view: &EnrolledView, cx: &Context<Desk>) -> Stateful<Div> {
        let pal = palette();
        let on = view.is_live();
        let locked = view.phase == EnrolledPhase::ConfirmUnpair;
        let tone = Tone::online();
        let hover = pal.bg_surface_2_hover;
        let border = if on {
            tone.border
        } else {
            rgba(pal.border_subtle)
        };
        let accent = if on { tone.fg } else { pal.text_secondary };
        div()
            .id("share")
            .role(Role::Switch)
            .aria_label(t!("sharing.title"))
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .w_full()
            .h(px(56.))
            .px(px(12.))
            .rounded(px(10.))
            .bg(rgb(if on { tone.bg } else { pal.bg_surface_2 }))
            .border_1()
            .border_color(border)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .when(locked, |el| el.opacity(0.65))
            .when(!locked, |el| {
                el.cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover)))
                    .on_click(cx.listener(|s, _, w, cx| {
                        if s.sharing.is_active() {
                            s.stop_sharing(w, cx);
                        } else {
                            s.start_sharing(w, cx);
                        }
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
                            .border_color(border)
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .child(icon("icon/cast.svg", 14., accent)),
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
                                    .child(t!("sharing.title")),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(accent))
                                    .truncate()
                                    .child(if on {
                                        t!("sharing.share_on")
                                    } else {
                                        t!("sharing.share_off")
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
                    .bg(if on {
                        rgb(tone.fg)
                    } else {
                        rgba(pal.border_strong)
                    })
                    .when(on, |e| e.justify_end())
                    .child(
                        div()
                            .size(px(16.))
                            .bg(rgb(pal.text_on_accent))
                            .rounded_full(),
                    ),
            )
    }
}
