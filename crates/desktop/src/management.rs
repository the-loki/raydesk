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
    SwitchOrg {
        org_index: usize,
        org_name: String,
        role: String,
    },
    PairCurrentOrg,
    InviteCurrentOrg,
    CreateOrg,
    JoinOrg,
    OpenSharing,
    ToggleTheme,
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
    if profile.orgs.len() > 1 {
        for (org_index, org) in profile.orgs.iter().enumerate() {
            if org_index == active_org {
                continue;
            }
            let haystack = format!("切换组织 {} org", org.name);
            if fuzzy_match(query, &haystack) {
                items.push(PaletteItem::SwitchOrg {
                    org_index,
                    org_name: org.name.clone(),
                    role: org.role.clone(),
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
            "添加设备 配对码 pair",
            PaletteItem::PairCurrentOrg,
            is_owner,
        ),
        (
            "邀请成员 邀请码 invite",
            PaletteItem::InviteCurrentOrg,
            is_owner,
        ),
        ("创建组织 新建 create org", PaletteItem::CreateOrg, true),
        ("加入组织 邀请码 join org", PaletteItem::JoinOrg, true),
        ("本机共享 被控机 host share", PaletteItem::OpenSharing, true),
        (
            "切换主题 浅色 深色 light dark theme",
            PaletteItem::ToggleTheme,
            true,
        ),
        ("修改密码 账号 password", PaletteItem::ChangePassword, true),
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
            "搜索设备、组织或命令…",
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
                    self.status = "该被控机占用中".into();
                } else {
                    self.status = "该被控机离线".into();
                }
            }
            PaletteItem::SwitchOrg { org_index, .. } => {
                self.org = org_index;
                self.status.clear();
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
            PaletteItem::ToggleTheme => {
                toggle_theme(cx);
            }
            PaletteItem::ChangePassword => self.edit(Action::Password, w, cx),
        }
    }

    pub(crate) fn render_org_menu(&self, cx: &Context<Self>) -> Stateful<Div> {
        let pal = palette(cx);
        let Some((_, profile)) = &self.account else {
            return div().id("org-menu-empty");
        };
        let mut menu = col()
            .id("org-menu-card")
            .role(Role::Menu)
            .aria_label("切换组织")
            .occlude()
            .absolute()
            .top(px(44.))
            .left(px(126.))
            .w(px(212.))
            .p(px(5.))
            .gap(px(2.))
            .rounded(px(8.))
            .bg(rgb(pal.bg_hud_solid))
            .border_1()
            .border_color(rgb(pal.border_strong))
            .shadow(hud_shadow_for(pal.mode))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        for (i, org) in profile.orgs.iter().enumerate() {
            let active = i == self.org;
            let available = org.devices.iter().filter(|d| d.online && !d.busy).count();
            let total = org.devices.len();
            let hover_bg = if active {
                pal.bg_surface_3
            } else {
                pal.bg_surface_2
            };
            menu = menu.child(
                div()
                    .id(("org-opt", i))
                    .role(Role::MenuItem)
                    .aria_label(org.name.clone())
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .cursor_pointer()
                    .bg(rgb(if active {
                        pal.bg_surface_3
                    } else {
                        pal.bg_hud_solid
                    }))
                    .hover(move |s| s.bg(rgb(hover_bg)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.org = i;
                        s.org_menu = false;
                        s.status.clear();
                        cx.notify();
                    }))
                    .child(
                        row()
                            .min_w_0()
                            .flex_1()
                            .gap(px(6.))
                            .child(icon(
                                if active {
                                    "icon/check.svg"
                                } else {
                                    "icon/org.svg"
                                },
                                12.,
                                if active {
                                    pal.accent_primary
                                } else {
                                    pal.text_muted
                                },
                            ))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(rgb(pal.text_primary))
                                    .truncate()
                                    .child(org.name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(10.5))
                            .text_color(rgb(if available > 0 {
                                pal.status_online_fg
                            } else {
                                pal.text_muted
                            }))
                            .child(format!("{available}/{total}")),
                    ),
            );
        }

        let hover_item = pal.bg_surface_2;
        menu = menu
            .child(
                div()
                    .my(px(2.))
                    .w_full()
                    .h(px(1.))
                    .bg(rgb(pal.border_subtle)),
            )
            .child(
                div()
                    .id("org-menu-create")
                    .role(Role::MenuItem)
                    .aria_label("创建组织")
                    .h(px(26.))
                    .px(px(8.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover_item)))
                    .child(icon("icon/plus.svg", 12., pal.accent_primary))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(pal.text_secondary))
                            .child("创建组织"),
                    )
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.org_menu = false;
                        s.edit(Action::Create, w, cx);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("org-menu-join")
                    .role(Role::MenuItem)
                    .aria_label("加入组织")
                    .h(px(26.))
                    .px(px(8.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover_item)))
                    .child(icon("icon/key.svg", 12., pal.text_secondary))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(pal.text_secondary))
                            .child("加入组织"),
                    )
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.org_menu = false;
                        s.edit(Action::Join, w, cx);
                        cx.notify();
                    })),
            );

        div()
            .id("org-menu-backdrop")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.org_menu = false;
                    cx.notify();
                }),
            )
            .child(menu)
    }

    pub(crate) fn render_palette(&self, cx: &Context<Self>) -> Stateful<Div> {
        let pal = palette(cx);
        let (Some(cpal), Some((_, profile))) = (&self.palette, &self.account) else {
            return div().id("palette-empty");
        };
        let query = cpal.query.read(cx).value.clone();
        let entries = palette_entries(profile, self.org, &query);
        let selected = cpal.selected.min(entries.len().saturating_sub(1));

        let mut list = col()
            .id("palette-list")
            .max_h(px(248.))
            .overflow_y_scroll()
            .gap(px(2.));

        if entries.is_empty() {
            list = list.child(
                div()
                    .py(px(14.))
                    .flex()
                    .justify_center()
                    .text_size(px(11.5))
                    .text_color(rgb(pal.text_muted))
                    .child("无匹配项"),
            );
        }

        for (idx, entry) in entries.into_iter().enumerate() {
            let is_sel = idx == selected;
            let choice = entry.clone();
            let row_el = match entry {
                PaletteItem::Connect {
                    org_name, device, ..
                } => {
                    let (badge, fg_col, bg_col, border_col) =
                        device_status_for(&pal, device.online, device.busy);
                    row()
                        .justify_between()
                        .w_full()
                        .child(
                            row()
                                .gap(px(7.))
                                .min_w_0()
                                .child(icon(
                                    "icon/monitor.svg",
                                    13.,
                                    if device.online && !device.busy {
                                        pal.status_online_fg
                                    } else {
                                        pal.text_muted
                                    },
                                ))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(pal.text_primary))
                                        .truncate()
                                        .child(device.name.clone()),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(10.5))
                                        .text_color(rgb(pal.text_muted))
                                        .child(format!("#{}", device.id)),
                                ),
                        )
                        .child(
                            row()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgb(pal.text_muted))
                                        .child(org_name),
                                )
                                .child(
                                    row()
                                        .gap(px(4.))
                                        .h(px(18.))
                                        .px(px(6.))
                                        .rounded_full()
                                        .bg(rgb(bg_col))
                                        .border_1()
                                        .border_color(rgb(border_col))
                                        .child(div().size(px(4.5)).rounded_full().bg(rgb(fg_col)))
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(rgb(fg_col))
                                                .child(badge),
                                        ),
                                ),
                        )
                }
                PaletteItem::SwitchOrg { org_name, role, .. } => row()
                    .justify_between()
                    .w_full()
                    .child(
                        row()
                            .gap(px(7.))
                            .child(icon("icon/org.svg", 13., pal.accent_primary))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(pal.text_primary))
                                    .child(format!("切换至 {org_name}")),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(pal.text_muted))
                            .child(if role == "owner" {
                                "所有者"
                            } else {
                                "成员"
                            }),
                    ),
                other => {
                    let (ic, title, tag) = match other {
                        PaletteItem::PairCurrentOrg => ("icon/plus.svg", "添加设备", "配对码"),
                        PaletteItem::InviteCurrentOrg => ("icon/users.svg", "邀请成员", "邀请码"),
                        PaletteItem::CreateOrg => ("icon/org.svg", "创建组织", "新建"),
                        PaletteItem::JoinOrg => ("icon/key.svg", "加入组织", "邀请码"),
                        PaletteItem::OpenSharing => ("icon/cast.svg", "本机共享", "被控机"),
                        PaletteItem::ToggleTheme => (
                            pal.mode.toggle_icon(),
                            "切换主题",
                            if pal.mode == ThemeMode::Light {
                                "深色"
                            } else {
                                "浅色"
                            },
                        ),
                        PaletteItem::ChangePassword => ("icon/shield.svg", "修改密码", "账号"),
                        PaletteItem::Connect { .. } | PaletteItem::SwitchOrg { .. } => {
                            unreachable!()
                        }
                    };
                    row()
                        .justify_between()
                        .w_full()
                        .child(
                            row()
                                .gap(px(7.))
                                .child(icon(ic, 13., pal.accent_primary))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(pal.text_primary))
                                        .child(title),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgb(pal.text_muted))
                                .child(tag),
                        )
                }
            };

            let sel_bg = pal.bg_surface_3;
            let row_bg = if is_sel {
                pal.bg_surface_3
            } else {
                pal.bg_hud_solid
            };
            list = list.child(
                div()
                    .id(("pal-item", idx))
                    .role(Role::ListBoxOption)
                    .px(px(8.))
                    .h(px(28.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .bg(rgb(row_bg))
                    .hover(move |s| s.bg(rgb(sel_bg)))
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
            .w(px(420.))
            .p(px(8.))
            .gap(px(6.))
            .rounded(px(10.))
            .bg(rgb(pal.bg_hud_solid))
            .border_1()
            .border_color(rgb(pal.border_strong))
            .shadow(hud_shadow_for(pal.mode))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                row()
                    .px(px(4.))
                    .gap(px(6.))
                    .child(icon("icon/search.svg", 13., pal.text_secondary))
                    .child(div().flex_1().child(cpal.query.clone()))
                    .child(
                        div()
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .bg(rgb(pal.bg_surface_2))
                            .border_1()
                            .border_color(rgb(pal.border_subtle))
                            .font_family(FONT_MONO)
                            .text_size(px(10.))
                            .text_color(rgb(pal.text_muted))
                            .child("ESC"),
                    ),
            )
            .child(div().w_full().h(px(1.)).bg(rgb(pal.border_subtle)))
            .child(list);

        div()
            .id("palette-scrim")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .pt(px(52.))
            .flex()
            .items_start()
            .justify_center()
            .bg(rgba(pal.bg_scrim))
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
        self.org_menu = false;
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
            self.status = "已复制".into();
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
                                s.status = "操作已完成".into()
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
        let pal = palette(cx);
        let share_dot = self.sharing.rail_dot(&pal);
        let avatar_char = p
            .name
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "R".into());

        let rail_icon_btn =
            |id: &'static str,
             label_str: &'static str,
             ic: &'static str,
             active: bool,
             dot: Option<u32>,
             action: fn(&mut Desk, &mut Window, &mut Context<Desk>)| {
                let hover_bg = pal.bg_surface_2_hover;
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(label_str)
                    .relative()
                    .size(px(32.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(active, |el| {
                        el.bg(rgb(pal.bg_surface_1))
                            .border_1()
                            .border_color(rgb(pal.border_strong))
                    })
                    .when(!active, |el| el.hover(move |s| s.bg(rgb(hover_bg))))
                    .child(icon(
                        ic,
                        13.,
                        if active {
                            pal.accent_primary
                        } else {
                            pal.text_secondary
                        },
                    ))
                    .when_some(dot, |el, dot_col| {
                        el.child(
                            div()
                                .absolute()
                                .top(px(5.))
                                .right(px(5.))
                                .size(px(5.))
                                .rounded_full()
                                .bg(rgb(dot_col)),
                        )
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.org_menu = false;
                        action(s, w, cx);
                        cx.notify();
                    }))
            };

        let bottom_icon_btn =
            |id: &'static str,
             label_str: &'static str,
             ic: &'static str,
             h_px: f32,
             action: fn(&mut Desk, &mut Window, &mut Context<Desk>)| {
                let hover_bg = pal.bg_surface_2_hover;
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(label_str)
                    .w(px(30.))
                    .h(px(h_px))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover_bg)))
                    .child(icon(ic, 13., pal.text_secondary))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.org_menu = false;
                        action(s, w, cx);
                        cx.notify();
                    }))
            };

        let side = col()
            .w(px(RAIL_WIDTH))
            .h_full()
            .py(px(10.))
            .border_r_1()
            .border_color(rgb(pal.border_subtle))
            .bg(rgb(pal.bg_rail))
            .items_center()
            .justify_between()
            .child(
                col()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .mb(px(4.))
                            .size(px(24.))
                            .rounded(px(6.))
                            .bg(rgb(pal.accent_primary))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("icon/logo.svg", 13., pal.text_on_accent)),
                    )
                    .child(rail_icon_btn(
                        "devices-tab",
                        "我的设备",
                        "icon/monitor.svg",
                        !self.management,
                        None,
                        |s, _, _| {
                            s.management = false;
                            s.status.clear();
                        },
                    ))
                    .child(rail_icon_btn(
                        "org-tab",
                        "组织管理",
                        "icon/users.svg",
                        self.management,
                        None,
                        |s, _, _| {
                            s.management = true;
                            s.status.clear();
                        },
                    ))
                    .child(rail_icon_btn(
                        "host-rail",
                        "本机共享",
                        "icon/cast.svg",
                        false,
                        share_dot,
                        Self::open_sharing,
                    ))
                    .child(rail_icon_btn(
                        "palette-trigger",
                        "快速命令",
                        "icon/search.svg",
                        false,
                        None,
                        Self::open_palette,
                    )),
            )
            .child(
                col()
                    .items_center()
                    .gap(px(6.))
                    .child(bottom_icon_btn(
                        "rail-theme",
                        "切换主题",
                        pal.mode.toggle_icon(),
                        30.,
                        |_, _, cx| {
                            toggle_theme(cx);
                        },
                    ))
                    .child(bottom_icon_btn(
                        "password",
                        "修改密码",
                        "icon/key.svg",
                        30.,
                        |s, w, cx| s.edit(Action::Password, w, cx),
                    ))
                    .child(
                        div()
                            .id("account-avatar")
                            .aria_label(p.name.clone())
                            .size(px(22.))
                            .rounded_full()
                            .bg(rgb(pal.bg_surface_3))
                            .border_1()
                            .border_color(rgb(pal.border_strong))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(pal.accent_text))
                            .child(avatar_char),
                    )
                    .child(bottom_icon_btn(
                        "logout",
                        "退出",
                        "icon/logout.svg",
                        28.,
                        Self::logout,
                    )),
            );

        let mut content = col()
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(16.))
            .py(px(12.))
            .bg(rgb(pal.bg_app));
        if let Some(org) = p.orgs.get(self.org) {
            content = if self.management {
                self.members(content, org, &pal, cx)
            } else {
                self.machines(content, org, &pal, cx)
            };
        }
        if !self.status.is_empty() && self.dialog.is_none() {
            content = content.child(
                div()
                    .mt(px(6.))
                    .text_size(px(11.5))
                    .text_color(rgb(pal.text_secondary))
                    .child(self.status.clone()),
            );
        }
        row()
            .size_full()
            .gap(px(0.))
            .bg(rgb(pal.bg_app))
            .child(side)
            .child(content)
    }

    fn org_switcher_pill(
        &self,
        org_name: &str,
        pal: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let hover_bg = pal.bg_surface_2;
        div()
            .id("org-switcher")
            .role(Role::Button)
            .aria_label("切换组织")
            .h(px(24.))
            .px(px(8.))
            .rounded(px(6.))
            .bg(rgb(pal.bg_surface_1))
            .border_1()
            .border_color(rgb(if self.org_menu {
                pal.accent_primary
            } else {
                pal.border_strong
            }))
            .flex()
            .items_center()
            .gap(px(5.))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(hover_bg)))
            .on_click(cx.listener(|s, _, _, cx| {
                s.org_menu = !s.org_menu;
                cx.notify();
            }))
            .child(icon("icon/org.svg", 12., pal.accent_text))
            .child(
                div()
                    .max_w(px(136.))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(pal.text_primary))
                    .truncate()
                    .child(org_name.to_owned()),
            )
            .child(icon("icon/chevron-down.svg", 10., pal.text_muted))
    }

    fn machines(&self, content: Div, org: &Org, pal: &Palette, cx: &Context<Self>) -> Div {
        let owner = org.role == "owner";
        let id = org.id;
        let idle_count = org.devices.iter().filter(|d| d.online && !d.busy).count();
        let busy_count = org.devices.iter().filter(|d| d.online && d.busy).count();
        let offline_count = org.devices.iter().filter(|d| !d.online).count();

        let count_pill = |text: String, fg: u32, bg: u32, border: u32| {
            row()
                .gap(px(4.))
                .px(px(6.))
                .h(px(19.))
                .rounded_full()
                .bg(rgb(bg))
                .border_1()
                .border_color(rgb(border))
                .child(div().size(px(4.5)).rounded_full().bg(rgb(fg)))
                .child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(fg))
                        .child(text),
                )
        };

        let header = row()
            .h(px(38.))
            .justify_between()
            .child(
                row()
                    .gap(px(8.))
                    .child(heading("我的设备", pal))
                    .child(self.org_switcher_pill(&org.name, pal, cx))
                    .child(count_pill(
                        format!("{idle_count} 空闲"),
                        pal.status_online_fg,
                        pal.status_online_bg,
                        pal.status_online_border,
                    ))
                    .when(busy_count > 0, |el| {
                        el.child(count_pill(
                            format!("{busy_count} 占用"),
                            pal.status_warn_fg,
                            pal.status_warn_bg,
                            pal.status_warn_border,
                        ))
                    })
                    .child(count_pill(
                        format!("{offline_count} 离线"),
                        pal.status_offline_fg,
                        pal.status_offline_bg,
                        pal.status_offline_border,
                    )),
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
                    .w(px(84.))
                    .h(px(26.))
                    .rounded(px(6.)),
                )
            });

        if org.devices.is_empty() {
            let empty = row()
                .id("devices")
                .mt(px(8.))
                .h(px(64.))
                .rounded(px(8.))
                .bg(rgb(pal.bg_surface_1))
                .border_1()
                .border_color(rgb(pal.border_subtle))
                .justify_center()
                .gap(px(8.))
                .child(icon("icon/monitor.svg", 14., pal.text_muted))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(pal.text_muted))
                        .child("暂无被控机"),
                );
            return content.child(header).child(empty);
        }

        let mut sheet = col()
            .id("devices")
            .mt(px(8.))
            .rounded(px(8.))
            .bg(rgb(pal.bg_surface_1))
            .border_1()
            .border_color(rgb(pal.border_subtle))
            .overflow_y_scroll();

        for (idx, device) in org.devices.iter().enumerate() {
            let d = device.clone();
            let rename = d.clone();
            let forget = d.clone();
            let connectable = d.online && !d.busy;
            let (status_text, status_fg, status_bg, status_border) =
                device_status_for(pal, d.online, d.busy);
            let row_hover = pal.bg_surface_2;
            let tile = row()
                .h(px(42.))
                .px(px(10.))
                .when(idx > 0, |el| {
                    el.border_t_1().border_color(rgb(pal.border_subtle))
                })
                .hover(move |s| s.bg(rgb(row_hover)))
                .justify_between()
                .gap(px(8.))
                .child(
                    row()
                        .min_w_0()
                        .flex_1()
                        .gap(px(9.))
                        .child(
                            div()
                                .size(px(24.))
                                .rounded(px(5.))
                                .bg(rgb(if connectable {
                                    pal.status_online_bg
                                } else if d.online {
                                    pal.status_warn_bg
                                } else {
                                    pal.bg_surface_2
                                }))
                                .border_1()
                                .border_color(rgb(if connectable {
                                    pal.status_online_border
                                } else if d.online {
                                    pal.status_warn_border
                                } else {
                                    pal.border_subtle
                                }))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(
                                    "icon/monitor.svg",
                                    13.,
                                    if connectable {
                                        pal.status_online_fg
                                    } else if d.online {
                                        pal.status_warn_fg
                                    } else {
                                        pal.text_muted
                                    },
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(pal.text_primary))
                                .truncate()
                                .child(d.name.clone()),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.5))
                                .text_color(rgb(pal.text_muted))
                                .child(format!("#{}", d.id)),
                        ),
                )
                .child(
                    row()
                        .gap(px(8.))
                        .child(
                            row()
                                .gap(px(4.))
                                .h(px(19.))
                                .px(px(7.))
                                .rounded_full()
                                .bg(rgb(status_bg))
                                .border_1()
                                .border_color(rgb(status_border))
                                .child(div().size(px(4.5)).rounded_full().bg(rgb(status_fg)))
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(status_fg))
                                        .child(status_text),
                                ),
                        )
                        .child(
                            row()
                                .gap(px(5.))
                                .when(owner, |e| {
                                    e.child(
                                        studio_button(
                                            ("rename", d.id as usize),
                                            "重命名",
                                            None,
                                            BtnKind::Secondary,
                                            cx,
                                            move |s, w, cx| {
                                                s.edit(Action::Rename(rename.clone()), w, cx)
                                            },
                                        )
                                        .w(px(52.))
                                        .h(px(24.))
                                        .px(px(6.))
                                        .text_size(px(11.)),
                                    )
                                    .child(
                                        studio_button(
                                            ("forget", d.id as usize),
                                            "忘记",
                                            None,
                                            BtnKind::DangerSubtle,
                                            cx,
                                            move |s, w, cx| {
                                                s.edit(Action::Forget(forget.clone()), w, cx)
                                            },
                                        )
                                        .w(px(46.))
                                        .h(px(24.))
                                        .px(px(6.))
                                        .text_size(px(11.)),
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
                                    .w(px(54.))
                                    .h(px(25.))
                                    .px(px(6.)),
                                ),
                        ),
                );
            sheet = sheet.child(tile);
        }

        content.child(header).child(sheet)
    }

    fn members(&self, content: Div, org: &Org, pal: &Palette, cx: &Context<Self>) -> Div {
        let id = org.id;
        let owner = org.role == "owner";
        let header = row()
            .h(px(38.))
            .justify_between()
            .child(
                row()
                    .gap(px(8.))
                    .child(heading("组织管理", pal))
                    .child(self.org_switcher_pill(&org.name, pal, cx)),
            )
            .child(
                row()
                    .gap(px(6.))
                    .child(
                        studio_button(
                            "create",
                            "创建组织",
                            Some("icon/plus.svg"),
                            BtnKind::Secondary,
                            cx,
                            |s, w, cx| s.edit(Action::Create, w, cx),
                        )
                        .w(px(82.))
                        .h(px(26.)),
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
                        .w(px(82.))
                        .h(px(26.)),
                    ),
            );

        let org_card = row()
            .mt(px(8.))
            .h(px(48.))
            .px(px(12.))
            .rounded(px(8.))
            .bg(rgb(pal.bg_surface_1))
            .border_1()
            .border_color(rgb(pal.border_subtle))
            .justify_between()
            .child(
                row()
                    .gap(px(8.))
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(pal.text_primary))
                            .truncate()
                            .child(org.name.clone()),
                    )
                    .child(
                        div()
                            .h(px(19.))
                            .px(px(7.))
                            .rounded_full()
                            .bg(rgb(if owner {
                                pal.bg_surface_3
                            } else {
                                pal.bg_surface_2
                            }))
                            .flex()
                            .items_center()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if owner {
                                pal.accent_text
                            } else {
                                pal.text_secondary
                            }))
                            .child(if owner { "所有者" } else { "成员" }),
                    ),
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
                    .w(px(82.))
                    .h(px(26.)),
                )
            });

        if !owner {
            let boundary = row()
                .mt(px(8.))
                .h(px(40.))
                .px(px(12.))
                .rounded(px(8.))
                .bg(rgb(pal.bg_surface_1))
                .border_1()
                .border_color(rgb(pal.border_subtle))
                .gap(px(7.))
                .child(icon("icon/shield.svg", 13., pal.accent_text))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(pal.text_secondary))
                        .child("普通成员 · 可连接本组织在线被控机"),
                );
            return content.child(header).child(org_card).child(boundary);
        }

        let mut sheet = col()
            .id("members")
            .mt(px(8.))
            .rounded(px(8.))
            .bg(rgb(pal.bg_surface_1))
            .border_1()
            .border_color(rgb(pal.border_subtle))
            .overflow_y_scroll();

        for (idx, member) in org.members.iter().enumerate() {
            let name = member.name.clone();
            let member_id = member.id;
            let is_member_owner = member.role == "owner";
            let removable = owner && !is_member_owner;
            let initial = name
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "U".into());
            sheet = sheet.child(
                row()
                    .h(px(38.))
                    .px(px(10.))
                    .when(idx > 0, |el| {
                        el.border_t_1().border_color(rgb(pal.border_subtle))
                    })
                    .justify_between()
                    .child(
                        row()
                            .gap(px(8.))
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .size(px(22.))
                                    .rounded_full()
                                    .bg(rgb(pal.bg_surface_3))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(pal.accent_text))
                                    .child(initial),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(pal.text_primary))
                                    .truncate()
                                    .child(name.clone()),
                            ),
                    )
                    .child(
                        row()
                            .gap(px(8.))
                            .child(
                                div()
                                    .h(px(18.))
                                    .px(px(6.))
                                    .rounded_full()
                                    .bg(rgb(pal.bg_surface_2))
                                    .flex()
                                    .items_center()
                                    .text_size(px(10.5))
                                    .text_color(rgb(if is_member_owner {
                                        pal.accent_text
                                    } else {
                                        pal.text_secondary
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
                                    .w(px(48.))
                                    .h(px(24.))
                                    .px(px(6.))
                                    .text_size(px(11.)),
                                )
                            }),
                    ),
            );
        }

        content.child(header).child(org_card).child(sheet)
    }
}

