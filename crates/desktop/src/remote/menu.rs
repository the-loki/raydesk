//! The menu of a session, next to its button, and the list that opens beside a line of it.

use super::{
    Remote,
    core::{Entry, LIST_ROWS, MENU_FOOT, MENU_WIDTH, OverlayLayout, SessionPopover},
    picture::{Choice, Picture, Setting, Size},
};
use crate::{desk::Desk, theme::*, ui::*};
use gpui::{prelude::*, *};
use raydesk_client::{
    api::default_inbox_dir,
    settings::{Fit, Mouse},
    viewer::{Cause, FileInfo, Transfer},
};
use std::{borrow::Cow, time::Instant};

/// Shortcuts that the own desktop would take before they reach the other one.
const KEYS: [(&str, &str, &[&str]); 4] = [
    (
        "key-cad",
        "Ctrl+Alt+Del",
        &["ControlLeft", "AltLeft", "Delete"],
    ),
    ("key-win", "Win / Super", &["MetaLeft"]),
    ("key-alttab", "Alt+Tab", &["AltLeft", "Tab"]),
    ("key-prtsc", "PrintScreen", &["PrintScreen"]),
];

pub(super) fn resolution((width, height): Size) -> String {
    format!("{width}×{height}")
}

/// How a choice reads in its list.
fn choice_label(choice: Choice, picture: &Picture) -> Cow<'static, str> {
    match choice {
        Choice::Screen(None) => {
            t!(
                "session.screen_unchanged",
                size = resolution(picture.original())
            )
        }
        _ => choice_value(choice, picture),
    }
}

/// How a choice reads at the end of its line of the menu.
fn choice_value(choice: Choice, picture: &Picture) -> Cow<'static, str> {
    match choice {
        Choice::Screen(size) => resolution(size.unwrap_or(picture.original())).into(),
        Choice::Lines(None) => t!("session.sent_whole"),
        Choice::Lines(Some(lines)) => format!("{lines}p").into(),
        Choice::Fps(count) => format!("{count} FPS").into(),
        Choice::Mbps(count) => format!("{count} Mbps").into(),
        Choice::Fit(Fit::Contain) => t!("session.fit_contain"),
        Choice::Fit(Fit::Stretch) => t!("session.fit_stretch"),
        Choice::Fit(Fit::Original) => t!("session.fit_original"),
        Choice::Sound(true) => t!("session.sound_on"),
        Choice::Sound(false) => t!("session.sound_off"),
        Choice::Mouse(Mouse::Auto) => t!("session.mouse_auto"),
        Choice::Mouse(Mouse::Captured) => t!("session.mouse_captured"),
        Choice::Mouse(Mouse::Free) => t!("session.mouse_free"),
    }
}

/// What a list is called, and the icon of its line.
fn heading(popover: SessionPopover) -> (&'static str, &'static str, Cow<'static, str>) {
    match popover {
        SessionPopover::Picture(Setting::Screen) => {
            ("their-screen", "monitor", t!("session.their_screen"))
        }
        SessionPopover::Picture(Setting::Lines) => ("lines", "picture", t!("session.sent_size")),
        SessionPopover::Picture(Setting::Fps) => ("fps", "clock", t!("session.frame_rate")),
        SessionPopover::Picture(Setting::Mbps) => ("mbps", "bars", t!("session.bitrate")),
        SessionPopover::Picture(Setting::Fit) => ("fit", "fit", t!("session.fit")),
        SessionPopover::Picture(Setting::Sound) => ("sound", "sound", t!("session.sound")),
        SessionPopover::Picture(Setting::Mouse) => ("mouse", "mouse", t!("session.mouse")),
        SessionPopover::Files => ("inbox", "folder", t!("session.inbox")),
        SessionPopover::Clipboard => ("clipboard", "clipboard", t!("session.clipboard")),
        SessionPopover::Keys => ("keys", "keyboard", t!("session.keys")),
    }
}

fn hint(content: impl Into<SharedString>) -> Div {
    text(11., palette().ink_faint, content)
        .pb(px(1.))
        .flex_none()
}

fn tick() -> Svg {
    icon("check", 12., palette().ink)
}

