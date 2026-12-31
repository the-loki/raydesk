//! The pages for the account and for the server that everything goes through.

use crate::{
    desk::{Desk, Page},
    invitation::Invitation,
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use raydesk_client::api::is_same_server;

const FORM_WIDTH: f32 = 320.;

fn form() -> Div {
    col().w(px(FORM_WIDTH)).max_w_full().gap(px(12.))
}

impl Desk {
    pub(crate) fn login(&self, cx: &Context<Self>) -> Stateful<Div> {
        let pal = palette();
        let registering = self.hub.is_registering();
        let status = self.hub.status();
        let (title, step, question, other) = if registering {
            (
                t!("auth.create_title"),
                t!("auth.create_account"),
                t!("auth.have_account"),
                t!("auth.sign_in"),
            )
        } else {
            (
                t!("auth.sign_in"),
                t!("auth.sign_in"),
                t!("auth.no_account"),
                t!("auth.register"),
            )
        };
        let label = if self.hub.is_busy() {
            t!("auth.connecting")
        } else {
            step
        };
        let content = form()
            .child(
                text(12., pal.ink_faint, t!("auth.sign_in_title"))
                    .line_height(px(18.))
                    .mt(px(-4.))
                    .mb(px(2.)),
            )
            .child(self.user.clone())
            .child(self.password.clone())
            .when(!status.is_empty(), |el| {
                let done = status == t!("account.password_changed");
                el.child(
                    alert("auth-alert", status.to_owned())
                        .when(done, |el| el.text_color(rgb(pal.ink))),
                )
            })
            .child(
                row().mt(px(2.)).child(
                    button("auth", label, Look::Next, cx, Self::auth)
                        .h(px(32.))
                        .min_w(px(88.)),
                ),
            )
            .child(
                row()
                    .gap(px(8.))
                    .child(text(12., pal.ink_faint, question))
                    .child(text_link("switch", other, cx, |s, _, _| {
                        s.hub.toggle_registering()
                    })),
            );
        page("login", page_title(title), "", content)
    }

    /// Where this program finds its server. Nothing works before that is known, so until then
    /// this is all that the window shows.
    pub(crate) fn server_page(&self, cx: &Context<Self>) -> Stateful<Div> {
        let pal = palette();
        let known = !self.settings.server.is_empty();
        let status = self.hub.status();
        let label = if self.hub.is_busy() {
            t!("auth.connecting")
        } else if known {
            t!("dialog.save")
        } else {
            t!("server.start")
        };
        let content = form()
            .when(!known, |el| {
                el.child(
                    text(12., pal.ink_faint, t!("server.paste_note"))
                        .line_height(px(18.))
                        .mt(px(-4.))
                        .mb(px(2.)),
                )
            })
            .child(self.server.clone())
            .child(self.server_key.clone())
            .when(!status.is_empty(), |el| {
                el.child(alert("server-alert", status.to_owned()))
            })
            .child(
                row().mt(px(2.)).child(
                    button("server-save", label, Look::Next, cx, Self::choose_server)
                        .h(px(32.))
                        .min_w(px(88.)),
                ),
            );
        if known {
            return page("server", page_title(t!("settings.server")), "", content);
        }
        div()
            .id("welcome")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .items_center()
            .justify_center()
            .child(
                col()
                    .child(logo(36.).mb(px(14.)))
                    .child(page_title(t!("server.connect_title")).mb(px(10.)))
                    .child(content)
                    .child(row().mt(px(24.)).child(Self::language_choice(cx))),
            )
    }

    /// Takes the server out of a text that someone sent, and keeps the rest until it is reached.
    pub(crate) fn server_changed(&mut self, cx: &mut Context<Self>) {
        let typed = self.server.read(cx).value.clone();
        if let Some((invitation, server)) = Invitation::find(&typed) {
            let server = server.to_owned();
            self.server.update(cx, |f, cx| f.set(server, cx));
            self.invited = Some(invitation);
            return cx.notify();
        }
        // The key of one server is not sent to another one.
        let same = is_same_server(&typed, &self.settings.server);
        let key = self.server_key.read(cx).value.clone();
        if same && key.is_empty() {
            let key = self.settings.key.clone();
            self.server_key.update(cx, |f, cx| f.set(key, cx));
        } else if !same && key == self.settings.key {
            self.server_key.update(cx, |f, cx| f.clear(cx));
        }
    }

    pub(crate) fn page_after_server(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.show_page(Page::Home, w, cx);
        if let Some(invitation) = self.invited.take() {
            self.accept(invitation, cx);
        }
    }
}
