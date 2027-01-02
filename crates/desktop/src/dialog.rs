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
    pub(crate) fn edit(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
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
        if let Some(input) = fields.first() {
            input.read(cx).focus_handle().focus(w, cx);
        } else {
            self.focus.focus(w, cx);
        }
        let issue = matches!(action, Action::Invite(_) | Action::Pair(_));
        self.overlay_fields = fields;
        if issue {
            self.submit(w, cx);
        }
    }

    pub(crate) fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.hub.dismiss_dialog() {
            self.close_overlay();
            self.page_focus(cx).focus(w, cx);
        }
    }

    fn copy_code(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(code) = self.hub.dialog_code().map(str::to_owned) {
            keep_secret(&code);
            cx.write_to_clipboard(ClipboardItem::new_string(code));
            self.code_copied = true;
        }
    }

    pub(crate) fn dialog_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        match k.key.as_str() {
            "escape" => self.dismiss(w, cx),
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

    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let inputs: Vec<String> = self
            .overlay_fields
            .iter()
            .map(|f| f.read(cx).value.clone())
            .collect();
        self.code_copied = false;
        let mut forgotten = None;
        if let Overlay::Dialog(dialog) = self.hub.overlay() {
            match &dialog.action {
                Action::Forget(device) => forgotten = Some(device.id),
                Action::Call(device) => {
                    let (device, secret) = (device.clone(), inputs[0].trim().to_owned());
                    if secret.is_empty() {
                        return self.hub.set_status(t!("access.missing"));
                    }
                    if self.caller().is_none() {
                        return self.hub.set_status(t!("home.no_number"));
                    }
                    self.close_overlay();
                    return self.open_session(device, Some(secret), w, cx);
                }
                Action::AccessPassword => return self.choose_access_password(&inputs[0], w, cx),
                Action::Adopt => {
                    return self.pair(&inputs[0], inputs.get(1).map(String::as_str), w, cx);
                }
                Action::Leave => return self.leave_organization(w, cx),
                _ => {}
            }
        }
        let Some(mutation) = self.hub.prepare_submit(&inputs) else {
            return;
        };
        let new_password = inputs.get(1).cloned().unwrap_or_default();
        self.focus.focus(w, cx);
        let task = tokio::spawn(async move { mutation.run().await });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                match s.hub.finish_submit(result) {
                    SubmitEffect::SignedOut => {
                        s.password_changed(&new_password, cx);
                        s.sign_in_again(w, cx);
                    }
                    SubmitEffect::CodeIssued => {}
                    SubmitEffect::Completed => {
                        if let Some(id) = forgotten {
                            s.forget_computer(id, cx);
                        }
                        s.close_overlay();
                        s.page_focus(cx).focus(w, cx);
                    }
                    SubmitEffect::Failed => {
                        if let Some(input) = s.overlay_fields.first() {
                            input.read(cx).focus_handle().focus(w, cx);
                        }
                    }
                }
                cx.notify()
            });
        })
        .detach();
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
                        icon_button("dismiss-x", t!("dialog.close"), "close", cx, Self::dismiss)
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
        } else if self.code_copied {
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
                text_link("elsewhere", t!("code.elsewhere"), cx, move |s, w, cx| {
                    s.edit(pair.clone(), w, cx)
                })
            }))
            .child(div().flex_1())
            .when(!passes_code, |el| {
                el.child(button(
                    "dismiss",
                    t!("dialog.cancel"),
                    Look::Plain,
                    cx,
                    Self::dismiss,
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
                cx.listener(|s, _, w, cx| {
                    s.dismiss(w, cx);
                    cx.notify();
                }),
            )
            .child(appear("dialog", sheet.child(footer)))
    }
}
