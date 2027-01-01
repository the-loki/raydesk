//! The menu of a session, next to its button, and what opens beside a line of it.

use super::{
    Remote,
    core::{
        INBOX_ROWS, INBOX_WIDTH, KEYS_WIDTH, MENU_FOOT, MENU_WIDTH, OverlayLayout, SCREEN_ROWS,
        SETTINGS_LINE, SETTINGS_NOTE, SETTINGS_WIDTH, SessionPopover,
    },
    picture::{Choice, Size},
};
use crate::{desk::Desk, theme::*, ui::*};
use gpui::{prelude::*, *};
use raydesk_client::{
    api::default_inbox_dir,
    settings::Fit,
    viewer::{Cause, FileInfo, Transfer},
};
use std::{borrow::Cow, time::Instant};

const SECURE_KEYS: (&str, &[&str]) = ("Ctrl+Alt+Del", &["ControlLeft", "AltLeft", "Delete"]);
/// Shortcuts that the own desktop would take before they reach the other one.
const OTHER_KEYS: [(&str, &str, &[&str]); 3] = [
    ("key-win", "Win / Super", &["MetaLeft"]),
    ("key-alttab", "Alt + Tab", &["AltLeft", "Tab"]),
    ("key-prtsc", "PrintScreen", &["PrintScreen"]),
];

/// How a choice reads in its line of the picture settings.
fn choice_label(choice: Choice) -> Cow<'static, str> {
    match choice {
        Choice::Lines(None) => t!("session.sent_whole"),
        Choice::Lines(Some(lines)) => format!("{lines}p").into(),
        Choice::Fit(Fit::Contain) => t!("session.fit_contain"),
        Choice::Fit(Fit::Stretch) => t!("session.fit_stretch"),
        Choice::Fit(Fit::Original) => t!("session.fit_original"),
        Choice::Fps(count) | Choice::Mbps(count) => count.to_string().into(),
    }
}

pub(super) fn resolution((width, height): Size) -> String {
    format!("{width}×{height}")
}

fn screen_label(original: Size, chosen: Option<Size>) -> Cow<'static, str> {
    match chosen {
        Some(size) => resolution(size).into(),
        None => t!("session.screen_unchanged", size = resolution(original)),
    }
}

fn setting_line(label: Cow<'static, str>, unit: &'static str, control: impl IntoElement) -> Div {
    row()
        .h(px(SETTINGS_LINE))
        .flex_none()
        .pl(px(8.))
        .pr(px(4.))
        .justify_between()
        .child(
            row()
                .gap(px(5.))
                .child(text(12., palette().ink, label).pb(px(2.)))
                .child(hint(unit)),
        )
        .child(control)
}

fn hint(text_of: impl Into<SharedString>) -> Div {
    text(11., palette().ink_faint, text_of)
        .pb(px(2.))
        .flex_none()
}

