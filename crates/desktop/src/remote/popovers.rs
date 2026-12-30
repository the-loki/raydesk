use super::{
    Remote,
    core::{
        OverlayLayout, POPOVER_CLIP_SIZE, POPOVER_FILES_WIDTH, POPOVER_KEYS_SIZE, SessionPopover,
    },
};
use crate::{desk::Desk, theme::*, ui::*};
use gpui::{prelude::*, *};
use raydesk_client::{
    api::default_inbox_dir,
    viewer::{FileInfo, Transfer},
};
use std::{borrow::Cow, time::Instant};

impl Remote {
    pub(super) fn render_active_popover(
        &self,
        popover: SessionPopover,
        layout: OverlayLayout,
        pal: &Palette,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let at = layout.popover;
        match popover {
            SessionPopover::Keys => popover_frame(
                "popover-keys",
                t!("session.shortcuts"),
                at,
                POPOVER_KEYS_SIZE.0,
                pal,
            )
            .gap(px(6.))
            .child(Self::render_popover_title(t!("session.shortcuts"), pal, cx))
            .child(Self::render_combo_grid(pal, cx)),
            SessionPopover::Clipboard => popover_frame(
                "popover-clipboard",
                t!("session.clipboard"),
                at,
                POPOVER_CLIP_SIZE.0,
                pal,
            )
            .gap(px(8.))
            .child(Self::render_popover_title(t!("session.clipboard"), pal, cx))
            .child(Self::render_clipboard_buttons(pal, cx)),
            SessionPopover::Files => self.render_files(
                popover_frame(
                    "popover-files",
                    t!("session.files"),
                    at,
                    POPOVER_FILES_WIDTH,
                    pal,
                )
                .gap(px(6.)),
                pal,
                cx,
            ),
        }
    }

