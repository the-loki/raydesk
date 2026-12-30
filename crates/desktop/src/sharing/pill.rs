use super::{
    core::{PillTone, PillView},
    floating::drag_grip,
};
use crate::{desk::Desk, theme::*, ui::*};
use gpui::{prelude::*, *};
use std::time::Instant;

pub(super) struct SharingPillWindow {
    desk: Entity<Desk>,
    focus: FocusHandle,
}

impl SharingPillWindow {
    pub(super) fn new(desk: Entity<Desk>, cx: &mut Context<Self>) -> Self {
        cx.observe(&desk, |_, _, cx| cx.notify()).detach();
        Self {
            desk,
            focus: cx.focus_handle(),
        }
    }
}

impl Render for SharingPillWindow {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = palette();
        let csd = matches!(w.window_decorations(), Decorations::Client { .. })
            || cfg!(target_os = "windows");
        let pill = self
            .desk
            .read(cx)
            .sharing
            .core
            .projection(Instant::now())
            .pill_window
            .unwrap_or(PillView {
                title: "Raydesk 共享",
                width: PILL_WIDTH,
                height: PILL_HEIGHT,
                tone: PillTone::ManualStandby,
                label: String::new(),
                file_toast: None,
            });

        if (f32::from(w.viewport_size().height) - pill.height).abs() > 1.5 {
            w.resize(size(px(pill.width), px(pill.height)));
        }

        let dot_color = match pill.tone {
            PillTone::ActiveController => pal.status_online_fg,
            PillTone::UnattendedStandby => pal.status_warn_fg,
            PillTone::ManualStandby => pal.status_online_fg,
        };

        let desk_for_open = self.desk.clone();
        let desk_for_stop = self.desk.clone();
        let desk_for_key = self.desk.clone();
        let main_hover = pal.bg_surface_2_hover;
        let stop_hover = danger_hover_gradient();

        let top_row = row()
            .w_full()
            .h(px(26.))
            .justify_between()
            .gap(px(5.))
            .child(
                drag_grip(
                    "pill-drag",
                    row()
                        .min_w_0()
                        .flex_1()
                        .gap(px(6.))
                        .child(icon("icon/grip.svg", 11., pal.text_muted))
                        .child(div().size(px(6.5)).rounded_full().bg(rgb(dot_color)))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(pal.text_primary))
                                .truncate()
                                .child(pill.label),
                        ),
                )
                .min_w_0()
                .flex_1(),
            )
            .child(
                row()
                    .flex_none()
                    .gap(px(5.))
                    .child(
                        div()
                            .id("pill-main")
                            .role(Role::Button)
                            .aria_label("主窗口")
                            .w(px(40.))
                            .h(px(22.))
                            .rounded(px(6.))
                            .bg(rgb(pal.bg_surface_2))
                            .border_1()
                            .border_color(rgba(pal.border_strong))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(pal.text_primary))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(main_hover)))
                            .child("主窗")
                            .on_click(move |_, _, cx| {
                                desk_for_open.update(cx, |d, cx| {
                                    d.view_sharing = true;
                                    d.activate_main_window(cx);
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        div()
                            .id("pill-stop")
                            .role(Role::Button)
                            .aria_label("停止共享")
                            .w(px(46.))
                            .h(px(22.))
                            .rounded(px(6.))
                            .bg(danger_gradient())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(pal.text_on_accent))
                            .cursor_pointer()
                            .hover(move |s| s.bg(stop_hover))
                            .child("停止")
                            .on_click(move |_, _, cx| {
                                desk_for_stop.update(cx, |d, cx| {
                                    d.stop_sharing_any(cx);
                                });
                            }),
                    ),
            );

        let expanded = pill.file_toast.is_some();
        col()
            .size_full()
            .px(px(10.))
            .py(px(5.))
            .justify_start()
            .gap(px(4.))
            .font_family(FONT_UI)
            .track_focus(&self.focus)
            .when(csd, |el| {
                el.rounded(px(if expanded { 12. } else { 19. }))
                    .bg(rgba(pal.bg_hud_glass))
            })
            .when(!csd, |el| el.bg(rgb(pal.bg_hud_solid)))
            .border_1()
            .border_color(rgba(pal.border_strong))
            .on_key_down(move |e: &KeyDownEvent, _, cx| {
                if !e.is_held && e.keystroke.key == "escape" {
                    desk_for_key.update(cx, |d, cx| {
                        if d.sharing.core.has_pending_consent() {
                            d.decide_consent_key("escape", cx);
                        } else {
                            d.stop_sharing_any(cx);
                        }
                    });
                }
            })
            .child(top_row)
            .when_some(pill.file_toast, |el, toast| {
                let fpath = toast.path;
                let open_hover = pal.accent_hover;
                el.child(
                    row()
                        .h(px(23.))
                        .px(px(7.))
                        .rounded(px(6.))
                        .bg(rgb(pal.status_online_bg))
                        .border_1()
                        .border_color(rgb(pal.status_online_border))
                        .justify_between()
                        .gap(px(6.))
                        .child(
                            row()
                                .min_w_0()
                                .flex_1()
                                .gap(px(5.))
                                .child(icon("icon/folder.svg", 11., pal.status_online_fg))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .text_size(px(11.))
                                        .text_color(rgb(pal.status_online_fg))
                                        .truncate()
                                        .child(format!("{} {}", toast.name, toast.formatted_size)),
                                ),
                        )
                        .child(
                            div()
                                .id("pill-reveal")
                                .role(Role::Button)
                                .aria_label("打开收件箱")
                                .h(px(18.))
                                .px(px(7.))
                                .rounded(px(4.))
                                .bg(rgb(pal.accent_primary))
                                .flex()
                                .flex_none()
                                .items_center()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(pal.text_on_accent))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(open_hover)))
                                .child("打开")
                                .on_click(move |_, _, cx| {
                                    cx.reveal_path(&fpath);
                                }),
                        ),
                )
            })
    }
}
