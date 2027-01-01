use super::{
    linux::{Access, Formats, LIMIT, contents},
    *,
};
use ashpd::{
    desktop::{
        Session,
        clipboard::{Clipboard as Proxy, SetSelectionOptions},
        remote_desktop::RemoteDesktop,
    },
    zbus::{
        self, Connection,
        wire::{OwnedObjectPath, OwnedVariant, Variant},
    },
};
use futures_util::{StreamExt, pin_mut};
use std::{collections::HashMap, sync::Arc};
use tokio::{io::AsyncWriteExt, net::unix::pipe, sync::watch, time::timeout};
use tokio_util::task::AbortOnDropHandle;

type Remote = Arc<Session<RemoteDesktop>>;

impl Clipboard {
    pub(crate) async fn request(bus: Connection, session: Remote) -> Self {
        let access = match Portal::request(bus, session).await {
            Ok(portal) => Access::Portal(portal),
            Err(ashpd::Error::PortalNotFound(_)) => Access::Local,
            Err(ashpd::Error::Zbus(zbus::Error::FDO(err))) if matches!(*err, zbus::fdo::Error::InvalidArgs(ref reason) if reason.contains("org.freedesktop.portal.Clipboard")) => {
                Access::Local
            }
            Err(error) => {
                eprintln!("{}", t!("error.clipboard.ask", reason = error));
                Access::Disabled
            }
        };
        Self {
            access,
            #[cfg(test)]
            fake: None,
        }
    }

    pub(crate) fn authorize(mut self, enabled: bool) -> Self {
        if !enabled && matches!(self.access, Access::Portal(_)) {
            self.access = Access::Disabled;
        }
        self
    }
}

/// What the clipboard has now.
#[derive(Default)]
struct Offered {
    formats: Vec<String>,
    /// Whether it is what this session put there, which some desktops do not let it read.
    own: bool,
}

pub(super) struct Portal {
    proxy: Arc<Proxy>,
    session: Remote,
    selection: watch::Sender<Arc<Formats>>,
    _task: AbortOnDropHandle<()>,
    offered: watch::Receiver<Offered>,
    /// Hears of what others copied.
    changes: watch::Sender<()>,
    _observer: AbortOnDropHandle<()>,
}

impl Portal {
    // The portal associates access with this connection and this single desktop session.
    async fn request(bus: Connection, session: Remote) -> ashpd::Result<Self> {
        let proxy = Arc::new(Proxy::with_connection(bus).await?);
        proxy.request(&session, Default::default()).await?;
        let (selection, current) = watch::channel(Arc::new(Formats::new()));
        let (changed, offered) = watch::channel(Offered::default());
        let changes = watch::Sender::default();
        let (reader, others) = (proxy.clone(), changes.clone());
        let observer = tokio::spawn(async move {
            let Ok(owners) = reader.receive_signal("SelectionOwnerChanged").await else {
                return;
            };
            pin_mut!(owners);
            while let Some(msg) = owners.next().await {
                let mut fields = msg
                    .body()
                    .deserialize::<(OwnedObjectPath, HashMap<String, OwnedVariant>)>()
                    .map_or_else(|_| HashMap::new(), |(_, fields)| fields);
                let own = fields.remove("session_is_owner");
                let formats = fields.remove("mime_types").and_then(mime_types);
                let own = own.is_some_and(|own| bool::try_from(own).unwrap_or(false));
                changed.send_replace(Offered {
                    formats: formats.unwrap_or_default(),
                    own,
                });
                if !own {
                    others.send_replace(());
                }
            }
        });
        let writer = proxy.clone();
        let grant = session.clone();
        let task = tokio::spawn(async move {
            let Ok(transfers) = writer.receive_selection_transfer::<RemoteDesktop>().await else {
                return;
            };
            pin_mut!(transfers);
            while let Some((_, mime, serial)) = transfers.next().await {
                let value = current.borrow().clone();
                let write = async {
                    let (_, data) = value
                        .iter()
                        .find(|(name, _)| *name == mime)
                        .context(t!("error.clipboard.other_format"))?;
                    let fd = writer.selection_write(&grant, serial).await?;
                    let mut pipe = pipe::Sender::from_owned_fd(fd.into())?;
                    pipe.write_all(data).await?;
                    Ok::<_, anyhow::Error>(())
                };
                let ok = matches!(timeout(LIMIT, write).await, Ok(Ok(())));
                let _ = writer.selection_write_done(&grant, serial, ok).await;
            }
        });
        Ok(Self {
            proxy,
            session,
            selection,
            _task: AbortOnDropHandle::new(task),
            offered,
            changes,
            _observer: AbortOnDropHandle::new(observer),
        })
    }

    pub async fn offer(&self, formats: Formats) -> Result<()> {
        let names: Vec<_> = formats.iter().map(|(name, _)| *name).collect();
        let old = self.selection.send_replace(Arc::new(formats));
        let options = SetSelectionOptions::default().set_mime_types(&names[..]);
        if let Err(err) = self.proxy.set_selection(&self.session, options).await {
            self.selection.send_replace(old);
            return Err(err.into());
        }
        Ok(())
    }

    pub fn formats(&self) -> Vec<String> {
        self.offered.borrow().formats.clone()
    }

    pub fn watch(&self) -> watch::Receiver<()> {
        self.changes.subscribe()
    }

    pub async fn read(&self, kind: Kind, format: &str) -> Result<Contents> {
        if self.offered.borrow().own {
            let formats = self.selection.borrow().clone();
            let own = formats.iter().find(|(name, _)| *name == format);
            let (_, data) = own.context(t!("error.clipboard.nothing"))?;
            return contents(kind, data.clone());
        }
        let fd = self.proxy.selection_read(&self.session, format).await?;
        Clipboard::receive(kind, fd.into()).await
    }
}

impl Drop for Portal {
    /// Some desktops empty the clipboard with the session. X11 contents are not bound to one, and
    /// Wayland applications get them too.
    fn drop(&mut self) {
        if self.offered.borrow().own {
            let _ = x11::offer(self.selection.borrow().to_vec());
        }
    }
}

// Some portal versions wrap the string array in a single-field D-Bus struct.
fn mime_types(v: OwnedVariant) -> Option<Vec<String>> {
    match Variant::from(v) {
        Variant::Structure(s) => <(Vec<String>,)>::try_from(s).ok().map(|a| a.0),
        v => Vec::try_from(v).ok(),
    }
}
