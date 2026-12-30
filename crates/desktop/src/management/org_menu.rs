use crate::{
    desk::Desk,
    hub::{Action, Overlay},
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use raydesk_shared::Org;

impl Desk {
    pub(super) fn org_switcher_pill(
        &self,
        org: &Org,
        show_ratio: bool,
        pal: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let hover_bg = pal.bg_surface_2;
        let menu_open = matches!(self.hub.overlay(), Overlay::OrgMenu);
        let idle = org.devices.iter().filter(|d| d.online && !d.busy).count();
        let total = org.devices.len();
        div()
            .id("org-switcher")
            .role(Role::Button)
            .aria_label("切换组织")
            .h(px(28.))
            .px(px(9.))
            .rounded(px(8.))
            .bg(rgb(pal.bg_surface_1))
            .border_1()
            .border_color(if menu_open {
                rgb(pal.ring_focus)
            } else {
                rgba(pal.border_strong)
            })
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(hover_bg)))
            .on_click(cx.listener(|s, _, _, cx| {
                s.hub.toggle_org_menu();
                cx.notify();
            }))
            .child(icon("icon/org.svg", 12.5, pal.text_secondary))
            .child(
                div()
                    .max_w(px(148.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(pal.text_primary))
                    .truncate()
                    .child(org.name.clone()),
            )
            .when(show_ratio, |el| {
                el.child(
                    div()
                        .px(px(6.))
                        .h(px(18.))
                        .rounded_full()
                        .bg(rgb(if idle > 0 {
                            pal.status_online_bg
                        } else {
                            pal.bg_surface_2
                        }))
                        .flex()
                        .items_center()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if idle > 0 {
                            pal.status_online_fg
                        } else {
                            pal.text_muted
                        }))
                        .child(format!("{idle}/{total}")),
                )
            })
            .child(icon("icon/chevron-down.svg", 10.5, pal.text_muted))
    }

    pub(crate) fn render_org_menu(&self, cx: &Context<Self>) -> Stateful<Div> {
        let pal = palette();
        let Some(profile) = self.hub.profile() else {
            return div().id("org-menu-empty");
        };
        let active_org = self.hub.active_org_index();
        let mut menu = col()
            .id("org-menu-card")
            .role(Role::Menu)
            .aria_label("切换组织")
            .occlude()
            .absolute()
            .top(px(46.))
            .left(px(142.))
            .w(px(236.))
            .p(px(6.))
            .gap(px(2.))
            .rounded(px(11.))
            .bg(rgb(pal.bg_hud_solid))
            .border_1()
            .border_color(rgba(pal.border_strong))
            .shadow(hud_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        for (i, org) in profile.orgs.iter().enumerate() {
            let active = i == active_org;
            let available = org.devices.iter().filter(|d| d.online && !d.busy).count();
            let total = org.devices.len();
            let hover_bg = if active {
                pal.bg_surface_3
            } else {
                pal.bg_surface_2
            };
            menu = menu.child(
                div()
                    .id(("org-opt", i))
                    .role(Role::MenuItem)
                    .aria_label(org.name.clone())
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .cursor_pointer()
                    .bg(rgb(if active {
                        pal.bg_surface_3
                    } else {
                        pal.bg_hud_solid
                    }))
                    .hover(move |s| s.bg(rgb(hover_bg)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.hub.select_org(i);
                        cx.notify();
                    }))
                    .child(
                        row()
                            .min_w_0()
                            .flex_1()
                            .gap(px(7.))
                            .child(icon(
                                if active {
                                    "icon/check.svg"
                                } else {
                                    "icon/org.svg"
                                },
                                12.5,
                                if active {
                                    pal.accent_text
                                } else {
                                    pal.text_muted
                                },
                            ))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(rgb(pal.text_primary))
                                    .truncate()
                                    .child(org.name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(11.))
                            .text_color(rgb(if available > 0 {
                                pal.status_online_fg
                            } else {
                                pal.text_muted
                            }))
                            .child(format!("{available}/{total}")),
                    ),
            );
        }

        let hover_item = pal.bg_surface_2;
        menu = menu
            .child(
                div()
                    .my(px(3.))
                    .w_full()
                    .h(px(1.))
                    .bg(rgba(pal.border_subtle)),
            )
            .child(
                div()
                    .id("org-menu-create")
                    .role(Role::MenuItem)
                    .aria_label("创建组织")
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover_item)))
                    .child(icon("icon/plus.svg", 12., pal.accent_text))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(pal.text_secondary))
                            .child("创建组织"),
                    )
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.edit(Action::Create, w, cx);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("org-menu-join")
                    .role(Role::MenuItem)
                    .aria_label("加入组织")
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover_item)))
                    .child(icon("icon/key.svg", 12., pal.text_secondary))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(pal.text_secondary))
                            .child("加入组织"),
                    )
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.edit(Action::Join, w, cx);
                        cx.notify();
                    })),
            );

        div()
            .id("org-menu-backdrop")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.close_overlay();
                    cx.notify();
                }),
            )
            .child(menu)
    }
}