fn sheet(id: &'static str, label: Cow<'static, str>, at: Point<f32>, width: f32) -> Stateful<Div> {
    floating(id)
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

impl Remote {
    pub(super) fn render_menu(
        &self,
        fullscreen: bool,
        layout: OverlayLayout,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let pal = palette();
        let (full_glyph, full_label) = if fullscreen {
            ("minimize", t!("session.exit_full_screen"))
        } else {
            ("maximize", t!("session.full_screen"))
        };
        let (secure, codes) = SECURE_KEYS;
        let waiting = self.core.inbox().len();
        let informed = self.core.is_perf_bar_visible();
        sheet("session-menu", t!("session.menu"), layout.menu, MENU_WIDTH)
            .role(Role::Menu)
            .child(line("full", Some(full_glyph), full_label, cx, |s, w, _| {
                if let Some(r) = &mut s.remote {
                    r.core.dismiss_all();
                }
                w.toggle_fullscreen();
            }))
            .child(
                line(
                    "perf-toggle",
                    Some("activity"),
                    t!("session.info"),
                    cx,
                    |s, _, _| {
                        if let Some(r) = &mut s.remote {
                            r.core.toggle_perf_bar();
                        }
                    },
                )
                .aria_toggled(if informed {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .when(informed, |el| el.child(icon("check", 13., pal.ink))),
            )
            .child(self.opener(
                "picture",
                "sliders",
                t!("session.picture"),
                None,
                SessionPopover::Picture,
                cx,
            ))
            .child(menu_line())
            .child(line(
                "upload",
                Some("upload"),
                t!("session.send_files"),
                cx,
                Desk::upload,
            ))
            .child(self.opener(
                "inbox",
                "folder",
                t!("session.inbox"),
                (waiting > 0).then(|| waiting.to_string()),
                SessionPopover::Files,
                cx,
            ))
            .child(line(
                "push",
                Some("clipboard-send"),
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
                Some("clipboard-get"),
                t!("session.fetch_clipboard"),
                cx,
                |s, _, cx| {
                    if let Some(r) = &mut s.remote {
                        r.core.dismiss_all();
                        r.request(Transfer::Pull, Instant::now(), cx);
                    }
                },
            ))
            .child(menu_line())
            .child(line(
                "key-cad",
                Some("secure"),
                t!("session.send_keys", keys = secure),
                cx,
                move |s, _, cx| {
                    if let Some(r) = &mut s.remote {
                        r.send_combo(codes, secure, cx);
                    }
                },
            ))
            .child(self.opener(
                "keys",
                "keyboard",
                t!("session.other_keys"),
                None,
                SessionPopover::Keys,
                cx,
            ))
            .child(menu_line())
            .child(
                menu_row(
                    "close",
                    Role::MenuItem,
                    Some("disconnect"),
                    t!("session.disconnect"),
                    pal.danger_ink,
                )
                .child(hint("Ctrl+Alt+Esc"))
                .on_click(cx.listener(|s, _, w, cx| s.disconnect(w, cx))),
            )
            .child(menu_line())
            .child(
                col()
                    .h(px(MENU_FOOT))
                    .px(px(8.))
                    .justify_center()
                    .child(
                        medium(13., self.core.name().to_owned())
                            .line_height(px(18.))
                            .truncate(),
                    )
                    .child(text(11., pal.ink_faint, self.route()).line_height(px(16.))),
            )
    }

    /// A line that opens a list beside the menu.
    fn opener(
        &self,
        id: &'static str,
        glyph: &'static str,
        label: Cow<'static, str>,
        count: Option<String>,
        target: SessionPopover,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let open = self.core.active_popover() == Some(target);
        line(id, Some(glyph), label, cx, move |s, _, cx| {
            if let Some(r) = &mut s.remote
                && r.core.toggle_popover(target)
            {
                r.request(Transfer::List, Instant::now(), cx);
            }
        })
        .aria_expanded(open)
        .when(open, |el| el.bg(rgba(palette().fill)))
        .children(count.map(hint))
        .child(icon("chevron", 10., palette().ink_faint))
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
        match popover {
            SessionPopover::Keys => sheet(
                "popover-keys",
                t!("session.other_keys"),
                layout.popover,
                KEYS_WIDTH,
            )
            .role(Role::Menu)
            .children(OTHER_KEYS.map(|(id, name, codes)| {
                line(id, None, name, cx, move |s, _, cx| {
                    if let Some(r) = &mut s.remote {
                        r.send_combo(codes, name, cx);
                    }
                })
            })),
            SessionPopover::Files => self.render_inbox(layout.popover, cx),
            SessionPopover::Picture => self.render_picture_settings(layout.popover, cx),
        }
    }

    fn render_picture_settings(&self, at: Point<f32>, cx: &Context<Desk>) -> Stateful<Div> {
        let picture = &self.core.picture;
        let lines = picture.lines().into_iter().map(|(choices, chosen)| {
            let (id, label, unit) = match chosen {
                Choice::Lines(_) => ("lines", t!("session.sent_size"), ""),
                Choice::Fit(_) => ("fit", t!("session.fit"), ""),
                Choice::Fps(_) => ("fps", t!("session.frame_rate"), "FPS"),
                Choice::Mbps(_) => ("mbps", t!("session.bitrate"), "Mbps"),
            };
            let choices = choices.into_iter().map(|c| (choice_label(c).into(), c));
            let choose = |s: &mut Desk, choice, _: &mut Context<Desk>| s.choose_picture(choice);
            setting_line(
                label,
                unit,
                segments(id, choices, chosen, false, cx, choose),
            )
        });
        let note = text(11., palette().ink_faint, t!("session.picture_old"))
            .h(px(SETTINGS_NOTE))
            .px(px(8.))
            .pt(px(3.))
            .line_height(px(16.));
        let sheet = sheet("popover-picture", t!("session.picture"), at, SETTINGS_WIDTH);
        sheet
            .children(picture.screen().map(|(original, chosen)| {
                setting_line(
                    t!("session.their_screen"),
                    "",
                    self.screen_choice(original, chosen, cx),
                )
            }))
            .when(self.core.lists_screens(), |el| {
                el.child(self.render_screens(cx))
            })
            .children(lines)
            .when(picture.report().is_none(), |el| el.child(note))
    }

    /// The resolution of the other screen, which opens the list of the others.
    fn screen_choice(
        &self,
        original: Size,
        chosen: Option<Size>,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let pal = palette();
        let shown = screen_label(original, chosen);
        let down = Transformation::rotate(percentage(0.25));
        row()
            .id("their-screen")
            .role(Role::Button)
            .aria_label(t!("session.their_screen"))
            .aria_expanded(self.core.lists_screens())
            .h(px(26.))
            .pl(px(10.))
            .pr(px(8.))
            .gap(px(8.))
            .rounded(px(6.))
            .bg(rgb(pal.well))
            .cursor_pointer()
            .hover(|s| s.bg(rgba(palette().fill)))
            .child(text(12., pal.ink, shown).pb(px(2.)))
            .child(icon("chevron", 10., pal.ink_faint).with_transformation(down))
            .on_click(cx.listener(|s, _, _, cx| {
                if let Some(r) = &mut s.remote {
                    r.core.toggle_screens();
                    cx.notify();
                }
            }))
    }

    fn render_screens(&self, cx: &Context<Desk>) -> Stateful<Div> {
        let picture = &self.core.picture;
        let (original, chosen) = picture.screen().unwrap_or_default();
        let all = std::iter::once(None).chain(picture.screens().iter().copied().map(Some));
        let rows = all.enumerate().map(|(i, size)| {
            let label = screen_label(original, size);
            line(("screen", i), None, label, cx, move |s, _, _| {
                if let Some(r) = &mut s.remote {
                    r.core.toggle_screens();
                    r.view.ask(r.core.picture.choose_screen(size));
                }
            })
            .when(size == chosen, |el| {
                el.child(icon("check", 13., palette().ink))
            })
        });
        col()
            .id("their-screens")
            .max_h(px(SCREEN_ROWS as f32 * MENU_ROW))
            .flex_none()
            .overflow_y_scroll()
            .children(rows)
    }

    fn render_inbox(&self, at: Point<f32>, cx: &Context<Desk>) -> Stateful<Div> {
        let files = self.core.inbox();
        let list = sheet("popover-files", t!("session.inbox"), at, INBOX_WIDTH);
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
            list.child(
                col()
                    .id("inbox-files")
                    .max_h(px(INBOX_ROWS as f32 * MENU_ROW))
                    .overflow_y_scroll()
                    .children(rows),
            )
        };
        list.child(menu_line()).child(line(
            "open-local-inbox",
            Some("folder"),
            t!("session.open_folder"),
            cx,
            |_, _, cx| cx.reveal_path(&default_inbox_dir()),
        ))
    }

    fn inbox_row(i: usize, file: &FileInfo, cx: &Context<Desk>) -> Stateful<Div> {
        let name = file.name.clone();
        line(("download", i), None, name.clone(), cx, move |s, _, cx| {
            if let Some(r) = &mut s.remote {
                r.request(Transfer::Download(name.clone()), Instant::now(), cx);
            }
        })
        .aria_label(t!("session.download", name = file.name))
        .child(hint(format_bytes(file.size)))
        .child(icon("download", 13., palette().ink_faint))
    }
}
