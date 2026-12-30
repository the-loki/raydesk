use super::device_art::mini_desktop_art;
use crate::{desk::Desk, hub::Action, theme::*, ui::*};
use gpui::{prelude::*, *};
use raydesk_shared::Org;

pub(super) fn device_status_for(
    pal: &Palette,
    online: bool,
    busy: bool,
) -> (&'static str, u32, u32, u32) {
    if !online {
        (
            "离线",
            pal.status_offline_fg,
            pal.status_offline_bg,
            pal.status_offline_border,
        )
    } else if busy {
        (
            "占用中",
            pal.status_warn_fg,
            pal.status_warn_bg,
            pal.status_warn_border,
        )
    } else {
        (
            "空闲",
            pal.status_online_fg,
            pal.status_online_bg,
            pal.status_online_border,
        )
    }
}

fn host_monogram(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    if words.len() >= 2 {
        let a = words[0].chars().next().unwrap_or('R');
        let b = words[1].chars().next().unwrap_or('D');
        if a.is_ascii_alphanumeric() && !b.is_ascii() {
            let prefix: Vec<char> = words[0].chars().take(2).collect();
            if prefix.len() == 2 {
                return prefix.into_iter().flat_map(char::to_uppercase).collect();
            }
        }
        return format!("{}{}", a.to_uppercase(), b.to_uppercase());
    }
    let chars: Vec<char> = name
        .chars()
        .filter(|c| !c.is_whitespace())
        .take(2)
        .collect();
    if chars.is_empty() {
        "RD".into()
    } else {
        chars.into_iter().flat_map(char::to_uppercase).collect()
    }
}

