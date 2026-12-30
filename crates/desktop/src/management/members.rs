use crate::{desk::Desk, hub::Action, theme::*, ui::*};
use gpui::{prelude::*, *};
use raydesk_shared::{Org, Profile};

impl Desk {
    pub(super) fn members(
        &self,
        content: Div,
        profile: &Profile,
        org: &Org,
        pal: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let id = org.id;
        let owner = org.role.is_owner();
        let idle_count = org.devices.iter().filter(|d| d.online && !d.busy).count();
        let header = row()
            .w_full()
            .flex_none()
            .h(px(48.))
            .px(px(16.))
            .border_b_1()
            .border_color(rgba(pal.border_subtle))
            .justify_between()
            .child(
                row()
                    .gap(px(10.))
                    .child(heading("组织管理", pal))
                    .child(self.org_switcher_pill(org, false, pal, cx))
                    .child(
                        div()
                            .h(px(21.))
                            .px(px(8.))
                            .rounded_full()
                            .bg(rgb(if owner {
                                pal.bg_surface_3
                            } else {
                                pal.bg_surface_2
                            }))
                            .border_1()
                            .border_color(if owner {
                                rgba(pal.accent_border)
                            } else {
                                rgba(pal.border_subtle)
                            })
                            .flex()
                            .items_center()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if owner {
                                pal.accent_text
                            } else {
                                pal.text_secondary
                            }))
                            .child(if owner { "所有者" } else { "成员" }),
                    ),
            )
            .child(
                row()
                    .gap(px(6.))
                    .child(
                        studio_button(
                            "create",
                            "创建组织",
                            None,
                            BtnKind::Secondary,
                            cx,
                            |s, w, cx| s.edit(Action::Create, w, cx),
                        )
                        .w(px(76.))
                        .h(px(28.)),
                    )
                    .child(
                        studio_button(
                            "join",
                            "加入组织",
                            None,
                            BtnKind::Secondary,
                            cx,
                            |s, w, cx| s.edit(Action::Join, w, cx),
                        )
                        .w(px(76.))
                        .h(px(28.)),
                    )
                    .when(owner, |el| {
                        el.child(
                            studio_button(
                                "invite",
                                "邀请成员",
                                Some("icon/plus.svg"),
                                BtnKind::Primary,
                                cx,
                                move |s, w, cx| s.edit(Action::Invite(id), w, cx),
                            )
                            .w(px(88.))
                            .h(px(28.)),
                        )
                    }),
            );

        let metric_chip =
            |label_txt: &'static str, value: String, unit: &'static str, highlight: bool| {
                row()
                    .h(px(52.))
                    .px(px(14.))
                    .rounded(px(11.))
                    .bg(rgb(pal.bg_surface_1))
                    .border_1()
                    .border_color(rgba(pal.border_subtle))
                    .shadow(card_shadow())
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(pal.text_secondary))
                            .child(label_txt),
                    )
                    .child(
                        row()
                            .gap(px(3.))
                            .items_baseline()
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(if highlight {
                                        pal.status_online_fg
                                    } else {
                                        pal.text_primary
                                    }))
                                    .child(value),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(pal.text_muted))
                                    .child(unit),
                            ),
                    )
            };

        let metrics = div()
            .w_full()
            .grid()
            .grid_cols(3)
            .gap(px(10.))
            .child(metric_chip(
                "组织成员",
                if owner {
                    org.members.len().to_string()
                } else {
                    "已加入".into()
                },
                if owner { "人" } else { "" },
                false,
            ))
            .child(metric_chip(
                "已登记被控机",
                org.devices.len().to_string(),
                "台",
                false,
            ))
            .child(metric_chip(
                "当前在线空闲",
                idle_count.to_string(),
                "台",
                idle_count > 0,
            ));

        let mut body = col()
            .id("org-body")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .px(px(16.))
            .py(px(14.))
            .gap(px(12.))
            .child(metrics);

        if !owner {
            body = body.child(
                row()
                    .p(px(14.))
                    .rounded(px(12.))
                    .bg(rgb(pal.bg_surface_1))
                    .border_1()
                    .border_color(rgba(pal.border_subtle))
                    .shadow(card_shadow())
                    .gap(px(10.))
                    .child(icon("icon/shield.svg", 15., pal.accent_text))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(pal.text_secondary))
                            .child(format!(
                                "当前为「{}」普通成员，可向本组织在线被控机发起控制会话与收件箱传输。",
                                org.name
                            )),
                    ),
            );
            return content.child(header).child(body);
        }

        let mut sheet = col()
            .id("members")
            .rounded(px(12.))
            .bg(rgb(pal.bg_surface_1))
            .border_1()
            .border_color(rgba(pal.border_subtle))
            .shadow(card_shadow())
            .overflow_hidden()
            .child(
                row()
                    .h(px(36.))
                    .px(px(14.))
                    .border_b_1()
                    .border_color(rgba(pal.border_subtle))
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(pal.text_primary))
                            .child("成员与权限"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(pal.text_muted))
                            .child("所有者可签发配对码与邀请码；成员可发起控制会话"),
                    ),
            );

        for (idx, member) in org.members.iter().enumerate() {
            let name = member.name.clone();
            let member_id = member.id;
            let is_member_owner = member.role.is_owner();
            let is_self = member.id == profile.id;
            let removable = owner && !is_member_owner;
            let initial = name
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "U".into());
            sheet = sheet.child(
                row()
                    .h(px(44.))
                    .px(px(14.))
                    .when(idx > 0, |el| {
                        el.border_t_1().border_color(rgba(pal.border_subtle))
                    })
                    .justify_between()
                    .child(
                        row()
                            .gap(px(10.))
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .size(px(28.))
                                    .rounded_full()
                                    .bg(rgb(if is_member_owner {
                                        pal.bg_surface_3
                                    } else {
                                        pal.bg_surface_2
                                    }))
                                    .border_1()
                                    .border_color(if is_member_owner {
                                        rgba(pal.accent_border)
                                    } else {
                                        rgba(pal.border_subtle)
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(if is_member_owner {
                                        pal.accent_text
                                    } else {
                                        pal.text_secondary
                                    }))
                                    .child(initial),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(pal.text_primary))
                                    .truncate()
                                    .child(name.clone()),
                            )
                            .when(is_self, |el| {
                                el.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgb(pal.text_muted))
                                        .child("当前账号"),
                                )
                            }),
                    )
                    .child(
                        row()
                            .gap(px(8.))
                            .child(
                                div()
                                    .h(px(21.))
                                    .px(px(8.))
                                    .rounded_full()
                                    .bg(rgb(if is_member_owner {
                                        pal.bg_surface_3
                                    } else {
                                        pal.bg_surface_2
                                    }))
                                    .border_1()
                                    .border_color(if is_member_owner {
                                        rgba(pal.accent_border)
                                    } else {
                                        rgba(pal.border_subtle)
                                    })
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(if is_member_owner {
                                        pal.accent_text
                                    } else {
                                        pal.text_secondary
                                    }))
                                    .child(if is_member_owner {
                                        "所有者"
                                    } else {
                                        "成员"
                                    }),
                            )
                            .when(removable, |el| {
                                el.child(
                                    studio_button(
                                        ("remove", member_id as usize),
                                        "移除",
                                        None,
                                        BtnKind::DangerSubtle,
                                        cx,
                                        move |s, w, cx| {
                                            s.edit(
                                                Action::Remove {
                                                    org: id,
                                                    id: member_id,
                                                    name: name.clone(),
                                                },
                                                w,
                                                cx,
                                            )
                                        },
                                    )
                                    .w(px(48.))
                                    .h(px(24.))
                                    .px(px(6.))
                                    .rounded(px(6.))
                                    .text_size(px(11.5)),
                                )
                            }),
                    ),
            );
        }

        let hint_bar = row()
            .h(px(44.))
            .px(px(14.))
            .rounded(px(11.))
            .bg(rgb(pal.bg_surface_1))
            .border_1()
            .border_color(rgba(pal.border_subtle))
            .justify_between()
            .child(
                row()
                    .gap(px(8.))
                    .child(icon("icon/shield.svg", 13.5, pal.text_muted))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(pal.text_secondary))
                            .child("配对码登记新被控机，邀请码添加成员，有效期 10 分钟。"),
                    ),
            )
            .child(
                studio_button(
                    "org-pair-code",
                    "签发配对码",
                    None,
                    BtnKind::Secondary,
                    cx,
                    move |s, w, cx| s.edit(Action::Pair(id), w, cx),
                )
                .h(px(26.))
                .px(px(10.)),
            );

        body = body.child(sheet).child(hint_bar);
        content.child(header).child(body)
    }
}
