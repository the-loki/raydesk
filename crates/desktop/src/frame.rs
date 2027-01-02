//! The frame that the main window draws itself, so that its corners are like those of everything in
//! it. Around a remote picture the desktop draws one, and everywhere on Windows.

use crate::{desk::Desk, theme::*, ui::*};
use gpui::{prelude::*, *};

pub(crate) const OWN_FRAME: Option<WindowDecorations> = if cfg!(windows) {
    None
} else {
    Some(WindowDecorations::Client)
};
/// What lies behind the window shows at its corners.
pub(crate) const BEHIND_OWN_FRAME: WindowBackgroundAppearance = if cfg!(windows) {
    WindowBackgroundAppearance::Opaque
} else {
    WindowBackgroundAppearance::Transparent
};

/// Has the window draw its own frame, as far as the desktop lets it, or leaves that to the desktop.
pub(crate) fn draw_own_frame(own: bool, w: &Window) {
    if let Some(frame) = OWN_FRAME {
        w.request_decorations(if own {
            frame
        } else {
            WindowDecorations::Server
        });
        w.set_background_appearance(if own {
            BEHIND_OWN_FRAME
        } else {
            WindowBackgroundAppearance::Opaque
        });
    }
}

pub(crate) fn has_own_frame(w: &Window) -> bool {
    matches!(w.window_decorations(), Decorations::Client { .. })
}

/// Whether nothing touches the edges of the window, so that they can be seen and dragged.
fn is_free(w: &Window) -> bool {
    matches!(w.window_decorations(), Decorations::Client { tiling } if !tiling.is_tiled())
}

/// The corners of whatever fills the window.
pub(crate) fn window_corner(w: &Window) -> Pixels {
    px(if is_free(w) { CORNER } else { 0. })
}

/// Above the sheet, with the buttons for the window. The window moves with it.
pub(crate) fn title_bar(cx: &Context<Desk>) -> Div {
    row()
        .h(px(TITLE_HEIGHT))
        .flex_none()
        .justify_end()
        .gap(px(2.))
        .pr(px(SHEET_GAP - 2.))
        .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
        .child(
            icon_button(
                "minimize-window",
                t!("window.minimize"),
                "minus",
                cx,
                |_, w, _| w.minimize_window(),
            )
            .occlude(),
        )
        .child(
            icon_button(
                "close-window",
                t!("dialog.close"),
                "close",
                cx,
                Desk::close_main_window,
            )
            .occlude(),
        )
}

/// The window moves with this much above everything in the side, too.
pub(crate) fn side_grip() -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .w(px(SIDE_WIDTH))
        .h(px(14.))
        .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
}

/// The line around the window, and what resizes it at its edges.
pub(crate) fn edges(w: &Window) -> Option<Div> {
    /// How far from an edge it can be taken hold of, and how far from a corner.
    const REACH: f32 = 4.;
    const CORNER_REACH: f32 = 10.;
    let hold = |edge: ResizeEdge| {
        let hold = div()
            .absolute()
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, w, _| {
                w.start_window_resize(edge)
            });
        let at_side = |el: Div| {
            el.top(px(CORNER_REACH))
                .bottom(px(CORNER_REACH))
                .w(px(REACH))
        };
        let along = |el: Div| {
            el.left(px(CORNER_REACH))
                .right(px(CORNER_REACH))
                .h(px(REACH))
        };
        let corner = |el: Div| el.size(px(CORNER_REACH));
        match edge {
            ResizeEdge::Top => along(hold).top_0().cursor_ns_resize(),
            ResizeEdge::Bottom => along(hold).bottom_0().cursor_ns_resize(),
            ResizeEdge::Left => at_side(hold).left_0().cursor_ew_resize(),
            ResizeEdge::Right => at_side(hold).right_0().cursor_ew_resize(),
            ResizeEdge::TopLeft => corner(hold).top_0().left_0().cursor_nwse_resize(),
            ResizeEdge::BottomRight => corner(hold).bottom_0().right_0().cursor_nwse_resize(),
            ResizeEdge::TopRight => corner(hold).top_0().right_0().cursor_nesw_resize(),
            ResizeEdge::BottomLeft => corner(hold).bottom_0().left_0().cursor_nesw_resize(),
        }
    };
    is_free(w).then(|| {
        div()
            .absolute()
            .inset_0()
            .rounded(px(CORNER))
            .border_1()
            .border_color(rgba(palette().line_strong))
            .children(
                [
                    ResizeEdge::Top,
                    ResizeEdge::Bottom,
                    ResizeEdge::Left,
                    ResizeEdge::Right,
                    ResizeEdge::TopLeft,
                    ResizeEdge::TopRight,
                    ResizeEdge::BottomLeft,
                    ResizeEdge::BottomRight,
                ]
                .map(hold),
            )
    })
}
