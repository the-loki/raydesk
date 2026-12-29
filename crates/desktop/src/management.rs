use super::*;
use raydesk_shared::{Device, Org};
use serde_json::{Value, json};

#[derive(Clone)]
pub(crate) enum Action {
    Password,
    Create,
    Join,
    Invite(i64),
    Pair(i64),
    Rename(Device),
    Forget(Device),
    Remove { org: i64, id: i64, name: String },
}

pub(crate) struct Dialog {
    action: Action,
    fields: Vec<Entity<Field>>,
    code: Option<String>,
}

pub(crate) struct CommandPalette {
    query: Entity<Field>,
    selected: usize,
}

#[derive(Clone, Debug)]
pub(super) enum PaletteItem {
    Connect {
        org_index: usize,
        org_name: String,
        device: Device,
    },
    PairCurrentOrg,
    InviteCurrentOrg,
    CreateOrg,
    JoinOrg,
    OpenSharing,
    ChangePassword,
}

pub(super) fn first_available_device(devices: &[Device]) -> Option<Device> {
    match devices {
        // A single saved machine can be back before the next status poll.
        [only] if !only.busy => Some(only.clone()),
        _ => devices.iter().find(|d| d.online && !d.busy).cloned(),
    }
}

pub(super) fn palette_entries(
    profile: &Profile,
    active_org: usize,
    query: &str,
) -> Vec<PaletteItem> {
    let mut items = Vec::new();
    for (org_index, org) in profile.orgs.iter().enumerate() {
        for device in &org.devices {
            let haystack = format!("{} {} #{}", device.name, org.name, device.id);
            if fuzzy_match(query, &haystack) {
                items.push(PaletteItem::Connect {
                    org_index,
                    org_name: org.name.clone(),
                    device: device.clone(),
                });
            }
        }
    }
    let is_owner = profile
        .orgs
        .get(active_org)
        .is_some_and(|o| o.role == "owner");
    let actions: &[(&str, PaletteItem, bool)] = &[
        (
            "添加设备 签发一次性配对码 pair",
            PaletteItem::PairCurrentOrg,
            is_owner,
        ),
        (
            "邀请成员 签发邀请码 invite",
            PaletteItem::InviteCurrentOrg,
            is_owner,
        ),
        ("创建组织 新建 create org", PaletteItem::CreateOrg, true),
        ("加入组织 邀请码 join org", PaletteItem::JoinOrg, true),
        (
            "本机共享设置 被控机 host share",
            PaletteItem::OpenSharing,
            true,
        ),
        (
            "修改密码 账号安全 password",
            PaletteItem::ChangePassword,
            true,
        ),
    ];
    for (keywords, item, allowed) in actions {
        if *allowed && fuzzy_match(query, keywords) {
            items.push(item.clone());
        }
    }
    items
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

    pub(crate) fn open_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let query = Field::new_styled(
            "命令搜索",
            "搜索跨组织被控机或快捷命令…",
            String::new(),
            false,
            false,
            true,
            cx,
        );
        query.read(cx).focus_handle().focus(w, cx);
        self.palette = Some(CommandPalette { query, selected: 0 });
    }

    pub(crate) fn close_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.focus.focus(w, cx);
    }

    pub(super) fn palette_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(pal), Some((_, profile))) = (&mut self.palette, &self.account) else {
            return;
        };
        let query = pal.query.read(cx).value.clone();
        let entries = palette_entries(profile, self.org, &query);
        match k.key.as_str() {
            "escape" => self.close_palette(w, cx),
            "k" if k.modifiers.control || k.modifiers.platform => self.close_palette(w, cx),
            "up" => {
                if !entries.is_empty() {
                    pal.selected = (pal.selected + entries.len() - 1) % entries.len();
                }
                w.prevent_default();
            }
            "down" | "tab" => {
                if !entries.is_empty() {
                    pal.selected = (pal.selected + 1) % entries.len();
                }
                w.prevent_default();
            }
            "enter" => {
                let index = pal.selected.min(entries.len().saturating_sub(1));
                if let Some(choice) = entries.get(index).cloned() {
                    self.execute_palette_item(choice, w, cx);
                }
            }
            _ => return,
        }
        cx.notify();
    }

    fn execute_palette_item(&mut self, item: PaletteItem, w: &mut Window, cx: &mut Context<Self>) {
        self.close_palette(w, cx);
        let active_org_id = self
            .account
            .as_ref()
            .and_then(|(_, p)| p.orgs.get(self.org))
            .map(|o| o.id);
        match item {
            PaletteItem::Connect {
                org_index, device, ..
            } => {
                self.org = org_index;
                self.management = false;
                if device.online && !device.busy {
                    self.connect(device, w, cx);
                } else if device.busy {
                    self.status = "该被控机当前正处于控制会话占用中".into();
                } else {
                    self.status = "该被控机当前离线".into();
                }
            }
            PaletteItem::PairCurrentOrg => {
                if let Some(id) = active_org_id {
                    self.edit(Action::Pair(id), w, cx);
                }
            }
            PaletteItem::InviteCurrentOrg => {
                if let Some(id) = active_org_id {
                    self.edit(Action::Invite(id), w, cx);
                }
            }
            PaletteItem::CreateOrg => self.edit(Action::Create, w, cx),
            PaletteItem::JoinOrg => self.edit(Action::Join, w, cx),
            PaletteItem::OpenSharing => self.open_sharing(w, cx),
            PaletteItem::ChangePassword => self.edit(Action::Password, w, cx),
        }
    }

    pub(crate) fn render_palette(&self, cx: &Context<Self>) -> Stateful<Div> {
        let (Some(pal), Some((_, profile))) = (&self.palette, &self.account) else {
            return div().id("palette-empty");
        };
        let query = pal.query.read(cx).value.clone();
        let entries = palette_entries(profile, self.org, &query);
        let selected = pal.selected.min(entries.len().saturating_sub(1));

        let mut list = col()
            .id("palette-list")
            .max_h(px(340.))
            .overflow_y_scroll()
            .gap(px(4.));

        if entries.is_empty() {
            list = list.child(
                div()
                    .py(px(24.))
                    .flex()
                    .justify_center()
                    .text_size(px(13.))
                    .text_color(rgb(TEXT_MUTED))
                    .child("未找到匹配的被控机或命令"),
            );
        }

        for (idx, entry) in entries.into_iter().enumerate() {
            let is_sel = idx == selected;
            let choice = entry.clone();
            let row_el = match entry {
                PaletteItem::Connect {
                    org_name, device, ..
                } => {
                    let (badge, dot_color, badge_bg) = device_status(device.online, device.busy);
                    row()
                        .justify_between()
                        .w_full()
                        .child(
                            row()
                                .gap(px(10.))
                                .min_w_0()
                                .child(icon(
                                    "icon/monitor.svg",
                                    15.,
                                    if device.online && !device.busy {
                                        STATUS_ONLINE
                                    } else {
                                        TEXT_MUTED
                                    },
                                ))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .truncate()
                                        .child(device.name.clone()),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(11.))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(format!("#{}", device.id)),
                                ),
                        )
                        .child(
                            row()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(org_name),
                                )
                                .child(
                                    row()
                                        .gap(px(5.))
                                        .px(px(8.))
                                        .py(px(2.))
                                        .rounded_full()
                                        .bg(rgb(badge_bg))
                                        .child(div().size(px(6.)).rounded_full().bg(rgb(dot_color)))
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgb(dot_color))
                                                .child(badge),
                                        ),
                                ),
                        )
                }
                other => {
                    let (ic, title, hint) = match other {
                        PaletteItem::PairCurrentOrg => {
                            ("icon/plus.svg", "添加设备（签发一次性配对码）", "当前组织")
                        }
                        PaletteItem::InviteCurrentOrg => {
                            ("icon/users.svg", "邀请成员加入当前组织", "10 分钟有效")
                        }
                        PaletteItem::CreateOrg => ("icon/org.svg", "创建新组织", "新建工作空间"),
                        PaletteItem::JoinOrg => ("icon/key.svg", "凭邀请码加入组织", "成员接入"),
                        PaletteItem::OpenSharing => {
                            ("icon/monitor.svg", "本机共享设置", "被控机待机与浮窗")
                        }
                        PaletteItem::ChangePassword => {
                            ("icon/shield.svg", "修改账号密码", "安全吊销全部会话")
                        }
                        PaletteItem::Connect { .. } => unreachable!(),
                    };
                    row()
                        .justify_between()
                        .w_full()
                        .child(
                            row()
                                .gap(px(10.))
                                .child(icon(ic, 15., ACCENT_HOVER))
                                .child(div().text_color(rgb(TEXT_PRIMARY)).child(title)),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(TEXT_MUTED))
                                .child(hint),
                        )
                }
            };

            list = list.child(
                div()
                    .id(("pal-item", idx))
                    .role(Role::ListBoxOption)
                    .px(px(12.))
                    .h(px(38.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .bg(rgb(if is_sel { BG_SURFACE_3 } else { BG_SURFACE_1 }))
                    .hover(|s| s.bg(rgb(BG_SURFACE_3)))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.execute_palette_item(choice.clone(), w, cx);
                        cx.notify();
                    }))
                    .child(row_el),
            );
        }

        let card = col()
            .id("palette-card")
            .role(Role::Dialog)
            .aria_label("快速命令面板")
            .w(px(560.))
            .p(px(14.))
            .gap(px(10.))
            .rounded(px(14.))
            .bg(rgb(BG_SURFACE_1))
            .border_1()
            .border_color(rgb(BORDER_HUD))
            .shadow(hud_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                row()
                    .gap(px(10.))
                    .child(icon("icon/search.svg", 16., TEXT_SECONDARY))
                    .child(div().flex_1().child(pal.query.clone()))
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .bg(rgb(BG_SURFACE_2))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .font_family(FONT_MONO)
                            .text_size(px(11.))
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("ESC"),
                    ),
            )
            .child(div().w_full().h(px(1.)).bg(rgb(BORDER_SUBTLE)))
            .child(list);

        div()
            .id("palette-scrim")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .pt(px(88.))
            .flex()
            .items_start()
            .justify_center()
            .bg(rgba(BG_SCRIM))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    s.close_palette(w, cx);
                    cx.notify();
                }),
            )
            .child(card)
    }

    fn edit(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        let fields = match &action {
            Action::Password => [
                ("当前密码", "输入当前登录密码"),
                ("新密码", "至少 12 个字符"),
                ("确认新密码", "再次输入新密码"),
            ]
            .map(|(lbl, ph)| Field::new_styled(lbl, ph, String::new(), true, false, false, cx))
            .into(),
            Action::Create => vec![Field::new_styled(
                "组织名称",
                "例如：渲染工作组",
                String::new(),
                false,
                false,
                false,
                cx,
            )],
            Action::Join => vec![Field::new_styled(
                "邀请码",
                "粘贴组织所有者提供的一次性邀请码",
                String::new(),
                false,
                true,
                false,
                cx,
            )],
            Action::Rename(device) => vec![Field::new_styled(
                "设备名称",
                "输入被控机名称",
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

    pub(crate) fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.dialog = None;
        self.status.clear();
        self.focus.focus(w, cx);
    }

    pub(crate) fn copy_code(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(code) = self.dialog.as_ref().and_then(|d| d.code.as_ref()) {
            cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
            self.status = "已复制到本机剪贴板".into();
        }
    }

    pub(super) fn dialog_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        match k.key.as_str() {
            "escape" => self.dismiss(w, cx),
            "c" if k.modifiers.control || k.modifiers.platform => self.copy_code(w, cx),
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

    pub(crate) fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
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
        let mut orgs = col().id("orgs").flex_1().overflow_y_scroll().gap(px(4.));
        for (i, org) in p.orgs.iter().enumerate() {
            let active = i == self.org;
            let available = org.devices.iter().filter(|d| d.online && !d.busy).count();
            let total = org.devices.len();
            let role_tag = if org.role == "owner" {
                "所有者"
            } else {
                "成员"
            };
            orgs = orgs.child(
                div()
                    .id(("org", i))
                    .role(Role::Button)
                    .aria_label(org.name.clone())
                    .h(px(42.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .cursor_pointer()
                    .bg(rgb(if active { BG_SURFACE_3 } else { BG_APP }))
                    .when(active, |el| el.border_1().border_color(rgb(BORDER_HUD)))
                    .hover(move |s| s.bg(rgb(if active { BG_SURFACE_3 } else { BG_SURFACE_2 })))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.org = i;
                        s.status.clear();
                        cx.notify();
                    }))
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(rgb(if active {
                                        TEXT_PRIMARY
                                    } else {
                                        TEXT_SECONDARY
                                    }))
                                    .truncate()
                                    .child(org.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(role_tag),
                            ),
                    )
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded_full()
                            .bg(rgb(BG_SURFACE_2))
                            .font_family(FONT_MONO)
                            .text_size(px(11.))
                            .text_color(rgb(if available > 0 {
                                STATUS_ONLINE
                            } else {
                                TEXT_MUTED
                            }))
                            .child(format!("{available}/{total}")),
                    ),
            );
        }

        let (share_dot, share_title, share_sub) = self.sharing.rail_summary();
        let avatar_char = p
            .name
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "R".into());

        let nav_btn = |id: &'static str,
                       title: &'static str,
                       ic: &'static str,
                       active: bool,
                       to_mgmt: bool| {
            div()
                .id(id)
                .role(Role::Tab)
                .aria_label(title)
                .h(px(36.))
                .px(px(10.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_pointer()
                .bg(rgb(if active { BG_SURFACE_2 } else { BG_APP }))
                .when(active, |el| el.border_1().border_color(rgb(BORDER_SUBTLE)))
                .hover(|s| s.bg(rgb(BG_SURFACE_2)))
                .child(icon(
                    ic,
                    15.,
                    if active { ACCENT_HOVER } else { TEXT_SECONDARY },
                ))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(if active { TEXT_PRIMARY } else { TEXT_SECONDARY }))
                        .child(title),
                )
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.management = to_mgmt;
                    s.status.clear();
                    cx.notify();
                }))
        };

        let side = col()
            .w(px(236.))
            .h_full()
            .p(px(16.))
            .border_r_1()
            .border_color(rgb(BORDER_SUBTLE))
            .bg(rgb(BG_APP))
            .child(div().h(px(32.)).flex().items_center().child(brand_mark()))
            .child(
                div()
                    .id("palette-trigger")
                    .role(Role::Button)
                    .aria_label("搜索被控机或命令")
                    .mt(px(12.))
                    .h(px(34.))
                    .px(px(10.))
                    .rounded(px(7.))
                    .bg(rgb(BG_SURFACE_1))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_SURFACE_2)))
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.open_palette(w, cx);
                        cx.notify();
                    }))
                    .child(
                        row()
                            .gap(px(7.))
                            .child(icon("icon/search.svg", 13., TEXT_MUTED))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("搜索被控机…"),
                            ),
                    )
                    .child(
                        div()
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .bg(rgb(BG_SURFACE_2))
                            .font_family(FONT_MONO)
                            .text_size(px(10.))
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Ctrl+K"),
                    ),
            )
            .child(
                div()
                    .mt(px(16.))
                    .mb(px(6.))
                    .px(px(4.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_MUTED))
                    .child("组织"),
            )
            .child(orgs)
            .child(
                col()
                    .gap(px(10.))
                    .pt(px(10.))
                    .child(
                        col()
                            .gap(px(6.))
                            .child(nav_btn(
                                "devices-tab",
                                "我的设备",
                                "icon/monitor.svg",
                                !self.management,
                                false,
                            ))
                            .child(nav_btn(
                                "org-tab",
                                "组织管理",
                                "icon/users.svg",
                                self.management,
                                true,
                            )),
                    )
                    .child(
                        div()
                            .id("host-rail")
                            .role(Role::Button)
                            .aria_label("本机共享")
                            .h(px(56.))
                            .px(px(10.))
                            .rounded(px(9.))
                            .bg(rgb(BG_SURFACE_1))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(3.))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_SURFACE_2)))
                            .on_click(cx.listener(|s, _, w, cx| {
                                s.open_sharing(w, cx);
                                cx.notify();
                            }))
                            .child(
                                row()
                                    .gap(px(7.))
                                    .child(div().size(px(7.)).rounded_full().bg(rgb(share_dot)))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .truncate()
                                            .child(share_title),
                                    ),
                            )
                            .child(
                                div()
                                    .pl(px(14.))
                                    .text_size(px(11.))
                                    .text_color(rgb(TEXT_MUTED))
                                    .truncate()
                                    .child(share_sub),
                            ),
                    )
                    .child(
                        row()
                            .h(px(40.))
                            .pt(px(4.))
                            .border_t_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                row()
                                    .min_w_0()
                                    .flex_1()
                                    .gap(px(7.))
                                    .child(
                                        div()
                                            .size(px(24.))
                                            .rounded_full()
                                            .bg(rgb(BG_SURFACE_3))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(ACCENT_HOVER))
                                            .child(avatar_char),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .truncate()
                                            .child(p.name.clone()),
                                    ),
                            )
                            .child(
                                studio_button(
                                    "password",
                                    "修改密码",
                                    None,
                                    BtnKind::Ghost,
                                    cx,
                                    |s, w, cx| s.edit(Action::Password, w, cx),
                                )
                                .w(px(64.))
                                .h(px(28.))
                                .px(px(4.))
                                .text_size(px(12.)),
                            )
                            .child(
                                studio_button(
                                    "logout",
                                    "退出",
                                    None,
                                    BtnKind::Ghost,
                                    cx,
                                    Self::logout,
                                )
                                .w(px(44.))
                                .h(px(28.))
                                .px(px(4.))
                                .text_size(px(12.)),
                            ),
                    ),
            );

        let mut content = col()
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(28.))
            .py(px(24.))
            .bg(rgb(BG_APP));
        if let Some(org) = p.orgs.get(self.org) {
            content = if self.management {
                self.members(content, org, cx)
            } else {
                self.machines(content, org, cx)
            };
        }
        if !self.status.is_empty() && self.dialog.is_none() {
            content = content.child(
                div()
                    .mt(px(8.))
                    .text_size(px(12.))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(self.status.clone()),
            );
        }
        row()
            .size_full()
            .gap(px(0.))
            .bg(rgb(BG_APP))
            .child(side)
            .child(content)
    }

    fn machines(&self, content: Div, org: &Org, cx: &Context<Self>) -> Div {
        let owner = org.role == "owner";
        let id = org.id;
        let idle_count = org.devices.iter().filter(|d| d.online && !d.busy).count();
        let busy_count = org.devices.iter().filter(|d| d.online && d.busy).count();
        let offline_count = org.devices.iter().filter(|d| !d.online).count();

        let stat_pill = |label_str: &'static str, count: usize, dot: u32, bg_col: u32| {
            row()
                .gap(px(6.))
                .px(px(9.))
                .h(px(24.))
                .rounded_full()
                .bg(rgb(bg_col))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child(div().size(px(6.)).rounded_full().bg(rgb(dot)))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(label_str),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(count.to_string()),
                )
        };

        let header = row()
            .h(px(40.))
            .justify_between()
            .child(
                row()
                    .gap(px(14.))
                    .child(heading("我的设备"))
                    .child(stat_pill(
                        "在线 · 空闲",
                        idle_count,
                        STATUS_ONLINE,
                        STATUS_ONLINE_BG,
                    ))
                    .when(busy_count > 0, |el| {
                        el.child(stat_pill(
                            "控制会话占用中",
                            busy_count,
                            STATUS_WARNING,
                            STATUS_WARNING_BG,
                        ))
                    })
                    .child(stat_pill("离线", offline_count, TEXT_MUTED, BG_SURFACE_1)),
            )
            .when(owner, |e| {
                e.child(
                    studio_button(
                        "pair-code",
                        "添加设备",
                        Some("icon/plus.svg"),
                        BtnKind::Primary,
                        cx,
                        move |s, w, cx| s.edit(Action::Pair(id), w, cx),
                    )
                    .w(px(108.))
                    .h(px(36.)),
                )
            });

        let mut list = col()
            .id("devices")
            .mt(px(20.))
            .overflow_y_scroll()
            .flex_1()
            .gap(px(10.));

        for device in &org.devices {
            let d = device.clone();
            let rename = d.clone();
            let forget = d.clone();
            let connectable = d.online && !d.busy;
            let (status_text, status_dot, status_bg) = device_status(d.online, d.busy);
            let tile = row()
                .h(px(64.))
                .px(px(16.))
                .rounded(px(10.))
                .bg(rgb(BG_SURFACE_1))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .justify_between()
                .gap(px(12.))
                .child(
                    row()
                        .min_w_0()
                        .flex_1()
                        .gap(px(12.))
                        .child(
                            div()
                                .size(px(36.))
                                .rounded(px(8.))
                                .bg(rgb(if connectable {
                                    STATUS_ONLINE_BG
                                } else {
                                    BG_SURFACE_2
                                }))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(
                                    "icon/monitor.svg",
                                    18.,
                                    if connectable {
                                        STATUS_ONLINE
                                    } else if d.online {
                                        STATUS_WARNING
                                    } else {
                                        TEXT_MUTED
                                    },
                                )),
                        )
                        .child(
                            col()
                                .min_w_0()
                                .gap(px(3.))
                                .child(
                                    row()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .text_size(px(15.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .truncate()
                                                .child(d.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .font_family(FONT_MONO)
                                                .text_size(px(11.))
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(format!("#{}", d.id)),
                                        ),
                                )
                                .child(
                                    row().child(
                                        row()
                                            .gap(px(5.))
                                            .px(px(8.))
                                            .py(px(1.))
                                            .rounded_full()
                                            .bg(rgb(status_bg))
                                            .child(
                                                div()
                                                    .size(px(6.))
                                                    .rounded_full()
                                                    .bg(rgb(status_dot)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(status_dot))
                                                    .child(status_text),
                                            ),
                                    ),
                                ),
                        ),
                )
                .child(
                    row()
                        .gap(px(8.))
                        .when(owner, |e| {
                            e.child(
                                studio_button(
                                    ("rename", d.id as usize),
                                    "重命名",
                                    None,
                                    BtnKind::Secondary,
                                    cx,
                                    move |s, w, cx| s.edit(Action::Rename(rename.clone()), w, cx),
                                )
                                .w(px(68.))
                                .h(px(34.)),
                            )
                            .child(
                                studio_button(
                                    ("forget", d.id as usize),
                                    "忘记",
                                    None,
                                    BtnKind::DangerSubtle,
                                    cx,
                                    move |s, w, cx| s.edit(Action::Forget(forget.clone()), w, cx),
                                )
                                .w(px(60.))
                                .h(px(34.)),
                            )
                        })
                        .child(
                            studio_button(
                                ("connect", d.id as usize),
                                if d.online { "连接" } else { "重试" },
                                None,
                                if connectable {
                                    BtnKind::Primary
                                } else {
                                    BtnKind::Secondary
                                },
                                cx,
                                move |s, w, cx| s.connect(d.clone(), w, cx),
                            )
                            .w(px(76.))
                            .h(px(34.)),
                        ),
                );
            list = list.child(tile);
        }

        if org.devices.is_empty() {
            list = list.child(
                col()
                    .mt(px(32.))
                    .p(px(36.))
                    .rounded(px(12.))
                    .bg(rgb(BG_SURFACE_1))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .size(px(48.))
                            .rounded(px(12.))
                            .bg(rgb(BG_SURFACE_2))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("icon/monitor.svg", 24., ACCENT_HOVER)),
                    )
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child("当前组织尚无已登记的被控机"),
                    )
                    .child(label(if owner {
                        "点击右上角「添加设备」签发一次性配对码，在被控机的「本机共享」中输入即可完成登记"
                    } else {
                        "请联系本组织所有者添加被控机"
                    })),
            );
        }

        content.child(header).child(list)
    }

    fn members(&self, content: Div, org: &Org, cx: &Context<Self>) -> Div {
        let id = org.id;
        let owner = org.role == "owner";
        let header = row()
            .h(px(40.))
            .justify_between()
            .child(heading("组织管理"))
            .child(
                row()
                    .gap(px(8.))
                    .child(
                        studio_button(
                            "create",
                            "创建组织",
                            Some("icon/plus.svg"),
                            BtnKind::Secondary,
                            cx,
                            |s, w, cx| s.edit(Action::Create, w, cx),
                        )
                        .w(px(96.))
                        .h(px(36.)),
                    )
                    .child(
                        studio_button(
                            "join",
                            "加入组织",
                            Some("icon/key.svg"),
                            BtnKind::Secondary,
                            cx,
                            |s, w, cx| s.edit(Action::Join, w, cx),
                        )
                        .w(px(96.))
                        .h(px(36.)),
                    ),
            );

        let org_card = row()
            .mt(px(16.))
            .h(px(68.))
            .px(px(16.))
            .rounded(px(10.))
            .bg(rgb(BG_SURFACE_1))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .justify_between()
            .child(
                col()
                    .gap(px(4.))
                    .min_w_0()
                    .child(
                        row()
                            .gap(px(10.))
                            .child(
                                div()
                                    .text_size(px(17.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .truncate()
                                    .child(org.name.clone()),
                            )
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(2.))
                                    .rounded_full()
                                    .bg(rgb(if owner { BG_SURFACE_3 } else { BG_SURFACE_2 }))
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(if owner {
                                        ACCENT_HOVER
                                    } else {
                                        TEXT_SECONDARY
                                    }))
                                    .child(if owner { "所有者" } else { "成员" }),
                            ),
                    )
                    .child(label(if owner {
                        "您拥有此组织的完整管理权限，可签发配对码、管理被控机与邀请成员"
                    } else {
                        "您已加入此组织，可连接并操作组织内全部空闲在线的被控机"
                    })),
            )
            .when(owner, |el| {
                el.child(
                    studio_button(
                        "invite",
                        "邀请成员",
                        Some("icon/users.svg"),
                        BtnKind::Primary,
                        cx,
                        move |s, w, cx| s.edit(Action::Invite(id), w, cx),
                    )
                    .w(px(104.))
                    .h(px(36.)),
                )
            });

        if !owner {
            let boundary = col()
                .mt(px(16.))
                .p(px(20.))
                .rounded(px(10.))
                .bg(rgb(BG_SURFACE_1))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .gap(px(8.))
                .child(
                    row()
                        .gap(px(8.))
                        .child(icon("icon/shield.svg", 16., ACCENT_HOVER))
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child("成员权限说明"),
                        ),
                )
                .child(label(format!(
                    "您是「{}」的成员。您可以查看并请求连接本组织内的全部在线被控机；成员名单管理与配对码签发仅限组织所有者操作。",
                    org.name
                )));
            return content.child(header).child(org_card).child(boundary);
        }

        let mut list = col()
            .id("members")
            .mt(px(16.))
            .overflow_y_scroll()
            .flex_1()
            .gap(px(8.));

        for member in &org.members {
            let name = member.name.clone();
            let member_id = member.id;
            let is_member_owner = member.role == "owner";
            let removable = owner && !is_member_owner;
            let initial = name
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "U".into());
            list = list.child(
                row()
                    .h(px(52.))
                    .px(px(16.))
                    .rounded(px(10.))
                    .bg(rgb(BG_SURFACE_1))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .justify_between()
                    .child(
                        row()
                            .gap(px(10.))
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .size(px(28.))
                                    .rounded_full()
                                    .bg(rgb(BG_SURFACE_3))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(initial),
                            )
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .truncate()
                                    .child(name.clone()),
                            ),
                    )
                    .child(
                        row()
                            .gap(px(12.))
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(2.))
                                    .rounded_full()
                                    .bg(rgb(BG_SURFACE_2))
                                    .text_size(px(11.))
                                    .text_color(rgb(if is_member_owner {
                                        ACCENT_HOVER
                                    } else {
                                        TEXT_SECONDARY
                                    }))
                                    .child(if is_member_owner {
                                        "所有者"
                                    } else {
                                        "成员"
                                    }),
                            )
                            .when(removable, |el| {
                                el.child(
                                    studio_button(
                                        ("remove", member_id as usize),
                                        "移除",
                                        None,
                                        BtnKind::DangerSubtle,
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
                                    .w(px(64.))
                                    .h(px(32.)),
                                )
                            }),
                    ),
            );
        }

        content.child(header).child(org_card).child(list)
    }
}

