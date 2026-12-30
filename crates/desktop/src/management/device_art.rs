use crate::ui::row;
use gpui::{prelude::*, *};
use raydesk_shared::Device;

pub(super) fn mini_desktop_art(device: &Device) -> Div {
    let variant = (device.id.unsigned_abs() % 4) as usize;
    let dim = !device.online;
    let strong = if device.online && !device.busy {
        0x5eead466
    } else if device.busy {
        0xfcd34d66
    } else {
        0xc2cedf38
    };
    let faint = if device.online && !device.busy {
        0x6394ff59
    } else if device.busy {
        0xfcd34d47
    } else {
        0xc2cedf29
    };

    let stage = div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .when(dim, |el| el.opacity(0.62));

    match variant {
        0 => windows(stage, strong, faint),
        1 => rings(stage, strong, faint),
        2 => columns(stage, strong, faint),
        _ => list(stage, strong, faint),
    }
}

fn bar(width: f32, height: f32, color: u32) -> Div {
    div()
        .w(px(width))
        .h(px(height))
        .rounded_full()
        .bg(rgba(color))
}

fn windows(stage: Div, strong: u32, faint: u32) -> Div {
    stage
        .child(
            div()
                .absolute()
                .top(px(14.))
                .left(px(16.))
                .w(px(168.))
                .h(px(78.))
                .rounded(px(7.))
                .bg(rgba(0x253048cc))
                .border_1()
                .border_color(rgba(0xffffff1f))
                .p(px(8.))
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(bar(62., 4., faint))
                .child(bar(108., 4., strong))
                .child(bar(84., 4., 0xffffff24))
                .child(bar(124., 4., 0xffffff1a))
                .child(bar(52., 4., faint)),
        )
        .child(
            div()
                .absolute()
                .top(px(26.))
                .right(px(16.))
                .w(px(106.))
                .h(px(62.))
                .rounded(px(7.))
                .bg(rgba(0x253048d6))
                .border_1()
                .border_color(rgba(0xffffff21))
                .p(px(8.))
                .flex()
                .flex_col()
                .justify_between()
                .child(bar(48., 4., 0xffffff26))
                .child(
                    row()
                        .items_end()
                        .gap(px(5.))
                        .child(bar(12., 14., strong).rounded(px(2.)))
                        .child(bar(12., 22., faint).rounded(px(2.)))
                        .child(bar(12., 18., strong).rounded(px(2.)))
                        .child(bar(12., 28., strong).rounded(px(2.))),
                ),
        )
}

fn rings(stage: Div, strong: u32, faint: u32) -> Div {
    stage.flex().items_center().justify_center().child(
        div()
            .size(px(108.))
            .rounded_full()
            .border_1()
            .border_color(rgba(faint))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .size(px(74.))
                    .rounded_full()
                    .bg(rgba(0x526fe429))
                    .border_1()
                    .border_color(rgba(strong)),
            ),
    )
}

fn columns(stage: Div, strong: u32, faint: u32) -> Div {
    stage
        .child(
            div()
                .absolute()
                .bottom(px(12.))
                .left(px(20.))
                .flex()
                .items_end()
                .gap(px(8.))
                .child(bar(14., 24., faint).rounded(px(3.)))
                .child(bar(14., 42., strong).rounded(px(3.)))
                .child(bar(14., 34., faint).rounded(px(3.)))
                .child(bar(14., 56., strong).rounded(px(3.)))
                .child(bar(14., 46., faint).rounded(px(3.))),
        )
        .child(
            div()
                .absolute()
                .top(px(20.))
                .right(px(18.))
                .w(px(126.))
                .h(px(64.))
                .rounded(px(7.))
                .bg(rgba(0x253048d6))
                .border_1()
                .border_color(rgba(0xffffff21))
                .p(px(9.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(bar(76., 4., strong))
                .child(bar(98., 4., 0xffffff24))
                .child(bar(64., 6., strong)),
        )
}

fn list(stage: Div, strong: u32, faint: u32) -> Div {
    stage
        .p(px(16.))
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(7.))
        .child(
            div()
                .w_full()
                .h(px(20.))
                .rounded(px(5.))
                .bg(rgba(0x253048b8))
                .border_1()
                .border_color(rgba(0xffffff1a))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().size(px(4.)).rounded_full().bg(rgba(strong)))
                .child(bar(88., 3.5, 0xffffff24)),
        )
        .child(
            div()
                .w_full()
                .h(px(20.))
                .rounded(px(5.))
                .bg(rgba(0x253048b8))
                .border_1()
                .border_color(rgba(0xffffff1a))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().size(px(4.)).rounded_full().bg(rgba(faint)))
                .child(bar(116., 3.5, 0xffffff1f)),
        )
        .child(
            div()
                .w_full()
                .h(px(20.))
                .rounded(px(5.))
                .bg(rgba(0x253048b8))
                .border_1()
                .border_color(rgba(0xffffff1a))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().size(px(4.)).rounded_full().bg(rgba(0xffffff2e)))
                .child(bar(64., 3.5, 0xffffff1c)),
        )
}
