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

/// A small round status light.
pub(crate) fn dot(size_px: f32, color: u32) -> Div {
    div().size(px(size_px)).rounded_full().bg(rgb(color))
}

/// Text, fill and border of a status pill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tone {
    pub fg: u32,
    pub bg: u32,
    pub border: Rgba,
}

impl Tone {
    pub(crate) fn online() -> Self {
        let pal = palette();
        Self {
            fg: pal.status_online_fg,
            bg: pal.status_online_bg,
            border: rgb(pal.status_online_border),
        }
    }

    pub(crate) fn warn() -> Self {
        let pal = palette();
        Self {
            fg: pal.status_warn_fg,
            bg: pal.status_warn_bg,
            border: rgb(pal.status_warn_border),
        }
    }

    pub(crate) fn offline() -> Self {
        let pal = palette();
        Self {
            fg: pal.status_offline_fg,
            bg: pal.status_offline_bg,
            border: rgb(pal.status_offline_border),
        }
    }

    pub(crate) fn danger() -> Self {
        let pal = palette();
        Self {
            fg: pal.danger_ghost_fg,
            bg: pal.danger_ghost_bg,
            border: rgb(pal.danger_ghost_border),
        }
    }

    pub(crate) fn accent() -> Self {
        let pal = palette();
        Self {
            fg: pal.accent_text,
            bg: pal.bg_surface_3,
            border: rgba(pal.accent_border),
        }
    }

    pub(crate) fn neutral() -> Self {
        let pal = palette();
        Self {
            fg: pal.text_secondary,
            bg: pal.bg_surface_2,
            border: rgba(pal.border_subtle),
        }
    }
}

/// A rounded badge in the colors of its tone. The caller sets the text style and the content.
pub(crate) fn pill(height: f32, padding: f32, tone: Tone) -> Div {
    div()
        .h(px(height))
        .px(px(padding))
        .rounded_full()
        .bg(rgb(tone.bg))
        .border_1()
        .border_color(tone.border)
        .flex()
        .items_center()
        .text_color(rgb(tone.fg))
}

/// The red box that reports why a form or a dialog could not continue.
pub(crate) fn alert(id: &'static str, text: impl Into<SharedString>) -> Stateful<Div> {
    let pal = palette();
    div()
        .id(id)
        .role(Role::Alert)
        .px(px(10.))
        .py(px(7.))
        .rounded(px(8.))
        .bg(rgb(pal.danger_ghost_bg))
        .border_1()
        .border_color(rgb(pal.danger_ghost_border))
        .text_size(px(11.5))
        .text_color(rgb(pal.danger_ghost_fg))
        .child(text.into())
}

/// One line of a popup menu. The caller adds its layout, hover color, content and action.
pub(crate) fn menu_row(
    id: impl Into<ElementId>,
    role: Role,
    label: impl Into<SharedString>,
    height: f32,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(role)
        .aria_label(label.into())
        .w_full()
        .h(px(height))
        .px(px(8.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .cursor_pointer()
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
