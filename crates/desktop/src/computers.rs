//! The computers on the first page: those of the account and those that were reached by number.

use crate::{
    desk::{Desk, Page},
    hub::{Action, Overlay},
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use raydesk_client::settings::Recent;
use raydesk_shared::{Device, Profile};
use std::{collections::HashMap, sync::Arc};

const GAP: f32 = 14.;
const NARROWEST: f32 = 210.;
const PICTURE_HEIGHT: f32 = 104.;

/// The last picture of each computer, kept for as long as the program runs.
pub(crate) type LastPictures = HashMap<i64, Arc<RenderImage>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// The computer that this program runs on.
    Here,
    Online,
    Busy,
    Offline,
    /// Reached by its number. Only calling it tells more.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Computer {
    pub device: Device,
    pub state: State,
    /// Named only when the account belongs to several.
    pub organization: Option<String>,
    /// Whether this account may rename it and take it out.
    pub managed: bool,
}

/// Everything that the first page offers. Those that are offline come last, the others keep their
/// place, so that nobody clicks on the wrong one when somebody starts to use a computer.
pub(crate) fn computers(
    profile: Option<&Profile>,
    recent: &[Recent],
    here: Option<i64>,
) -> Vec<Computer> {
    let organizations = profile.map_or(&[][..], |profile| &profile.orgs);
    let several = organizations.len() > 1;
    let mut all: Vec<_> = organizations
        .iter()
        .flat_map(|org| {
            org.devices.iter().map(move |device| Computer {
                state: match device {
                    device if here == Some(device.id) => State::Here,
                    Device { busy: true, .. } => State::Busy,
                    Device { online: true, .. } => State::Online,
                    _ => State::Offline,
                },
                device: device.clone(),
                organization: several.then(|| org.name.clone()),
                managed: org.role.is_owner(),
            })
        })
        .collect();
    for known in recent {
        if all.iter().all(|listed| listed.device.id != known.id) {
            all.push(Computer {
                device: Device {
                    id: known.id,
                    name: known.name.clone(),
                    online: true,
                    busy: false,
                    own: false,
                },
                state: State::Unknown,
                organization: None,
                managed: false,
            });
        }
    }
    all.sort_by_key(|computer| computer.state == State::Offline);
    all
}

/// What the text over the numbers looks for among the names, if it is not a number itself.
pub(crate) fn name_part(typed: &str) -> Option<&str> {
    let typed = typed.trim();
    let is_number = |c: char| c.is_ascii_digit() || c == ' ' || c == '-';
    (!typed.chars().all(is_number)).then_some(typed)
}

pub(crate) fn is_named(computer: &Computer, part: &str) -> bool {
    let name = computer.device.name.to_lowercase();
    name.contains(&part.to_lowercase())
}

impl Desk {
    pub(crate) fn computers(&self) -> Vec<Computer> {
        computers(
            self.hub.profile(),
            &self.settings.recent,
            self.sharing.number(),
        )
    }

    pub(crate) fn computer_section(&self, w: &Window, cx: &Context<Self>) -> Div {
        let mut all = self.computers();
        let none = all.is_empty();
        if let Some(part) = name_part(&self.dial.read(cx).value) {
            all.retain(|computer| is_named(computer, part));
        }
        let room = f32::from(w.viewport_size().width) - RAIL_WIDTH - 2. * PAGE_MARGIN;
        let columns = (room.min(PAGE_MAX_WIDTH) + GAP) / (NARROWEST + GAP);
        let signed_in = self.hub.is_authenticated();
        col()
            .pt(px(22.))
            .gap(px(10.))
            .child(
                row()
                    .justify_between()
                    .child(section_title(t!("home.list")))
                    .when(signed_in && !none, |el| {
                        el.child(text_link("add", t!("home.add"), cx, Self::add_computer))
                    }),
            )
            .child(if none {
                Self::no_computers(signed_in, cx)
            } else {
                div()
                    .grid()
                    .grid_cols(columns.max(1.) as u16)
                    .gap(px(GAP))
                    .children(all.iter().map(|computer| self.computer_card(computer, cx)))
            })
    }

    /// Takes this computer in first, because only a program with a window can offer that.
    fn add_computer(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let action = match self.owned_org().map(|org| org.id) {
            Some(org) if !self.can_adopt() => Action::Pair(org),
            _ => Action::Adopt,
        };
        self.edit(action, w, cx);
    }

