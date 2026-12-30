use super::{
    Remote,
    core::{MENU_WIDTH, OverlayLayout, SessionPopover, Viewport},
};
use crate::{desk::Desk, theme::*, ui::*};
use gpui::{prelude::*, *};
use raydesk_client::viewer::Transfer;
use std::{borrow::Cow, time::Instant};

impl Remote {
    pub(super) fn render_popup_menu(
        &self,
        viewport: Viewport,
        layout: OverlayLayout,
        pal: &Palette,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let inbox_count = self.core.inbox().len();
        let files_label: SharedString = if inbox_count > 0 {
            t!("session.files_count", count = inbox_count).into()
        } else {
            t!("session.files").into()
        };

        col()
            .id("session-menu")
            .role(Role::Menu)
            .aria_label(t!("session.control_menu"))
            .occlude()
            .absolute()
            .left(px(layout.menu.x))
            .top(px(layout.menu.y))
            .w(px(MENU_WIDTH))
            .p(px(6.))
            .gap(px(2.))
            .rounded(px(11.))
            .bg(rgba(pal.bg_hud_glass))
            .border_1()
            .border_color(rgba(pal.border_strong))
            .shadow(hud_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.render_menu_header(pal))
            .child(menu_divider(pal))
            .child(self.render_perf_switch(pal, cx))
            .child(self.render_submenu_row(
                "menu-keys",
                "icon/keyboard.svg",
                t!("session.shortcuts").into(),
                SessionPopover::Keys,
                pal,
                cx,
            ))
            .child(self.render_submenu_row(
                "menu-clipboard",
                "icon/clipboard.svg",
                t!("session.clipboard").into(),
                SessionPopover::Clipboard,
                pal,
                cx,
            ))
            .child(self.render_submenu_row(
                "menu-files",
                "icon/folder.svg",
                files_label,
                SessionPopover::Files,
                pal,
                cx,
            ))
            .child(Self::render_fullscreen_row(viewport.fullscreen, pal, cx))
            .child(menu_divider(pal))
            .child(Self::render_disconnect_row(pal, cx))
    }

    fn route(&self) -> (Cow<'static, str>, Tone) {
        let pal = palette();
        if !self.core.is_ready() {
            let connecting = Tone {
                border: rgb(pal.ring_focus),
                ..Tone::accent()
            };
            (t!("session.connecting"), connecting)
        } else if self.core.is_relayed() {
            (t!("session.route_relay"), Tone::warn())
        } else {
            (t!("session.route_direct"), Tone::online())
        }
    }

