//! The side of the main window. On the first page it is about this computer and leads to the
//! server, the account and the settings. In the settings it lists their pages.

use crate::{desk::Desk, hub::Page, sharing::Connection, theme::*, ui::*};
use gpui::{prelude::*, *};

/// An entry of the side with a sign in front of its name.
fn entry(
    id: &'static str,
    sign: impl IntoElement,
    label: impl Into<SharedString>,
    chosen: bool,
    page: Page,
    cx: &Context<Desk>,
) -> Stateful<Div> {
    let label = label.into();
    choice(id, label.clone(), chosen)
        .child(sign)
        .child(div().flex_1().min_w_0().pb(px(1.)).truncate().child(label))
        .on_click(cx.listener(move |s, _, _, cx| {
            s.show_page(page, cx);
            cx.notify();
        }))
}

impl Connection {
    /// The color of the dot beside the server.
    pub(crate) fn light(self) -> u32 {
        match self {
            Self::None => palette().ink_faint,
            Self::Up => palette().online,
            Self::Lost => palette().danger,
        }
    }
}

fn sign(glyph: &'static str) -> Svg {
    icon(glyph, 15., palette().ink_soft)
}

impl Desk {
    pub(crate) fn side(&self, cx: &Context<Self>) -> Div {
        let side = col()
            .w(px(SIDE_WIDTH))
            .h_full()
            .flex_none()
            .pt(px(16.))
            .pb(px(12.))
            .pl(px(18.))
            .pr(px(14.));
        // The entries begin at the same line as the rest, and their background before it.
        let entries = || col().ml(px(-8.)).gap(px(1.));
        if self.settings.server.is_empty() {
            return side
                .child(logo(24.))
                .child(div().flex_1())
                .child(row().child(Self::language_choice(cx)));
        }
        if self.hub.page() == Page::Home {
            return side
                .child(logo(24.))
                .child(self.sharing.panel(cx))
                .child(div().flex_1())
                .child(entries().children(self.links(cx)));
        }
        let pages = [
            (
                "sharing-page",
                "share",
                t!("settings.sharing"),
                Page::Sharing,
            ),
            (
                "account-page",
                "account",
                t!("settings.account"),
                Page::Account,
            ),
            ("server-page", "server", t!("settings.server"), Page::Server),
            (
                "program-page",
                "settings",
                t!("settings.program"),
                Page::Program,
            ),
        ];
        side.pt(px(14.)).child(
            entries()
                .child(entry(
                    "back",
                    sign("back"),
                    t!("nav.back"),
                    false,
                    Page::Home,
                    cx,
                ))
                .child(div().h(px(10.)))
                .children(pages.map(|(id, glyph, label, page)| {
                    entry(id, sign(glyph), label, self.hub.page() == page, page, cx)
                })),
        )
    }

    fn links(&self, cx: &Context<Self>) -> [Stateful<Div>; 3] {
        let pal = palette();
        let server = entry(
            "server",
            sign("server"),
            t!("settings.server"),
            false,
            Page::Server,
            cx,
        )
        .child(dot(6., self.connection().light()));
        let account = match self.hub.profile() {
            Some(profile) => {
                let initial: String = profile
                    .name
                    .chars()
                    .take(1)
                    .flat_map(char::to_uppercase)
                    .collect();
                let initial = row()
                    .size(px(16.))
                    .flex_none()
                    .justify_center()
                    .rounded(px(CORNER))
                    .bg(rgb(pal.avatar))
                    .text_size(px(9.))
                    .text_color(rgb(pal.ink))
                    .child(initial);
                let name = profile.name.clone();
                entry("account", initial, name, false, Page::Account, cx)
            }
            None => entry(
                "account",
                sign("account"),
                t!("auth.sign_in"),
                false,
                Page::Account,
                cx,
            ),
        };
        let settings = entry(
            "settings",
            sign("settings"),
            t!("nav.settings"),
            false,
            Page::Sharing,
            cx,
        );
        [server, account, settings]
    }
}
