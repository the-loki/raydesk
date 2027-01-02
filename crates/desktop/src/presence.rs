//! The program between its windows. The main window comes and goes, while the account, sharing
//! and the tray icon stay.

use crate::{
    desk::Desk,
    frame::{BEHIND_OWN_FRAME, OWN_FRAME},
    hub::Page,
    surface,
    theme::{LAUNCHER_HEIGHT, LAUNCHER_MIN_HEIGHT, LAUNCHER_MIN_WIDTH, LAUNCHER_WIDTH},
    tray::Request,
    ui::{APP_ID, logo_pixels},
};
use gpui::{prelude::*, *};
use raydesk_client::viewer::Cause;
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc::UnboundedReceiver;

#[derive(Clone, Copy, Default)]
pub(crate) enum MainWindow {
    #[default]
    Closed,
    Opening,
    Open(AnyWindowHandle),
}

impl Desk {
    /// Follows what is asked for outside the main window for as long as the program runs.
    pub(crate) fn serve(
        &mut self,
        mut requests: UnboundedReceiver<Request>,
        cx: &mut Context<Self>,
    ) {
        let desk = cx.entity();
        cx.spawn(async move |_, cx| {
            while let Some(request) = requests.recv().await {
                desk.update(cx, |s, cx| s.answer(request, cx));
            }
        })
        .detach();
        cx.observe_self(|s, _| s.tray.show(s.sharing.tray_state()))
            .detach();
        let desk = cx.weak_entity();
        cx.on_window_closed(move |cx, closed| {
            let desk = desk.clone();
            // The desk may be closing this window itself, so it can only be updated afterwards.
            cx.defer(move |cx| {
                let _ = desk.update(cx, |s, cx| s.window_closed(closed, cx));
            });
        })
        .detach();
    }

    fn answer(&mut self, request: Request, cx: &mut Context<Self>) {
        match request {
            Request::Open => self.show_main_window(cx),
            Request::ToggleSharing => self.toggle_sharing(cx),
            Request::Quit => {
                self.end_session(cx);
                cx.quit()
            }
            Request::TrayShown(shown) => {
                self.tray_shown = shown;
                self.refresh_sharing_windows(cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn show_main_window(&mut self, cx: &mut Context<Self>) {
        match self.main_window {
            MainWindow::Opening => return,
            MainWindow::Open(_) => return self.activate_main_window(cx),
            MainWindow::Closed => self.main_window = MainWindow::Opening,
        }
        let bounds = Bounds::centered(None, size(px(LAUNCHER_WIDTH), px(LAUNCHER_HEIGHT)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(LAUNCHER_MIN_WIDTH), px(LAUNCHER_MIN_HEIGHT))),
            app_id: Some(APP_ID.into()),
            icon: Some(Arc::new(logo_pixels(128))),
            window_decorations: OWN_FRAME,
            window_background: BEHIND_OWN_FRAME,
            ..Default::default()
        };
        let desk = cx.entity();
        let window = cx.open_window(options, move |w, cx| {
            w.set_window_title("Raydesk");
            desk.update(cx, |s, cx| s.window_opened(w, cx));
            desk
        });
        cx.spawn(async move |this, cx| {
            if let Err(e) = window.await {
                eprintln!("{}", t!("error.window.open", reason = e : {:#}));
                let _ = this.update(cx, |s, cx| s.main_window_gone(cx));
            }
        })
        .detach();
        cx.activate(true);
    }

    pub(crate) fn activate_main_window(&self, cx: &mut App) {
        if let MainWindow::Open(window) = self.main_window {
            let _ = cx.update_window(window, |_, w, _| w.activate_window());
        }
    }

    fn window_opened(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.main_window = MainWindow::Open(w.window_handle());
        (self.surface, self.clipboard) = surface::connect_platform(w, self.platform.clone());
        self.first_focus(cx).focus(w, cx);
        cx.observe_window_activation(w, |s, w, cx| {
            if !w.is_window_active() {
                // Another program may hold the pointer without moving it out of this window.
                s.surface.hide_pointer(false);
                if let Some(remote) = &mut s.remote {
                    remote.reset()
                }
            } else {
                s.push_clipboard(Cause::Return, cx);
            }
            if let Some(remote) = &s.remote {
                remote.gamepads.set_active(w.is_window_active());
            }
            // A window that is not in front may not be drawn for long.
            s.follow_mouse(w, cx);
            cx.notify()
        })
        .detach();
        let desk = cx.weak_entity();
        w.on_window_should_close(cx, move |_, cx| {
            let _ = desk.update(cx, |s, cx| s.clear_main_window(cx));
            true
        });
        self.refresh = Some(self.refresh_profile(Duration::ZERO, cx));
    }

    /// The window may still be changing on the desktop, so nothing here may touch it.
    fn clear_main_window(&mut self, cx: &mut Context<Self>) {
        self.end_session(cx);
        // The video surface belongs to the window and has to go first.
        self.surface = Default::default();
    }

    pub(crate) fn close_main_window(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.clear_main_window(cx);
        w.remove_window();
    }

    fn window_closed(&mut self, closed: WindowId, cx: &mut Context<Self>) {
        if matches!(self.main_window, MainWindow::Open(w) if w.window_id() == closed) {
            self.main_window_gone(cx);
        }
    }

    /// Keeps the program running where the tray can bring its window back.
    fn main_window_gone(&mut self, cx: &mut Context<Self>) {
        self.main_window = MainWindow::Closed;
        self.refresh = None;
        self.clear_main_window(cx);
        self.clipboard = Default::default();
        self.close_overlay();
        // Whoever has not chosen a server yet goes on with what they typed.
        if self.settings.server.is_empty() {
            self.hub.open_page(Page::Server);
        } else if !self.needs_another_key() {
            self.hub.open_page(Page::Home);
        }
        if !self.tray_shown {
            cx.quit();
        }
    }
}