    fn no_computers(signed_in: bool, cx: &Context<Self>) -> Div {
        let pal = palette();
        let (note, step) = if signed_in {
            (
                t!("home.empty_signed_in"),
                button("add", t!("home.add"), Look::Plain, cx, Self::add_computer),
            )
        } else {
            (
                t!("home.empty_note"),
                button(
                    "sign-in",
                    t!("home.sign_in"),
                    Look::Plain,
                    cx,
                    |s, w, cx| s.show_page(Page::Login, w, cx),
                ),
            )
        };
        panel()
            .flex_row()
            .items_center()
            .gap(px(24.))
            .px(px(16.))
            .py(px(14.))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(text(13., pal.ink, t!("home.empty")).line_height(px(18.)))
                    .child(text(12., pal.ink_faint, note).line_height(px(17.))),
            )
            .child(step)
    }

    fn computer_card(&self, computer: &Computer, cx: &Context<Self>) -> Stateful<Div> {
        let pal = palette();
        let id = computer.device.id;
        let calls = matches!(computer.state, State::Online | State::Unknown);
        let name = computer.device.name.clone();
        let detail = computer
            .organization
            .clone()
            .unwrap_or_else(|| spaced_number(id));
        let picture = div()
            .id("picture")
            .w_full()
            .h(px(PICTURE_HEIGHT))
            .overflow_hidden()
            .rounded_t(px(8.))
            .border_b_1()
            .border_color(rgba(pal.line))
            .bg(rgb(pal.picture))
            .child(match self.pictures.get(&id) {
                // As wide as the card. What does not fit is cut off at the bottom.
                Some(last) => {
                    let size = last.size(0);
                    div()
                        .w_full()
                        .min_h_full()
                        .aspect_ratio(size.width.0 as f32 / size.height.0.max(1) as f32)
                        .child(
                            img(last.clone())
                                .size_full()
                                .rounded_t(px(8.))
                                .object_fit(ObjectFit::Cover)
                                .when(!calls, |el| el.opacity(0.4)),
                        )
                        .into_any_element()
                }
                None => row()
                    .size_full()
                    .justify_center()
                    .child(icon("computer", 34., pal.ink_faint).opacity(if calls {
                        0.75
                    } else {
                        0.4
                    }))
                    .into_any_element(),
            })
            .when(calls, |el| {
                el.cursor_pointer()
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.call(id, w, cx);
                        cx.notify();
                    }))
            });
        let resting = |label| {
            text(12., pal.ink_faint, label)
                .flex_none()
                .into_any_element()
        };
        let step = match computer.state {
            State::Online | State::Unknown => small(button_face(
                "connect",
                t!("devices.connect_named", name = name),
                Look::Plain,
            ))
            .child(SharedString::from(t!("devices.connect")))
            .on_click(cx.listener(move |s, _, w, cx| {
                s.call(id, w, cx);
                cx.notify();
            }))
            .into_any_element(),
            State::Busy => resting(t!("devices.busy")),
            State::Offline => resting(t!("devices.offline")),
            State::Here => resting(t!("home.this")),
        };
        let light = match computer.state {
            State::Online | State::Here => Some(pal.online),
            State::Busy => Some(pal.danger),
            State::Offline => Some(pal.ink_faint),
            State::Unknown => None,
        };
        col()
            .id(("computer", id as usize))
            .min_w_0()
            .rounded(px(8.))
            .bg(rgb(pal.card))
            .when(calls, |el| el.hover(|s| s.bg(rgb(palette().card_hover))))
            .child(
                div()
                    .relative()
                    .child(picture)
                    .when(computer.managed || computer.state == State::Unknown, |el| {
                        el.child(self.computer_menu(computer, cx))
                    }),
            )
            .child(
                row()
                    .h(px(48.))
                    .pl(px(12.))
                    .pr(px(10.))
                    .gap(px(8.))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                medium(13., name.clone())
                                    .line_height(px(18.))
                                    .when(computer.state == State::Offline, |el| {
                                        el.text_color(rgb(pal.ink_soft))
                                    })
                                    .truncate(),
                            )
                            // A computer without a name is called by its number.
                            .when(detail != name, |el| {
                                el.child(
                                    row()
                                        .gap(px(6.))
                                        .children(light.map(|color| dot(5., color)))
                                        .child(
                                            text(12., pal.ink_faint, detail)
                                                .line_height(px(16.))
                                                .min_w_0()
                                                .truncate(),
                                        ),
                                )
                            }),
                    )
                    .child(step),
            )
    }

    fn computer_menu(&self, computer: &Computer, cx: &Context<Self>) -> Div {
        let pal = palette();
        let device = computer.device.clone();
        let id = device.id;
        let open = self.hub.overlay() == &Overlay::Computer(id);
        let mut entries = floating("entries")
            .w(px(144.))
            .p(px(MENU_PADDING))
            .role(Role::Menu)
            .aria_label(device.name.clone());
        if computer.managed {
            let (renamed, removed) = (device.clone(), device.clone());
            entries = entries
                .child(
                    menu_row(
                        "rename",
                        Role::MenuItem,
                        None,
                        t!("devices.rename"),
                        pal.ink,
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.edit(Action::Rename(renamed.clone()), w, cx);
                        cx.notify();
                    })),
                )
                .child(
                    menu_row(
                        "remove",
                        Role::MenuItem,
                        None,
                        t!("devices.forget"),
                        pal.danger_ink,
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.edit(Action::Forget(removed.clone()), w, cx);
                        cx.notify();
                    })),
                );
        } else {
            entries = entries.child(
                menu_row(
                    "remove",
                    Role::MenuItem,
                    None,
                    t!("devices.forget"),
                    pal.danger_ink,
                )
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.close_overlay();
                    s.settings.recent.retain(|known| known.id != id);
                    s.pictures.remove(&id);
                    s.keep_settings();
                    cx.notify();
                })),
            );
        }
        let more = icon_button(
            "more",
            t!("devices.more", name = device.name),
            "dots",
            cx,
            move |s, _, _| s.hub.open_menu(Overlay::Computer(id)),
        );
        div()
            .absolute()
            .top(px(5.))
            .right(px(5.))
            .occlude()
            // A picture may be bright.
            .child(more.when(self.pictures.contains_key(&id), |el| el.bg(rgba(VEIL))))
            .when(open, |el| {
                el.child(
                    div().absolute().top(px(26.)).right_0().child(
                        deferred(
                            anchored()
                                .anchor(Anchor::TopRight)
                                .snap_to_window_with_margin(px(8.))
                                .child(appear("computer-menu", entries)),
                        )
                        .with_priority(95),
                    ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{State, computers, is_named, name_part};
    use raydesk_client::settings::Recent;
    use raydesk_shared::{Device, Org, Profile, Role};

    fn device(id: i64, name: &str, online: bool, busy: bool) -> Device {
        Device {
            id,
            name: name.into(),
            online,
            busy,
            own: true,
        }
    }

    fn org(id: i64, role: Role, devices: Vec<Device>) -> Org {
        Org {
            id,
            name: format!("组织 {id}"),
            role,
            devices,
            members: vec![],
        }
    }

    fn recent(id: i64, name: &str) -> Recent {
        Recent {
            id,
            name: name.into(),
            password: "12345678".into(),
        }
    }

    #[test]
    fn computers_of_the_account_come_first_and_nothing_is_listed_twice() {
        let mut profile = Profile {
            id: 1,
            name: "alice".into(),
            orgs: vec![org(
                1,
                Role::Owner,
                vec![
                    device(11, "Studio Linux", true, false),
                    device(12, "Render", true, true),
                    device(13, "Laptop", false, false),
                    device(14, "Desk", true, false),
                ],
            )],
        };
        let known = [recent(21, "客厅电脑"), recent(11, "Old name")];
        let all = computers(Some(&profile), &known, Some(14));
        let shown: Vec<_> = all.iter().map(|c| (c.device.id, c.state)).collect();
        assert_eq!(
            shown,
            [
                (11, State::Online),
                (12, State::Busy),
                (14, State::Here),
                (21, State::Unknown),
                (13, State::Offline),
            ]
        );
        assert!(all.iter().all(|c| c.organization.is_none()));
        assert!(all[0].managed && !all[3].managed);

        profile.orgs.push(org(
            2,
            Role::Member,
            vec![device(31, "Shared", true, false)],
        ));
        let all = computers(Some(&profile), &[], None);
        assert_eq!(all[3].organization.as_deref(), Some("组织 2"));
        assert!(!all[3].managed);
        assert_eq!(computers(None, &known, None).len(), 2);
    }

    #[test]
    fn a_name_is_looked_for_and_a_number_is_not() {
        assert_eq!(name_part(" 384 272-776 "), None);
        assert_eq!(name_part(""), None);
        assert_eq!(name_part(" 渲染 3 "), Some("渲染 3"));
        let all = computers(None, &[recent(21, "Studio Linux")], None);
        assert!(is_named(&all[0], "LINUX") && !is_named(&all[0], "mac"));
    }
}
