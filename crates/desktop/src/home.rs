//! The first page: the address of any computer, and the list of those known.

use crate::{
    computers::{meant, name_part},
    desk::Desk,
    hub::Action,
    invitation::Invitation,
    presence::MainWindow,
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use raydesk_client::{api::is_same_server, settings::Recent};
use raydesk_shared::Device;

impl Desk {
    pub(crate) fn home(&self, cx: &Context<Self>) -> Div {
        col()
            .size_full()
            .p(px(12.))
            .pb_0()
            .child(self.address_bar(cx))
            .child(self.list(cx))
    }

    /// Takes the number or a part of the name of another computer, and what someone sent.
    fn address_bar(&self, cx: &Context<Self>) -> Div {
        let pal = palette();
        row()
            .h(px(40.))
            .flex_none()
            .pl(px(12.))
            .pr(px(6.))
            .gap(px(10.))
            .rounded(px(CORNER))
            .bg(rgb(pal.well))
            .child(icon("search", 14., pal.ink_faint))
            .child(div().flex_1().min_w_0().child(self.dial.clone()))
            .child(
                row()
                    .id("dial")
                    .role(Role::Button)
                    .aria_label(t!("devices.connect"))
                    .size(px(28.))
                    .flex_none()
                    .justify_center()
                    .rounded(px(CORNER))
                    .bg(rgb(pal.action))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(palette().action_hover)))
                    .active(|s| s.bg(rgb(palette().action_pressed)))
                    .child(icon("arrow", 15., pal.on_action))
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.dial(w, cx);
                        cx.notify();
                    })),
            )
    }

    /// Follows what is typed or pasted where the number belongs.
    pub(crate) fn dial_changed(&mut self, cx: &mut Context<Self>) {
        let typed = self.dial.read(cx).value.clone();
        if typed == self.dialed {
            return;
        }
        self.refusal.clear();
        self.dialed.clone_from(&typed);
        cx.notify();
        let Some((invitation, server)) = Invitation::find(&typed) else {
            return;
        };
        // The password in it is none of the business of another server.
        if !server.is_empty() && !is_same_server(server, &self.settings.server) {
            self.refusal = t!("home.other_server", server = server).into();
            return;
        }
        let MainWindow::Open(window) = self.main_window else {
            return;
        };
        let desk = cx.entity();
        cx.defer(move |cx| {
            let _ = cx.update_window(window, |_, w, cx| {
                desk.update(cx, |s, cx| s.accept(invitation, w, cx));
            });
        });
    }

    /// Fills in what someone sent. Connecting stays the decision of whoever reads it.
    pub(crate) fn accept(
        &mut self,
        invitation: Invitation,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.fill_dial(spaced_number(invitation.number), cx);
        if self.sharing.number() == Some(invitation.number) {
            self.refusal = t!("home.dial_self").into();
            return cx.notify();
        }
        self.edit(Action::Call(self.device(invitation.number)), w, cx);
        if let Some(secret) = self.overlay_fields.first() {
            secret.update(cx, |f, cx| f.set(invitation.password, cx));
        }
        cx.notify();
    }

    fn fill_dial(&mut self, number: String, cx: &mut Context<Self>) {
        self.dialed.clone_from(&number);
        self.dial.update(cx, |f, cx| f.set(number, cx));
    }

    /// Connects to whatever the address bar says.
    pub(crate) fn dial(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let typed = self.dial.read(cx).value.clone();
        if let Some(part) = name_part(&typed)
            && let Some(computer) = meant(&self.computers(), part)
        {
            return self.call(computer.device.id, w, cx);
        }
        match typed.replace([' ', '-'], "").parse() {
            Ok(number) => self.call(number, w, cx),
            Err(_) => self.refusal = t!("home.dial_missing").into(),
        }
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
            None => self.edit(Action::Call(device), w, cx),
        }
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
        let Some(password) = password else {
            return;
        };
        let name = if name.is_empty() {
            device.name.clone()
        } else {
            name
        };
        let orgs = self.hub.profile().into_iter().flat_map(|p| &p.orgs);
        let of_account = orgs.flat_map(|org| &org.devices).any(|d| d.id == device.id);
        self.settings.remember_recent(Recent {
            id: device.id,
            name,
            password: password.clone(),
            of_account,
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
        self.edit(Action::Call(self.device(number)), w, cx);
        self.hub.set_status(t!("error.access.refused"));
    }
}
