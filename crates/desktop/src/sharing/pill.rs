use super::{
    core::{FileToastView, PillView},
    floating::drag_grip,
};
use crate::{desk::Desk, theme::*, ui::*};
use gpui::{prelude::*, *};
use std::time::Instant;

/// The small window that says over the desktop who is in control, and ends that.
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

    fn status(&self, pill: &PillView) -> Div {
        let desk_for_open = self.desk.clone();
        let desk_for_stop = self.desk.clone();
        row()
            .w_full()
            .h(px(PILL_HEIGHT - 2.))
            .flex_none()
            .pl(px(10.))
            .pr(px(9.))
            .gap(px(10.))
            .child(
                div()
                    .id("pill-main")
                    .role(Role::Button)
                    .aria_label(t!("tray.open"))
                    .flex_none()
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.85))
                    .child(logo(22.))
                    .on_click(move |_, _, cx| {
                        desk_for_open.update(cx, |d, cx| {
                            d.show_main_window(cx);
                            cx.notify();
                        });
                    }),
            )
            .child(
                drag_grip(
                    "pill-drag",
                    row()
                        .h_full()
                        .child(medium(13., pill.label.clone()).min_w_0().truncate()),
                )
                .h_full()
                .min_w_0()
                .flex_1(),
            )
            .child({
                let label: SharedString = t!("home.stop").into();
                small(button_face("pill-stop", label.clone(), Look::Danger))
                    .child(label)
                    .on_click(move |_, _, cx| {
                        desk_for_stop.update(cx, |d, cx| d.stop_sharing_any(cx));
                    })
            })
    }

    fn received_file(toast: FileToastView) -> Div {
        let pal = palette();
        let path = toast.path;
        row()
            .w_full()
            .flex_1()
            .pl(px(15.))
            .pr(px(9.))
            .gap(px(16.))
            .border_t_1()
            .border_color(rgba(pal.line))
            .child(icon("folder", 15., pal.ink_soft))
            .child(text(12., pal.ink, toast.name).flex_1().min_w_0().truncate())
            .child(text(12., pal.ink_faint, toast.formatted_size).flex_none())
            .child({
                let label: SharedString = t!("sharing.open").into();
                small(button_face(
                    "pill-reveal",
                    t!("sharing.open_inbox"),
                    Look::Plain,
                ))
                .child(label)
                .on_click(move |_, _, cx| cx.reveal_path(&path))
            })
    }
}

impl Render for SharingPillWindow {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = palette();
        let csd = matches!(w.window_decorations(), Decorations::Client { .. })
            || cfg!(target_os = "windows");
        let pill = self.desk.read(cx).sharing.core.pill(Instant::now());
        if let Some(pill) = &pill
            && (f32::from(w.viewport_size().height) - pill.height).abs() > 1.5
        {
            w.resize(size(px(pill.width), px(pill.height)));
        }
        let desk_for_key = self.desk.clone();
        col()
            .size_full()
            .font_family(FONT_UI)
            .track_focus(&self.focus)
            .when(csd, |el| el.rounded(px(8.)))
            .bg(rgb(pal.floating))
            .border_1()
            .border_color(rgba(pal.line_strong))
            .on_key_down(move |e: &KeyDownEvent, _, cx| {
                if !e.is_held && e.keystroke.key == "escape" {
                    desk_for_key.update(cx, |d, cx| d.stop_sharing_any(cx));
                }
            })
            .children(pill.map(|pill| {
                col()
                    .size_full()
                    .child(self.status(&pill))
                    .children(pill.file_toast.map(Self::received_file))
            }))
    }
}