    fn render_popover_title(title: Cow<'static, str>, pal: &Palette, cx: &Context<Desk>) -> Div {
        let chip_hover = pal.bg_surface_2_hover;
        row()
            .h(px(20.))
            .justify_between()
            .child(
                div()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(pal.text_primary))
                    .child(title),
            )
            .child(
                div()
                    .id("popover-close")
                    .role(Role::Button)
                    .aria_label(t!("dialog.close"))
                    .size(px(18.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(chip_hover)))
                    .child(icon("icon/close.svg", 10.5, pal.text_muted))
                    .on_click(cx.listener(|s, _, _, cx| {
                        if let Some(r) = &mut s.remote {
                            r.core.close_popover();
                        }
                        cx.notify();
                    })),
            )
    }

    fn render_combo_grid(pal: &Palette, cx: &Context<Desk>) -> Div {
        let chip_hover = pal.bg_surface_2_hover;
        let combos: &[(&'static str, &'static str, &'static [&'static str])] = &[
            (
                "key-cad",
                "Ctrl+Alt+Del",
                &["ControlLeft", "AltLeft", "Delete"],
            ),
            ("key-win", "Win / Super", &["MetaLeft"]),
            ("key-alttab", "Alt + Tab", &["AltLeft", "Tab"]),
            ("key-prtsc", "PrintScreen", &["PrintScreen"]),
        ];
        let mut grid = div().w_full().grid().grid_cols(2).gap(px(5.));
        for &(id, title, seq) in combos {
            grid = grid.child(
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(title)
                    .h(px(28.))
                    .rounded(px(7.))
                    .bg(rgb(pal.bg_surface_2))
                    .border_1()
                    .border_color(rgba(pal.border_subtle))
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(FONT_MONO)
                    .text_size(px(11.))
                    .text_color(rgb(pal.text_primary))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(chip_hover)))
                    .child(title)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(r) = &mut s.remote {
                            r.send_combo(seq, title, cx);
                        }
                        cx.notify();
                    })),
            );
        }
        grid
    }

    fn render_clipboard_buttons(pal: &Palette, cx: &Context<Desk>) -> Div {
        div()
            .w_full()
            .grid()
            .grid_cols(2)
            .gap(px(6.))
            .child(
                clipboard_button("push", t!("session.send_clipboard"), "icon/upload.svg", pal)
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.push_clipboard(false, cx);
                        cx.notify();
                    })),
            )
            .child(
                clipboard_button(
                    "pull",
                    t!("session.fetch_clipboard"),
                    "icon/download.svg",
                    pal,
                )
                .on_click(cx.listener(|s, _, _, cx| {
                    if let Some(r) = &mut s.remote {
                        r.core.dismiss_all();
                        r.request(Transfer::Pull, Instant::now(), cx);
                    }
                    cx.notify();
                })),
            )
    }

    fn render_files(
        &self,
        frame: Stateful<Div>,
        pal: &Palette,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let reveal_dir = default_inbox_dir();
        let foot_hover = pal.text_primary;
        let upload_hover = brand_hover_gradient();
        frame
            .child(
                row()
                    .h(px(26.))
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(pal.text_primary))
                            .child(t!("session.files")),
                    )
                    .child(
                        div()
                            .id("upload")
                            .role(Role::Button)
                            .aria_label(t!("session.send_files"))
                            .h(px(24.))
                            .px(px(8.))
                            .rounded(px(6.))
                            .bg(brand_gradient())
                            .border_1()
                            .border_color(rgba(0xffffff24))
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(pal.text_on_accent))
                            .cursor_pointer()
                            .hover(move |s| s.bg(upload_hover))
                            .child(icon("icon/upload.svg", 11., pal.text_on_accent))
                            .child(t!("session.send_files"))
                            .on_click(cx.listener(|s, _, w, cx| {
                                s.upload(w, cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(self.render_inbox(pal, cx))
            .child(
                row()
                    .h(px(20.))
                    .px(px(2.))
                    .justify_between()
                    .child(
                        div()
                            .id("list")
                            .role(Role::Button)
                            .aria_label(t!("session.refresh_inbox"))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(11.))
                            .text_color(rgb(pal.text_muted))
                            .cursor_pointer()
                            .hover(move |s| s.text_color(rgb(foot_hover)))
                            .child(icon("icon/refresh.svg", 11., pal.text_muted))
                            .child(t!("session.refresh"))
                            .on_click(cx.listener(|s, _, _, cx| {
                                if let Some(r) = &mut s.remote {
                                    r.request(Transfer::List, Instant::now(), cx);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("open-local-inbox")
                            .role(Role::Button)
                            .aria_label(t!("session.open_folder"))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(11.))
                            .text_color(rgb(pal.text_muted))
                            .cursor_pointer()
                            .hover(move |s| s.text_color(rgb(foot_hover)))
                            .child(icon("icon/folder.svg", 11., pal.text_muted))
                            .child(t!("session.open_folder"))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.reveal_path(&reveal_dir);
                            })),
                    ),
            )
    }

    fn render_inbox(&self, pal: &Palette, cx: &Context<Desk>) -> Div {
        let mut well = col()
            .p(px(5.))
            .rounded(px(8.))
            .bg(rgb(pal.bg_code_well))
            .border_1()
            .border_color(rgba(pal.border_subtle));

        if self.core.inbox().is_empty() {
            well = well.child(
                div()
                    .h(px(26.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .text_size(px(11.))
                    .text_color(rgb(pal.text_muted))
                    .child(t!("session.inbox_empty")),
            );
        } else {
            let mut rows_box = col()
                .id("inbox")
                .max_h(px(132.))
                .overflow_y_scroll()
                .gap(px(3.));
            for (i, file) in self.core.inbox().iter().enumerate() {
                rows_box = rows_box.child(Self::render_inbox_row(i, file, pal, cx));
            }
            well = well.child(rows_box);
        }
        well
    }

    fn render_inbox_row(i: usize, file: &FileInfo, pal: &Palette, cx: &Context<Desk>) -> Div {
        let name = file.name.clone();
        let chip_hover = pal.bg_surface_2_hover;
        row()
            .h(px(26.))
            .px(px(6.))
            .rounded(px(6.))
            .bg(rgb(pal.bg_surface_1))
            .justify_between()
            .gap(px(6.))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_size(px(11.))
                    .text_color(rgb(pal.text_primary))
                    .truncate()
                    .child(name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(FONT_MONO)
                    .text_size(px(10.5))
                    .text_color(rgb(pal.text_muted))
                    .child(format_bytes(file.size)),
            )
            .child(
                div()
                    .id(("download", i))
                    .role(Role::Button)
                    .aria_label(t!("session.download", name = file.name))
                    .size(px(20.))
                    .rounded(px(5.))
                    .bg(rgb(pal.bg_surface_2))
                    .border_1()
                    .border_color(rgba(pal.border_subtle))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(chip_hover)))
                    .child(icon("icon/download.svg", 11., pal.accent_text))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(r) = &mut s.remote {
                            r.request(Transfer::Download(name.clone()), Instant::now(), cx);
                        }
                        cx.notify();
                    })),
            )
    }
}

fn popover_frame(
    id: &'static str,
    label: impl Into<SharedString>,
    at: Point<f32>,
    width: f32,
    pal: &Palette,
) -> Stateful<Div> {
    col()
        .id(id)
        .role(Role::Dialog)
        .aria_label(label)
        .occlude()
        .absolute()
        .left(px(at.x))
        .top(px(at.y))
        .w(px(width))
        .p(px(8.))
        .rounded(px(11.))
        .bg(rgba(pal.bg_hud_glass))
        .border_1()
        .border_color(rgba(pal.border_strong))
        .shadow(hud_shadow())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn clipboard_button(
    id: &'static str,
    label: Cow<'static, str>,
    ic: &'static str,
    pal: &Palette,
) -> Stateful<Div> {
    let chip_hover = pal.bg_surface_2_hover;
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .h(px(32.))
        .rounded(px(7.))
        .bg(rgb(pal.bg_surface_2))
        .border_1()
        .border_color(rgba(pal.border_subtle))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(pal.text_primary))
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(chip_hover)))
        .child(icon(ic, 12., pal.text_secondary))
        .child(label)
}