impl Dialog {
    pub(super) fn render(
        &self,
        status: &str,
        busy: bool,
        org_name: &str,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let pal = palette(cx);
        let is_destructive = matches!(self.action, Action::Remove { .. } | Action::Forget(_));
        let (title, destructive_target, confirm) = match &self.action {
            Action::Password => ("修改密码", None, "保存"),
            Action::Create => ("创建组织", None, "创建"),
            Action::Join => ("加入组织", None, "加入"),
            Action::Rename(_) => ("重命名设备", None, "保存"),
            Action::Forget(d) => (
                "忘记设备",
                Some(format!("确定移除「{}」？", d.name)),
                "忘记",
            ),
            Action::Remove { name, .. } => (
                "移除成员",
                Some(format!("确定移除成员「{name}」？")),
                "移除",
            ),
            Action::Invite(_) => ("邀请成员", None, "重新生成"),
            Action::Pair(_) => ("添加设备", None, "重新生成"),
        };

        let mut card = col()
            .id("modal-card")
            .role(Role::Dialog)
            .aria_label(title)
            .w(px(356.))
            .p(px(14.))
            .gap(px(10.))
            .rounded(px(10.))
            .bg(rgb(pal.bg_hud_solid))
            .border_1()
            .border_color(rgb(pal.border_strong))
            .shadow(hud_shadow_for(pal.mode))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                row()
                    .h(px(20.))
                    .justify_between()
                    .child(heading(title, &pal))
                    .when(
                        matches!(self.action, Action::Pair(_) | Action::Invite(_)),
                        |el| {
                            el.child(
                                row()
                                    .gap(px(5.))
                                    .child(
                                        div()
                                            .h(px(18.))
                                            .px(px(6.))
                                            .rounded_full()
                                            .bg(rgb(pal.bg_surface_3))
                                            .flex()
                                            .items_center()
                                            .text_size(px(10.5))
                                            .text_color(rgb(pal.accent_text))
                                            .child(org_name.to_owned()),
                                    )
                                    .child(
                                        div()
                                            .h(px(18.))
                                            .px(px(6.))
                                            .rounded_full()
                                            .bg(rgb(pal.status_warn_bg))
                                            .border_1()
                                            .border_color(rgb(pal.status_warn_border))
                                            .flex()
                                            .items_center()
                                            .text_size(px(10.5))
                                            .text_color(rgb(pal.status_warn_fg))
                                            .child("10m 有效"),
                                    ),
                            )
                        },
                    ),
            );

