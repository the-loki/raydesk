//! The page for the server that everything goes through.

use crate::{
    account::{form, submit},
    desk::{Desk, Page},
    invitation::Invitation,
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use raydesk_client::api::is_same_server;

impl Desk {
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
        let fields = form()
            .child(self.server.clone())
            .child(self.server_key.clone())
            .when(!status.is_empty(), |el| {
                el.child(alert("server-alert", status.to_owned()))
            })
            .child(submit(button(
                "server-save",
                label,
                Look::Next,
                cx,
                Self::choose_server,
            )));
        if known {
            return page("server", fields.pt(px(40.)).pb(px(16.)));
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
                    .child(logo(32.).mb(px(16.)))
                    .child(text(15., pal.ink, t!("server.connect_title")).line_height(px(22.)))
                    .child(
                        text(11., pal.ink_faint, t!("server.paste_note"))
                            .line_height(px(16.))
                            .mt(px(2.))
                            .mb(px(14.)),
                    )
                    .child(fields)
                    .child(row().mt(px(22.)).child(Self::language_choice(cx))),
            )
    }

    /// Takes the server out of a text that someone sent, and keeps the rest until it is reached.
    pub(crate) fn server_changed(&mut self, cx: &mut Context<Self>) {
        let typed = self.server.read(cx).value.clone();
        if let Some((invitation, server)) = Invitation::find(&typed) {
            let server = server.to_owned();
            self.server.update(cx, |f, cx| f.set(server.clone(), cx));
            self.invited = Some((invitation, server));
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
        // The password in it is none of the business of another server.
        if let Some((invitation, server)) = self.invited.take()
            && (server.is_empty() || is_same_server(&server, &self.settings.server))
        {
            self.accept(invitation, w, cx);
        }
    }
}
