//! Building blocks shared by every page and window.

use crate::{desk::Desk, theme::*};
use gpui::{prelude::*, *};
use std::time::Duration;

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

/// Titles and names. Nothing is bolder than this.
pub(crate) fn medium(size_px: f32, content: impl Into<SharedString>) -> Div {
    text(size_px, palette().ink, content).font_weight(FontWeight::MEDIUM)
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

/// Lets a menu or a dialog fade in when it opens.
pub(crate) fn appear<E: IntoElement + Styled + 'static>(
    id: &'static str,
    element: E,
) -> AnimationElement<E> {
    let motion = Animation::new(APPEAR).with_easing(ease_out_quint());
    element.with_animation(id, motion, |el, shown| el.opacity(shown))
}

pub(crate) fn page_title(title: impl Into<SharedString>) -> Div {
    text(18., palette().ink, title)
        .line_height(px(30.))
        .min_w_0()
        .truncate()
}

/// A page of the main window. `notice` says what went wrong, if anything did.
pub(crate) fn page(
    id: &'static str,
    heading: impl IntoElement,
    notice: &str,
    content: impl IntoElement,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scroll()
        .bg(rgb(palette().page))
        .child(
            col()
                .w_full()
                .max_w(px(PAGE_MAX_WIDTH + 2. * PAGE_MARGIN))
                .mx_auto()
                .px(px(PAGE_MARGIN))
                .pt(px(14.))
                .pb(px(20.))
                .child(heading)
                .when(!notice.is_empty(), |el| {
                    el.child(alert("notice", notice.to_owned()).mt(px(4.)))
                })
                .child(div().h(px(8.)))
                .child(content),
        )
}

pub(crate) fn section_title(title: impl Into<SharedString>) -> Div {
    medium(13., title).line_height(px(18.))
}

/// The surface of what belongs together on a page.
pub(crate) fn panel() -> Div {
    col().rounded(px(8.)).bg(rgb(palette().card))
}

/// Lines below each other in a panel, with a hairline between them.
pub(crate) fn rows(lines: impl IntoIterator<Item = Div>) -> Div {
    let line = rgba(palette().line);
    panel().px(px(14.)).children(
        lines
            .into_iter()
            .enumerate()
            .map(|(i, row)| row.when(i > 0, |el| el.border_t_1().border_color(line))),
    )
}

/// Says why something could not go on.
pub(crate) fn alert(id: &'static str, message: impl Into<SharedString>) -> Stateful<Div> {
    text(13., palette().danger_ink, message)
        .line_height(px(20.))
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
        .rounded(px(6.))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer();
    let solid = |el: Stateful<Div>, ink, fill, hover, pressed| {
        el.bg(rgb(fill))
            .text_color(rgb(ink))
            .hover(move |s| s.bg(rgb(hover)))
            .active(move |s| s.bg(rgb(pressed)))
    };
    match look {
        Look::Next => solid(
            base,
            pal.on_action,
            pal.action,
            pal.action_hover,
            pal.action_pressed,
        ),
        Look::Danger => solid(
            base,
            pal.on_danger,
            pal.danger,
            pal.danger_hover,
            pal.danger_pressed,
        ),
        Look::Plain => base
            .bg(rgba(pal.fill))
            .text_color(rgb(pal.ink))
            .hover(|s| s.bg(rgba(palette().fill_strong)))
            .active(|s| s.bg(rgba(palette().fill_pressed))),
    }
}

/// A button at the end of a line of text.
pub(crate) fn small(button: Stateful<Div>) -> Stateful<Div> {
    button.h(px(26.)).px(px(10.)).text_size(px(12.))
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let pal = palette();
        // The window places a tip right under the pointer.
        div().pt(px(6.)).child(
            div()
                .px(px(8.))
                .h(px(26.))
                .flex()
                .items_center()
                .rounded(px(4.))
                .bg(rgb(pal.floating))
                .border_1()
                .border_color(rgba(pal.line))
                .shadow(floating_shadow())
                .font_family(FONT_UI)
                .text_size(px(12.))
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
        .size(px(22.))
        .flex_none()
        .rounded(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(rgba(palette().fill)))
        .active(|s| s.bg(rgba(palette().fill_pressed)))
        .tooltip_show_delay(TIP_DELAY)
        .tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into())
        .child(icon(glyph, 13., pal.ink_faint))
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
        .rounded_full()
        .p(px(3.))
        .bg(if on {
            rgb(pal.online)
        } else {
            rgba(pal.line_strong)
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
                .size(px(12.))
                .rounded_full()
                .bg(rgb(0xffffff))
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
            .pb(px(LOW_GLYPHS))
            .rounded(px(4.))
            .text_size(px(12.))
            .text_color(rgb(if holds { pal.ink } else { pal.ink_faint }))
            .when(holds, |el| el.bg(rgba(pal.fill_strong)))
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
        .gap(px(2.))
        .rounded(px(6.))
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
        .rounded(px(8.))
        .bg(rgb(pal.floating))
        .border_1()
        .border_color(rgba(pal.line_strong))
        .shadow(floating_shadow())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

pub(crate) const MENU_ROW: f32 = 28.;
/// Between the edge of a menu and its lines.
pub(crate) const MENU_PADDING: f32 = 4.;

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
        .gap(px(10.))
        .rounded(px(5.))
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
            icon(glyph, 15., color)
        }))
        .child(
            text(13., color, label)
                .pb(px(LOW_GLYPHS))
                .flex_1()
                .min_w_0()
                .truncate(),
        )
}

pub(crate) fn menu_line() -> Div {
    div()
        .mx(px(8.))
        .my(px(4.))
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
