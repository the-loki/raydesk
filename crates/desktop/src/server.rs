//! The page for the server that everything goes through.

use crate::{
    account::{form, submit},
    desk::Desk,
    invitation::Invitation,
    sharing::Connection,
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use raydesk_client::api::is_same_server;

impl Desk {
    /// Where this program finds its server. Nothing works before that is known.
    pub(crate) fn server_page(&self, cx: &Context<Self>) -> Stateful<Div> {
        let pal = palette();
        let known = !self.settings.server.is_empty();
        let locked = self.sharing.view().controller.is_some();
        let status = self.hub.status();
        let (title, note, step) = if known {
            (
                t!("settings.server"),
                if locked {
                    t!("error.access.in_control")
                } else {
                    t!("server.change_note")
                },
                t!("dialog.save"),
            )
        } else {
            (
                t!("server.connect_title"),
                t!("server.paste_note"),
                t!("server.start"),
            )
        };
        let label = if self.hub.is_busy() {
            t!("auth.connecting")
        } else {
            step
        };
        let fields = form(note)
            .when(known, |el| {
                let typed = &self.server.read(cx).value;
                let connection = if is_same_server(typed, &self.settings.server) {
                    self.connection()
                } else {
                    Connection::None
                };
                let state = if connection == Connection::Up {
                    t!("server.connected")
                } else {
                    t!("server.disconnected")
                };
                el.child(
                    row()
                        .gap(px(7.))
                        .child(dot(6., connection.light()))
                        .child(text(12., pal.ink, state)),
                )
            })
            .child(self.server.clone())
            .child(self.server_key.clone())
            .when(!status.is_empty(), |el| {
                el.child(alert("server-alert", status.to_owned()))
            })
            .when(!locked, |el| {
                el.child(submit(button(
                    "server-save",
                    label,
                    Look::Next,
                    cx,
                    |s, _, cx| s.choose_server(cx),
                )))
            });
        page("server-fields", title, fields)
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

    /// Goes on with the text that brought someone to this server.
    pub(crate) fn accept_invited(&mut self, cx: &mut Context<Self>) {
        // The password in it is none of the business of another server.
        if let Some((invitation, server)) = self.invited.take()
            && (server.is_empty() || is_same_server(&server, &self.settings.server))
        {
            self.accept(invitation, cx);
        }
    }
}
