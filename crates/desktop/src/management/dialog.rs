use crate::{
    desk::Desk,
    field::Field,
    hub::{Action, DialogState, SubmitEffect},
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};

impl Desk {
    pub(super) fn edit(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        self.hub.open_dialog(action.clone());
        let fields = match &action {
            Action::Password => [
                ("当前密码", "当前密码"),
                ("新密码", "至少 12 位"),
                ("确认新密码", "再次输入"),
            ]
            .map(|(lbl, ph)| Field::new_styled(lbl, ph, String::new(), true, false, false, cx))
            .into(),
            Action::Create => vec![Field::new_styled(
                "组织名称",
                "组织名称",
                String::new(),
                false,
                false,
                false,
                cx,
            )],
            Action::Join => vec![Field::new_styled(
                "邀请码",
                "一次性邀请码",
                String::new(),
                false,
                true,
                false,
                cx,
            )],
            Action::Rename(device) => vec![Field::new_styled(
                "设备名称",
                "设备名称",
                device.name.clone(),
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
            self.hub.set_status("已复制");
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
        let busy = self.hub.is_busy();
        let org_name = self
            .hub
            .active_org()
            .map(|o| o.name.as_str())
            .unwrap_or("当前组织");
        let is_code_sheet = matches!(dialog.action, Action::Pair(_) | Action::Invite(_));
        let is_destructive = matches!(dialog.action, Action::Remove { .. } | Action::Forget(_));
        let (title, subtitle, confirm) = match &dialog.action {
            Action::Password => ("修改密码", None, "保存"),
            Action::Create => ("创建组织", None, "创建"),
            Action::Join => ("加入组织", None, "加入"),
            Action::Rename(_) => ("重命名被控机", None, "保存"),
            Action::Forget(d) => (
                "忘记被控机",
                Some(format!("确定移除被控机「{}」？", d.name)),
                "忘记",
            ),
            Action::Remove { name, .. } => (
                "移除成员",
                Some(format!("确定移除成员「{name}」？")),
                "移除",
            ),
            Action::Invite(_) => (
                "邀请成员",
                Some("对方在「加入组织」输入此一次性邀请码即可接入本组织。".into()),
                "重新生成",
            ),
            Action::Pair(_) => (
                "添加设备",
                Some("在目标主机「本机共享」输入此一次性配对码即可登记。".into()),
                "重新生成",
            ),
        };

        let copied = status.contains("已复制");
        let hover_close = pal.bg_surface_2;

        let mut card =
            col()
                .id("modal-card")
                .role(Role::Dialog)
                .aria_label(title)
                .w(px(if is_code_sheet { 396. } else { 368. }))
                .p(px(18.))
                .gap(px(12.))
                .rounded(px(14.))
                .bg(rgb(pal.bg_hud_solid))
                .border_1()
                .border_color(rgba(pal.border_strong))
                .shadow(hud_shadow())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    row()
                        .h(px(24.))
                        .justify_between()
                        .child(row().gap(px(7.)).child(heading(title, pal)).when(
                            is_code_sheet,
                            |el| {
                                el.child(
                                    div()
                                        .h(px(20.))
                                        .px(px(7.))
                                        .rounded_full()
                                        .bg(rgb(pal.bg_surface_3))
                                        .border_1()
                                        .border_color(rgba(pal.accent_border))
                                        .flex()
                                        .items_center()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(pal.accent_text))
                                        .child(org_name.to_owned()),
                                )
                                .child(
                                    div()
                                        .h(px(20.))
                                        .px(px(7.))
                                        .rounded_full()
                                        .bg(rgb(pal.status_warn_bg))
                                        .border_1()
                                        .border_color(rgb(pal.status_warn_border))
                                        .flex()
                                        .items_center()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(pal.status_warn_fg))
                                        .child("10m 有效"),
                                )
                            },
                        ))
                        .child(
                            div()
                                .id("dismiss-x")
                                .role(Role::Button)
                                .aria_label("关闭")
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
                        ),
                );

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
            card = card.child(
                div()
                    .id("modal-alert")
                    .role(Role::Alert)
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(8.))
                    .bg(rgb(pal.danger_ghost_bg))
                    .border_1()
                    .border_color(rgb(pal.danger_ghost_border))
                    .text_size(px(11.5))
                    .text_color(rgb(pal.danger_ghost_fg))
                    .child(status.to_owned()),
            );
        }

        let footer = if is_code_sheet && dialog.code.is_some() {
            let copy_label = if copied {
                "已复制"
            } else if matches!(dialog.action, Action::Pair(_)) {
                "复制配对码"
            } else {
                "复制邀请码"
            };
            let copy_icon = if copied {
                "icon/check.svg"
            } else {
                "icon/copy.svg"
            };
            let btn = if copied {
                div()
                    .id("copy")
                    .role(Role::Button)
                    .aria_label("已复制")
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
            };
            row().w_full().child(btn)
        } else {
            row()
                .h(px(32.))
                .justify_end()
                .gap(px(8.))
                .child(
                    studio_button(
                        "dismiss",
                        "取消",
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
                        if busy { "处理中…" } else { confirm },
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
}
