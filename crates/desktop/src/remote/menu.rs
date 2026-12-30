use super::{
    Remote,
    core::{MENU_WIDTH, OverlayLayout, SessionPopover, Viewport},
};
use crate::{desk::Desk, theme::*, ui::*};
use gpui::{prelude::*, *};
use raydesk_client::viewer::Transfer;
use std::time::Instant;

impl Remote {
    pub(super) fn render_popup_menu(
        &self,
        viewport: Viewport,
        layout: OverlayLayout,
        pal: &Palette,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let active_popover = self.core.active_popover();
        let perf_on = self.core.is_perf_bar_visible();
        let full = viewport.fullscreen;

        let route_label = if !self.core.is_ready() {
            "连接中"
        } else if self.core.is_relayed() {
            "TURN 中继"
        } else {
            "ICE 直连"
        };
        let (route_fg, route_bg, route_border) = if !self.core.is_ready() {
            (pal.accent_text, pal.bg_surface_3, pal.ring_focus)
        } else if self.core.is_relayed() {
            (
                pal.status_warn_fg,
                pal.status_warn_bg,
                pal.status_warn_border,
            )
        } else {
            (
                pal.status_online_fg,
                pal.status_online_bg,
                pal.status_online_border,
            )
        };

        let row_hover = pal.bg_surface_2_hover;
        let active_bg = pal.bg_surface_3;
        let danger_bg = pal.danger_ghost_bg;
        let danger_hover_fg = pal.danger_ghost_hover_fg;

        let divider = || {
            div()
                .w_full()
                .h(px(5.))
                .px(px(4.))
                .flex()
                .items_center()
                .child(div().w_full().h(px(1.)).bg(rgba(pal.border_subtle)))
        };

        let inbox_count = self.core.inbox().len();
        let files_label: SharedString = if inbox_count > 0 {
            format!("文件与收件箱 ({inbox_count})").into()
        } else {
            "文件与收件箱".into()
        };

        let submenu_row =
            |id: &'static str, ic: &'static str, label: SharedString, target: SessionPopover| {
                let is_open = active_popover == Some(target);
                let aria = label.clone();
                div()
                    .id(id)
                    .role(Role::MenuItem)
                    .aria_label(aria)
                    .w_full()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .cursor_pointer()
                    .when(is_open, |el| el.bg(rgb(active_bg)))
                    .hover(move |s| s.bg(rgb(if is_open { active_bg } else { row_hover })))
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
            };

        col()
            .id("session-menu")
            .role(Role::Menu)
            .aria_label("控制会话菜单")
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
            .child(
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
                            .child(div().size(px(6.5)).rounded_full().bg(rgb(route_fg)))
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
                        div()
                            .h(px(18.))
                            .px(px(5.))
                            .rounded_full()
                            .bg(rgb(route_bg))
                            .border_1()
                            .border_color(rgb(route_border))
                            .flex()
                            .flex_none()
                            .items_center()
                            .font_family(FONT_MONO)
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(route_fg))
                            .child(route_label),
                    ),
            )
            .child(divider())
            .child(
                div()
                    .id("perf-toggle")
                    .role(Role::Switch)
                    .aria_label("性能指标")
                    .w_full()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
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
                                    .child("性能指标条"),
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
                            .child(
                                div()
                                    .size(px(12.))
                                    .rounded_full()
                                    .bg(rgb(pal.text_on_accent)),
                            ),
                    ),
            )
            .child(submenu_row(
                "menu-keys",
                "icon/keyboard.svg",
                "组合键".into(),
                SessionPopover::Keys,
            ))
            .child(submenu_row(
                "menu-clipboard",
                "icon/clipboard.svg",
                "剪贴板".into(),
                SessionPopover::Clipboard,
            ))
            .child(submenu_row(
                "menu-files",
                "icon/folder.svg",
                files_label,
                SessionPopover::Files,
            ))
            .child(
                div()
                    .id("full")
                    .role(Role::MenuItem)
                    .aria_label(if full { "退出全屏" } else { "全屏模式" })
                    .w_full()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .cursor_pointer()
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
                            .child(if full { "退出全屏" } else { "全屏模式" }),
                    )
                    .on_click(cx.listener(|s, _, w, cx| {
                        if let Some(r) = &mut s.remote {
                            r.core.dismiss_all();
                        }
                        w.toggle_fullscreen();
                        cx.notify();
                    })),
            )
            .child(divider())
            .child(
                div()
                    .id("close")
                    .role(Role::MenuItem)
                    .aria_label("断开")
                    .w_full()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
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
                                    .child("断开会话"),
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
                    })),
            )
    }
}
