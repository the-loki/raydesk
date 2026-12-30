use super::devices::device_status_for;
use crate::{
    desk::Desk,
    field::Field,
    hub::{PaletteCommand, PaletteItem},
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use raydesk_shared::Device;

impl Desk {
    pub(crate) fn open_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.hub.is_authenticated() {
            return;
        }
        let query = Field::new_styled(
            "palette.search",
            "palette.search_hint",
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
            Some(PaletteCommand::SwitchLanguage(locale)) => self.switch_language(&locale, cx),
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
                    .child(t!("palette.no_matches")),
            );
        }

        for (idx, entry) in entries.into_iter().enumerate() {
            list = list.child(Self::palette_row(idx, entry, idx == selected, cx));
        }

        let card = col()
            .id("palette-card")
            .role(Role::Dialog)
            .aria_label(t!("palette.title"))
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

    fn palette_row(
        idx: usize,
        entry: PaletteItem,
        selected: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let pal = palette();
        let content = match &entry {
            PaletteItem::Connect {
                org_name, device, ..
            } => Self::palette_device(org_name, device),
            PaletteItem::SwitchOrg { org_name, role, .. } => Self::palette_command(
                "icon/org.svg",
                t!("palette.switch_org", name = org_name),
                if role.is_owner() {
                    t!("members.owner")
                } else {
                    t!("members.member")
                },
            ),
            PaletteItem::PairCurrentOrg => {
                Self::palette_command("icon/plus.svg", t!("devices.add"), t!("code.pairing"))
            }
            PaletteItem::InviteCurrentOrg => {
                Self::palette_command("icon/users.svg", t!("members.invite"), t!("code.invite"))
            }
            PaletteItem::CreateOrg => {
                Self::palette_command("icon/org.svg", t!("org.create"), t!("palette.new"))
            }
            PaletteItem::JoinOrg => {
                Self::palette_command("icon/key.svg", t!("org.join"), t!("code.invite"))
            }
            PaletteItem::OpenSharing => {
                Self::palette_command("icon/cast.svg", t!("sharing.title"), t!("palette.device"))
            }
            PaletteItem::SwitchLanguage(locale) => Self::palette_command(
                "icon/edit.svg",
                t!("language.switch", locale = locale),
                t!("language.name", locale = locale),
            ),
            PaletteItem::ChangePassword => Self::palette_command(
                "icon/shield.svg",
                t!("account.change_password"),
                t!("palette.account"),
            ),
        };
        let sel_bg = pal.bg_surface_3;
        let row_bg = if selected {
            pal.bg_surface_3
        } else {
            pal.bg_hud_solid
        };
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
            .when(selected, |el| {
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
                let cmd = s.hub.execute_palette_item(entry.clone());
                s.finish_palette(cmd, w, cx);
                cx.notify();
            }))
            .child(content)
    }

    fn palette_device(org_name: &str, device: &Device) -> Div {
        let pal = palette();
        let (badge, tone) = device_status_for(device.online, device.busy);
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
                            .child(org_name.to_owned()),
                    )
                    .child(
                        pill(20., 7., tone)
                            .gap(px(4.))
                            .child(dot(5., tone.fg))
                            .child(div().text_size(px(11.)).child(badge)),
                    ),
            )
    }

    fn palette_command(
        ic: &'static str,
        title: impl Into<SharedString>,
        tag: impl Into<SharedString>,
    ) -> Div {
        let pal = palette();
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
                            .child(title.into()),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(pal.text_muted))
                    .child(tag.into()),
            )
    }
}
