use super::{ICON_SIZE, Request, TrayState, icon};
use ksni::{
    Icon, MenuItem, OfflineReason, ToolTip, TrayMethods,
    menu::{CheckmarkItem, StandardItem},
};
use std::{
    borrow::Cow,
    sync::atomic::{AtomicBool, Ordering},
};
use tokio::sync::{mpsc::UnboundedSender, watch};

struct Item {
    state: TrayState,
    requests: UnboundedSender<Request>,
    offline: AtomicBool,
}

impl Item {
    fn ask(&self, request: Request) {
        let _ = self.requests.send(request);
    }
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        "org.raydesk.Raydesk".into()
    }

    fn title(&self) -> String {
        "Raydesk".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        let mut data = icon(&self.state);
        for pixel in data.as_chunks_mut::<4>().0 {
            pixel.rotate_right(1); // RGBA to ARGB
        }
        let size = ICON_SIZE as i32;
        vec![Icon {
            width: size,
            height: size,
            data,
        }]
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: "Raydesk".into(),
            description: self.state.summary(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.ask(Request::Open);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let entry = |label: Cow<str>, request| {
            StandardItem {
                label: label.into(),
                activate: Box::new(move |item: &mut Self| item.ask(request)),
                ..Default::default()
            }
            .into()
        };
        let mut menu = vec![
            StandardItem {
                label: self.state.summary(),
                enabled: false,
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            entry(t!("tray.open"), Request::Open),
        ];
        if self.state != TrayState::NotEnrolled {
            menu.push(
                CheckmarkItem {
                    label: t!("tray.share").into(),
                    checked: self.state.is_shared(),
                    activate: Box::new(|item: &mut Self| item.ask(Request::ToggleSharing)),
                    ..Default::default()
                }
                .into(),
            );
        }
        menu.push(entry(t!("tray.quit"), Request::Quit));
        menu
    }

    fn watcher_online(&self) {
        self.ask(Request::TrayShown(true));
    }

    fn watcher_offline(&self, _: OfflineReason) -> bool {
        self.offline.store(true, Ordering::Relaxed);
        self.ask(Request::TrayShown(false));
        true
    }
}

pub(crate) struct Tray {
    states: watch::Sender<(TrayState, String)>,
}

impl Tray {
    /// Registers the icon. The desktop may offer its tray later or never, which `requests` tells.
    pub(crate) fn new(requests: UnboundedSender<Request>) -> Self {
        let (states, mut changes) =
            watch::channel((TrayState::default(), rust_i18n::locale().to_string()));
        tokio::spawn(async move {
            let item = Item {
                state: TrayState::default(),
                requests: requests.clone(),
                offline: AtomicBool::new(false),
            };
            let handle = match item.assume_sni_available(true).spawn().await {
                Ok(handle) => handle,
                Err(e) => return log::warn!("No tray: {e}"),
            };
            let shown = handle
                .update(|item| !item.offline.load(Ordering::Relaxed))
                .await;
            let _ = requests.send(Request::TrayShown(shown == Some(true)));
            while changes.changed().await.is_ok() {
                let (state, _) = changes.borrow_and_update().clone();
                handle.update(|item| item.state = state).await;
            }
        });
        Self { states }
    }

    pub(crate) fn show(&mut self, state: TrayState) {
        let next = (state, rust_i18n::locale().to_string());
        self.states.send_if_modified(|shown| {
            let changed = *shown != next;
            *shown = next;
            changed
        });
    }
}
