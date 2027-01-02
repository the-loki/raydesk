//! Building blocks shared by every page and window.

use crate::{desk::Desk, theme::*};
use gpui::{prelude::*, *};
use image::{ImageFormat, RgbaImage, imageops};
use std::{sync::OnceLock, time::Duration};

/// Desktops find the name and the icon of a window in the desktop file of this name.
pub(crate) const APP_ID: &str = "raydesk";
const APPEAR: Duration = Duration::from_millis(120);
/// The characters of the font sit this much too low in their line to look centered.
const LOW_GLYPHS: f32 = 2.;
const TIP_DELAY: Duration = Duration::from_millis(500);

pub(crate) fn row() -> Div {
    div().flex().items_center()
}

pub(crate) fn col() -> Div {
    div().flex().flex_col()
}

pub(crate) fn text(size_px: f32, color: u32, content: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(size_px))
        .text_color(rgb(color))
        .child(content.into())
}

/// A small round status light.
pub(crate) fn dot(size_px: f32, color: u32) -> Div {
    div()
        .size(px(size_px))
        .flex_none()
        .rounded_full()
        .bg(rgb(color))
}

pub(crate) fn logo(size_px: f32) -> Img {
    img("logo.png")
        .size(px(size_px))
        .flex_none()
        .object_fit(ObjectFit::Contain)
}

pub(crate) fn logo_pixels(size: u32) -> RgbaImage {
    static LOGO: OnceLock<RgbaImage> = OnceLock::new();
    let logo = LOGO.get_or_init(|| {
        let png = include_bytes!("../../../web/logo.png");
        image::load_from_memory_with_format(png, ImageFormat::Png)
            .expect("embedded logo.png must be a valid PNG")
            .to_rgba8()
    });
    imageops::resize(logo, size, size, imageops::FilterType::Lanczos3)
}

/// Lets a menu or a dialog fade in when it opens.
pub(crate) fn appear<E: IntoElement + Styled + 'static>(
    id: &'static str,
    element: E,
) -> AnimationElement<E> {
    let motion = Animation::new(APPEAR).with_easing(ease_out_quint());
    element.with_animation(id, motion, |el, shown| el.opacity(shown))
}

/// A page of the settings. It scrolls when there is too little room.
pub(crate) fn page(
    id: &'static str,
    title: impl Into<SharedString>,
    content: impl IntoElement,
) -> Stateful<Div> {
    let title = text(14., palette().ink, title)
        .font_weight(FontWeight::MEDIUM)
        .line_height(px(20.))
        .mb(px(6.));
    div()
        .id(id)
        .size_full()
        .overflow_y_scroll()
        .child(col().p(px(PAGE_MARGIN)).child(title).child(content))
}

/// One of several pages or organizations.
pub(crate) fn choice(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    chosen: bool,
) -> Stateful<Div> {
    let pal = palette();
    let label = label.into();
    row()
        .id(id)
        .role(Role::Tab)
        .aria_label(label.clone())
        .aria_selected(chosen)
        .h(px(28.))
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(CORNER))
        .text_size(px(12.))
        .text_color(rgb(if chosen { pal.ink } else { pal.ink_soft }))
        .cursor_pointer()
        .when(chosen, |el| el.bg(rgba(pal.fill_strong)))
        .hover(|s| s.bg(rgba(palette().fill)).text_color(rgb(palette().ink)))
        .active(|s| s.bg(rgba(palette().fill_pressed)))
}

/// Lines below each other, with a hairline between them.
pub(crate) fn rows(lines: impl IntoIterator<Item = Div>) -> Div {
    let line = rgba(palette().line);
    col().children(
        lines
            .into_iter()
            .enumerate()
            .map(|(i, row)| row.when(i > 0, |el| el.border_t_1().border_color(line))),
    )
}

/// Says why something could not go on.
pub(crate) fn alert(id: &'static str, message: impl Into<SharedString>) -> Stateful<Div> {
    text(12., palette().danger_ink, message)
        .line_height(px(17.))
        .id(id)
        .role(Role::Alert)
}

