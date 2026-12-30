use super::{ICON_SIZE, Request, TrayState, icon};
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};

pub(crate) struct Tray {
    /// Lives on the thread that owns the windows, whose message loop also serves the icon.
    icon: Option<TrayIcon>,
    shown: (TrayState, String),
}

fn image(state: &TrayState) -> Option<Icon> {
    Icon::from_rgba(icon(state), ICON_SIZE, ICON_SIZE).ok()
}

fn menu(state: &TrayState) -> tray_icon::menu::Result<Menu> {
    let menu = Menu::new();
    menu.append(&MenuItem::new(state.summary(), false, None))?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&MenuItem::with_id("open", t!("tray.open"), true, None))?;
    if *state != TrayState::NotEnrolled {
        let shared = state.is_shared();
        menu.append(&CheckMenuItem::with_id(
            "share",
            t!("tray.share"),
            true,
            shared,
            None,
        ))?;
    }
    menu.append(&MenuItem::with_id("quit", t!("tray.quit"), true, None))?;
    Ok(menu)
}

impl Tray {
    /// Adds the icon. `requests` tells whether it could be shown.
    pub(crate) fn new(requests: UnboundedSender<Request>) -> Self {
        let events = requests.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let _ = events.send(match event.id.as_ref() {
                "open" => Request::Open,
                "share" => Request::ToggleSharing,
                "quit" => Request::Quit,
                _ => return,
            });
        })));
        let events = requests.clone();
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = events.send(Request::Open);
            }
        }));
        let state = TrayState::default();
        let shown = (state.clone(), rust_i18n::locale().to_string());
        let mut builder = TrayIconBuilder::new()
            .with_tooltip("Raydesk")
            .with_menu_on_left_click(false);
        if let Ok(menu) = menu(&state) {
            builder = builder.with_menu(Box::new(menu));
        }
        if let Some(image) = image(&state) {
            builder = builder.with_icon(image);
        }
        let icon = builder
            .build()
            .inspect_err(|e| log::warn!("No tray: {e}"))
            .ok();
        let _ = requests.send(Request::TrayShown(icon.is_some()));
        Self { icon, shown }
    }

    pub(crate) fn show(&mut self, state: TrayState) {
        let next = (state, rust_i18n::locale().to_string());
        if next == self.shown {
            return;
        }
        self.shown = next;
        let state = &self.shown.0;
        let Some(icon) = &self.icon else { return };
        let _ = icon.set_icon(image(state));
        let _ = icon.set_tooltip(Some(format!("Raydesk · {}", state.summary())));
        if let Ok(menu) = menu(state) {
            icon.set_menu(Some(Box::new(menu)));
        }
    }
}
