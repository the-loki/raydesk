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
        let proj = self.core.projection(Instant::now());

        let header = |status_pill: Option<Div>| {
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
                        .children(status_pill),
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
        };

        match proj.main_page {
            MainSharingView::Unenrolled { status } => {
                let pair_card = col()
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
                    .when(!status.is_empty(), |e| {
                        e.child(
                            div()
                                .id("pair-alert")
                                .role(Role::Alert)
                                .px(px(10.))
                                .py(px(7.))
                                .rounded(px(8.))
                                .bg(rgb(pal.danger_ghost_bg))
                                .border_1()
                                .border_color(rgb(pal.danger_ghost_border))
                                .text_size(px(11.5))
                                .text_color(rgb(pal.danger_ghost_fg))
                                .child(status),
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
                        .h(px(36.))
                        .rounded(px(9.)),
                    );

                col()
                    .size_full()
                    .bg(rgb(pal.bg_app))
                    .child(header(None))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .w_full()
                            .items_center()
                            .justify_center()
                            .child(pair_card),
                    )
            }
            MainSharingView::Enrolled(view) => {
                let badge = match &view.phase {
                    EnrolledPhase::Standby => div()
                        .h(px(22.))
                        .px(px(9.))
                        .rounded_full()
                        .bg(rgb(pal.bg_surface_3))
                        .border_1()
                        .border_color(rgba(pal.accent_border))
                        .flex()
                        .items_center()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(pal.accent_text))
                        .child("已登记被控机"),
                    EnrolledPhase::ConfirmUnpair => div()
                        .h(px(22.))
                        .px(px(9.))
                        .rounded_full()
                        .bg(rgb(pal.danger_ghost_bg))
                        .border_1()
                        .border_color(rgb(pal.danger_ghost_border))
                        .flex()
                        .items_center()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(pal.danger_ghost_fg))
                        .child("确认解除配对"),
                    EnrolledPhase::Live { .. } => row()
                        .h(px(22.))
                        .px(px(9.))
                        .gap(px(5.))
                        .rounded_full()
                        .bg(rgb(pal.status_online_bg))
                        .border_1()
                        .border_color(rgb(pal.status_online_border))
                        .child(
                            div()
                                .size(px(5.5))
                                .rounded_full()
                                .bg(rgb(pal.status_online_fg)),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(pal.status_online_fg))
                                .child("正在共享"),
                        ),
                };
                self.render_enrolled_studio(pal, has_rail, header(Some(badge)), *view, cx)
            }
        }
    }
}
