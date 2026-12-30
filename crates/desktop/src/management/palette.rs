use super::devices::device_status_for;
use crate::{
    desk::Desk,
    field::Field,
    hub::{PaletteCommand, PaletteItem},
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};

impl Desk {
    pub(crate) fn open_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.hub.is_authenticated() {
            return;
        }
        let query = Field::new_styled(
            "命令搜索",
            "搜索被控机、组织或命令…",
            String::new(),
            false,
            false,
            true,
            cx,
        );
        cx.observe(&query, |desk, field, cx| {
            let next = field.read(cx).value.clone();
            if desk.hub.set_palette_query(next) {
                cx.notify();
            }
        })
        .detach();
        query.read(cx).focus_handle().focus(w, cx);
        self.overlay_fields = vec![query];
        self.hub.open_palette();
    }

    fn close_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay();
        self.focus.focus(w, cx);
    }

    pub(crate) fn palette_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        match k.key.as_str() {
            "escape" => self.close_palette(w, cx),
            "k" if k.modifiers.control || k.modifiers.platform => self.close_palette(w, cx),
            "up" => {
                self.hub.move_palette(-1);
                w.prevent_default();
            }
            "down" | "tab" => {
                self.hub.move_palette(1);
                w.prevent_default();
            }
            "enter" => {
                let cmd = self.hub.execute_palette_selection();
                self.finish_palette(cmd, w, cx);
            }
            _ => return,
        }
        cx.notify();
    }

    fn finish_palette(
        &mut self,
        cmd: Option<PaletteCommand>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_palette(w, cx);
        match cmd {
            Some(PaletteCommand::Connect(device)) => self.connect(device, w, cx),
            Some(PaletteCommand::OpenDialog(action)) => self.edit(action, w, cx),
            Some(PaletteCommand::OpenSharing) => self.open_sharing(w, cx),
            None => {}
        }
    }

    pub(crate) fn render_palette(&self, cx: &Context<Self>) -> Stateful<Div> {
        let pal = palette();
        let (Some((entries, selected)), Some(query_field)) = (
            self.hub.palette_view(),
            self.overlay_fields.first().cloned(),
        ) else {
            return div().id("palette-empty");
        };

        let mut list = col()
            .id("palette-list")
            .max_h(px(252.))
            .overflow_y_scroll()
            .gap(px(2.));

        if entries.is_empty() {
            list = list.child(
                div()
                    .py(px(16.))
                    .flex()
                    .justify_center()
                    .text_size(px(12.))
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
                        device_status_for(pal, device.online, device.busy);
                    row()
                        .justify_between()
                        .w_full()
                        .child(
                            row()
                                .gap(px(8.))
                                .min_w_0()
                                .child(icon(
                                    "icon/monitor.svg",
                                    13.5,
                                    if device.online && !device.busy {
                                        pal.status_online_fg
                                    } else {
                                        pal.text_muted
                                    },
                                ))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(pal.text_primary))
                                        .truncate()
                                        .child(device.name.clone()),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(11.))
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
                                        .h(px(20.))
                                        .px(px(7.))
                                        .rounded_full()
                                        .bg(rgb(bg_col))
                                        .border_1()
                                        .border_color(rgb(border_col))
                                        .child(div().size(px(5.)).rounded_full().bg(rgb(fg_col)))
                                        .child(
                                            div()
                                                .text_size(px(11.))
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
                            .gap(px(8.))
                            .child(icon("icon/org.svg", 13.5, pal.accent_text))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(pal.text_primary))
                                    .child(format!("切换至 {org_name}")),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(pal.text_muted))
                            .child(if role.is_owner() {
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
                                .gap(px(8.))
                                .child(icon(ic, 13.5, pal.accent_text))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(rgb(pal.text_primary))
                                        .child(title),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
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
                    .relative()
                    .px(px(10.))
                    .h(px(32.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .bg(rgb(row_bg))
                    .hover(move |s| s.bg(rgb(sel_bg)))
                    .when(is_sel, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(6.))
                                .w(px(2.5))
                                .h(px(20.))
                                .rounded_full()
                                .bg(rgb(pal.ring_focus)),
                        )
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let cmd = s.hub.execute_palette_item(choice.clone());
                        s.finish_palette(cmd, w, cx);
                        cx.notify();
                    }))
                    .child(row_el),
            );
        }

        let card = col()
            .id("palette-card")
            .role(Role::Dialog)
            .aria_label("快速命令面板")
            .w(px(432.))
            .p(px(10.))
            .gap(px(8.))
            .rounded(px(14.))
            .bg(rgb(pal.bg_hud_solid))
            .border_1()
            .border_color(rgba(pal.border_strong))
            .shadow(hud_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                row()
                    .px(px(4.))
                    .gap(px(8.))
                    .child(icon("icon/search.svg", 14., pal.text_secondary))
                    .child(div().flex_1().child(query_field))
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(5.))
                            .bg(rgb(pal.bg_surface_2))
                            .border_1()
                            .border_color(rgba(pal.border_subtle))
                            .font_family(FONT_MONO)
                            .text_size(px(11.))
                            .text_color(rgb(pal.text_muted))
                            .child("ESC"),
                    ),
            )
            .child(div().w_full().h(px(1.)).bg(rgba(pal.border_subtle)))
            .child(list);

        div()
            .id("palette-scrim")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .pt(px(56.))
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
}
