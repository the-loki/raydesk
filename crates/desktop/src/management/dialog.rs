use crate::{
    desk::Desk,
    field::Field,
    hub::{Action, DialogState, Overlay, SubmitEffect},
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use std::borrow::Cow;

impl Desk {
    pub(crate) fn edit(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        self.hub.open_dialog(action.clone());
        let fields = match &action {
            Action::Password => [
                ("account.current_password", "account.current_password"),
                ("account.new_password", "account.new_password_hint"),
                ("account.confirm_password", "account.confirm_password_hint"),
            ]
            .map(|(lbl, ph)| Field::new_styled(lbl, ph, String::new(), true, false, false, cx))
            .into(),
            Action::Create => vec![Field::new_styled(
                "org.name",
                "org.name",
                String::new(),
                false,
                false,
                false,
                cx,
            )],
            Action::Join => vec![Field::new_styled(
                "code.invite",
                "code.invite_hint",
                String::new(),
                false,
                true,
                false,
                cx,
            )],
            Action::Rename(device) => vec![Field::new_styled(
                "devices.name",
                "devices.name",
                device.name.clone(),
                false,
                false,
                false,
                cx,
            )],
            Action::Unlock(_) => vec![Field::new_styled(
                "access.secret",
                "access.secret",
                String::new(),
                true,
                false,
                false,
                cx,
            )],
            Action::AccessPassword => vec![Field::new_styled(
                "access.password",
                "access.password_hint",
                String::new(),
                false,
                false,
                false,
                cx,
            )],
            _ => Vec::new(),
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

    fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.hub.dismiss_dialog() {
            self.close_overlay();
            self.focus.focus(w, cx);
        }
    }

    fn copy_code(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(code) = self.hub.dialog_code().map(str::to_owned) {
            cx.write_to_clipboard(ClipboardItem::new_string(code));
            self.hub.set_status(t!("code.copied_short"));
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
        if let Overlay::Dialog(dialog) = self.hub.overlay() {
            match dialog.action.clone() {
                Action::Unlock(_) if inputs[0].is_empty() => {
                    return self.hub.set_status(t!("dialog.incomplete"));
                }
                Action::Unlock(device) => {
                    return self.open_session(device, Some(inputs[0].clone()), w, cx);
                }
                Action::AccessPassword => return self.set_access_password(&inputs[0], w, cx),
                _ => {}
            }
        }
        let Some(mutation) = self.hub.prepare_submit(&inputs) else {
            return;
        };
        self.focus.focus(w, cx);
        let task = tokio::spawn(async move { mutation.run().await });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                match s.hub.finish_submit(result) {
                    SubmitEffect::SignedOut => {
                        s.close_overlay();
                        s.password.read(cx).focus_handle().focus(w, cx);
                    }
                    SubmitEffect::CodeIssued => {}
                    SubmitEffect::Completed => {
                        s.close_overlay();
                        s.focus.focus(w, cx);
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

    pub(crate) fn render_dialog(&self, dialog: &DialogState, cx: &Context<Self>) -> Stateful<Div> {
        let pal = palette();
        let status = self.hub.status();
        let is_code_sheet = matches!(dialog.action, Action::Pair(_) | Action::Invite(_));
        let is_destructive = matches!(dialog.action, Action::Remove { .. } | Action::Forget(_));
        let (title, subtitle, confirm) = match &dialog.action {
            Action::Password => (t!("account.change_password"), None, t!("dialog.save")),
            Action::Create => (t!("org.create"), None, t!("org.create_submit")),
            Action::Join => (t!("org.join"), None, t!("org.join_submit")),
            Action::Rename(_) => (t!("devices.rename_title"), None, t!("dialog.save")),
            Action::Forget(d) => (
                t!("devices.forget_title"),
                Some(t!("devices.forget_question", name = d.name)),
                t!("devices.forget"),
            ),
            Action::Remove { name, .. } => (
                t!("members.remove_title"),
                Some(t!("members.remove_question", name = name)),
                t!("members.remove"),
            ),
            Action::Invite(_) => (
                t!("members.invite"),
                Some(t!("code.invite_help")),
                t!("code.renew"),
            ),
            Action::Pair(_) => (
                t!("devices.add"),
                Some(t!("code.pairing_help_app")),
                t!("code.renew"),
            ),
            Action::Unlock(d) => (
                t!("devices.connect_named", name = d.name),
                Some(t!("access.secret_help")),
                t!("devices.connect"),
            ),
            Action::AccessPassword => (
                t!("access.password"),
                Some(t!("access.password_help")),
                t!("dialog.save"),
            ),
        };

        let copied = status.contains(&*t!("code.copied_short"));

        let mut card = col()
            .id("modal-card")
            .role(Role::Dialog)
            .aria_label(title.clone())
            .w(px(if is_code_sheet { 396. } else { 368. }))
            .p(px(18.))
            .gap(px(12.))
            .rounded(px(14.))
            .bg(rgb(pal.bg_hud_solid))
            .border_1()
            .border_color(rgba(pal.border_strong))
            .shadow(hud_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.dialog_header(title, is_code_sheet, cx));

        if let Some(target_text) = subtitle {
            card = card.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(pal.text_secondary))
                    .child(target_text),
            );
        }

        for input in &self.overlay_fields {
            card = card.child(input.clone());
        }

        if let Some(code) = &dialog.code {
            card = card.child(
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(13.))
                    .rounded(px(10.))
                    .bg(rgb(pal.bg_code_well))
                    .border_1()
                    .border_color(rgba(pal.accent_border))
                    .flex()
                    .justify_center()
                    .font_family(FONT_MONO)
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(pal.text_primary))
                    .child(code.clone()),
            );
        }

        if !status.is_empty() && !(is_code_sheet && copied) {
            card = card.child(alert("modal-alert", status.to_owned()));
        }

        let footer = if is_code_sheet && dialog.code.is_some() {
            row()
                .w_full()
                .child(Self::copy_button(&dialog.action, copied, cx))
        } else {
            self.dialog_buttons(confirm, is_destructive, cx)
        };

        div()
            .id("modal-scrim")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(pal.bg_scrim))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    s.dismiss(w, cx);
                    cx.notify();
                }),
            )
            .child(card.child(footer))
    }

    fn dialog_header(
        &self,
        title: impl Into<SharedString>,
        is_code_sheet: bool,
        cx: &Context<Self>,
    ) -> Div {
        let pal = palette();
        let org_name = self
            .hub
            .active_org()
            .map_or_else(|| t!("org.current"), |org| Cow::from(org.name.clone()));
        let hover_close = pal.bg_surface_2;
        row()
            .h(px(24.))
            .justify_between()
            .child(
                row()
                    .gap(px(7.))
                    .child(heading(title, pal))
                    .when(is_code_sheet, |el| {
                        el.child(
                            pill(20., 7., Tone::accent())
                                .text_size(px(10.5))
                                .font_weight(FontWeight::MEDIUM)
                                .child(org_name),
                        )
                        .child(
                            pill(20., 7., Tone::warn())
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(t!("code.valid")),
                        )
                    }),
            )
            .child(
                div()
                    .id("dismiss-x")
                    .role(Role::Button)
                    .aria_label(t!("dialog.close"))
                    .size(px(24.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover_close)))
                    .child(icon("icon/close.svg", 12.5, pal.text_secondary))
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.dismiss(w, cx);
                        cx.notify();
                    })),
            )
    }

    fn copy_button(action: &Action, copied: bool, cx: &Context<Self>) -> Stateful<Div> {
        let pal = palette();
        let copy_label = if copied {
            t!("code.copied_short")
        } else if matches!(action, Action::Pair(_)) {
            t!("code.copy_pairing")
        } else {
            t!("code.copy_invite")
        };
        let copy_icon = if copied {
            "icon/check.svg"
        } else {
            "icon/copy.svg"
        };
        if copied {
            div()
                .id("copy")
                .role(Role::Button)
                .aria_label(t!("code.copied_short"))
                .w_full()
                .h(px(36.))
                .rounded(px(9.))
                .bg(rgb(pal.status_online_bg))
                .border_1()
                .border_color(rgb(pal.status_online_border))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(pal.status_online_fg))
                .cursor_pointer()
                .child(icon(copy_icon, 13.5, pal.status_online_fg))
                .child(copy_label)
                .on_click(cx.listener(|s, _, w, cx| {
                    s.copy_code(w, cx);
                    cx.notify();
                }))
        } else {
            studio_button(
                "copy",
                copy_label,
                Some(copy_icon),
                BtnKind::Primary,
                cx,
                Desk::copy_code,
            )
            .w_full()
            .h(px(36.))
            .rounded(px(9.))
            .text_size(px(12.5))
        }
    }

    fn dialog_buttons(
        &self,
        confirm: impl Into<SharedString>,
        is_destructive: bool,
        cx: &Context<Self>,
    ) -> Div {
        row()
            .h(px(32.))
            .justify_end()
            .gap(px(8.))
            .child(
                studio_button(
                    "dismiss",
                    t!("dialog.cancel"),
                    None,
                    BtnKind::Secondary,
                    cx,
                    Desk::dismiss,
                )
                .w(px(64.))
                .h(px(30.)),
            )
            .child(
                studio_button(
                    "submit",
                    if self.hub.is_busy() {
                        t!("dialog.working").into()
                    } else {
                        confirm.into()
                    },
                    None,
                    if is_destructive {
                        BtnKind::Danger
                    } else {
                        BtnKind::Primary
                    },
                    cx,
                    Desk::submit,
                )
                .w(px(72.))
                .h(px(30.)),
            )
    }
}
