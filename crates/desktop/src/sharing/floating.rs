//! Windows that float above the desktop: opening, tracking and closing them.

use super::pill::SharingPillWindow;
use crate::{desk::Desk, theme::PILL_WIDTH};
use gpui::{prelude::*, *};

/// Distance of a floating window from the top and from the right of the screen.
const MARGIN: f32 = 12.;

/// One floating window. It stays claimed while it is still opening and after the window manager
/// closed it, so neither opens a second one.
pub(super) struct WindowSlot<H> {
    claimed: bool,
    window: Option<H>,
}

impl<H> Default for WindowSlot<H> {
    fn default() -> Self {
        Self {
            claimed: false,
            window: None,
        }
    }
}

impl<H> WindowSlot<H> {
    /// Returns whether the window has to be opened now.
    pub(super) fn claim(&mut self) -> bool {
        !std::mem::replace(&mut self.claimed, true)
    }

    /// Stores the window that finished opening, or returns it when nobody waits for it anymore.
    pub(super) fn opened(&mut self, window: Option<H>) -> Option<H> {
        if !self.claimed || self.window.is_some() {
            return window;
        }
        self.claimed = window.is_some();
        self.window = window;
        None
    }

    pub(super) fn release(&mut self) -> Option<H> {
        self.claimed = false;
        self.window.take()
    }
}

fn floating_bounds(height: f32, cx: &App) -> Bounds<Pixels> {
    let size = size(px(PILL_WIDTH), px(height));
    if let Some(display) = cx.primary_display() {
        let b = display.bounds();
        let x = (b.right() - size.width - px(MARGIN)).max(b.left());
        Bounds::new(point(x, b.top() + px(MARGIN)), size)
    } else {
        Bounds::centered(None, size, cx)
    }
}

/// Opens the small window above every other one, as far as the desktop allows that.
pub(super) async fn open_floating_window(
    desk: Entity<Desk>,
    height: f32,
    cx: &mut AsyncApp,
) -> Option<AnyWindowHandle> {
    let bounds = cx.update(|cx| floating_bounds(height, cx));
    let kinds = [
        #[cfg(target_os = "linux")]
        std::env::var_os("WAYLAND_DISPLAY").map(|_| {
            WindowKind::LayerShell(layer_shell::LayerShellOptions {
                namespace: "raydesk-sharing".into(),
                layer: layer_shell::Layer::Overlay,
                anchor: layer_shell::Anchor::TOP | layer_shell::Anchor::RIGHT,
                exclusive_zone: Some(px(0.)),
                exclusive_edge: None,
                margin: Some((px(MARGIN), px(MARGIN), px(0.), px(0.))),
                keyboard_interactivity: layer_shell::KeyboardInteractivity::OnDemand,
            })
        }),
        Some(if cfg!(windows) {
            WindowKind::PopUp
        } else {
            WindowKind::Floating
        }),
    ];
    for kind in kinds.into_iter().flatten() {
        let title = SharedString::from(t!("sharing.window"));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(title.clone()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            kind,
            window_background: WindowBackgroundAppearance::Transparent,
            window_decorations: Some(WindowDecorations::Client),
            app_id: Some("org.raydesk.Raydesk".into()),
            is_resizable: false,
            ..Default::default()
        };
        let desk = desk.clone();
        let opening = cx.update(|cx| {
            cx.open_window(options, move |w, cx| {
                w.set_window_title(&title);
                cx.new(|cx| SharingPillWindow::new(desk, cx))
            })
        });
        if let Ok(window) = opening.await {
            return Some(window.into());
        }
    }
    None
}

pub(super) fn close_window_handle(handle: AnyWindowHandle, cx: &mut Context<Desk>) {
    if cx
        .update_window(handle, |_, w, _| {
            w.remove_window();
        })
        .is_err()
    {
        cx.spawn(async move |_, cx| {
            let _ = cx.update_window(handle, |_, w, _| {
                w.remove_window();
            });
        })
        .detach();
    }
}

pub(super) fn drag_grip(id: &'static str, child: impl IntoElement) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_move()
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(MouseButton::Left, |_, w, _| {
            w.start_window_move();
        })
        .child(child)
}

#[cfg(test)]
mod tests {
    use super::WindowSlot;

    #[test]
    fn a_floating_window_opens_once() {
        let mut slot = WindowSlot::default();
        assert!(slot.claim());
        assert!(
            !slot.claim(),
            "a second window would open while the first one is still opening"
        );
        assert_eq!(slot.opened(Some("card")), None);
        assert!(!slot.claim());
        assert_eq!(slot.release(), Some("card"));

        // A window that finishes opening after nobody wants it is handed back for closing.
        assert!(slot.claim());
        assert_eq!(slot.release(), None);
        assert_eq!(slot.opened(Some("late")), Some("late"));

        // So is the second one, when it was wanted again in between.
        assert!(slot.claim());
        assert_eq!(slot.release(), None);
        assert!(slot.claim());
        assert_eq!(slot.opened(Some("first")), None);
        assert_eq!(slot.opened(Some("second")), Some("second"));
        assert_eq!(slot.release(), Some("first"));

        // A failed attempt frees the slot for another try.
        assert!(slot.claim());
        assert_eq!(slot.opened(None), None);
        assert!(slot.claim());
    }
}
