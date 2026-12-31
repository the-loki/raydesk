//! The pages of the main window and the account, always at its left edge.

use crate::{
    desk::{Desk, Page},
    hub::{Action, Overlay},
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use std::borrow::Cow;

impl Desk {
    pub(crate) fn rail(&self, cx: &Context<Self>) -> Div {
        let pal = palette();
        let account = self.hub.profile().map(|profile| profile.name.clone());
        col()
            .w(px(RAIL_WIDTH))
            .flex_none()
            .h_full()
            .pt(px(14.))
            .pb(px(12.))
            .gap(px(4.))
            .bg(rgb(pal.well))
            .border_r_1()
            .border_color(rgba(pal.line))
            .items_center()
            .child(logo(26.).mb(px(12.)))
            .child(self.page_tab("home-tab", t!("nav.computers"), "monitor", Page::Home, cx))
            .when(account.is_some(), |el| {
                el.child(self.page_tab(
                    "org-tab",
                    t!("nav.organization"),
                    "users",
                    Page::Organization,
                    cx,
                ))
            })
            .child(self.page_tab(
                "settings-tab",
                t!("nav.settings"),
                "settings",
                Page::Settings,
                cx,
            ))
            .child(div().flex_1())
            .child(match account {
                Some(name) => self.account_tab(name, cx),
                None => self.page_tab("sign-in-tab", t!("auth.sign_in"), "user", Page::Login, cx),
            })
    }

    fn tab_face(
        id: &'static str,
        label: SharedString,
        glyph: &'static str,
        open: bool,
    ) -> Stateful<Div> {
        let pal = palette();
        col()
            .id(id)
            .role(Role::Button)
            .aria_label(label.clone())
            .aria_selected(open)
            .group("tab")
            .w(px(RAIL_WIDTH - 4.))
            .h(px(46.))
            .items_center()
            .justify_center()
            .gap(px(3.))
            .cursor_pointer()
            .text_color(rgb(if open { pal.ink } else { pal.ink_faint }))
            .child(
                row()
                    .w(px(38.))
                    .h(px(26.))
                    .justify_center()
                    .rounded(px(6.))
                    .when(open, |el| el.bg(rgba(pal.fill)))
                    .group_hover("tab", |s| s.bg(rgba(palette().fill)))
                    .child(icon(glyph, 17., if open { pal.ink } else { pal.ink_faint })),
            )
            .child(
                div()
                    .max_w_full()
                    .truncate()
                    .text_size(px(11.))
                    .line_height(px(14.))
                    .child(label),
            )
    }

    fn page_tab(
        &self,
        id: &'static str,
        label: Cow<'static, str>,
        glyph: &'static str,
        page: Page,
        cx: &Context<Self>,
    ) -> Div {
        let open = self.page == page;
        div().child(
            Self::tab_face(id, label.into(), glyph, open).on_click(cx.listener(
                move |s, _, w, cx| {
                    s.show_page(page, w, cx);
                    cx.notify();
                },
            )),
        )
    }

    fn account_tab(&self, name: String, cx: &Context<Self>) -> Div {
        let pal = palette();
        let open = self.hub.overlay() == &Overlay::Account;
        div()
            .relative()
            .child(
                Self::tab_face("account", name.clone().into(), "user", open).on_click(cx.listener(
                    |s, _, _, cx| {
                        s.hub.open_menu(Overlay::Account);
                        cx.notify();
                    },
                )),
            )
            .when(open, |el| {
                let menu = floating("entries")
                    .w(px(168.))
                    .p(px(MENU_PADDING))
                    .role(Role::Menu)
                    .aria_label(name)
                    .child(
                        menu_row(
                            "password",
                            Role::MenuItem,
                            None,
                            t!("account.change_password"),
                            pal.ink,
                        )
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.edit(Action::Password, w, cx);
                            cx.notify();
                        })),
                    )
                    .child(
                        menu_row(
                            "logout",
                            Role::MenuItem,
                            None,
                            t!("auth.sign_out"),
                            pal.danger_ink,
                        )
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.logout(w, cx);
                            cx.notify();
                        })),
                    );
                el.child(
                    div().absolute().bottom_0().left(px(RAIL_WIDTH - 2.)).child(
                        deferred(
                            anchored()
                                .anchor(Anchor::BottomLeft)
                                .snap_to_window_with_margin(px(8.))
                                .child(appear("account-menu", menu)),
                        )
                        .with_priority(95),
                    ),
                )
            })
    }
}
