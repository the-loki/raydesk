//! The first page: how others reach this computer, how to reach another one, and those known.

use crate::{
    computers::{State, is_named, name_part},
    desk::{Desk, Page},
    invitation::Invitation,
    sharing::half,
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use raydesk_client::{api::is_same_server, settings::Recent};
use raydesk_shared::Device;

impl Desk {
    pub(crate) fn home(&self, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let dialing = !self.dial.read(cx).value.trim().is_empty();
        page(
            "home",
            page_title(t!("home.title")),
            self.hub.status(),
            col()
                .child(
                    panel()
                        .flex_row()
                        .child(self.sharing.half(!dialing, cx))
                        .child(self.other_computer(dialing, cx)),
                )
                .child(self.computer_section(w, cx)),
        )
    }

    fn other_computer(&self, dialing: bool, cx: &Context<Self>) -> Div {
        let title = if self.refusal.is_empty() {
            section_title(t!("home.other"))
        } else {
            div().child(
                section_title(self.refusal.clone())
                    .id("refusal")
                    .role(Role::Alert),
            )
        };
        let look = if dialing { Look::Next } else { Look::Plain };
        half()
            .border_l_1()
            .border_color(rgba(palette().line))
            .child(title)
            .child(div().mt(px(16.)).child(self.dial.clone()))
            .child(div().flex_1().min_h(px(8.)))
            .child(
                row()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(self.secret.clone()))
                    .child(
                        button("dial", t!("devices.connect"), look, cx, Self::dial)
                            .h(px(32.))
                            .px(px(16.)),
                    ),
            )
    }

    /// Follows what is typed or pasted where the number belongs.
    pub(crate) fn dial_changed(&mut self, cx: &mut Context<Self>) {
        let typed = self.dial.read(cx).value.clone();
        if typed == self.dialed {
            return;
        }
        self.refusal.clear();
        match Invitation::find(&typed) {
            // The password in it is none of the business of this server.
            Some((_, server))
                if !server.is_empty() && !is_same_server(server, &self.settings.server) =>
            {
                self.refusal = t!("home.other_server", server = server).into();
                self.dialed = typed;
            }
            Some((invitation, _)) => self.accept(invitation, cx),
            None => self.dialed = typed,
        }
        cx.notify();
    }

    /// Fills in what someone sent. Connecting stays the decision of whoever reads it.
    pub(crate) fn accept(&mut self, invitation: Invitation, cx: &mut Context<Self>) {
        self.fill_dial(spaced_number(invitation.number), cx);
        self.secret
            .update(cx, |f, cx| f.set(invitation.password, cx));
    }

    fn fill_dial(&mut self, number: String, cx: &mut Context<Self>) {
        self.dialed.clone_from(&number);
        self.dial.update(cx, |f, cx| f.set(number, cx));
    }

    /// Connects to whatever the two fields say.
    pub(crate) fn dial(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let typed = self.dial.read(cx).value.clone();
        if let Some(part) = name_part(&typed) {
            let named = self.computers().into_iter().find(|computer| {
                is_named(computer, part) && !matches!(computer.state, State::Here | State::Offline)
            });
            if let Some(computer) = named {
                return self.call(computer.device.id, w, cx);
            }
        }
        let Ok(number) = typed.replace([' ', '-'], "").parse::<i64>() else {
            self.refusal = t!("home.dial_missing").into();
            return self.dial.read(cx).focus_handle().focus(w, cx);
        };
        let secret = self.secret.read(cx).value.trim().to_owned();
        if secret.is_empty() || self.sharing.number() == Some(number) {
            return self.call(number, w, cx);
        }
        let device = self.device(number);
        self.open_session(device, Some(secret), w, cx);
    }

    /// Connects to a computer by its number, and asks for its password when none is known.
    pub(crate) fn call(&mut self, number: i64, w: &mut Window, cx: &mut Context<Self>) {
        self.refusal.clear();
        if self.sharing.number() == Some(number) {
            self.refusal = t!("home.dial_self").into();
            return;
        }
        let device = self.device(number);
        if device.busy {
            self.refusal = t!("devices.busy_notice").into();
            return;
        }
        if device.own {
            return self.open_session(device, None, w, cx);
        }
        let known = self.settings.recent.iter().find(|known| known.id == number);
        match known.filter(|known| !known.password.is_empty()) {
            Some(known) => {
                let password = known.password.clone();
                self.open_session(device, Some(password), w, cx);
            }
            None => {
                self.refusal = t!("home.ask", name = device.name).into();
                self.ask_secret(number, w, cx);
            }
        }
    }

    fn ask_secret(&mut self, number: i64, w: &mut Window, cx: &mut Context<Self>) {
        self.fill_dial(spaced_number(number), cx);
        self.secret.update(cx, |f, cx| f.clear(cx));
        self.secret.read(cx).focus_handle().focus(w, cx);
    }

    fn device(&self, number: i64) -> Device {
        let mut listed = self.computers().into_iter().map(|computer| computer.device);
        listed.find(|device| device.id == number).unwrap_or(Device {
            id: number,
            name: spaced_number(number),
            online: true,
            busy: false,
            own: false,
        })
    }

    /// The other side has let this program in.
    pub(crate) fn call_accepted(
        &mut self,
        device: &Device,
        name: String,
        password: Option<&String>,
        cx: &mut Context<Self>,
    ) {
        self.fill_dial(String::new(), cx);
        self.secret.update(cx, |f, cx| f.clear(cx));
        let mut orgs = self.hub.profile().into_iter().flat_map(|p| &p.orgs);
        let listed = orgs.any(|org| org.devices.iter().any(|known| known.id == device.id));
        let Some(password) = password.filter(|_| !listed) else {
            return;
        };
        let name = if name.is_empty() {
            device.name.clone()
        } else {
            name
        };
        self.settings.remember_recent(Recent {
            id: device.id,
            name,
            password: password.clone(),
        });
        self.keep_settings();
    }

    /// Asks again after a computer did not take a password.
    pub(crate) fn password_refused(&mut self, number: i64, w: &mut Window, cx: &mut Context<Self>) {
        for known in &mut self.settings.recent {
            if known.id == number {
                known.password.clear();
            }
        }
        self.keep_settings();
        self.page = Page::Home;
        self.ask_secret(number, w, cx);
        self.refusal = t!("error.access.refused").into();
    }
}
