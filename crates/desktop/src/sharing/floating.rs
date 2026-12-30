//! Windows that float above the desktop: opening, tracking and closing them.

use crate::desk::Desk;
use gpui::{prelude::*, *};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum FloatingAnchor {
    TopRight { top: f32, right: f32 },
    BottomRight { bottom: f32, right: f32 },
}

/// One floating window and the request it was opened for. A request keeps its claim while the
/// window is still opening and after the window manager closed it, so neither opens a second one.
pub(super) struct WindowSlot<H> {
    request: Option<u64>,
    window: Option<H>,
}

impl<H> Default for WindowSlot<H> {
    fn default() -> Self {
        Self {
            request: None,
            window: None,
        }
    }
}

impl<H> WindowSlot<H> {
    pub(super) fn is_claimed_by(&self, request: u64) -> bool {
        self.request == Some(request)
    }

    pub(super) fn claim(&mut self, request: u64) {
        self.request = Some(request);
    }

    /// Stores the window that finished opening, or returns it when nobody waits for it anymore.
    pub(super) fn opened(&mut self, request: u64, window: Option<H>) -> Option<H> {
        if self.request != Some(request) || self.window.is_some() {
            return window;
        }
        if window.is_none() {
            self.request = None;
        }
        self.window = window;
        None
    }

    pub(super) fn window(&self) -> Option<&H> {
        self.window.as_ref()
    }

    pub(super) fn forget(&mut self, closed: impl FnOnce(&mut H) -> bool) -> bool {
        self.window.take_if(closed).is_some()
    }

    pub(super) fn release(&mut self) -> Option<H> {
        self.request = None;
        self.window.take()
    }
}

fn floating_bounds(width: f32, height: f32, anchor: FloatingAnchor, cx: &App) -> Bounds<Pixels> {
    if let Some(display) = cx.primary_display() {
        let b = display.bounds();
        match anchor {
            FloatingAnchor::TopRight { top, right } => {
                let x = (b.right() - px(width + right)).max(b.left());
                let y = b.top() + px(top);
                Bounds::new(point(x, y), size(px(width), px(height)))
            }
            FloatingAnchor::BottomRight { bottom, right } => {
                let x = (b.right() - px(width + right)).max(b.left());
                let y = (b.bottom() - px(height + bottom)).max(b.top());
                Bounds::new(point(x, y), size(px(width), px(height)))
            }
        }
    } else {
        Bounds::centered(None, size(px(width), px(height)), cx)
    }
}

pub(super) async fn open_floating_window_async<V: Render + 'static>(
    title: impl Into<SharedString>,
    _namespace: &'static str,
    (width, height): (f32, f32),
    anchor: FloatingAnchor,
    cx: &mut AsyncApp,
    build: impl Fn(&mut Window, &mut Context<V>) -> V + Clone + 'static,
) -> Option<AnyWindowHandle> {
    let title = title.into();
    let bounds = cx.update(|cx| floating_bounds(width, height, anchor, cx));
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        let (wl_anchor, margin) = match anchor {
            FloatingAnchor::TopRight { top, right } => (
                layer_shell::Anchor::TOP | layer_shell::Anchor::RIGHT,
                Some((px(top), px(right), px(0.), px(0.))),
            ),
            FloatingAnchor::BottomRight { bottom, right } => (
                layer_shell::Anchor::BOTTOM | layer_shell::Anchor::RIGHT,
                Some((px(0.), px(right), px(bottom), px(0.))),
            ),
        };
        let layer_opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(title.clone()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            kind: WindowKind::LayerShell(layer_shell::LayerShellOptions {
                namespace: _namespace.into(),
                layer: layer_shell::Layer::Overlay,
                anchor: wl_anchor,
                exclusive_zone: Some(px(0.)),
                exclusive_edge: None,
                margin,
                keyboard_interactivity: layer_shell::KeyboardInteractivity::OnDemand,
            }),
            window_background: WindowBackgroundAppearance::Transparent,
            window_decorations: Some(WindowDecorations::Client),
            app_id: Some("org.raydesk.Raydesk".into()),
            is_resizable: false,
            ..Default::default()
        };
        let build_clone = build.clone();
        let window_title = title.clone();
        let task = cx.update(|cx| {
            cx.open_window(layer_opts, move |w, cx| {
                w.set_window_title(&window_title);
                cx.new(|cx| build_clone(w, cx))
            })
        });
        if let Ok(handle) = task.await {
            return Some(handle.into());
        }
    }

    #[cfg(target_os = "windows")]
    let kind = WindowKind::PopUp;
    #[cfg(not(target_os = "windows"))]
    let kind = WindowKind::Floating;

    let fallback_opts = WindowOptions {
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
    let task = cx.update(|cx| {
        cx.open_window(fallback_opts, move |w, cx| {
            w.set_window_title(&title);
            cx.new(|cx| build(w, cx))
        })
    });
    task.await.ok().map(Into::into)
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

pub(super) fn close_floating(slot: &mut WindowSlot<AnyWindowHandle>, cx: &mut Context<Desk>) {
    if let Some(handle) = slot.release() {
        close_window_handle(handle, cx);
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
    fn a_floating_window_opens_once_per_request_and_is_forgotten_when_closed_elsewhere() {
        let mut slot = WindowSlot::default();
        assert!(!slot.is_claimed_by(7));
        slot.claim(7);
        assert!(
            slot.is_claimed_by(7),
            "a second window would open while the first one is still opening"
        );
        assert_eq!(slot.opened(7, Some("card")), None);
        assert_eq!(slot.window(), Some(&"card"));

        // The window manager closed it: nothing to focus, and it does not pop up again.
        assert!(!slot.forget(|w| *w == "other"));
        assert!(slot.forget(|w| *w == "card"));
        assert_eq!(slot.window(), None);
        assert!(slot.is_claimed_by(7));

        // A window that finishes opening after its request ended is handed back for closing.
        assert_eq!(slot.release(), None);
        slot.claim(8);
        assert_eq!(slot.release(), None);
        assert_eq!(slot.opened(8, Some("late")), Some("late"));

        // A failed attempt frees the slot for another try.
        slot.claim(9);
        assert_eq!(slot.opened(9, None), None);
        assert!(!slot.is_claimed_by(9));
    }
}