fn sheet(id: &'static str, label: Cow<'static, str>, at: Point<f32>, width: f32) -> Stateful<Div> {
    floating(id)
        .role(Role::Menu)
        .aria_label(label)
        .absolute()
        .left(px(at.x))
        .top(px(at.y))
        .w(px(width))
        .p(px(MENU_PADDING))
}

/// A line that does something in the session.
fn line(
    id: impl Into<ElementId>,
    glyph: Option<&'static str>,
    label: impl Into<SharedString>,
    cx: &Context<Desk>,
    action: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
) -> Stateful<Div> {
    menu_row(id, Role::MenuItem, glyph, label, palette().ink).on_click(cx.listener(
        move |s, _, w, cx| {
            action(s, w, cx);
            cx.notify();
        },
    ))
}

/// Something that a line does to the session itself.
fn to_session(
    action: impl Fn(&mut Remote, &mut Window, &mut Context<Desk>) + 'static,
) -> impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static {
    move |s, w, cx| {
        if let Some(r) = &mut s.remote {
            action(r, w, cx);
        }
    }
}

impl Remote {
    pub(super) fn render_menu(
        &self,
        fullscreen: bool,
        layout: OverlayLayout,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let mut menu = sheet("session-menu", t!("session.menu"), layout.menu, MENU_WIDTH);
        for group in self.core.menu() {
            for entry in group {
                menu = menu.child(self.render_entry(entry, fullscreen, cx));
            }
            menu = menu.child(menu_line());
        }
        menu.child(
            col()
                .h(px(MENU_FOOT))
                .px(px(8.))
                .justify_center()
                .child(
                    text(12., palette().ink, self.core.name().to_owned())
                        .line_height(px(16.))
                        .truncate(),
                )
                .child(text(11., palette().ink_faint, self.route()).line_height(px(15.))),
        )
    }

    fn render_entry(&self, entry: Entry, fullscreen: bool, cx: &Context<Desk>) -> Stateful<Div> {
        match entry {
            Entry::Fullscreen => {
                let (glyph, label) = if fullscreen {
                    ("minimize", t!("session.exit_full_screen"))
                } else {
                    ("maximize", t!("session.full_screen"))
                };
                let toggle = to_session(|r, w, _| {
                    r.core.dismiss_all();
                    w.toggle_fullscreen();
                });
                line("full", Some(glyph), label, cx, toggle)
            }
            Entry::Info => {
                let shown = self.core.is_perf_bar_visible();
                let toggle = to_session(|r, _, _| r.core.toggle_perf_bar());
                line("info", Some("activity"), t!("session.info"), cx, toggle)
                    .aria_toggled(if shown { Toggled::True } else { Toggled::False })
                    .child(if shown {
                        tick().into_any_element()
                    } else {
                        hint("Ctrl+Shift+M").into_any_element()
                    })
            }
            Entry::SendFiles => line(
                "upload",
                Some("upload"),
                t!("session.send_files"),
                cx,
                Desk::upload,
            ),
            Entry::Opens(popover) => self.opener(popover, cx),
            Entry::Disconnect => menu_row(
                "close",
                Role::MenuItem,
                Some("disconnect"),
                t!("session.disconnect"),
                palette().danger_ink,
            )
            .child(hint("Ctrl+Alt+Esc"))
            .on_click(cx.listener(|s, _, _, cx| s.disconnect(cx))),
        }
    }

    /// A line that says what holds now and opens its list beside the menu.
    fn opener(&self, popover: SessionPopover, cx: &Context<Desk>) -> Stateful<Div> {
        let open = self.core.active_popover() == Some(popover);
        let (id, glyph, label) = heading(popover);
        let value = match popover {
            SessionPopover::Picture(setting) => {
                let picture = &self.core.picture;
                Some(choice_value(picture.choices(setting).1, picture))
            }
            SessionPopover::Files => {
                let waiting = self.core.inbox().len();
                (waiting > 0).then(|| waiting.to_string().into())
            }
            SessionPopover::Clipboard | SessionPopover::Keys => None,
        };
        let toggle = to_session(move |r, _, cx| {
            if r.core.toggle_popover(popover) {
                r.request(Transfer::List, Instant::now(), cx);
            }
        });
        line(id, Some(glyph), label, cx, toggle)
            .aria_expanded(open)
            .when(open, |el| el.bg(rgba(palette().fill_strong)))
            .child(
                row()
                    .flex_none()
                    .gap(px(5.))
                    .children(value.map(hint))
                    .child(icon("chevron", 9., palette().ink_faint)),
            )
    }

