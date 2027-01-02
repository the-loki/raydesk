use crate::theme::{CORNER, FONT_MONO, palette, ui_font};
use gpui::{prelude::*, *};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// Codes and addresses, whose characters are easy to mistake.
    Code,
    Secret,
}

pub struct Field {
    focus: FocusHandle,
    label: &'static str,
    placeholder: &'static str,
    kind: Kind,
    /// Whether it stands in a box of its own, below its label. Otherwise it is a part of something
    /// that has one, and the placeholder has to say enough.
    boxed: bool,
    pub value: String,
    anchor: usize,
    caret: usize,
    marked: Option<Range<usize>>,
    layout: Option<(Pixels, ShapedLine)>,
}

impl Field {
    pub fn new(
        label: &'static str,
        placeholder: &'static str,
        value: String,
        kind: Kind,
        cx: &mut App,
    ) -> Entity<Self> {
        Self::build(label, placeholder, value, kind, true, cx)
    }

    pub fn bare(
        label: &'static str,
        placeholder: &'static str,
        kind: Kind,
        cx: &mut App,
    ) -> Entity<Self> {
        Self::build(label, placeholder, String::new(), kind, false, cx)
    }

    fn build(
        label: &'static str,
        placeholder: &'static str,
        value: String,
        kind: Kind,
        boxed: bool,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| Self {
            focus: cx.focus_handle(),
            label,
            placeholder,
            kind,
            boxed,
            anchor: value.len(),
            caret: value.len(),
            value,
            marked: None,
            layout: None,
        })
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.set(String::new(), cx);
    }

    pub fn set(&mut self, value: String, cx: &mut Context<Self>) {
        self.marked = None;
        self.caret = value.len();
        self.anchor = value.len();
        self.value = value;
        self.layout = None;
        cx.notify();
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn active(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    fn range(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn byte(&self, units: usize) -> usize {
        let mut n = 0;
        for (i, c) in self.value.char_indices() {
            n += c.len_utf16();
            if n > units {
                return i;
            }
        }
        self.value.len()
    }

    fn units(&self, b: usize) -> usize {
        self.value[..b].encode_utf16().count()
    }

    fn utf16(&self, r: Range<usize>) -> Range<usize> {
        self.units(r.start)..self.units(r.end)
    }

    fn index(&self, i: usize) -> usize {
        if self.kind == Kind::Secret {
            self.value[..i].chars().count() * '●'.len_utf8()
        } else {
            i
        }
    }

    fn cursor_at(&self, x: Pixels) -> usize {
        if self.value.is_empty() {
            return 0;
        }
        let Some((left, line)) = &self.layout else {
            return self.value.len();
        };
        let b = line.closest_index_for_x(x - *left);
        if self.kind == Kind::Secret {
            self.value
                .char_indices()
                .nth(b / '●'.len_utf8())
                .map(|(i, _)| i)
                .unwrap_or(self.value.len())
        } else {
            self.value.floor_char_boundary(b.min(self.value.len()))
        }
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        let cmd = m.control || m.platform;
        let left = self.value[..self.caret]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        let right = self.value[self.caret..]
            .chars()
            .next()
            .map_or(self.caret, |c| self.caret + c.len_utf8());
        match (cmd, key) {
            (true, "a") => {
                self.anchor = 0;
                self.caret = self.value.len();
            }
            (true, "v") => {
                if let Some(item) = cx.read_from_clipboard() {
                    self.paste(item, w, cx)
                }
            }
            (true, "c" | "x") if self.kind != Kind::Secret && self.anchor != self.caret => {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    self.value[self.range()].to_owned(),
                ));
                if key == "x" {
                    self.replace_text_in_range(None, "", w, cx)
                }
            }
            (false, "backspace" | "delete") => {
                if self.caret == self.anchor {
                    self.anchor = if key == "backspace" { left } else { right }
                }
                self.replace_text_in_range(None, "", w, cx);
            }
            (false, "home" | "end" | "left" | "right") => {
                self.caret = match key {
                    "home" => 0,
                    "end" => self.value.len(),
                    "left" => left,
                    _ => right,
                };
                if !m.shift {
                    self.anchor = self.caret
                }
            }
            _ => return,
        }
        w.prevent_default();
        w.notify_text_selection_changed(&self.focus);
        cx.stop_propagation();
        cx.notify();
    }

    fn change(&mut self, range: Option<Range<usize>>, text: &str) -> Range<usize> {
        let r = range
            .map(|r| self.byte(r.start)..self.byte(r.end))
            .or_else(|| self.marked.take())
            .unwrap_or_else(|| self.range());
        let text: String = text
            .chars()
            .filter(|c| !c.is_control())
            .take(2048)
            .collect();
        let start = r.start;
        if r.end < r.start || self.value.len() + text.len() - r.len() > 8192 {
            return start..start;
        }
        self.value.replace_range(r, &text);
        self.caret = start + text.len();
        self.anchor = self.caret;
        self.marked = None;
        start..self.caret
    }
}

impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let bytes = self.byte(r.start)..self.byte(r.end);
        *actual = Some(self.utf16(bytes.clone()));
        if self.kind == Kind::Secret {
            return Some("●".repeat(actual.as_ref()?.len()));
        }
        self.value.get(bytes).map(String::from)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.utf16(self.range()),
            reversed: self.caret < self.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone().map(|r| self.utf16(r))
    }

    fn unmark_text(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        w.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change(r, text);
        w.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let new = self.change(r, text);
        if !new.is_empty() {
            if let Some(s) = selection {
                let at = self.units(new.start);
                self.caret = self.byte(at + s.end.min(text.len())).min(new.end);
                self.anchor = self.byte(at + s.start.min(text.len())).min(new.end);
            }
            self.marked = Some(new);
        }
        w.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        mut bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (left, line) = self.layout.as_ref()?;
        bounds.origin.x = *left + line.x_for_index(self.index(self.byte(r.start)));
        bounds.size.width = px(1.);
        Some(bounds)
    }

    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.units(self.cursor_at(p.x)))
    }
}

impl Render for Field {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = palette();
        let entity = cx.entity();
        let active = self.active(window);
        let is_empty = self.value.is_empty();
        let mono = self.kind == Kind::Code && !is_empty;
        let content: SharedString = if is_empty {
            t!(self.placeholder).into()
        } else if self.kind == Kind::Secret {
            "●".repeat(self.value.chars().count()).into()
        } else {
            self.value.clone().into()
        };
        let selection = self.range();
        let (a, b) = if is_empty {
            (0, 0)
        } else {
            (self.index(selection.start), self.index(selection.end))
        };
        // The dots of a font are as wide as its characters, which is too much for a password.
        let text_size = if self.kind == Kind::Secret && !is_empty {
            px(8.)
        } else if self.boxed {
            px(12.)
        } else {
            px(13.)
        };
        let color = if is_empty { pal.ink_faint } else { pal.ink };
        let line_box = canvas(
            |_, _, _| (),
            move |bounds, _, w, cx| {
                let focus = entity.read(cx).focus.clone();
                w.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                // What floats over the page is painted without the font of the page.
                let mut font = ui_font();
                if mono {
                    font.family = FONT_MONO.into();
                }
                let run = TextRun {
                    len: content.len(),
                    font,
                    color: rgb(color).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = w.text_system().shape_line(content, text_size, &[run], None);
                let left = if is_empty {
                    bounds.left()
                } else {
                    bounds.left() - (line.x_for_index(b) + px(3.) - bounds.size.width).max(px(0.))
                };
                let start = left + line.x_for_index(a);
                let width = line.x_for_index(b) - line.x_for_index(a);
                let bar = |width| {
                    Bounds::new(point(start, bounds.top()), size(width, bounds.size.height))
                };
                if active && a != b {
                    w.paint_quad(fill(bar(width), rgba(palette().selection)));
                }
                // Leaves the caret in front of a placeholder free.
                let text_left = if is_empty { left + px(3.) } else { left };
                let _ = line.paint(
                    point(text_left, bounds.top()),
                    bounds.size.height,
                    TextAlign::Left,
                    None,
                    w,
                    cx,
                );
                if active && a == b {
                    w.paint_quad(fill(bar(px(1.)), rgb(palette().ink)));
                }
                entity.update(cx, |s, _| s.layout = Some((left, line)));
            },
        )
        .w_full()
        .h(px(20.));

        let input = div()
            .id(self.label)
            .role(Role::TextInput)
            .aria_label(t!(self.label))
            .track_focus(&self.focus)
            .flex()
            .items_center()
            .w_full()
            .pb(px(2.))
            .h(px(32.))
            .when(self.boxed, |el| {
                el.px(px(10.))
                    .rounded(px(CORNER))
                    .bg(rgb(pal.well))
                    .border_1()
                    .border_color(rgba(if active { pal.line_focus } else { pal.line }))
                    .when(!active, |el| {
                        el.hover(|s| s.border_color(rgba(palette().line_strong)))
                    })
            })
            .cursor_text()
            .overflow_hidden()
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, w, cx| {
                    s.focus.focus(w, cx);
                    s.caret = s.cursor_at(e.position.x);
                    s.anchor = s.caret;
                    if e.click_count > 1 {
                        s.anchor = 0;
                        s.caret = s.value.len()
                    }
                    cx.notify()
                }),
            )
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, w, cx| {
                if e.pressed_button == Some(MouseButton::Left) && s.active(w) {
                    s.caret = s.cursor_at(e.position.x);
                    cx.notify()
                }
            }))
            .child(line_box);

        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .w_full()
            .when(self.boxed, |el| {
                el.child(
                    div()
                        .text_size(px(11.))
                        .line_height(px(15.))
                        .text_color(rgb(pal.ink_soft))
                        .child(t!(self.label)),
                )
            })
            .child(input)
    }
}
