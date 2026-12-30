//! Building blocks shared by every page and window.

use crate::{desk::Desk, theme::*};
use gpui::{prelude::*, *};

#[derive(Clone, Copy)]
pub(crate) enum BtnKind {
    Primary,
    Secondary,
    Danger,
    DangerSubtle,
}

pub(crate) fn row() -> Div {
    div().flex().items_center().gap(px(6.))
}

pub(crate) fn col() -> Div {
    div().flex().flex_col()
}

pub(crate) fn heading(text: impl Into<SharedString>, pal: &Palette) -> Div {
    div()
        .text_size(px(15.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(pal.text_primary))
        .child(text.into())
}

pub(crate) fn brand_emblem(size_px: f32, radius_px: f32) -> Div {
    div()
        .size(px(size_px))
        .rounded(px(radius_px))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .child(
            img("logo.png")
                .size(px(size_px))
                .rounded(px(radius_px))
                .object_fit(ObjectFit::Contain),
        )
}

pub(crate) fn studio_button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    svg_icon: Option<&'static str>,
    kind: BtnKind,
    cx: &Context<Desk>,
    action: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
) -> Stateful<Div> {
    let pal = palette();
    let text_shared: SharedString = text.into();
    let base = div()
        .id(id)
        .role(Role::Button)
        .aria_label(text_shared.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .px(px(11.))
        .h(px(28.))
        .rounded(px(8.))
        .text_size(px(12.))
        .cursor_pointer();

    let styled = match kind {
        BtnKind::Primary => {
            let hover_grad = brand_hover_gradient();
            base.bg(brand_gradient())
                .border_1()
                .border_color(rgba(0xffffff24))
                .shadow(accent_shadow())
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(pal.text_on_accent))
                .hover(move |s| s.bg(hover_grad))
                .when_some(svg_icon, |el, ic| {
                    el.child(icon(ic, 12.5, pal.text_on_accent))
                })
        }
        BtnKind::Secondary => {
            let hover_bg = pal.bg_surface_2_hover;
            base.bg(rgb(pal.bg_surface_2))
                .border_1()
                .border_color(rgba(pal.border_strong))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(pal.text_primary))
                .hover(move |s| s.bg(rgb(hover_bg)))
                .when_some(svg_icon, |el, ic| {
                    el.child(icon(ic, 12.5, pal.text_secondary))
                })
        }
        BtnKind::Danger => {
            let hover_grad = danger_hover_gradient();
            base.bg(danger_gradient())
                .border_1()
                .border_color(rgba(0xffffff29))
                .shadow(danger_shadow())
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(pal.text_on_accent))
                .hover(move |s| s.bg(hover_grad))
                .when_some(svg_icon, |el, ic| {
                    el.child(icon(ic, 12.5, pal.text_on_accent))
                })
        }
        BtnKind::DangerSubtle => {
            let hover_bg = pal.danger_ghost_bg;
            let hover_fg = pal.danger_ghost_fg;
            let hover_border = pal.danger_ghost_border;
            base.bg(rgb(pal.bg_surface_1))
                .border_1()
                .border_color(rgba(pal.border_strong))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(pal.text_secondary))
                .hover(move |s| {
                    s.bg(rgb(hover_bg))
                        .border_color(rgb(hover_border))
                        .text_color(rgb(hover_fg))
                })
                .when_some(svg_icon, |el, ic| {
                    el.child(icon(ic, 12.5, pal.text_secondary))
                })
        }
    };

    styled
        .child(text_shared)
        .on_click(cx.listener(move |s, _, w, cx| {
            action(s, w, cx);
            cx.notify()
        }))
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MIB {
        format!("{:.1} KiB", b / KIB)
    } else if b < GIB {
        format!("{:.1} MiB", b / MIB)
    } else {
        format!("{:.2} GiB", b / GIB)
    }
}

#[cfg(test)]
mod tests {
    use super::format_bytes;

    #[test]
    fn byte_counts_read_in_binary_units() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KiB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MiB");
        assert_eq!(format_bytes(3 * 1024 * 1024 * 1024), "3.00 GiB");
    }
}
