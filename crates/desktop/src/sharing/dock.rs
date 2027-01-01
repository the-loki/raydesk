//! The bar about this computer at the bottom of the first page: whether it is shared, and what
//! someone else needs to reach it.

use super::{Copied, Sharing};
use crate::{desk::Desk, invitation::spaced_password, theme::*, ui::*};
use gpui::{prelude::*, *};
use std::borrow::Cow;

/// Digits under their label, with what can be done with them.
fn entry(label: Cow<'static, str>, digits: String, tool: Stateful<Div>) -> Div {
    col()
        .flex_none()
        .child(text(11., palette().ink_faint, label).line_height(px(14.)))
        .child(
            row()
                .h(px(20.))
                .gap(px(3.))
                .child(
                    text(15., palette().ink, digits)
                        .font_weight(FontWeight::MEDIUM)
                        .line_height(px(20.))
                        .whitespace_nowrap(),
                )
                .child(tool),
        )
}

fn bar(color: u32) -> Div {
    row()
        .w_full()
        .h(px(DOCK_HEIGHT))
        .flex_none()
        .pl(px(PAGE_MARGIN))
        .pr(px(16.))
        .bg(shaded(color, 0.86))
        .shadow(raised(0xffffff0e))
}

impl Sharing {
    fn has_copied(&self, what: Copied) -> bool {
        self.copied.as_ref().is_some_and(|(last, _)| *last == what)
    }

    pub(crate) fn dock(&self, cx: &Context<Desk>) -> Div {
        let pal = palette();
        let view = self.core.view();
        if let Some(user) = &view.controller {
            return bar(pal.controlled)
                .gap(px(9.))
                .child(dot(5., pal.danger))
                .child(
                    text(13., pal.ink, t!("home.controlled", user = user))
                        .pb(px(1.))
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .child(button(
                    "stop",
                    t!("home.stop"),
                    Look::Danger,
                    cx,
                    |s, _, cx| s.stop_sharing_any(cx),
                ));
        }
        let state = if view.shared {
            t!("home.sharing")
        } else {
            t!("home.not_sharing")
        };
        let bar = bar(pal.bar).gap(px(20.)).child(
            row()
                .flex_none()
                .gap(px(10.))
                .child(switch(
                    "share",
                    t!("home.share"),
                    view.shared,
                    view.number.is_none(),
                    cx,
                    |s, _, cx| s.toggle_sharing(cx),
                ))
                .child(
                    col()
                        .child(
                            text(12., pal.ink, t!("home.this"))
                                .font_weight(FontWeight::MEDIUM)
                                .line_height(px(17.)),
                        )
                        .child(text(11., pal.ink_faint, state).line_height(px(15.))),
                ),
        );
        let note = |color, content: String| {
            text(11., color, content)
                .line_height(px(15.))
                .flex_1()
                .min_w_0()
        };
        let (Some(number), Some(random), true) = (view.number, &view.random, view.shared) else {
            return bar.child(if !view.status.is_empty() {
                note(pal.danger_ink, view.status.clone())
            } else if view.number.is_none() {
                note(pal.ink_faint, t!("home.no_number").into())
            } else {
                note(pal.ink_faint, t!("home.share_note").into())
            });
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
        bar.child(entry(t!("home.number"), spaced_number(number), copy))
            .child(entry(t!("home.password"), spaced_password(random), renew))
            // Nobody gets through while the connection to the server is down.
            .child(if view.status.is_empty() {
                row().flex_1().justify_end().child(button(
                    "invite-caller",
                    invitation,
                    Look::Next,
                    cx,
                    |s, _, cx| s.copy(Copied::Invitation, cx),
                ))
            } else {
                note(pal.danger_ink, view.status.clone())
            })
    }
}
