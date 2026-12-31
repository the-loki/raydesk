//! This computer on the first page: its number, its password and whether it is shared.

use super::{Copied, Sharing};
use crate::{desk::Desk, invitation::spaced_password, theme::*, ui::*};
use gpui::{prelude::*, *};
use std::borrow::Cow;

/// A label with what it stands for below it.
fn entry(label: Cow<'static, str>, tool: Option<Stateful<Div>>, value: Div) -> Div {
    col()
        .min_w_0()
        .child(
            row()
                .h(px(22.))
                .gap(px(3.))
                .child(text(12., palette().ink_faint, label))
                .children(tool),
        )
        .child(value.line_height(px(26.)).truncate())
}

fn digits(value: String) -> Div {
    text(20., palette().ink, value)
}

/// Says why there are no digits.
fn absent(reason: Cow<'static, str>) -> Div {
    text(13., palette().ink_faint, reason)
}

impl Sharing {
    fn has_copied(&self, what: Copied) -> bool {
        self.copied.as_ref().is_some_and(|(last, _)| *last == what)
    }

    /// `next` tells whether sharing is what most people want to do next.
    pub(crate) fn half(&self, next: bool, cx: &Context<Desk>) -> Div {
        let pal = palette();
        let view = self.core.view();
        let look = if next { Look::Next } else { Look::Plain };

        let number = match view.number {
            Some(number) => {
                let glyph = if self.has_copied(Copied::Number) {
                    "check"
                } else {
                    "copy"
                };
                let copy = icon_button(
                    "copy-number",
                    t!("home.copy_number"),
                    glyph,
                    cx,
                    |s, _, cx| s.copy(Copied::Number, cx),
                );
                entry(t!("home.number"), Some(copy), digits(spaced_number(number)))
            }
            None => entry(t!("home.number"), None, absent(t!("home.no_number"))),
        };
        let password = match &view.random {
            Some(random) if view.shared => entry(
                t!("home.password"),
                Some(icon_button(
                    "renew-random",
                    t!("access.renew_random"),
                    "refresh",
                    cx,
                    |s, _, _| {
                        s.sharing.core.renew_random();
                        s.remember_sharing();
                    },
                )),
                digits(spaced_password(random)),
            ),
            Some(_) => entry(t!("home.password"), None, absent(t!("home.password_later"))),
            None => entry(t!("home.password"), None, absent(t!("access.hidden"))),
        };

        let head = if let Some(user) = &view.controller {
            section_title(t!("home.controlled", user = user)).truncate()
        } else {
            let state = if view.shared {
                t!("home.sharing")
            } else {
                t!("home.not_sharing")
            };
            row()
                .justify_between()
                .child(section_title(t!("home.this")))
                .child(
                    row()
                        .gap(px(10.))
                        .child(text(12., pal.ink_faint, state))
                        .when(view.shared, |el| {
                            el.child(switch(
                                "share",
                                t!("home.share"),
                                true,
                                false,
                                cx,
                                |s, _, cx| s.toggle_sharing(cx),
                            ))
                        }),
                )
        };

        let step = if view.controller.is_some() {
            button("stop", t!("home.stop"), Look::Danger, cx, |s, _, cx| {
                s.stop_sharing_any(cx)
            })
        } else if view.shared {
            let copied = self.has_copied(Copied::Invitation);
            let label = if copied {
                t!("home.copied")
            } else {
                t!("home.copy_invitation")
            };
            button("invite-caller", label, look, cx, |s, _, cx| {
                s.copy(Copied::Invitation, cx)
            })
        } else {
            button("share", t!("home.share"), look, cx, |s, _, cx| {
                s.toggle_sharing(cx)
            })
            .when(view.number.is_none(), |el| el.opacity(0.5))
        };

        half()
            .when(view.controller.is_some(), |el| {
                el.rounded_l(px(8.)).bg(rgb(pal.controlled))
            })
            .child(head.h(px(18.)))
            .child(
                row()
                    .mt(px(6.))
                    .items_start()
                    // The number is the longer one.
                    .child(number.flex_none().w(relative(0.54)))
                    .child(password.flex_1()),
            )
            .child(div().flex_1().min_h(px(8.)))
            .child(row().gap(px(12.)).child(step.min_w(px(80.))).when(
                !view.status.is_empty(),
                |el| {
                    el.child(
                        text(12., pal.danger_ink, view.status.clone())
                            .line_height(px(16.))
                            .flex_1()
                            .min_w_0(),
                    )
                },
            ))
    }
}

/// One of the two halves of the panel at the top of the first page.
pub(crate) fn half() -> Div {
    col()
        .flex_1()
        .min_w_0()
        .min_h(px(146.))
        .px(px(18.))
        .pt(px(14.))
        .pb(px(18.))
}