    fn route(&self) -> Cow<'static, str> {
        let route = self.route_name();
        match self.core.stats().rtt_ms {
            Some(delay) => t!(
                "session.latency",
                route = route,
                delay = format!("{delay:.0}")
            ),
            None => route,
        }
    }

    pub(super) fn route_name(&self) -> Cow<'static, str> {
        if self.core.is_relayed() {
            t!("session.route_relay")
        } else {
            t!("session.route_direct")
        }
    }

    pub(super) fn render_popover(
        &self,
        popover: SessionPopover,
        layout: OverlayLayout,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let (_, _, label) = heading(popover);
        let (width, _) = self.core.popover_size(popover);
        let list = sheet("popover", label, layout.popover, width);
        match popover {
            SessionPopover::Picture(setting) => list.child(self.render_choices(setting, cx)),
            SessionPopover::Files => self.render_inbox(list, cx),
            SessionPopover::Clipboard => list
                .child(line(
                    "push",
                    None,
                    t!("session.send_clipboard"),
                    cx,
                    |s, _, cx| {
                        if let Some(r) = &mut s.remote {
                            r.core.dismiss_all();
                            s.push_clipboard(Cause::Menu, cx);
                        }
                    },
                ))
                .child(line(
                    "pull",
                    None,
                    t!("session.fetch_clipboard"),
                    cx,
                    to_session(|r, _, cx| {
                        r.core.dismiss_all();
                        r.request(Transfer::Pull, Instant::now(), cx);
                    }),
                )),
            SessionPopover::Keys => list.children(KEYS.map(|(id, name, codes)| {
                let send = to_session(move |r, _, cx| r.send_combo(codes, name, cx));
                line(id, None, name, cx, send)
            })),
        }
    }

    fn render_choices(&self, setting: Setting, cx: &Context<Desk>) -> Stateful<Div> {
        let picture = &self.core.picture;
        let (choices, chosen) = picture.choices(setting);
        let rows = choices.into_iter().enumerate().map(|(i, choice)| {
            let holds = choice == chosen;
            line(
                ("choice", i),
                None,
                choice_label(choice, picture),
                cx,
                move |s, _, _| s.choose_picture(choice),
            )
            .aria_selected(holds)
            .when(holds, |el| el.child(tick()))
        });
        scrolling("choices").children(rows)
    }

    fn render_inbox(&self, list: Stateful<Div>, cx: &Context<Desk>) -> Stateful<Div> {
        let files = self.core.inbox();
        let list = if files.is_empty() {
            list.child(
                row()
                    .h(px(MENU_ROW))
                    .px(px(8.))
                    .child(hint(t!("session.inbox_empty"))),
            )
        } else {
            let rows = files
                .iter()
                .enumerate()
                .map(|(i, file)| Self::inbox_row(i, file, cx));
            list.child(scrolling("inbox-files").children(rows))
        };
        list.child(menu_line()).child(line(
            "open-local-inbox",
            None,
            t!("session.open_folder"),
            cx,
            |_, _, cx| cx.reveal_path(&default_inbox_dir()),
        ))
    }

    fn inbox_row(i: usize, file: &FileInfo, cx: &Context<Desk>) -> Stateful<Div> {
        let name = file.name.clone();
        let fetch = to_session(move |r, _, cx| {
            r.request(Transfer::Download(name.clone()), Instant::now(), cx);
        });
        line(("download", i), None, file.name.clone(), cx, fetch)
            .aria_label(t!("session.download", name = file.name))
            .child(hint(format_bytes(file.size)))
            .child(icon("download", 12., palette().ink_faint))
    }
}

/// The lines of a list, as many in sight as the layout has counted.
fn scrolling(id: &'static str) -> Stateful<Div> {
    col()
        .id(id)
        .max_h(px(LIST_ROWS as f32 * MENU_ROW))
        .overflow_y_scroll()
}
