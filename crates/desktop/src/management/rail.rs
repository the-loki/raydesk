use crate::{
    desk::Desk,
    hub::{Action, HubTab},
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use raydesk_shared::Profile;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RailSection {
    Devices,
    Organization,
    Sharing,
}

type RailAction = fn(&mut Desk, &mut Window, &mut Context<Desk>);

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
                    .child(Self::rail_button(
                        "devices-tab",
                        t!("devices.title"),
                        "icon/monitor.svg",
                        active_section == RailSection::Devices,
                        None,
                        |s, _, _| {
                            s.view_sharing = false;
                            s.hub.set_tab(HubTab::Devices);
                        },
                        cx,
                    ))
                    .child(Self::rail_button(
                        "org-tab",
                        t!("org.title"),
                        "icon/users.svg",
                        active_section == RailSection::Organization,
                        None,
                        |s, _, _| {
                            s.view_sharing = false;
                            s.hub.set_tab(HubTab::Organization);
                        },
                        cx,
                    ))
                    .child(Self::rail_button(
                        "host-rail",
                        t!("sharing.title"),
                        "icon/cast.svg",
                        active_section == RailSection::Sharing,
                        share_dot,
                        Self::open_sharing,
                        cx,
                    ))
                    .child(Self::rail_button(
                        "palette-trigger",
                        t!("palette.commands"),
                        "icon/search.svg",
                        false,
                        None,
                        |s, w, cx| {
                            s.view_sharing = false;
                            s.open_palette(w, cx);
                        },
                        cx,
                    )),
            )
            .child(
                col()
                    .items_center()
                    .gap(px(6.))
                    .child(Self::account_button(
                        "password",
                        t!("account.change_password"),
                        "icon/key.svg",
                        false,
                        |s, w, cx| {
                            s.view_sharing = false;
                            s.edit(Action::Password, w, cx);
                        },
                        cx,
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
                    .child(Self::account_button(
                        "logout",
                        t!("auth.sign_out"),
                        "icon/logout.svg",
                        true,
                        Self::logout,
                        cx,
                    )),
            )
    }

    fn rail_button(
        id: &'static str,
        label: Cow<'static, str>,
        ic: &'static str,
        active: bool,
        light: Option<u32>,
        action: RailAction,
        cx: &Context<Self>,
    ) -> Div {
        let pal = palette();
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
                    .aria_label(label)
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
                    .when_some(light, |el, color| {
                        el.child(dot(6.5, color).absolute().top(px(5.)).right(px(5.)))
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.close_overlay();
                        action(s, w, cx);
                        cx.notify();
                    })),
            )
    }

    fn account_button(
        id: &'static str,
        label: Cow<'static, str>,
        ic: &'static str,
        danger: bool,
        action: RailAction,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let pal = palette();
        let hover_bg = if danger {
            pal.danger_ghost_bg
        } else {
            pal.bg_surface_2
        };
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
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
    }
}