        if let Some(target_text) = destructive_target {
            card = card.child(
                div()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .text_color(rgb(pal.text_secondary))
                    .child(target_text),
            );
        }

        for input in &self.fields {
            card = card.child(input.clone());
        }

        if let Some(code) = &self.code {
            card = card.child(
                div()
                    .px(px(8.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .bg(rgb(pal.bg_surface_2))
                    .border_1()
                    .border_color(rgb(pal.border_strong))
                    .font_family(FONT_MONO)
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(pal.text_primary))
                    .child(code.clone()),
            );
        }

        if !status.is_empty() {
            let copied = status.contains("已复制");
            card = card.child(
                div()
                    .id("modal-alert")
                    .role(Role::Alert)
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(5.))
                    .bg(rgb(if copied {
                        pal.status_online_bg
                    } else {
                        pal.danger_ghost_bg
                    }))
                    .border_1()
                    .border_color(rgb(if copied {
                        pal.status_online_border
                    } else {
                        pal.danger_ghost_border
                    }))
                    .text_size(px(11.5))
                    .text_color(rgb(if copied {
                        pal.status_online_fg
                    } else {
                        pal.danger_ghost_fg
                    }))
                    .child(status.to_owned()),
            );
        }

        let buttons = row()
            .h(px(26.))
            .justify_end()
            .gap(px(6.))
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
                .w(px(56.))
                .h(px(26.)),
            )
            .child(if self.code.is_some() {
                studio_button(
                    "copy",
                    "复制",
                    Some("icon/clipboard.svg"),
                    BtnKind::Primary,
                    cx,
                    Desk::copy_code,
                )
                .w(px(68.))
                .h(px(26.))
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
                .w(px(64.))
                .h(px(26.))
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
            .bg(rgba(pal.bg_scrim))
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
    fn command_palette_matches_machines_org_switches_theme_and_owner_actions() {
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
                .any(|i| matches!(i, PaletteItem::ToggleTheme))
        );
        assert!(
            member_all
                .iter()
                .any(|i| matches!(i, PaletteItem::SwitchOrg { org_index: 1, .. }))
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