impl Desk {
    pub(super) fn machines(
        &self,
        content: Div,
        org: &Org,
        w: &Window,
        pal: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let owner = org.role.is_owner();
        let id = org.id;
        let selected_idx = self.hub.selected_device_index();
        let cols: u16 = if f32::from(w.viewport_size().width) >= 1020.0 {
            3
        } else {
            2
        };

        let header = row()
            .w_full()
            .flex_none()
            .h(px(48.))
            .px(px(16.))
            .border_b_1()
            .border_color(rgba(pal.border_subtle))
            .justify_between()
            .child(
                row()
                    .gap(px(10.))
                    .child(heading("我的设备", pal))
                    .child(self.org_switcher_pill(org, true, pal, cx)),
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
                    .w(px(92.))
                    .h(px(28.)),
                )
            });

        if org.devices.is_empty() {
            let empty = div()
                .id("devices")
                .flex_1()
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(20.))
                .child(
                    col()
                        .w(px(340.))
                        .p(px(24.))
                        .gap(px(10.))
                        .rounded(px(14.))
                        .bg(rgb(pal.bg_surface_1))
                        .border_1()
                        .border_color(rgba(pal.border_subtle))
                        .shadow(card_shadow())
                        .items_center()
                        .child(
                            div()
                                .size(px(42.))
                                .rounded(px(12.))
                                .bg(rgb(pal.bg_surface_2))
                                .border_1()
                                .border_color(rgba(pal.border_subtle))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon("icon/monitor.svg", 20., pal.accent_text)),
                        )
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(pal.text_primary))
                                .child("暂无已登记被控机"),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(pal.text_secondary))
                                .child(if owner {
                                    "签发一次性配对码并在目标主机登记即可开始控制。"
                                } else {
                                    "请联系组织所有者登记被控机后刷新。"
                                }),
                        )
                        .when(owner, |el| {
                            el.child(
                                studio_button(
                                    "empty-pair-code",
                                    "签发配对码",
                                    Some("icon/plus.svg"),
                                    BtnKind::Primary,
                                    cx,
                                    move |s, w, cx| s.edit(Action::Pair(id), w, cx),
                                )
                                .mt(px(4.))
                                .h(px(32.)),
                            )
                        }),
                );
            return content.child(header).child(empty);
        }

        let mut grid = div()
            .id("devices")
            .w_full()
            .grid()
            .grid_cols(cols)
            .gap(px(12.));

        for (idx, device) in org.devices.iter().enumerate() {
            let d = device.clone();
            let d_stage = d.clone();
            let rename = d.clone();
            let forget = d.clone();
            let connectable = d.online && !d.busy;
            let is_selected = selected_idx == Some(idx);
            let group_name = SharedString::from(format!("card-{idx}"));
            let (status_text, status_fg, status_bg, status_border) =
                device_status_for(pal, d.online, d.busy);
            let monogram = host_monogram(&d.name);

            let stage_bg = if connectable {
                linear_gradient(
                    140.,
                    linear_color_stop(rgb(0x29395c), 0.),
                    linear_color_stop(rgb(0x1e2840), 1.),
                )
            } else if d.online {
                linear_gradient(
                    140.,
                    linear_color_stop(rgb(0x3e3631), 0.),
                    linear_color_stop(rgb(0x22293c), 1.),
                )
            } else {
                linear_gradient(
                    140.,
                    linear_color_stop(rgb(0x2b3244), 0.),
                    linear_color_stop(rgb(0x232a3a), 1.),
                )
            };

            let stage = div()
                .id(("device-stage", d.id as usize))
                .relative()
                .w_full()
                .h(px(108.))
                .overflow_hidden()
                .bg(stage_bg)
                .when(!d.busy, |el| {
                    el.cursor_pointer()
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if let Some(target) = s.hub.request_connect(&d_stage) {
                                s.connect(target, w, cx);
                            }
                            cx.notify();
                        }))
                })
                .child(mini_desktop_art(&d))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .size(px(36.))
                                .rounded(px(10.))
                                .bg(rgba(0x252c3ed1))
                                .border_1()
                                .border_color(rgba(0xffffff2e))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(if d.online {
                                    pal.text_primary
                                } else {
                                    pal.status_offline_fg
                                }))
                                .child(monogram),
                        ),
                )
                .child(
                    row()
                        .absolute()
                        .top(px(8.))
                        .left(px(8.))
                        .gap(px(5.))
                        .h(px(21.))
                        .px(px(8.))
                        .rounded_full()
                        .bg(rgba((status_bg << 8) | 0xe6))
                        .border_1()
                        .border_color(rgb(status_border))
                        .child(div().size(px(5.5)).rounded_full().bg(rgb(status_fg)))
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(status_fg))
                                .child(status_text),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .right(px(8.))
                        .h(px(20.))
                        .px(px(6.))
                        .rounded(px(5.))
                        .bg(rgba(0x212838d1))
                        .border_1()
                        .border_color(rgba(0xffffff1f))
                        .flex()
                        .items_center()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(rgb(pal.text_muted))
                        .child(format!("#{}", d.id)),
                );

            let hover_micro = pal.bg_surface_2;
            let hover_del_bg = pal.danger_ghost_bg;
            let hover_del_fg = pal.danger_ghost_fg;
            let action_btn = if connectable {
                let hover_grad = brand_hover_gradient();
                div()
                    .id(("connect", d.id as usize))
                    .role(Role::Button)
                    .aria_label(format!("连接 {}", d.name))
                    .w(px(58.))
                    .h(px(28.))
                    .rounded_full()
                    .bg(brand_gradient())
                    .border_1()
                    .border_color(rgba(0xffffff24))
                    .shadow(accent_shadow())
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(pal.text_on_accent))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_grad))
                    .child("连接")
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if let Some(target) = s.hub.request_connect(&d) {
                            s.connect(target, w, cx);
                        }
                        cx.notify();
                    }))
            } else if d.busy {
                div()
                    .id(("connect", d.id as usize))
                    .role(Role::Button)
                    .aria_label(format!("{} 占用中", d.name))
                    .w(px(58.))
                    .h(px(28.))
                    .rounded_full()
                    .bg(rgb(pal.bg_surface_2))
                    .border_1()
                    .border_color(rgba(pal.border_subtle))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(pal.text_muted))
                    .child("占用中")
            } else {
                let offline_hover = pal.bg_surface_2;
                div()
                    .id(("connect", d.id as usize))
                    .role(Role::Button)
                    .aria_label(format!("连接 {}", d.name))
                    .w(px(58.))
                    .h(px(28.))
                    .rounded_full()
                    .bg(rgb(pal.bg_surface_2))
                    .border_1()
                    .border_color(rgba(pal.border_subtle))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(pal.text_muted))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(offline_hover)))
                    .child("离线")
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if let Some(target) = s.hub.request_connect(&d) {
                            s.connect(target, w, cx);
                        }
                        cx.notify();
                    }))
            };

            let footer = row()
                .w_full()
                .h(px(48.))
                .px(px(12.))
                .border_t_1()
                .border_color(rgba(pal.border_subtle))
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if device.online {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        }))
                        .truncate()
                        .child(device.name.clone()),
                )
                .child(
                    row()
                        .flex_none()
                        .gap(px(5.))
                        .when(owner, |e| {
                            let group_r = group_name.clone();
                            let group_f = group_name.clone();
                            e.child(
                                div()
                                    .id(("rename", device.id as usize))
                                    .role(Role::Button)
                                    .aria_label(format!("重命名 {}", device.name))
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .opacity(if is_selected { 1.0 } else { 0.0 })
                                    .group_hover(group_r, |s| s.opacity(1.0))
                                    .hover(move |s| s.opacity(1.0).bg(rgb(hover_micro)))
                                    .child(icon("icon/edit.svg", 13., pal.text_secondary))
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        s.edit(Action::Rename(rename.clone()), w, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id(("forget", device.id as usize))
                                    .role(Role::Button)
                                    .aria_label(format!("忘记 {}", device.name))
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .opacity(if is_selected { 1.0 } else { 0.0 })
                                    .group_hover(group_f, |s| s.opacity(1.0))
                                    .hover(move |s| {
                                        s.opacity(1.0)
                                            .bg(rgb(hover_del_bg))
                                            .text_color(rgb(hover_del_fg))
                                    })
                                    .child(icon("icon/trash.svg", 13., pal.text_secondary))
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        s.edit(Action::Forget(forget.clone()), w, cx);
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(action_btn),
                );

            let accent_hover_border = pal.accent_border;
            let card = col()
                .id(("device-card", idx))
                .group(group_name)
                .rounded(px(12.))
                .overflow_hidden()
                .bg(rgb(pal.bg_surface_1))
                .border_1()
                .border_color(if is_selected {
                    rgb(pal.ring_focus)
                } else {
                    rgba(pal.border_subtle)
                })
                .shadow(card_shadow())
                .when(connectable && !is_selected, |el| {
                    el.hover(move |s| s.border_color(rgba(accent_hover_border)))
                })
                .child(stage)
                .child(footer);

            grid = grid.child(card);
        }

        let scroll = div()
            .id("devices-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .px(px(16.))
            .py(px(14.))
            .child(grid);

        content.child(header).child(scroll)
    }
}

#[cfg(test)]
mod tests {
    use super::{device_status_for, host_monogram};
    use crate::theme::palette;

    #[test]
    fn a_device_card_shows_two_initials_and_the_color_of_its_status() {
        assert_eq!(host_monogram("Studio Linux 工作站"), "SL");
        assert_eq!(host_monogram("RTX 渲染节点"), "RT");
        assert_eq!(host_monogram("Render-Node-02"), "RN");
        assert_eq!(host_monogram("Library"), "LI");

        let pal = palette();
        assert_eq!(
            device_status_for(pal, true, false),
            (
                "空闲",
                pal.status_online_fg,
                pal.status_online_bg,
                pal.status_online_border
            )
        );
        assert_eq!(
            device_status_for(pal, true, true),
            (
                "占用中",
                pal.status_warn_fg,
                pal.status_warn_bg,
                pal.status_warn_border
            )
        );
        assert_eq!(
            device_status_for(pal, false, false),
            (
                "离线",
                pal.status_offline_fg,
                pal.status_offline_bg,
                pal.status_offline_border
            )
        );
    }
}
