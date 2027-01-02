//! What the first page says about this computer: whether it is shared, and what someone else needs
//! to reach it.

use super::{Copied, Sharing};
use crate::{desk::Desk, invitation::spaced_password, theme::*, ui::*};
use gpui::{prelude::*, *};
use std::borrow::Cow;

/// Digits under their label, with what can be done with them.
fn digits(label: Cow<'static, str>, digits: String, tool: Stateful<Div>) -> Div {
    col()
        .mt(px(12.))
        .child(text(11., palette().ink_faint, label).line_height(px(15.)))
        .child(
            row()
                .h(px(28.))
                .gap(px(4.))
                .child(
                    text(20., palette().ink, digits)
                        .font_weight(FontWeight::MEDIUM)
                        .line_height(px(28.))
                        .whitespace_nowrap(),
                )
                .child(tool),
        )
}

fn note(color: u32, content: impl Into<SharedString>) -> Div {
    text(11., color, content).line_height(px(16.)).mt(px(8.))
}

/// A button as wide as the side.
fn wide(button: Stateful<Div>) -> Stateful<Div> {
    button.h(px(30.)).w_full().mt(px(12.))
}

impl Sharing {
    fn has_copied(&self, what: Copied) -> bool {
        self.copied.as_ref().is_some_and(|(last, _)| *last == what)
    }

    pub(crate) fn panel(&self, cx: &Context<Desk>) -> Div {
        let pal = palette();
        let view = self.core.view();
        let panel = col().mt(px(20.));
        if let Some(user) = &view.controller {
            return panel
                .child(
                    row()
                        .min_h(px(18.))
                        .gap(px(8.))
                        .child(dot(6., pal.danger))
                        .child(
                            text(12., pal.ink, t!("home.controlled", user = user))
                                .font_weight(FontWeight::MEDIUM)
                                .line_height(px(17.))
                                .min_w_0(),
                        ),
                )
                .child(wide(button(
                    "stop",
                    t!("home.stop"),
                    Look::Danger,
                    cx,
                    |s, _, cx| s.stop_sharing_any(cx),
                )));
        }
        let panel = panel.child(
            row()
                .h(px(18.))
                .justify_between()
                .child(
                    text(12., pal.ink, t!("home.share"))
                        .font_weight(FontWeight::MEDIUM)
                        .line_height(px(18.)),
                )
                .child(switch(
                    "share",
                    t!("home.share"),
                    view.shared,
                    view.number.is_none(),
                    cx,
                    |s, _, cx| s.toggle_sharing(cx),
                )),
        );
        let problem = (!view.status.is_empty()).then(|| note(pal.danger_ink, view.status.clone()));
        let (Some(number), Some(random), true) = (view.number, &view.random, view.shared) else {
            return panel.child(problem.unwrap_or_else(|| {
                let words = if view.number.is_none() {
                    t!("home.no_number")
                } else {
                    t!("home.share_note")
                };
                note(pal.ink_faint, words)
            }));
        };
        let copied = if self.has_copied(Copied::Number) {
            "check"
        } else {
            "copy"
        };
        let copy = icon_button(
            "copy-number",
            t!("home.copy_number"),
            copied,
            cx,
            |s, _, cx| s.copy(Copied::Number, cx),
        );
        let renew = icon_button(
            "renew-random",
            t!("access.renew_random"),
            "refresh",
            cx,
            |s, _, _| {
                s.sharing.core.renew_random();
                s.remember_sharing();
            },
        );
        let invitation = if self.has_copied(Copied::Invitation) {
            t!("home.copied")
        } else {
            t!("home.copy_invitation")
        };
        panel
            .child(digits(t!("home.number"), spaced_number(number), copy))
            .child(digits(t!("access.random"), spaced_password(random), renew))
            // Nobody gets through while the connection to the server is down.
            .child(problem.unwrap_or_else(|| {
                div().child(wide(button(
                    "invite-caller",
                    invitation,
                    Look::Plain,
                    cx,
                    |s, _, cx| s.copy(Copied::Invitation, cx),
                )))
            }))
    }
}