    fn render_menu_header(&self, pal: &Palette) -> Div {
        let (route_label, route) = self.route();
        row()
            .w_full()
            .h(px(30.))
            .px(px(8.))
            .justify_between()
            .gap(px(6.))
            .child(
                row()
                    .min_w_0()
                    .flex_1()
                    .gap(px(6.))
                    .child(dot(6.5, route.fg))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(pal.text_primary))
                            .truncate()
                            .child(self.core.name().to_owned()),
                    ),
            )
            .child(
                pill(18., 5., route)
                    .flex_none()
                    .font_family(FONT_MONO)
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(route_label),
            )
    }

    fn render_perf_switch(&self, pal: &Palette, cx: &Context<Desk>) -> Stateful<Div> {
        let perf_on = self.core.is_perf_bar_visible();
        let row_hover = pal.bg_surface_2_hover;
        menu_row("perf-toggle", Role::Switch, t!("session.performance"), 30.)
            .justify_between()
            .hover(move |s| s.bg(rgb(row_hover)))
            .on_click(cx.listener(|s, _, _, cx| {
                if let Some(r) = &mut s.remote {
                    r.core.toggle_perf_bar();
                }
                cx.notify();
            }))
            .child(
                row()
                    .gap(px(7.))
                    .child(icon("icon/activity.svg", 13., pal.text_secondary))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(pal.text_primary))
                            .child(t!("session.performance_bar")),
                    ),
            )
            .child(
                div()
                    .w(px(28.))
                    .h(px(16.))
                    .rounded_full()
                    .p(px(2.))
                    .flex()
                    .bg(if perf_on {
                        rgb(pal.accent_primary)
                    } else {
                        rgba(pal.border_strong)
                    })
                    .when(perf_on, |el| el.justify_end())
                    .child(dot(12., pal.text_on_accent)),
            )
    }

    fn render_submenu_row(
        &self,
        id: &'static str,
        ic: &'static str,
        label: SharedString,
        target: SessionPopover,
        pal: &Palette,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let is_open = self.core.active_popover() == Some(target);
        let active_bg = pal.bg_surface_3;
        let hover_bg = pal.bg_surface_2_hover;
        menu_row(id, Role::MenuItem, label.clone(), 30.)
            .justify_between()
            .gap(px(6.))
            .when(is_open, |el| el.bg(rgb(active_bg)))
            .hover(move |s| s.bg(rgb(if is_open { active_bg } else { hover_bg })))
            .on_click(cx.listener(move |s, _, _, cx| {
                if let Some(r) = &mut s.remote
                    && r.core.toggle_popover(target)
                {
                    r.request(Transfer::List, Instant::now(), cx);
                }
                cx.notify();
            }))
            .child(
                row()
                    .min_w_0()
                    .flex_1()
                    .gap(px(7.))
                    .child(icon(
                        ic,
                        13.,
                        if is_open {
                            pal.accent_text
                        } else {
                            pal.text_secondary
                        },
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(if is_open {
                                pal.accent_text
                            } else {
                                pal.text_primary
                            }))
                            .truncate()
                            .child(label),
                    ),
            )
            .child(icon(
                "icon/chevron-right.svg",
                11.,
                if is_open {
                    pal.accent_text
                } else {
                    pal.text_muted
                },
            ))
    }

    fn render_fullscreen_row(full: bool, pal: &Palette, cx: &Context<Desk>) -> Stateful<Div> {
        let label = if full {
            t!("session.exit_full_screen")
        } else {
            t!("session.full_screen")
        };
        let row_hover = pal.bg_surface_2_hover;
        menu_row("full", Role::MenuItem, label.clone(), 30.)
            .gap(px(7.))
            .hover(move |s| s.bg(rgb(row_hover)))
            .child(icon(
                if full {
                    "icon/minimize.svg"
                } else {
                    "icon/maximize.svg"
                },
                13.,
                pal.text_secondary,
            ))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(pal.text_primary))
                    .child(label),
            )
            .on_click(cx.listener(|s, _, w, cx| {
                if let Some(r) = &mut s.remote {
                    r.core.dismiss_all();
                }
                w.toggle_fullscreen();
                cx.notify();
            }))
    }

    fn render_disconnect_row(pal: &Palette, cx: &Context<Desk>) -> Stateful<Div> {
        let danger_bg = pal.danger_ghost_bg;
        let danger_hover_fg = pal.danger_ghost_hover_fg;
        menu_row("close", Role::MenuItem, t!("session.disconnect"), 30.)
            .justify_between()
            .text_color(rgb(pal.danger_ghost_fg))
            .hover(move |s| s.bg(rgb(danger_bg)).text_color(rgb(danger_hover_fg)))
            .child(
                row()
                    .gap(px(7.))
                    .child(icon("icon/power.svg", 13., pal.danger_ghost_fg))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(t!("session.end")),
                    ),
            )
            .child(
                div()
                    .font_family(FONT_MONO)
                    .text_size(px(9.5))
                    .text_color(rgb(pal.text_muted))
                    .child("Ctrl+Alt+Esc"),
            )
            .on_click(cx.listener(|s, _, w, cx| {
                s.disconnect(w, cx);
            }))
    }
}

fn menu_divider(pal: &Palette) -> Div {
    div()
        .w_full()
        .h(px(5.))
        .px(px(4.))
        .flex()
        .items_center()
        .child(div().w_full().h(px(1.)).bg(rgba(pal.border_subtle)))
}
