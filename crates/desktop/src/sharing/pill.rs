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
            .pl(px(8.))
            .pr(px(5.))
            .gap(px(8.))
            .child(
                div()
                    .id("pill-main")
                    .role(Role::Button)
                    .aria_label(t!("tray.open"))
                    .flex_none()
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.85))
                    .child(logo(18.))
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
                    row().h_full().child(
                        text(12., palette().ink, pill.label.clone())
                            .pb(px(1.))
                            .min_w_0()
                            .truncate(),
                    ),
                )
                .h_full()
                .min_w_0()
                .flex_1(),
            )
            .child({
                let label: SharedString = t!("home.stop").into();
                button_face("pill-stop", label.clone(), Look::Danger)
                    .h(px(22.))
                    .px(px(9.))
                    .rounded(px(CORNER))
                    .text_size(px(11.))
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
            .pl(px(10.))
            .pr(px(9.))
            .gap(px(10.))
            .border_t_1()
            .border_color(rgba(pal.line))
            .child(icon("folder", 14., pal.ink_soft))
            .child(text(11., pal.ink, toast.name).flex_1().min_w_0().truncate())
            .child(text(11., pal.ink_faint, toast.formatted_size).flex_none())
            .child(
                div()
                    .id("pill-reveal")
                    .role(Role::Button)
                    .aria_label(t!("sharing.open_inbox"))
                    .flex_none()
                    .text_size(px(11.))
                    .text_color(rgb(pal.ink_soft))
                    .cursor_pointer()
                    .hover(|s| s.text_color(rgb(palette().ink)))
                    .child(SharedString::from(t!("sharing.open")))
                    .on_click(move |_, _, cx| cx.reveal_path(&path)),
            )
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
            w.resize(size(px(PILL_WIDTH), px(pill.height)));
        }
        let desk_for_key = self.desk.clone();
        col()
            .size_full()
            .font(ui_font())
            .track_focus(&self.focus)
            .when(csd, |el| el.rounded(px(CORNER)))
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
