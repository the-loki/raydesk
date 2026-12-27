use super::*;
use raydesk_shared::{Device, Org};
use serde_json::{Value, json};

#[derive(Clone)]
enum Action {
    Password,
    Create,
    Join,
    Invite(i64),
    Pair(i64),
    Rename(Device),
    Forget(Device),
    Remove { org: i64, id: i64, name: String },
}

pub(super) struct Dialog {
    action: Action,
    fields: Vec<Entity<Field>>,
    code: Option<String>,
}

impl Desk {
    pub(super) fn update_profile(&mut self, next: Profile, select: Option<i64>) {
        if let Some((_, current)) = &mut self.account
            && current.id == next.id
        {
            let id = select.or_else(|| current.orgs.get(self.org).map(|org| org.id));
            self.org = next
                .orgs
                .iter()
                .position(|org| Some(org.id) == id)
                .unwrap_or(0);
            *current = next;
        }
    }

    fn edit(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        let fields = match &action {
            Action::Password => ["当前密码", "新密码，至少 12 个字符", "确认新密码"]
                .map(|label| Field::new(label, String::new(), true, cx))
                .into(),
            Action::Create => vec![Field::new("组织名称", String::new(), false, cx)],
            Action::Join => vec![Field::new("一次性邀请码", String::new(), true, cx)],
            Action::Rename(device) => vec![Field::new("设备名称", device.name.clone(), false, cx)],
            _ => Vec::new(),
        };
        if let Some(input) = fields.first() {
            input.read(cx).focus_handle().focus(w, cx);
        } else {
            self.focus.focus(w, cx)
        }
        self.status.clear();
        self.revision += 1;
        let issue = matches!(action, Action::Invite(_) | Action::Pair(_));
        self.dialog = Some(Dialog {
            action,
            fields,
            code: None,
        });
        if issue {
            self.submit(w, cx)
        }
    }

    fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.dialog = None;
        self.status.clear();
        self.focus.focus(w, cx);
    }

    fn copy_code(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(code) = self.dialog.as_ref().and_then(|d| d.code.as_ref()) {
            cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
            self.status = "已复制到本机剪贴板".into();
        }
    }

    pub(super) fn dialog_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        match k.key.as_str() {
            "escape" => self.dismiss(w, cx),
            "c" if k.modifiers.control => self.copy_code(w, cx),
            "tab" => {
                if let Some(dialog) = &self.dialog
                    && !dialog.fields.is_empty()
                {
                    let fields: Vec<_> = dialog.fields.iter().collect();
                    Self::tab(&fields, k.modifiers.shift, w, cx);
                }
            }
            "enter" if self.dialog.as_ref().is_some_and(|d| !d.fields.is_empty()) => {
                self.submit(w, cx)
            }
            _ => return,
        }
        cx.notify();
    }

    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(dialog), Some((user, _))) = (&self.dialog, &self.account) else {
            return;
        };
        if self.busy {
            return;
        }
        let password = matches!(dialog.action, Action::Password);
        let mut value = dialog
            .fields
            .first()
            .map(|f| f.read(cx).value.as_str())
            .unwrap_or_default();
        if !password {
            value = value.trim();
        }
        if !dialog.fields.is_empty() && value.is_empty() {
            self.status = "请填写完整信息".into();
            return;
        }
        let new_password = if password {
            let new = &dialog.fields[1].read(cx).value;
            if new != &dialog.fields[2].read(cx).value {
                self.status = "两次输入的新密码不一致".into();
                return;
            }
            Some(new.clone())
        } else {
            None
        };
        let value = value.to_owned();
        self.busy = true;
        self.status.clear();
        self.focus.focus(w, cx);
        let action = dialog.action.clone();
        let user = user.clone();
        let task = tokio::spawn(async move {
            let response = match action {
                Action::Password => {
                    user.post(
                        "/api/password",
                        json!({"currentPassword":value,"newPassword":new_password}),
                    )
                    .await?
                }
                Action::Create => user.post("/api/orgs", json!({"name":value})).await?,
                Action::Join => user.post("/api/join", json!({"code":value})).await?,
                Action::Rename(device) => {
                    user.post(
                        &format!("/api/devices/{}", device.id),
                        json!({"name":value}),
                    )
                    .await?
                }
                Action::Invite(id) => {
                    user.post(&format!("/api/orgs/{id}/invites"), json!({}))
                        .await?
                }
                Action::Pair(id) => {
                    user.post(&format!("/api/orgs/{id}/pairings"), json!({}))
                        .await?
                }
                Action::Forget(d) => {
                    user.delete(&format!("/api/devices/{}", d.id)).await?;
                    Value::Null
                }
                Action::Remove { org, id, .. } => {
                    user.delete(&format!("/api/orgs/{org}/members/{id}"))
                        .await?;
                    Value::Null
                }
            };
            // A successful mutation must not be retried if only the refresh failed.
            let profile = if password || response["code"].is_string() {
                None
            } else {
                user.profile().await.ok()
            };
            Ok::<_, anyhow::Error>((response, profile))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                s.busy = false;
                match result {
                    Ok(_) if password => s.signed_out("密码已修改，请重新登录", w, cx),
                    Ok((response, profile)) => {
                        if let (Some(dialog), Some(code)) =
                            (&mut s.dialog, response["code"].as_str())
                        {
                            dialog.code = Some(code.to_owned());
                        } else {
                            s.dismiss(w, cx);
                            if let Some(profile) = profile {
                                s.update_profile(profile, response["id"].as_i64());
                            } else {
                                s.status = "操作已完成，等待更新设备列表".into()
                            }
                        }
                    }
                    Err(e) => {
                        s.status = e.to_string();
                        if let Some(input) = s.dialog.as_ref().and_then(|d| d.fields.first()) {
                            input.read(cx).focus_handle().focus(w, cx)
                        }
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }

    pub(super) fn devices(&self, p: &Profile, cx: &Context<Self>) -> Div {
        let mut orgs = col().id("orgs").flex_1().overflow_y_scroll().gap_2();
        for (i, org) in p.orgs.iter().enumerate() {
            orgs = orgs.child(
                button(("org", i), org.name.clone(), false, cx, move |s, _, _| {
                    s.org = i;
                    s.status.clear()
                })
                .justify_start()
                .truncate()
                .when(i != self.org, |b| b.bg(white()).text_color(rgb(MUTED))),
            );
        }
        let side = col()
            .w(px(236.))
            .h_full()
            .p_6()
            .gap_5()
            .border_r_1()
            .border_color(rgb(LINE))
            .bg(white())
            .child(brand())
            .child(label("工作空间"))
            .child(orgs)
            .child(button(
                "manage",
                if self.management {
                    "返回我的设备"
                } else {
                    "组织管理"
                },
                false,
                cx,
                |s, _, _| {
                    s.management = !s.management;
                    s.status.clear()
                },
            ))
            .child(button("host", "本机共享", false, cx, Self::open_sharing))
            .child(
                row()
                    .justify_between()
                    .child(label(p.name.clone()).min_w_0().flex_1().truncate())
                    .child(
                        button("password", "修改密码", false, cx, |s, w, cx| {
                            s.edit(Action::Password, w, cx)
                        })
                        .bg(white())
                        .px_1(),
                    )
                    .child(
                        button("logout", "退出", false, cx, Self::logout)
                            .bg(white())
                            .px_1(),
                    ),
            );
        let mut content = col().flex_1().min_w_0().h_full().p_8().gap_5();
        if let Some(org) = p.orgs.get(self.org) {
            content = if self.management {
                self.members(content, org, cx)
            } else {
                self.machines(content, org, cx)
            };
        }
        row()
            .size_full()
            .bg(rgb(WASH))
            .child(side)
            .child(content.child(label(self.status.clone())))
    }

    fn machines(&self, content: Div, org: &Org, cx: &Context<Self>) -> Div {
        let owner = org.role == "owner";
        let id = org.id;
        let header = row()
            .justify_between()
            .child(heading("我的设备"))
            .when(owner, |e| {
                e.child(button(
                    "pair-code",
                    "添加设备",
                    true,
                    cx,
                    move |s, w, cx| s.edit(Action::Pair(id), w, cx),
                ))
            });
        let n = org.devices.iter().filter(|d| d.online).count();
        let mut list = col().id("devices").overflow_y_scroll().flex_1().gap_3();
        for device in &org.devices {
            let d = device.clone();
            let rename = d.clone();
            let forget = d.clone();
            let light = if d.online { 0x17ad78 } else { 0xb9c4d4 };
            let tile = row()
                .bg(white())
                .rounded_xl()
                .border_1()
                .border_color(rgb(LINE))
                .p_5()
                .gap_3()
                .child(img("logo.svg").size(px(38.)))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(d.name.clone()),
                        )
                        .child(
                            row()
                                .child(div().size_2().rounded_full().bg(rgb(light)))
                                .child(label(if d.online { "在线" } else { "离线" })),
                        ),
                )
                .when(owner, |e| {
                    e.child(
                        button(
                            ("rename", d.id as usize),
                            "重命名",
                            false,
                            cx,
                            move |s, w, cx| s.edit(Action::Rename(rename.clone()), w, cx),
                        )
                        .bg(white()),
                    )
                    .child(
                        button(
                            ("forget", d.id as usize),
                            "忘记",
                            false,
                            cx,
                            move |s, w, cx| s.edit(Action::Forget(forget.clone()), w, cx),
                        )
                        .bg(white())
                        .text_color(rgb(MUTED)),
                    )
                })
                .child(button(
                    ("connect", d.id as usize),
                    if d.online { "连接" } else { "重试" },
                    d.online,
                    cx,
                    move |s, w, cx| s.connect(d.clone(), w, cx),
                ));
            list = list.child(tile);
        }
        if org.devices.is_empty() {
            list = list.child(
                col()
                    .items_center()
                    .p_8()
                    .child(img("desks.svg").w(px(280.)).h(px(235.)))
                    .child(label(if owner {
                        "添加设备后，即可从这里连接"
                    } else {
                        "本组织尚未添加设备"
                    })),
            );
        }
        content
            .child(header)
            .child(label(format!(
                "{}  台设备     ·     {}  台在线",
                org.devices.len(),
                n
            )))
            .child(list)
    }

    fn members(&self, content: Div, org: &Org, cx: &Context<Self>) -> Div {
        let id = org.id;
        let owner = org.role == "owner";
        let header = row().justify_between().child(heading("组织管理")).child(
            row()
                .child(button("create", "创建组织", false, cx, |s, w, cx| {
                    s.edit(Action::Create, w, cx)
                }))
                .child(button("join", "加入组织", false, cx, |s, w, cx| {
                    s.edit(Action::Join, w, cx)
                })),
        );
        let title = row()
            .justify_between()
            .child(
                col()
                    .gap_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(org.name.clone()),
                    )
                    .child(label(if owner {
                        "你是所有者，成员可连接组织内的设备"
                    } else {
                        "你是成员，组织所有者可以管理设备和邀请成员"
                    })),
            )
            .when(owner, |el| {
                el.child(button(
                    "invite",
                    "邀请成员",
                    true,
                    cx,
                    move |s, w, cx| s.edit(Action::Invite(id), w, cx),
                ))
            });
        let mut list = col().id("members").overflow_y_scroll().flex_1().gap_2();
        for member in &org.members {
            let name = member.name.clone();
            let member_id = member.id;
            let removable = owner && member.role == "member";
            list = list.child(
                row()
                    .p_4()
                    .rounded_lg()
                    .bg(white())
                    .border_1()
                    .border_color(rgb(LINE))
                    .child(div().flex_1().truncate().child(name.clone()))
                    .child(label(if member.role == "owner" {
                        "所有者"
                    } else {
                        "成员"
                    }))
                    .when(removable, |el| {
                        el.child(
                            button(
                                ("remove", member_id as usize),
                                "移除",
                                false,
                                cx,
                                move |s, w, cx| {
                                    s.edit(
                                        Action::Remove {
                                            org: id,
                                            id: member_id,
                                            name: name.clone(),
                                        },
                                        w,
                                        cx,
                                    )
                                },
                            )
                            .bg(white())
                            .text_color(rgb(0xbb3344)),
                        )
                    }),
            );
        }
        content.child(header).child(title).child(list)
    }
}

