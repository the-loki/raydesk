use crate::theme::{FONT_MONO, ThemeState, palette};
use gpui::{prelude::*, *};
use std::ops::Range;

pub struct Field {
    focus: FocusHandle,
    label: &'static str,
    placeholder: &'static str,
    secret: bool,
    monospace: bool,
    compact: bool,
    pub value: String,
    anchor: usize,
    caret: usize,
    marked: Option<Range<usize>>,
    layout: Option<(Pixels, ShapedLine)>,
}

impl Field {
    pub fn new_styled(
        label: &'static str,
        placeholder: &'static str,
        value: String,
        secret: bool,
        monospace: bool,
        compact: bool,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| {
            cx.observe_global::<ThemeState>(|_, cx| cx.notify())
                .detach();
            Self {
                focus: cx.focus_handle(),
                label,
                placeholder,
                secret,
                monospace,
                compact,
                anchor: value.len(),
                caret: value.len(),
                value,
                marked: None,
                layout: None,
            }
        })
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.value.clear();
        self.marked = None;
        self.caret = 0;
        self.anchor = 0;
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
        if self.secret {
            self.value[..i].chars().count() * '•'.len_utf8()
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
        if self.secret {
            self.value
                .char_indices()
                .nth(b / '•'.len_utf8())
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
            (true, "c" | "x") if !self.secret && self.anchor != self.caret => {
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
        if self.secret {
            return Some("•".repeat(actual.as_ref()?.len()));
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
        let pal = palette(cx);
        let entity = cx.entity();
        let active = self.active(window);
        let is_empty = self.value.is_empty();
        let placeholder = self.placeholder;
        let mono = self.monospace;
        let font_size = if self.compact { px(11.5) } else { px(12.5) };
        let content: SharedString = if is_empty {
            placeholder.into()
        } else if self.secret {
            "•".repeat(self.value.chars().count()).into()
        } else {
            self.value.clone().into()
        };
        let selection = self.range();
        let (a, b) = if is_empty {
            (0, 0)
        } else {
            (self.index(selection.start), self.index(selection.end))
        };
        let text_muted = pal.text_muted;
        let text_primary = pal.text_primary;
        let caret_color = (pal.ring_focus << 8) | 0xff;
        let field = canvas(
            |_, _, _| (),
            move |bounds, _, w, cx| {
                let focus = entity.read(cx).focus.clone();
                w.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                let style = w.text_style();
                let mut font = style.font();
                if mono {
                    font.family = FONT_MONO.into();
                }
                let color = if is_empty {
                    rgb(text_muted).into()
                } else {
                    rgb(text_primary).into()
                };
                let run = TextRun {
                    len: content.len(),
                    font,
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = w.text_system().shape_line(content, font_size, &[run], None);
                let left = if is_empty {
                    bounds.left()
                } else {
                    bounds.left() - (line.x_for_index(b) + px(3.) - bounds.size.width).max(px(0.))
                };
                if active {
                    let x = left + line.x_for_index(a);
                    let width = (line.x_for_index(b) - line.x_for_index(a)).max(px(1.5));
                    w.paint_quad(fill(
                        Bounds::new(point(x, bounds.top()), size(width, bounds.size.height)),
                        if a == b {
                            rgba(caret_color)
                        } else {
                            rgba(0x2563eb4d)
                        },
                    ));
                }
                let _ = line.paint(
                    point(left, bounds.top()),
                    bounds.size.height,
                    TextAlign::Left,
                    None,
                    w,
                    cx,
                );
                entity.update(cx, |s, _| s.layout = Some((left, line)));
            },
        )
        .w_full()
        .h(if self.compact { px(16.) } else { px(18.) });

        let box_el = div()
            .id(self.label)
            .role(Role::TextInput)
            .aria_label(self.label)
            .track_focus(&self.focus)
            .flex()
            .items_center()
            .w_full()
            .px(if self.compact { px(8.) } else { px(9.) })
            .h(if self.compact { px(24.) } else { px(30.) })
            .border_1()
            .border_color(rgb(if active {
                pal.ring_focus
            } else {
                pal.border_strong
            }))
            .rounded(px(if self.compact { 5. } else { 6. }))
            .bg(rgb(if active {
                pal.bg_surface_1
            } else {
                pal.bg_surface_2
            }))
            .when(active, |el| {
                el.shadow(vec![BoxShadow {
                    color: rgba(pal.ring_focus_alpha).into(),
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(2.),
                    inset: false,
                }])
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
            .child(field);

        if self.compact {
            div().w_full().child(box_el)
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .w_full()
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(pal.text_secondary))
                        .child(self.label),
                )
                .child(box_el)
        }
    }
}
