use super::{
    Remote,
    core::{
        OverlayLayout, POPOVER_CLIP_SIZE, POPOVER_FILES_WIDTH, POPOVER_KEYS_SIZE, SessionPopover,
    },
};
use crate::{desk::Desk, theme::*, ui::*};
use gpui::{prelude::*, *};
use raydesk_client::{api::default_inbox_dir, viewer::Transfer};
use std::time::Instant;

impl Remote {
    pub(super) fn render_active_popover(
        &self,
        popover: SessionPopover,
        layout: OverlayLayout,
        pal: &Palette,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let chip_hover = pal.bg_surface_2_hover;
        let close_btn = || {
            div()
                .id("popover-close")
                .role(Role::Button)
                .aria_label("关闭")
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
                }))
        };

        let frame = |id: &'static str, aria: &'static str, width: f32, gap_px: f32| {
            col()
                .id(id)
                .role(Role::Dialog)
                .aria_label(aria)
                .occlude()
                .absolute()
                .left(px(layout.popover.x))
                .top(px(layout.popover.y))
                .w(px(width))
                .p(px(8.))
                .gap(px(gap_px))
                .rounded(px(11.))
                .bg(rgba(pal.bg_hud_glass))
                .border_1()
                .border_color(rgba(pal.border_strong))
                .shadow(hud_shadow())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };

        match popover {
            SessionPopover::Keys => {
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
                frame("popover-keys", "组合键", POPOVER_KEYS_SIZE.0, 6.)
                    .child(
                        row()
                            .h(px(20.))
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(pal.text_primary))
                                    .child("组合键"),
                            )
                            .child(close_btn()),
                    )
                    .child(grid)
            }
            SessionPopover::Clipboard => {
                frame("popover-clipboard", "剪贴板", POPOVER_CLIP_SIZE.0, 8.)
                    .child(
                        row()
                            .h(px(20.))
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(pal.text_primary))
                                    .child("剪贴板"),
                            )
                            .child(close_btn()),
                    )
                    .child(
                        div()
                            .w_full()
                            .grid()
                            .grid_cols(2)
                            .gap(px(6.))
                            .child(
                                div()
                                    .id("push")
                                    .role(Role::Button)
                                    .aria_label("发送剪贴板")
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
                                    .child(icon("icon/upload.svg", 12., pal.text_secondary))
                                    .child("发送剪贴板")
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.push_clipboard(false, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("pull")
                                    .role(Role::Button)
                                    .aria_label("取回剪贴板")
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
                                    .child(icon("icon/download.svg", 12., pal.text_secondary))
                                    .child("取回剪贴板")
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        if let Some(r) = &mut s.remote {
                                            r.core.dismiss_all();
                                            r.request(Transfer::Pull, Instant::now(), cx);
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
            }
            SessionPopover::Files => {
                let reveal_dir = default_inbox_dir();
                let foot_hover = pal.text_primary;
                let upload_hover = brand_hover_gradient();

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
                            .child("收件箱为空"),
                    );
                } else {
                    let mut rows_box = col()
                        .id("inbox")
                        .max_h(px(132.))
                        .overflow_y_scroll()
                        .gap(px(3.));
                    for (i, file) in self.core.inbox().iter().enumerate() {
                        let name = file.name.clone();
                        let short = format_bytes(file.size);
                        rows_box = rows_box.child(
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
                                        .child(short),
                                )
                                .child(
                                    div()
                                        .id(("download", i))
                                        .role(Role::Button)
                                        .aria_label(format!("下载 {}", file.name))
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
                                                r.request(
                                                    Transfer::Download(name.clone()),
                                                    Instant::now(),
                                                    cx,
                                                );
                                            }
                                            cx.notify();
                                        })),
                                ),
                        );
                    }
                    well = well.child(rows_box);
                }

                frame("popover-files", "文件与收件箱", POPOVER_FILES_WIDTH, 6.)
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
                                    .child("文件与收件箱"),
                            )
                            .child(
                                div()
                                    .id("upload")
                                    .role(Role::Button)
                                    .aria_label("发送文件")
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
                                    .child("发送文件")
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        s.upload(w, cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(well)
                    .child(
                        row()
                            .h(px(20.))
                            .px(px(2.))
                            .justify_between()
                            .child(
                                div()
                                    .id("list")
                                    .role(Role::Button)
                                    .aria_label("刷新收件箱")
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_size(px(11.))
                                    .text_color(rgb(pal.text_muted))
                                    .cursor_pointer()
                                    .hover(move |s| s.text_color(rgb(foot_hover)))
                                    .child(icon("icon/refresh.svg", 11., pal.text_muted))
                                    .child("刷新")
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
                                    .aria_label("打开本机目录")
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_size(px(11.))
                                    .text_color(rgb(pal.text_muted))
                                    .cursor_pointer()
                                    .hover(move |s| s.text_color(rgb(foot_hover)))
                                    .child(icon("icon/folder.svg", 11., pal.text_muted))
                                    .child("打开本机目录")
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.reveal_path(&reveal_dir);
                                    })),
                            ),
                    )
            }
        }
    }
}
