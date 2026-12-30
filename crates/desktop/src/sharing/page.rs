use super::{
    Sharing,
    core::{EnrolledPhase, MainSharingView},
};
use crate::{desk::Desk, theme::*, ui::*};
use gpui::{prelude::*, *};
use std::time::Instant;

impl Sharing {
    pub(crate) fn render(&self, owned_org: Option<&str>, busy: bool, cx: &Context<Desk>) -> Div {
        let pal = palette();

        match self.core.projection(Instant::now()).main_page {
            MainSharingView::Unenrolled { status } => col()
                .size_full()
                .bg(rgb(pal.bg_app))
                .child(Self::page_header(None))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .w_full()
                        .items_center()
                        .justify_center()
                        .child(self.pair_card(owned_org, status, busy, cx)),
                ),
            MainSharingView::Enrolled(view) => {
                let label = |text| {
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(text)
                };
                let badge = match &view.phase {
                    EnrolledPhase::Standby => {
                        pill(22., 9., Tone::accent()).child(label(t!("sharing.enrolled")))
                    }
                    EnrolledPhase::ConfirmUnpair => {
                        pill(22., 9., Tone::danger()).child(label(t!("sharing.confirm_unpair")))
                    }
                    EnrolledPhase::Live { .. } => pill(22., 9., Tone::online())
                        .gap(px(5.))
                        .child(dot(5.5, pal.status_online_fg))
                        .child(label(t!("sharing.live"))),
                };
                let header = Self::page_header(Some(badge));
                self.render_enrolled_studio(&view, header, cx)
            }
        }
    }

    fn page_header(badge: Option<Div>) -> Div {
        let pal = palette();
        row()
            .w_full()
            .flex_none()
            .h(px(52.))
            .px(px(16.))
            .gap(px(10.))
            .border_b_1()
            .border_color(rgba(pal.border_subtle))
            .child(heading(t!("sharing.title"), pal))
            .children(badge)
    }

    fn pair_card(
        &self,
        owned_org: Option<&str>,
        status: String,
        busy: bool,
        cx: &Context<Desk>,
    ) -> Div {
        let pal = palette();
        col()
            .w(px(396.))
            .p(px(22.))
            .gap(px(12.))
            .rounded(px(14.))
            .bg(rgb(pal.bg_surface_1))
            .border_1()
            .border_color(rgba(pal.border_strong))
            .shadow(hud_shadow())
            .child(
                row()
                    .gap(px(10.))
                    .child(
                        div()
                            .size(px(36.))
                            .rounded(px(10.))
                            .bg(brand_gradient())
                            .shadow(accent_shadow())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("icon/cast.svg", 18., pal.text_on_accent)),
                    )
                    .child(
                        col()
                            .gap(px(2.))
                            .child(heading(t!("sharing.enroll_title"), pal))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(pal.text_secondary))
                                    .child(match owned_org {
                                        Some(org) => t!("sharing.enroll_owner", organization = org),
                                        None => t!("sharing.enroll_member"),
                                    }),
                            ),
                    ),
            )
            .child(self.name.clone())
            .when(owned_org.is_none(), |el| el.child(self.code.clone()))
            .when(!status.is_empty(), |e| e.child(alert("pair-alert", status)))
            .child(
                studio_button(
                    "pair",
                    if busy {
                        t!("sharing.enrolling")
                    } else {
                        t!("sharing.enroll")
                    },
                    Some("icon/check.svg"),
                    BtnKind::Primary,
                    cx,
                    Desk::pair,
                )
                .w_full()
                .h(px(36.))
                .rounded(px(9.)),
            )
    }
}
