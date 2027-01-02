//! The wall of computers on the first page: those of the account and those that were reached by
//! their number, each with its last picture.

use crate::{
    desk::{Desk, Page},
    hub::{Action, Overlay},
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use raydesk_client::settings::Recent;
use raydesk_shared::{Device, Profile};
const GAP: f32 = 14.;
const NARROWEST: f32 = 180.;
const RADIUS: f32 = 8.;

const ROW_GAP: f32 = 18.;
/// The name below a picture, with the space between them.
const CAPTION: f32 = 25.;
/// How high the first picture is where it is as wide as the window.
const BANNER: f32 = 240.;
/// The same while there is no computer yet.
const EMPTY: f32 = 216.;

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

/// Stands for a computer whose picture nobody has seen yet. Its screen is dark while it is offline.
fn monitor(on: bool, height: f32) -> Div {
    let name = if on {
        "computer-on.svg"
    } else {
        "computer-off.svg"
    };
    // Drawn on 160 by 120, of which the computer leaves a little free.
    let tall = (height * 0.86).min(200.);
    row().size_full().justify_center().child(
        img(name)
            .h(px(tall))
            .w(px(tall * 4. / 3.))
            .flex_none()
            .object_fit(ObjectFit::Contain),
    )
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

    pub(crate) fn wall(&self, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let mut all = self.computers();
        if all.is_empty() {
            return self.no_computers(cx);
        }
        if let Some(part) = name_part(&self.dial.read(cx).value) {
            all.retain(|computer| is_named(computer, part));
        }
        let room = f32::from(w.viewport_size().width) - 2. * PAGE_MARGIN;
        let columns = ((room + GAP) / (NARROWEST + GAP)).max(1.) as u16;
        let height = (room - f32::from(columns - 1) * GAP) / f32::from(columns) * 9. / 16.;
        let adds = self.hub.is_authenticated();
        // The first picture takes the room of four, and the whole width when it stands alone.
        let beside = columns > 2 && (all.len() > 1 || adds);
        let first = if beside {
            2. * height + CAPTION + ROW_GAP
        } else {
            BANNER
        };
        let tiles = all.iter().enumerate().map(|(i, computer)| {
            let tile = self.computer_tile(computer, if i == 0 { first } else { height }, cx);
            match i {
                0 if beside => tile.col_span(2).row_span(2),
                0 => tile.col_span_full(),
                _ => tile,
            }
        });
        page(
            "computers",
            div()
                .grid()
                .grid_cols(columns)
                .gap_x(px(GAP))
                .gap_y(px(ROW_GAP))
                .pt(px(6.))
                .pb(px(18.))
                .children(tiles)
                .when(adds, |el| el.child(Self::add_tile(height, cx))),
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

    fn no_computers(&self, cx: &Context<Self>) -> Stateful<Div> {
        let pal = palette();
        let signed_in = self.hub.is_authenticated();
        let (note, step) = if signed_in {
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
        page(
            "computers",
            col()
                .pt(px(6.))
                .child(
                    div()
                        .h(px(EMPTY))
                        .rounded(px(RADIUS))
                        .bg(shaded(pal.picture, 0.68))
                        .shadow(raised(0xffffff14))
                        .child(monitor(true, EMPTY)),
                )
                .child(
                    row()
                        .mt(px(14.))
                        .gap(px(24.))
                        .child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    text(13., pal.ink, t!("home.empty"))
                                        .font_weight(FontWeight::MEDIUM)
                                        .line_height(px(19.)),
                                )
                                .child(text(12., pal.ink_faint, note).line_height(px(17.))),
                        )
                        .child(step),
                ),
        )
    }

    fn add_tile(height: f32, cx: &Context<Self>) -> Div {
        let pal = palette();
        col()
            .min_w_0()
            .child(
                row()
                    .id("add")
                    .role(Role::Button)
                    .aria_label(t!("home.add"))
                    .w_full()
                    .h(px(height))
                    .justify_center()
                    .rounded(px(RADIUS))
                    .border_1()
                    .border_color(rgba(pal.line))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(palette().fill)))
                    .active(|s| s.bg(rgba(palette().fill_pressed)))
                    .child(icon("plus", 15., pal.ink_faint))
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.add_computer(w, cx);
                        cx.notify();
                    })),
            )
            .child(
                text(12., pal.ink_soft, t!("home.add"))
                    .mt(px(7.))
                    .line_height(px(18.)),
            )
    }

    /// The picture of a computer over its name. A click on the picture connects to it.
    fn computer_tile(&self, computer: &Computer, height: f32, cx: &Context<Self>) -> Stateful<Div> {
        let pal = palette();
        let id = computer.device.id;
        let calls = matches!(computer.state, State::Online | State::Unknown);
        let name = computer.device.name.clone();
        let (light, detail) = match computer.state {
            State::Online => (Some(pal.online), None),
            State::Here if computer.device.online => (Some(pal.online), Some(t!("home.this"))),
            State::Here => (Some(pal.ink_faint), Some(t!("home.this"))),
            State::Busy => (Some(pal.danger), Some(t!("devices.busy"))),
            State::Offline => (Some(pal.ink_faint), Some(t!("devices.offline"))),
            State::Unknown => (None, None),
        };
        let detail = detail.map_or_else(
            || computer.organization.clone().unwrap_or(spaced_number(id)),
            Into::into,
        );
        let picture = match self.pictures.get(id) {
            // As wide as the tile. What does not fit is cut off at the bottom.
            Some(last) => {
                let size = last.size(0);
                div()
                    .w_full()
                    .min_h_full()
                    .aspect_ratio(size.width.0 as f32 / size.height.0.max(1) as f32)
                    .child(
                        img(last)
                            .size_full()
                            .rounded(px(RADIUS))
                            .object_fit(ObjectFit::Cover)
                            .when(!calls, |el| el.opacity(0.4)),
                    )
                    .into_any_element()
            }
            None => monitor(computer.state != State::Offline, height).into_any_element(),
        };
        let layer = || div().absolute().inset_0().rounded(px(RADIUS));
        let frame = div()
            .id("picture")
            .relative()
            .w_full()
            .h(px(height))
            .overflow_hidden()
            .rounded(px(RADIUS))
            .bg(shaded(pal.picture, 0.68))
            .shadow(raised(0xffffff00))
            .child(picture)
            .child(
                layer()
                    .border_1()
                    .border_color(rgba(pal.line))
                    .shadow(vec![lit_edge(0xffffff14)]),
            )
            .when(calls, |el| {
                el.role(Role::Button)
                    .aria_label(t!("devices.connect_named", name = name))
                    .cursor_pointer()
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.call(id, w, cx);
                        cx.notify();
                    }))
                    .child(
                        layer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgba(pal.scrim))
                            .opacity(0.)
                            .group_hover("computer", |s| s.opacity(1.))
                            .child(
                                button_face("connect", t!("devices.connect"), Look::Next)
                                    .h(px(24.))
                                    .child(SharedString::from(t!("devices.connect"))),
                            ),
                    )
            });
        let known = detail != name;
        col()
            .id(("computer", id as usize))
            .group("computer")
            .relative()
            .min_w_0()
            .child(frame)
            .child(
                row()
                    .mt(px(7.))
                    .h(px(18.))
                    .px(px(1.))
                    .gap(px(6.))
                    .children(light.map(|color| dot(5., color)))
                    .child(
                        text(
                            12.,
                            if computer.state == State::Offline {
                                pal.ink_soft
                            } else {
                                pal.ink
                            },
                            name,
                        )
                        .font_weight(FontWeight::MEDIUM)
                        .flex_1()
                        .min_w_0()
                        .pb(px(1.))
                        .truncate(),
                    )
                    // A computer without a name is called by its number.
                    .when(known, |el| {
                        el.child(
                            text(11., pal.ink_faint, detail)
                                .max_w(relative(0.5))
                                .pb(px(1.))
                                .truncate(),
                        )
                    }),
            )
            .when(computer.managed || computer.state == State::Unknown, |el| {
                el.child(self.computer_menu(computer, cx))
            })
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
            move |s, _, _| s.hub.open_menu(Overlay::Computer(id)),
        )
        // A picture may be bright.
        .bg(rgba(VEIL));
        div()
            .absolute()
            .top(px(6.))
            .right(px(6.))
            .occlude()
            .when(!open, |el| {
                el.opacity(0.).group_hover("computer", |s| s.opacity(1.))
            })
            .child(more)
            .when(open, |el| {
                el.child(
                    div().absolute().top(px(24.)).right_0().child(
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
