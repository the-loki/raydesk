use super::{
    Sharing,
    core::{EnrolledPhase, MainSharingView},
};
use crate::{desk::Desk, field::Field, theme::*, ui::*};
use gpui::{prelude::*, *};
use std::time::Instant;

impl Sharing {
    pub(crate) fn render(
        &self,
        server: &Entity<Field>,
        busy: bool,
        has_rail: bool,
        cx: &Context<Desk>,
    ) -> Div {
        let pal = palette();

        match self.core.projection(Instant::now()).main_page {
            MainSharingView::Unenrolled { status } => col()
                .size_full()
                .bg(rgb(pal.bg_app))
                .child(Self::page_header(None, has_rail, cx))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .w_full()
                        .items_center()
                        .justify_center()
                        .child(self.pair_card(server, status, busy, cx)),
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
                        pill(22., 9., Tone::accent()).child(label("已登记被控机"))
                    }
                    EnrolledPhase::ConfirmUnpair => {
                        pill(22., 9., Tone::danger()).child(label("确认解除配对"))
                    }
                    EnrolledPhase::Live { .. } => pill(22., 9., Tone::online())
                        .gap(px(5.))
                        .child(dot(5.5, pal.status_online_fg))
                        .child(label("正在共享")),
                };
                let header = Self::page_header(Some(badge), has_rail, cx);
                self.render_enrolled_studio(&view, has_rail, header, cx)
            }
        }
    }

    fn page_header(badge: Option<Div>, has_rail: bool, cx: &Context<Desk>) -> Div {
        let pal = palette();
        row()
            .w_full()
            .flex_none()
            .h(px(52.))
            .px(px(16.))
            .border_b_1()
            .border_color(rgba(pal.border_subtle))
            .justify_between()
            .child(
                row()
                    .gap(px(10.))
                    .when(!has_rail, |el| el.child(brand_emblem(26., 7.)))
                    .child(heading("本机共享", pal))
                    .children(badge),
            )
            .when(!has_rail, |el| {
                el.child(
                    studio_button(
                        "back",
                        "返回登录",
                        Some("icon/arrow-left.svg"),
                        BtnKind::Secondary,
                        cx,
                        Desk::leave_sharing,
                    )
                    .w(px(84.))
                    .h(px(30.)),
                )
            })
    }

    fn pair_card(
        &self,
        server: &Entity<Field>,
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
                            .child(heading("登记本机为被控机", pal))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(pal.text_secondary))
                                    .child("使用组织所有者签发的一次性配对码登记"),
                            ),
                    ),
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
            .when(!status.is_empty(), |e| e.child(alert("pair-alert", status)))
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
                .h(px(36.))
                .rounded(px(9.)),
            )
    }
}
