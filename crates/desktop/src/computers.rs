//! The computers on the first page: those of the account and those that were reached by their
//! number, each with its last picture.

use crate::{
    desk::{Desk, Page},
    hub::{Action, Overlay},
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use raydesk_client::settings::Recent;
use raydesk_shared::{Device, Profile};

const ROW_HEIGHT: f32 = 52.;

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

/// Everything that the first page offers. The one that was seen last comes first, and those that
/// nobody can connect to come last. The others keep their place, so that nobody clicks on the wrong
/// one when somebody starts to use a computer.
pub(crate) fn computers(
    profile: Option<&Profile>,
    recent: &[Recent],
    here: Option<i64>,
    latest: Option<i64>,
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
    all.sort_by_key(|computer| match computer.state {
        State::Here => 3,
        State::Offline => 2,
        _ if latest == Some(computer.device.id) => 0,
        _ => 1,
    });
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

/// The computer that someone means who typed this much of its name: the one with exactly this name,
/// or else the first that can be connected to.
pub(crate) fn meant<'a>(computers: &'a [Computer], part: &str) -> Option<&'a Computer> {
    let is_exact = |computer: &Computer| computer.device.name.to_lowercase() == part.to_lowercase();
    let rank = |computer: &Computer| match computer.state {
        State::Online | State::Unknown => 0,
        State::Busy => 1,
        State::Offline => 2,
        State::Here => 3,
    };
    computers
        .iter()
        .filter(|c| is_exact(c) || (is_named(c, part) && rank(c) < 2))
        .min_by_key(|c| (!is_exact(c), rank(c)))
}

impl Desk {
    pub(crate) fn computers(&self) -> Vec<Computer> {
        computers(
            self.hub.profile(),
            &self.settings.recent,
            self.sharing.number(),
            self.pictures.latest(),
        )
    }

    pub(crate) fn list(&self, cx: &Context<Self>) -> Div {
        let mut all = self.computers();
        if all.is_empty() {
            return self.no_computers(cx);
        }
        if let Some(part) = name_part(&self.dial.read(cx).value) {
            all.retain(|computer| is_named(computer, part));
        }
        let pal = palette();
        let adds = self
            .hub
            .is_authenticated()
            .then(|| text_link("add", t!("home.add"), cx, Self::add_computer).text_size(px(11.)));
        col()
            .flex_1()
            .min_h_0()
            .child(
                row()
                    .h(px(18.))
                    .flex_none()
                    .mt(px(12.))
                    .mb(px(4.))
                    .px(px(10.))
                    .justify_between()
                    .child(text(11., pal.ink_faint, t!("home.title")))
                    .children(adds),
            )
            .child(
                div()
                    .id("computers")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb(px(12.))
                    .children(all.iter().map(|computer| self.computer_row(computer, cx))),
            )
    }

    /// Takes this computer in first, because only a program with a window can offer that.
    fn add_computer(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let action = match self.owned_org().map(|org| org.id) {
            Some(org) if !self.can_adopt() => Action::Pair(org),
            _ => Action::Adopt,
        };
        self.edit(action, w, cx);
    }

    fn no_computers(&self, cx: &Context<Self>) -> Div {
        let pal = palette();
        let (note, step) = if self.hub.is_authenticated() {
            (
                t!("home.empty_signed_in"),
                button("add", t!("home.add"), Look::Plain, cx, Self::add_computer),
            )
        } else {
            (
                t!("home.empty_note"),
                button(
                    "empty-sign-in",
                    t!("home.sign_in"),
                    Look::Plain,
                    cx,
                    |s, w, cx| s.show_page(Page::Account, w, cx),
                ),
            )
        };
        col()
            .flex_1()
            .items_center()
            .justify_center()
            .pb(px(24.))
            .child(icon("monitor", 26., pal.ink_faint))
            .child(
                text(13., pal.ink, t!("home.empty"))
                    .font_weight(FontWeight::MEDIUM)
                    .line_height(px(20.))
                    .mt(px(12.)),
            )
            .child(
                text(12., pal.ink_faint, note)
                    .line_height(px(18.))
                    .mt(px(4.))
                    .max_w(px(300.))
                    .text_center(),
            )
            .child(step.mt(px(16.)))
    }