impl Dialog {
    pub(super) fn render(&self, status: &str, busy: bool, cx: &Context<Desk>) -> Div {
        let (title, hint, confirm) = match &self.action {
            Action::Password => (
                "修改密码",
                "保存后，此账号的所有主控将退出登录，正在使用的连接会断开。已配对的设备会保留。"
                    .into(),
                "保存并退出",
            ),
            Action::Create => (
                "创建组织",
                "为一组成员和设备创建独立的工作空间。".into(),
                "创建",
            ),
            Action::Join => ("加入组织", "请输入组织所有者提供的邀请码。".into(), "加入"),
            Action::Rename(_) => (
                "重命名设备",
                "此名称会同步给本组织的所有成员。".into(),
                "保存",
            ),
            Action::Forget(d) => (
                "忘记设备",
                format!("要从本组织移除「{}」吗？所有现有连接将断开。", d.name),
                "忘记设备",
            ),
            Action::Remove { name, .. } => (
                "移除成员",
                format!("「{name}」将立即失去对本组织所有设备的访问权。"),
                "移除成员",
            ),
            Action::Invite(_) => (
                "邀请成员",
                "邀请码仅能使用一次，10 分钟内有效。只与信任的人分享。".into(),
                "重新生成",
            ),
            Action::Pair(_) => (
                "添加设备",
                "请在被控端的「本机共享」中填写配对码。此码 10 分钟内有效，仅可使用一次。".into(),
                "重新生成",
            ),
        };
        let mut card = col()
            .w(px(470.))
            .gap_5()
            .p_8()
            .bg(white())
            .rounded_xl()
            .border_1()
            .border_color(rgb(LINE))
            .child(heading(title))
            .child(label(hint));
        for input in &self.fields {
            card = card.child(input.clone());
        }
        if let Some(code) = &self.code {
            card = card.child(
                div()
                    .p_3()
                    .rounded_lg()
                    .bg(rgb(WASH))
                    .text_sm()
                    .child(code.clone()),
            );
        }
        if !status.is_empty() {
            card = card.child(label(status.to_owned()));
        }
        let buttons = row()
            .justify_end()
            .child(button(
                "dismiss",
                if self.code.is_some() {
                    "完成"
                } else {
                    "取消"
                },
                false,
                cx,
                Desk::dismiss,
            ))
            .child(if self.code.is_some() {
                button("copy", "复制到剪贴板", true, cx, Desk::copy_code)
            } else {
                button(
                    "submit",
                    if busy { "处理中…" } else { confirm },
                    true,
                    cx,
                    Desk::submit,
                )
                .when(
                    matches!(self.action, Action::Remove { .. } | Action::Forget(_)),
                    |e| e.bg(rgb(0xbb3344)),
                )
            });
        col()
            .size_full()
            .items_center()
            .justify_center()
            .bg(rgb(WASH))
            .child(card.child(buttons))
    }
}
