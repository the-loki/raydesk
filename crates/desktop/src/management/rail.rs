use crate::{
    desk::Desk,
    hub::{Action, HubTab},
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use raydesk_shared::Profile;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RailSection {
    Devices,
    Organization,
    Sharing,
}

impl Desk {
    pub(crate) fn render_rail(
        &self,
        active_section: RailSection,
        p: &Profile,
        pal: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let share_dot = self.sharing.rail_dot(pal);
        let avatar_char = p
            .name
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "R".into());

        let rail_icon_btn =
            |id: &'static str,
             label_str: &'static str,
             ic: &'static str,
             active: bool,
             dot: Option<u32>,
             action: fn(&mut Desk, &mut Window, &mut Context<Desk>)| {
                let hover_bg = pal.bg_surface_2;
                div()
                    .w_full()
                    .h(px(36.))
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(active, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(9.))
                                .w(px(3.))
                                .h(px(18.))
                                .rounded_r(px(3.))
                                .bg(rgb(pal.ring_focus)),
                        )
                    })
                    .child(
                        div()
                            .id(id)
                            .role(Role::Button)
                            .aria_label(label_str)
                            .relative()
                            .size(px(36.))
                            .rounded(px(9.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .when(active, |el| {
                                el.bg(rgb(pal.bg_surface_3))
                                    .border_1()
                                    .border_color(rgba(pal.accent_border))
                            })
                            .when(!active, |el| el.hover(move |s| s.bg(rgb(hover_bg))))
                            .child(icon(
                                ic,
                                15.,
                                if active {
                                    pal.accent_text
                                } else {
                                    pal.text_secondary
                                },
                            ))
                            .when_some(dot, |el, dot_col| {
                                el.child(
                                    div()
                                        .absolute()
                                        .top(px(5.))
                                        .right(px(5.))
                                        .size(px(6.5))
                                        .rounded_full()
                                        .bg(rgb(dot_col)),
                                )
                            })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.close_overlay();
                                action(s, w, cx);
                                cx.notify();
                            })),
                    )
            };

        let bottom_icon_btn =
            |id: &'static str,
             label_str: &'static str,
             ic: &'static str,
             danger: bool,
             action: fn(&mut Desk, &mut Window, &mut Context<Desk>)| {
                let hover_bg = if danger {
                    pal.danger_ghost_bg
                } else {
                    pal.bg_surface_2
                };
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(label_str)
                    .size(px(30.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover_bg)))
                    .child(icon(
                        ic,
                        14.,
                        if danger {
                            pal.danger_ghost_fg
                        } else {
                            pal.text_secondary
                        },
                    ))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.close_overlay();
                        action(s, w, cx);
                        cx.notify();
                    }))
            };

        col()
            .w(px(RAIL_WIDTH))
            .flex_none()
            .h_full()
            .py(px(12.))
            .border_r_1()
            .border_color(rgba(pal.border_subtle))
            .bg(rgb(pal.bg_rail))
            .items_center()
            .justify_between()
            .child(
                col()
                    .w_full()
                    .items_center()
                    .gap(px(8.))
                    .child(brand_emblem(30., 8.).mb(px(4.)))
                    .child(rail_icon_btn(
                        "devices-tab",
                        "我的设备",
                        "icon/monitor.svg",
                        active_section == RailSection::Devices,
                        None,
                        |s, _, _| {
                            s.view_sharing = false;
                            s.hub.set_tab(HubTab::Devices);
                        },
                    ))
                    .child(rail_icon_btn(
                        "org-tab",
                        "组织管理",
                        "icon/users.svg",
                        active_section == RailSection::Organization,
                        None,
                        |s, _, _| {
                            s.view_sharing = false;
                            s.hub.set_tab(HubTab::Organization);
                        },
                    ))
                    .child(rail_icon_btn(
                        "host-rail",
                        "本机共享",
                        "icon/cast.svg",
                        active_section == RailSection::Sharing,
                        share_dot,
                        Self::open_sharing,
                    ))
                    .child(rail_icon_btn(
                        "palette-trigger",
                        "快速命令",
                        "icon/search.svg",
                        false,
                        None,
                        |s, w, cx| {
                            s.view_sharing = false;
                            s.open_palette(w, cx);
                        },
                    )),
            )
            .child(
                col()
                    .items_center()
                    .gap(px(6.))
                    .child(bottom_icon_btn(
                        "password",
                        "修改密码",
                        "icon/key.svg",
                        false,
                        |s, w, cx| {
                            s.view_sharing = false;
                            s.edit(Action::Password, w, cx);
                        },
                    ))
                    .child(
                        div()
                            .id("account-avatar")
                            .aria_label(p.name.clone())
                            .size(px(28.))
                            .rounded_full()
                            .bg(rgb(pal.bg_surface_3))
                            .border_1()
                            .border_color(rgba(pal.accent_border))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(pal.accent_text))
                            .child(avatar_char),
                    )
                    .child(bottom_icon_btn(
                        "logout",
                        "退出登录",
                        "icon/logout.svg",
                        true,
                        Self::logout,
                    )),
            )
    }
}