    /// A computer with its last picture. A click connects to it.
    fn computer_row(&self, computer: &Computer, cx: &Context<Self>) -> Stateful<Div> {
        let pal = palette();
        let id = computer.device.id;
        let calls = matches!(computer.state, State::Online | State::Unknown);
        let name = computer.device.name.clone();
        let number = spaced_number(id);
        let detail = match &computer.organization {
            Some(organization) => format!("{number} · {organization}"),
            // A computer without a name is called by its number.
            None if number == name => String::new(),
            None => number,
        };
        let state = match computer.state {
            State::Online | State::Unknown => div(),
            State::Here => text(11., pal.ink_faint, t!("home.this")),
            State::Busy => text(11., pal.danger_ink, t!("devices.busy")),
            State::Offline => text(11., pal.ink_faint, t!("devices.offline")),
        };
        let frame = || {
            row()
                .w(px(58.))
                .h(px(37.))
                .flex_none()
                .rounded(px(CORNER))
                .overflow_hidden()
        };
        let picture = match self.pictures.get(id) {
            Some(last) => frame()
                .child(
                    img(last)
                        .size_full()
                        .rounded(px(CORNER))
                        .object_fit(ObjectFit::Cover),
                )
                .when(!calls, |el| el.opacity(0.4)),
            None => frame()
                .justify_center()
                .bg(rgb(pal.blank))
                .when(calls, |el| {
                    el.group_hover("computer", |s| s.bg(rgb(palette().page)))
                })
                .child(icon("monitor", 16., pal.ink_faint)),
        };
        let has_menu = computer.managed || computer.state == State::Unknown;
        let open = self.hub.overlay() == &Overlay::Computer(id);
        row()
            .id(("computer", id as usize))
            .group("computer")
            .relative()
            .h(px(ROW_HEIGHT))
            .px(px(10.))
            .gap(px(12.))
            .rounded(px(CORNER))
            .when(open, |el| el.bg(rgba(pal.fill)))
            .when(calls, |el| {
                el.role(Role::Button)
                    .aria_label(t!("devices.connect_named", name = name))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(palette().fill)))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.call(id, w, cx);
                        cx.notify();
                    }))
            })
            .child(picture)
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        text(
                            13.,
                            if computer.state == State::Offline {
                                pal.ink_faint
                            } else {
                                pal.ink
                            },
                            name,
                        )
                        .font_weight(FontWeight::MEDIUM)
                        .line_height(px(19.))
                        .truncate(),
                    )
                    .when(!detail.is_empty(), |el| {
                        el.child(
                            row()
                                .gap(px(6.))
                                .when(computer.state == State::Online, |el| {
                                    el.child(dot(6., pal.online))
                                })
                                .child(
                                    text(11., pal.ink_faint, detail)
                                        .line_height(px(15.))
                                        .min_w_0()
                                        .truncate(),
                                ),
                        )
                    }),
            )
            // What can be done takes the place of the state.
            .child(
                row()
                    .flex_none()
                    .when(calls || has_menu, |el| {
                        el.when(open, |el| el.opacity(0.))
                            .group_hover("computer", |s| s.opacity(0.))
                    })
                    .child(state),
            )
            .child(
                row()
                    .absolute()
                    .right(px(10.))
                    .gap(px(6.))
                    .when(!open, |el| {
                        el.opacity(0.).group_hover("computer", |s| s.opacity(1.))
                    })
                    .when(calls, |el| {
                        el.child(
                            button_face("connect", t!("devices.connect"), Look::Next)
                                .h(px(26.))
                                .child(SharedString::from(t!("devices.connect"))),
                        )
                    })
                    .when(has_menu, |el| el.child(self.computer_menu(computer, cx))),
            )
    }

    fn computer_menu(&self, computer: &Computer, cx: &Context<Self>) -> Div {
        let pal = palette();
        let device = computer.device.clone();
        let id = device.id;
        let open = self.hub.overlay() == &Overlay::Computer(id);
        let entry = |id, label, color| menu_row(id, Role::MenuItem, None, label, color);
        let mut entries = floating("entries")
            .w(px(132.))
            .p(px(MENU_PADDING))
            .role(Role::Menu)
            .aria_label(device.name.clone());
        if computer.managed {
            let (renamed, removed) = (device.clone(), device.clone());
            entries = entries
                .child(
                    entry("rename", t!("devices.rename"), pal.ink).on_click(cx.listener(
                        move |s, _, w, cx| {
                            s.edit(Action::Rename(renamed.clone()), w, cx);
                            cx.notify();
                        },
                    )),
                )
                .child(
                    entry("remove", t!("devices.forget"), pal.danger_ink).on_click(cx.listener(
                        move |s, _, w, cx| {
                            s.edit(Action::Forget(removed.clone()), w, cx);
                            cx.notify();
                        },
                    )),
                );
        } else {
            entries = entries.child(
                entry("remove", t!("devices.forget"), pal.danger_ink).on_click(cx.listener(
                    move |s, _, _, cx| {
                        s.close_overlay();
                        s.forget_computer(id, cx);
                        cx.notify();
                    },
                )),
            );
        }
        let more = icon_button(
            "more",
            t!("devices.more", name = device.name),
            "dots",
            cx,
            move |s, _, cx| {
                cx.stop_propagation();
                s.hub.open_menu(Overlay::Computer(id));
            },
        )
        .size(px(24.));
        div().relative().child(more).when(open, |el| {
            el.child(
                div().absolute().top(px(28.)).right_0().child(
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
    use super::{State, computers, is_named, meant, name_part};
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
            of_account: false,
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
        let all = computers(Some(&profile), &known, Some(14), None);
        let shown: Vec<_> = all.iter().map(|c| (c.device.id, c.state)).collect();
        assert_eq!(
            shown,
            [
                (11, State::Online),
                (12, State::Busy),
                (21, State::Unknown),
                (13, State::Offline),
                (14, State::Here),
            ]
        );
        assert!(all.iter().all(|c| c.organization.is_none()));
        assert!(all[0].managed && !all[2].managed);

        profile.orgs.push(org(
            2,
            Role::Member,
            vec![device(31, "Shared", true, false)],
        ));
        let all = computers(Some(&profile), &[], None, None);
        assert_eq!(all[3].organization.as_deref(), Some("组织 2"));
        assert!(!all[3].managed);
        assert_eq!(computers(None, &known, None, Some(11))[0].device.id, 11);
    }

    #[test]
    fn a_name_is_looked_for_and_a_number_is_not() {
        assert_eq!(name_part(" 384 272-776 "), None);
        assert_eq!(name_part(""), None);
        assert_eq!(name_part(" 渲染 3 "), Some("渲染 3"));
        let all = computers(None, &[recent(21, "Studio Linux")], None, None);
        assert!(is_named(&all[0], "LINUX") && !is_named(&all[0], "mac"));
    }

    #[test]
    fn a_name_that_fits_several_computers_means_the_one_with_exactly_that_name() {
        let devices = vec![
            device(11, "PC-Office", true, false),
            device(12, "PC", true, true),
            device(13, "Studio old", false, false),
            device(14, "Studio 1", true, true),
            device(15, "Studio 2", true, false),
            device(16, "Here", true, false),
            device(17, "Here too", true, false),
        ];
        let profile = Profile {
            id: 1,
            name: "alice".into(),
            orgs: vec![org(1, Role::Owner, devices)],
        };
        let all = computers(Some(&profile), &[], Some(16), Some(11));
        let meant = |part| meant(&all, part).map(|computer| computer.device.id);
        assert_eq!(meant("pc"), Some(12));
        assert_eq!(meant("pc-"), Some(11));
        assert_eq!(meant("studio"), Some(15));
        assert_eq!(meant("dio 1"), Some(14));
        assert_eq!(meant("studio old"), Some(13));
        assert_eq!(meant("old"), None);
        assert_eq!(meant("here"), Some(16));
        assert_eq!(meant("her"), Some(17));
    }
}