/// The number of a computer in groups that are easy to read out.
pub(crate) fn spaced_number(number: i64) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(' ');
        }
        text.push(digit);
    }
    text
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    /// What most people want to do next. At most one is on a page.
    Next,
    Plain,
    Danger,
}

/// A button as wide as its text, or as wide as the caller makes it.
pub(crate) fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    look: Look,
    cx: &Context<Desk>,
    action: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    button_face(id, label.clone(), look)
        .child(div().min_w_0().truncate().child(label))
        .on_click(cx.listener(move |s, _, w, cx| {
            action(s, w, cx);
            cx.notify()
        }))
}

/// A button without its text and its action.
pub(crate) fn button_face(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    look: Look,
) -> Stateful<Div> {
    let pal = palette();
    let base = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .h(px(28.))
        .px(px(12.))
        .pb(px(LOW_GLYPHS))
        .rounded(px(CORNER))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer();
    let solid = |el: Stateful<Div>, ink, [fill, hover, pressed]: [u32; 3]| {
        el.bg(rgb(fill))
            .text_color(rgb(ink))
            .hover(move |s| s.bg(rgb(hover)))
            .active(move |s| s.bg(rgb(pressed)))
    };
    match look {
        Look::Next => solid(
            base,
            pal.on_action,
            [pal.action, pal.action_hover, pal.action_pressed],
        ),
        Look::Danger => solid(
            base,
            pal.on_danger,
            [pal.danger, pal.danger_hover, pal.danger_pressed],
        ),
        Look::Plain => solid(
            base,
            pal.ink,
            [pal.button, pal.button_hover, pal.button_pressed],
        )
        .shadow(raised()),
    }
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let pal = palette();
        // The window places a tip right under the pointer.
        div().pt(px(6.)).child(
            div()
                .px(px(8.))
                .h(px(24.))
                .flex()
                .items_center()
                .rounded(px(CORNER))
                .bg(rgb(pal.floating))
                .border_1()
                .border_color(rgba(pal.line))
                .shadow(floating_shadow())
                .font(ui_font())
                .text_size(px(11.))
                .text_color(rgb(pal.ink_soft))
                .child(self.0.clone()),
        )
    }
}

pub(crate) fn icon_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    glyph: &'static str,
    cx: &Context<Desk>,
    action: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
) -> Stateful<Div> {
    let pal = palette();
    let label = label.into();
    let tip = label.clone();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .size(px(20.))
        .flex_none()
        .rounded(px(CORNER))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(rgba(palette().fill)))
        .active(|s| s.bg(rgba(palette().fill_pressed)))
        .tooltip_show_delay(TIP_DELAY)
        .tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into())
        .child(icon(glyph, 12., pal.ink_faint))
        .on_click(cx.listener(move |s, _, w, cx| {
            action(s, w, cx);
            cx.notify()
        }))
}

/// Text that does something, for what few people need.
pub(crate) fn text_link(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &Context<Desk>,
    action: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
) -> Stateful<Div> {
    let pal = palette();
    let label = label.into();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .flex_none()
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(rgb(pal.ink_soft))
        .cursor_pointer()
        .hover(|s| s.text_color(rgb(palette().ink)))
        .child(label)
        .on_click(cx.listener(move |s, _, w, cx| {
            action(s, w, cx);
            cx.notify()
        }))
}

pub(crate) fn switch(
    id: &'static str,
    label: impl Into<SharedString>,
    on: bool,
    locked: bool,
    cx: &Context<Desk>,
    toggle: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
) -> Stateful<Div> {
    const TRAVEL: f32 = 12.;
    let pal = palette();
    let glide = SpringAnimation::new(SpringConfig::new(900., 60., 1.));
    div()
        .id(id)
        .role(Role::Switch)
        .aria_label(label)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .w(px(30.))
        .h(px(18.))
        .flex_none()
        .rounded(px(CORNER))
        .p(px(2.))
        .bg(if on {
            rgb(pal.action)
        } else {
            rgba(pal.fill_strong)
        })
        .when(locked, |el| el.opacity(0.5))
        .when(!locked, |el| {
            el.cursor_pointer()
                .hover(|s| s.opacity(0.88))
                .on_click(cx.listener(move |s, _, w, cx| {
                    toggle(s, w, cx);
                    cx.notify();
                }))
        })
        .child(
            div()
                .size(px(14.))
                .rounded(px(CORNER))
                .bg(rgb(if on { pal.on_action } else { 0xffffff }))
                .with_spring("knob", glide.to(if on { TRAVEL } else { 0. }), |el, at| {
                    el.ml(px(at))
                }),
        )
}

