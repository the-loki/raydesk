//! Questions that lie over the page: what to call something, what to remove, a code to pass on.

use crate::{
    desk::Desk,
    field::{Field, Kind},
    hub::{Action, DialogState, Overlay, SubmitEffect},
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use raydesk_client::{api::computer_name, transfer::keep_secret};
use std::borrow::Cow;

/// What a dialog says besides its fields.
struct Words {
    title: Cow<'static, str>,
    note: Option<Cow<'static, str>>,
    confirm: Cow<'static, str>,
    look: Look,
}

impl Desk {
    pub(crate) fn edit(&mut self, action: Action, cx: &mut Context<Self>) {
        self.hub.open_dialog(action.clone());
        let empty = String::new;
        let fields = match &action {
            Action::Call(_) => vec![Field::new(
                "access.secret",
                "access.secret_hint",
                empty(),
                Kind::Secret,
                cx,
            )],
            Action::Password => [
                ("account.current_password", "account.current_password_hint"),
                ("account.new_password", "account.new_password_hint"),
                ("account.confirm_password", "account.confirm_password_hint"),
            ]
            .map(|(label, hint)| Field::new(label, hint, empty(), Kind::Secret, cx))
            .into(),
            Action::Create => vec![Field::new(
                "org.name",
                "org.name_example",
                empty(),
                Kind::Text,
                cx,
            )],
            Action::Join => vec![Field::new(
                "code.invite",
                "code.invite_hint",
                empty(),
                Kind::Code,
                cx,
            )],
            Action::Rename(device) => vec![Field::new(
                "devices.name",
                "devices.name",
                device.name.clone(),
                Kind::Text,
                cx,
            )],
            Action::AccessPassword => vec![Field::new(
                "access.password",
                "access.password_hint",
                empty(),
                Kind::Text,
                cx,
            )],
            Action::Adopt => {
                let name = Field::new(
                    "devices.name",
                    "devices.name",
                    computer_name(),
                    Kind::Text,
                    cx,
                );
                let code = self.owned_org().is_none().then(|| {
                    Field::new("code.pairing", "code.pairing_hint", empty(), Kind::Code, cx)
                });
                [Some(name), code].into_iter().flatten().collect()
            }
            Action::Invite(_)
            | Action::Pair(_)
            | Action::Forget(_)
            | Action::Remove { .. }
            | Action::Leave => Vec::new(),
        };
        self.focus_on(fields.first(), cx);
        self.overlay_fields = fields;
        self.ask_for_code(cx);
    }

    /// A dialog that passes on a code asks for it as soon as nothing else is asked.
    pub(crate) fn ask_for_code(&mut self, cx: &mut Context<Self>) {
        if let Some(action) = self.hub.wanted_code().cloned() {
            self.send(action, cx);
        }
    }

    pub(crate) fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.hub.dismiss_dialog() {
            self.close_overlay();
            self.focus_page(cx);
        }
    }

    /// Closes the dialog for this, which may have been left before the answer came.
    pub(crate) fn close_dialog(&mut self, action: &Action, cx: &mut Context<Self>) {
        if self.hub.asks(action) {
            self.dismiss(cx);
        }
    }

    fn copy_code(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(code) = self.hub.copy_code() {
            keep_secret(&code);
            cx.write_to_clipboard(ClipboardItem::new_string(code));
        }
    }

    pub(crate) fn dialog_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        match k.key.as_str() {
            "escape" => self.dismiss(cx),
            "c" if k.modifiers.control || k.modifiers.platform => self.copy_code(w, cx),
            "tab" => {
                if !self.overlay_fields.is_empty() {
                    let fields: Vec<_> = self.overlay_fields.iter().collect();
                    Self::tab(&fields, k.modifiers.shift, w, cx);
                }
            }
            "enter" if !self.overlay_fields.is_empty() => self.submit(w, cx),
            _ => return,
        }
        cx.notify();
    }

    fn typed(&self, index: usize, cx: &App) -> Option<String> {
        let field = self.overlay_fields.get(index)?;
        Some(field.read(cx).value.clone())
    }

    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Overlay::Dialog(DialogState { action, .. }) = self.hub.overlay().clone() else {
            return;
        };
        let first = self.typed(0, cx).unwrap_or_default();
        match action {
            Action::Call(device) => {
                let secret = first.trim().to_owned();
                if secret.is_empty() {
                    return self.hub.set_status(t!("access.missing"));
                }
                if self.caller().is_none() {
                    return self.hub.set_status(t!("home.no_number"));
                }
                self.close_overlay();
                self.open_session(device, Some(secret), w, cx);
            }
            Action::AccessPassword => self.choose_access_password(&first, cx),
            Action::Adopt => self.pair(&first, self.typed(1, cx), cx),
            Action::Leave => self.leave_organization(cx),
            action => self.send(action, cx),
        }
    }

    /// Has the server do what the dialog is about.
    fn send(&mut self, action: Action, cx: &mut Context<Self>) {
        let fields = self.overlay_fields.iter();
        let inputs: Vec<_> = fields.map(|f| f.read(cx).value.clone()).collect();
        let Some(mutation) = self.hub.prepare_submit(&inputs) else {
            return;
        };
        self.focus_on(None, cx);
        self.request(mutation.run(), cx, move |s, result, cx| {
            match s.hub.finish_submit(&action, result) {
                SubmitEffect::PasswordChanged {
                    password,
                    signed_in,
                } => {
                    s.password_changed(&password, cx);
                    if signed_in {
                        s.sign_in_again(cx);
                    }
                }
                SubmitEffect::CodeIssued => {}
                SubmitEffect::Completed { forgotten, closed } => {
                    if let Some(id) = forgotten {
                        s.forget_computer(id, cx);
                    }
                    if closed {
                        s.close_overlay();
                        s.focus_page(cx);
                    }
                }
                SubmitEffect::Failed if s.hub.asks(&action) => {
                    s.focus_on(s.overlay_fields.first(), cx);
                }
                SubmitEffect::Failed => {}
            }
        });
    }

    fn words(&self, action: &Action) -> Words {
        let plain = |title, note, confirm| Words {
            title,
            note,
            confirm,
            look: Look::Next,
        };
        let removal = |title, note, confirm| Words {
            title,
            note: Some(note),
            confirm,
            look: Look::Danger,
        };
        match action {
            Action::Call(device) => plain(
                t!("devices.connect_named", name = device.name),
                Some(t!("access.enter")),
                t!("devices.connect"),
            ),
            Action::Password => plain(
                t!("account.change_password"),
                Some(t!("account.change_note")),
                t!("dialog.save"),
            ),
            Action::Create => plain(t!("org.create"), None, t!("org.create_submit")),
            Action::Join => plain(t!("org.join"), None, t!("org.join_submit")),
            Action::Rename(_) => plain(t!("devices.rename_title"), None, t!("dialog.save")),
            Action::AccessPassword => plain(
                t!("access.password"),
                Some(t!("access.password_help")),
                t!("dialog.save"),
            ),
            Action::Adopt => plain(
                t!("settings.adopt"),
                Some(t!("settings.free_note")),
                t!("dialog.add"),
            ),
            Action::Invite(_) => plain(
                t!("members.invite"),
                Some(t!("code.invite_help")),
                t!("code.copy"),
            ),
            Action::Pair(_) => plain(
                t!("home.add"),
                Some(t!("code.pairing_help")),
                t!("code.copy"),
            ),
            Action::Forget(device) => removal(
                t!("devices.forget_title"),
                t!("devices.forget_question", name = device.name),
                t!("devices.forget"),
            ),
            Action::Remove { name, .. } => removal(
                t!("members.remove_title"),
                t!("members.remove_question", name = name),
                t!("members.remove"),
            ),
            Action::Leave => removal(
                t!("sharing.unpair"),
                t!("sharing.unpair_note"),
                t!("sharing.unpair"),
            ),
        }
    }

    pub(crate) fn render_dialog(&self, dialog: &DialogState, cx: &Context<Self>) -> Stateful<Div> {
        let pal = palette();
        let status = self.hub.status();
        let Words {
            title,
            note,
            confirm,
            look,
        } = self.words(&dialog.action);
        let passes_code = matches!(dialog.action, Action::Pair(_) | Action::Invite(_));
        let sheet = floating("modal-card")
            .w(px(300.))
            .p(px(18.))
            .role(Role::Dialog)
            .aria_label(title.clone())
            .child(
                row()
                    .justify_between()
                    .child(
                        text(13., pal.ink, title)
                            .font_weight(FontWeight::MEDIUM)
                            .line_height(px(20.))
                            .min_w_0()
                            .truncate(),
                    )
                    .child(
                        icon_button("dismiss-x", t!("dialog.close"), "close", cx, |s, _, cx| {
                            s.dismiss(cx)
                        })
                        .mr(px(-4.)),
                    ),
            )
            .children(note.map(|note| {
                text(11., pal.ink_faint, note)
                    .line_height(px(16.))
                    .mt(px(2.))
            }))
            .children(
                self.overlay_fields
                    .iter()
                    .map(|field| div().mt(px(12.)).child(field.clone())),
            )
            .when(passes_code, |el| {
                el.child(
                    div()
                        .mt(px(12.))
                        .p(px(10.))
                        .min_h(px(38.))
                        .rounded(px(CORNER))
                        .bg(rgb(pal.well))
                        .font_family(FONT_MONO)
                        .text_size(px(11.))
                        .line_height(px(18.))
                        .text_color(rgb(pal.ink))
                        .child(dialog.code.clone().unwrap_or_default()),
                )
            })
            .when(!status.is_empty(), |el| {
                el.child(alert("modal-alert", status.to_owned()).mt(px(12.)))
            });
        let confirm = if self.hub.is_busy() {
            t!("dialog.working")
        } else if dialog.copied {
            t!("code.copied")
        } else {
            confirm
        };
        let act = if passes_code {
            Self::copy_code
        } else {
            Self::submit
        };
        // The computer to add may be another one, without a desktop.
        let elsewhere = self
            .owned_org()
            .filter(|_| dialog.action == Action::Adopt)
            .map(|org| Action::Pair(org.id));
        let footer = row()
            .mt(px(16.))
            .gap(px(8.))
            .children(elsewhere.map(|pair| {
                text_link("elsewhere", t!("code.elsewhere"), cx, move |s, _, cx| {
                    s.edit(pair.clone(), cx)
                })
            }))
            .child(div().flex_1())
            .when(!passes_code, |el| {
                el.child(button(
                    "dismiss",
                    t!("dialog.cancel"),
                    Look::Plain,
                    cx,
                    |s, _, cx| s.dismiss(cx),
                ))
            })
            .child(button("submit", confirm, look, cx, act).min_w(px(64.)));
        div()
            .id("modal-scrim")
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(pal.scrim))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.dismiss(cx);
                    cx.notify();
                }),
            )
            .child(appear("dialog", sheet.child(footer)))
    }
}