impl Dialog {
    pub(super) fn render(
        &self,
        status: &str,
        busy: bool,
        org_name: &str,
        server_url: &str,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let is_destructive = matches!(self.action, Action::Remove { .. } | Action::Forget(_));
        let (title, hint, confirm) = match &self.action {
            Action::Password => (
                "修改密码",
                "保存后，此账号的全部主控端将立即退出登录，活动控制会话会断开；已登记的被控机将保留。"
                    .into(),
                "保存并退出",
            ),
            Action::Create => (
                "创建组织",
                "为一组团队成员与被控机创建独立的组织空间。".into(),
                "创建",
            ),
            Action::Join => ("加入组织", "输入组织所有者签发的一次性邀请码。".into(), "加入"),
            Action::Rename(_) => (
                "重命名设备",
                "新名称将实时同步给本组织内的全部成员。".into(),
                "保存",
            ),
            Action::Forget(d) => (
                "忘记设备",
                format!("确定从本组织移除被控机「{}」吗？现有控制会话将立即断开。", d.name),
                "忘记设备",
            ),
            Action::Remove { name, .. } => (
                "移除成员",
                format!("确定移除成员「{name}」吗？其活动控制会话将立即终止。"),
                "移除成员",
            ),
            Action::Invite(_) => (
                "邀请成员",
                "一次性邀请码在 10 分钟内有效，仅可消费一次。".into(),
                "重新生成",
            ),
            Action::Pair(_) => (
                "添加设备（一次性配对码）",
                "在被控机的「本机共享」面板输入下方配对码完成登记。".into(),
                "重新生成",
            ),
        };

        let mut card = col()
            .id("modal-card")
            .role(Role::Dialog)
            .aria_label(title)
            .w(px(460.))
            .p(px(24.))
            .gap(px(16.))
            .rounded(px(14.))
            .bg(rgb(BG_SURFACE_1))
            .border_1()
            .border_color(rgb(BORDER_HUD))
            .shadow(hud_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().h(px(24.)).flex().items_center().child(heading(title)));

        if matches!(self.action, Action::Pair(_) | Action::Invite(_)) {
            card = card.child(
                row()
                    .gap(px(8.))
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(3.))
                            .rounded_full()
                            .bg(rgb(BG_SURFACE_2))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .text_size(px(11.))
                            .text_color(rgb(ACCENT_HOVER))
                            .child(format!("目标组织：{org_name}")),
                    )
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(3.))
                            .rounded_full()
                            .bg(rgb(STATUS_WARNING_BG))
                            .text_size(px(11.))
                            .text_color(rgb(STATUS_WARNING))
                            .child("10 分钟内有效 · 一次性凭证"),
                    ),
            );
        }

        if is_destructive {
            card = card.child(
                div()
                    .h(px(44.))
                    .text_size(px(13.))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(hint),
            );
        } else {
            card = card.child(label(hint));
        }

        for input in &self.fields {
            card = card.child(input.clone());
        }

        if let Some(code) = &self.code {
            card = card.child(
                col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(if matches!(self.action, Action::Pair(_)) {
                                "配对码（按 Ctrl+C 复制）"
                            } else {
                                "邀请码（按 Ctrl+C 复制）"
                            }),
                    )
                    .child(
                        div()
                            .px(px(12.))
                            .py(px(13.))
                            .rounded(px(8.))
                            .bg(rgb(BG_APP))
                            .border_1()
                            .border_color(rgb(BORDER_HUD))
                            .font_family(FONT_MONO)
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(code.clone()),
                    ),
            );
            if matches!(self.action, Action::Pair(_)) {
                card = card.child(
                    div()
                        .p(px(10.))
                        .rounded(px(6.))
                        .bg(rgb(BG_SURFACE_2))
                        .font_family(FONT_MONO)
                        .text_size(px(11.))
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(format!(
                            "CLI 登记：raydesk-host pair --server {server_url} --name <本机名>"
                        )),
                );
            }
        }

        if !status.is_empty() {
            let copied = status.contains("已复制");
            card = card.child(
                div()
                    .id("modal-alert")
                    .role(Role::Alert)
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(6.))
                    .bg(rgb(if copied {
                        STATUS_ONLINE_BG
                    } else {
                        STATUS_DANGER_BG
                    }))
                    .text_size(px(12.))
                    .text_color(rgb(if copied {
                        STATUS_ONLINE
                    } else {
                        STATUS_DANGER_TEXT
                    }))
                    .child(status.to_owned()),
            );
        }

        let buttons = row()
            .h(px(38.))
            .justify_end()
            .gap(px(10.))
            .child(
                studio_button(
                    "dismiss",
                    if self.code.is_some() {
                        "完成"
                    } else {
                        "取消"
                    },
                    None,
                    BtnKind::Secondary,
                    cx,
                    Desk::dismiss,
                )
                .w(px(76.))
                .h(px(38.)),
            )
            .child(if self.code.is_some() {
                studio_button(
                    "copy",
                    "复制凭证",
                    Some("icon/clipboard.svg"),
                    BtnKind::Primary,
                    cx,
                    Desk::copy_code,
                )
                .w(px(108.))
                .h(px(38.))
            } else {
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
                .w(px(104.))
                .h(px(38.))
            });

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
            .bg(rgba(BG_SCRIM))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    s.dismiss(w, cx);
                    cx.notify();
                }),
            )
            .child(card.child(buttons))
    }
}