/// A few choices next to each other, one of which holds.
pub(crate) fn segments<T: Copy + PartialEq + 'static>(
    id: &'static str,
    choices: impl IntoIterator<Item = (SharedString, T)>,
    chosen: T,
    locked: bool,
    cx: &Context<Desk>,
    choose: impl Fn(&mut Desk, T, &mut Context<Desk>) + Clone + 'static,
) -> Div {
    let pal = palette();
    let parts = choices.into_iter().enumerate().map(|(i, (label, value))| {
        let holds = value == chosen;
        let choose = choose.clone();
        row()
            .id((id, i))
            .role(Role::RadioButton)
            .aria_label(label.clone())
            .aria_selected(holds)
            .h(px(22.))
            .px(px(10.))
            .pb(px(1.))
            .rounded(px(CORNER))
            .text_size(px(11.))
            .text_color(rgb(if holds { pal.ink } else { pal.ink_faint }))
            .when(holds, |el| el.bg(rgb(pal.button)).shadow(raised()))
            .when(!holds && !locked, |el| {
                el.cursor_pointer()
                    .hover(|s| s.text_color(rgb(palette().ink)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        choose(s, value, cx);
                        cx.notify();
                    }))
            })
            .child(label)
    });
    row()
        .flex_none()
        .p(px(2.))
        .gap(px(1.))
        .rounded(px(CORNER))
        .bg(rgb(pal.well))
        .when(locked, |el| el.opacity(0.5))
        .children(parts)
}

/// The surface of everything that floats over a page or a picture.
pub(crate) fn floating(id: &'static str) -> Stateful<Div> {
    let pal = palette();
    col()
        .id(id)
        .occlude()
        .rounded(px(CORNER))
        .bg(rgb(pal.floating))
        .border_1()
        .border_color(rgba(pal.line_strong))
        .shadow(floating_shadow())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

pub(crate) const MENU_ROW: f32 = 26.;
/// Between the edge of a menu and its lines.
pub(crate) const MENU_PADDING: f32 = 4.;
/// A hairline between two groups, with the room around it.
pub(crate) const MENU_LINE: f32 = 7.;

/// One line of a menu. The caller adds what belongs at its end and its action.
pub(crate) fn menu_row(
    id: impl Into<ElementId>,
    role: Role,
    glyph: Option<&'static str>,
    label: impl Into<SharedString>,
    color: u32,
) -> Stateful<Div> {
    let label = label.into();
    row()
        .id(id)
        .role(role)
        .aria_label(label.clone())
        .w_full()
        .h(px(MENU_ROW))
        .flex_none()
        .px(px(8.))
        .gap(px(9.))
        .rounded(px(CORNER))
        .cursor_pointer()
        .hover(|s| s.bg(rgba(palette().fill)))
        .active(|s| s.bg(rgba(palette().fill_pressed)))
        .children(glyph.map(|glyph| {
            let pal = palette();
            let color = if color == pal.ink {
                pal.ink_soft
            } else {
                color
            };
            icon(glyph, 14., color)
        }))
        .child(
            text(12., color, label)
                .pb(px(1.))
                .flex_1()
                .min_w_0()
                .truncate(),
        )
}

pub(crate) fn menu_line() -> Div {
    div()
        .mx(px(8.))
        .my(px((MENU_LINE - 1.) / 2.))
        .h(px(1.))
        .flex_none()
        .bg(rgba(palette().line))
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
    use super::{format_bytes, spaced_number};

    #[test]
    fn byte_counts_read_in_binary_units() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KiB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MiB");
        assert_eq!(format_bytes(3 * 1024 * 1024 * 1024), "3.00 GiB");
    }

    #[test]
    fn a_number_is_read_out_in_groups_of_three() {
        assert_eq!(spaced_number(384_272_776), "384 272 776");
        assert_eq!(spaced_number(7), "7");
    }
}
