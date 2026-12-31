//! The menu of a session, next to its button, and the two lists that open beside a line of it.

use super::{
    Remote,
    core::{
        INBOX_ROWS, INBOX_WIDTH, KEYS_WIDTH, MENU_FOOT, MENU_WIDTH, OverlayLayout, SessionPopover,
    },
};
use crate::{desk::Desk, theme::*, ui::*};
use gpui::{prelude::*, *};
use raydesk_client::{
    api::default_inbox_dir,
    viewer::{FileInfo, Transfer},
};
use std::{borrow::Cow, time::Instant};

const SECURE_KEYS: (&str, &[&str]) = ("Ctrl+Alt+Del", &["ControlLeft", "AltLeft", "Delete"]);
/// Shortcuts that the own desktop would take before they reach the other one.
const OTHER_KEYS: [(&str, &str, &[&str]); 3] = [
    ("key-win", "Win / Super", &["MetaLeft"]),
    ("key-alttab", "Alt + Tab", &["AltLeft", "Tab"]),
    ("key-prtsc", "PrintScreen", &["PrintScreen"]),
];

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
                |s, _, cx| s.push_clipboard(false, cx),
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
        }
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