#[cfg(test)]
mod tests {
    use super::{PaletteItem, first_available_device, palette_entries};
    use raydesk_shared::{Device, Org, Profile};

    fn dev(id: i64, name: &str, online: bool, busy: bool) -> Device {
        Device {
            id,
            name: name.into(),
            online,
            busy,
        }
    }

    #[test]
    fn default_enter_target_skips_busy_and_offline_machines_when_multiple_exist() {
        let single_offline = [dev(1, "Solo", false, false)];
        assert_eq!(
            first_available_device(&single_offline).map(|d| d.id),
            Some(1)
        );

        let single_busy = [dev(1, "Solo", true, true)];
        assert!(first_available_device(&single_busy).is_none());

        let multi = [
            dev(1, "Offline", false, false),
            dev(2, "Busy", true, true),
            dev(3, "Idle Workstation", true, false),
        ];
        assert_eq!(first_available_device(&multi).map(|d| d.id), Some(3));
    }

    #[test]
    fn command_palette_matches_machines_across_organizations_and_filters_owner_actions() {
        let profile = Profile {
            id: 10,
            name: "alice".into(),
            orgs: vec![
                Org {
                    id: 1,
                    name: "研发组".into(),
                    role: "member".into(),
                    devices: vec![dev(11, "Studio Linux", true, false)],
                    members: vec![],
                },
                Org {
                    id: 2,
                    name: "渲染集群".into(),
                    role: "owner".into(),
                    devices: vec![dev(22, "Render Node", true, true)],
                    members: vec![],
                },
            ],
        };

        let member_all = palette_entries(&profile, 0, "");
        assert!(
            !member_all
                .iter()
                .any(|i| matches!(i, PaletteItem::PairCurrentOrg))
        );
        assert!(
            !member_all
                .iter()
                .any(|i| matches!(i, PaletteItem::InviteCurrentOrg))
        );
        assert!(
            member_all
                .iter()
                .any(|i| matches!(i, PaletteItem::CreateOrg))
        );

        let owner_all = palette_entries(&profile, 1, "");
        assert!(
            owner_all
                .iter()
                .any(|i| matches!(i, PaletteItem::PairCurrentOrg))
        );
        assert!(
            owner_all
                .iter()
                .any(|i| matches!(i, PaletteItem::InviteCurrentOrg))
        );

        let cross_org = palette_entries(&profile, 1, "studio");
        assert!(cross_org.iter().any(
            |item| matches!(item, PaletteItem::Connect { org_index: 0, device, .. } if device.id == 11)
        ));
    }
}
