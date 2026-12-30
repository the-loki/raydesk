use super::*;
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
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::unix::pipe,
    sync::watch,
    time::timeout,
};
use tokio_util::task::AbortOnDropHandle;
use url::Url;

const TEXT: &[&str] = &["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
const PNG: &[&str] = &["image/png"];
const URI: &[&str] = &["text/uri-list"];
const LIMIT: Duration = Duration::from_secs(5);
type Remote = Arc<Session<RemoteDesktop>>;

#[derive(Default)]
pub(super) enum Access {
    #[default]
    Local,
    Disabled,
    Remote(Portal),
    Controller,
    Tools,
}

pub(super) enum SelectionAccess<'a> {
    Portal(&'a Portal),
    Tools,
}

impl Clipboard {
    // This fallback is available only for explicit local actions in the viewer.
    pub(super) fn selection(&mut self) -> Result<Option<SelectionAccess<'_>>> {
        if matches!(self.access, Access::Controller)
            && std::env::var_os("WAYLAND_DISPLAY").is_some()
            && self.system().is_err()
        {
            self.access = Access::Tools;
        }
        match &self.access {
            Access::Controller | Access::Local => Ok(None),
            Access::Disabled => bail!(t!("error.clipboard.denied")),
            Access::Remote(portal) => Ok(Some(SelectionAccess::Portal(portal))),
            Access::Tools => Ok(Some(SelectionAccess::Tools)),
        }
    }

    pub(crate) async fn request(bus: Connection, session: Remote) -> Self {
        let access = match Portal::request(bus, session).await {
            Ok(portal) => Access::Remote(portal),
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
            local: None,
            access,
            #[cfg(test)]
            fake: None,
        }
    }

    pub(crate) fn authorize(mut self, enabled: bool) -> Self {
        if !enabled && matches!(self.access, Access::Remote(_)) {
            self.access = Access::Disabled;
        }
        self
    }
}

struct Selection {
    types: &'static [&'static str],
    data: Vec<u8>,
}

pub(super) struct Portal {
    proxy: Arc<Proxy>,
    session: Remote,
    selection: watch::Sender<Option<Arc<Selection>>>,
    _task: AbortOnDropHandle<()>,
    formats: watch::Receiver<Vec<String>>,
    _observer: AbortOnDropHandle<()>,
}

impl Portal {
    // The portal associates access with this connection and this single desktop session.
    async fn request(bus: Connection, session: Remote) -> ashpd::Result<Self> {
        let proxy = Arc::new(Proxy::with_connection(bus).await?);
        proxy.request(&session, Default::default()).await?;
        let (selection, current) = watch::channel::<Option<Arc<Selection>>>(None);
        let (changed, formats) = watch::channel(Vec::new());
        let reader = proxy.clone();
        let observer = tokio::spawn(async move {
            let Ok(owners) = reader.receive_signal("SelectionOwnerChanged").await else {
                return;
            };
            pin_mut!(owners);
            while let Some(msg) = owners.next().await {
                let types = msg
                    .body()
                    .deserialize::<(OwnedObjectPath, HashMap<String, OwnedVariant>)>()
                    .ok()
                    .and_then(|(_, mut fields)| fields.remove("mime_types"))
                    .and_then(mime_types)
                    .unwrap_or_default();
                changed.send_replace(types);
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
                    let value = value.context(t!("error.clipboard.empty"))?;
                    ensure!(
                        value.types.contains(&mime.as_str()),
                        t!("error.clipboard.other_format")
                    );
                    let fd = writer.selection_write(&grant, serial).await?;
                    let mut pipe = pipe::Sender::from_owned_fd(fd.into())?;
                    pipe.write_all(&value.data).await?;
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
            formats,
            _observer: AbortOnDropHandle::new(observer),
        })
    }
}

impl SelectionAccess<'_> {
    pub async fn set_files(&self, paths: &[PathBuf]) -> Result<()> {
        let mut list = String::new();
        for path in paths {
            let url = Url::from_file_path(path.canonicalize()?)
                .map_err(|_| anyhow::anyhow!(t!("error.clipboard.path")))?;
            list.push_str(url.as_str());
            list.push_str("\r\n");
        }
        self.set(Kind::Copy, list.into_bytes()).await
    }

    pub async fn set(&self, kind: Kind, data: Vec<u8>) -> Result<()> {
        let types = match kind {
            Kind::Text => TEXT,
            Kind::Png => PNG,
            Kind::Copy => URI,
            _ => bail!(t!("error.clipboard.format")),
        };
        let Self::Portal(portal) = self else {
            return timeout(LIMIT, super::tools::copy(types[0], &data)).await?;
        };
        let old = portal
            .selection
            .send_replace(Some(Arc::new(Selection { types, data })));
        let options = SetSelectionOptions::default().set_mime_types(types);
        if let Err(err) = portal.proxy.set_selection(&portal.session, options).await {
            portal.selection.send_replace(old);
            return Err(err.into());
        }
        Ok(())
    }

    pub async fn read(&self) -> Result<Vec<Outgoing>> {
        let offered = match self {
            Self::Portal(portal) => portal.formats.borrow().clone(),
            Self::Tools => {
                let bytes =
                    timeout(LIMIT, super::tools::paste(&["--list-types"], 16 * 1024)).await??;
                String::from_utf8(bytes)?
                    .lines()
                    .map(str::to_owned)
                    .collect()
            }
        };
        let (kind, mime) = Clipboard::format(|mime| offered.iter().any(|v| v == mime))
            .context(t!("error.clipboard.nothing"))?;
        match self {
            Self::Portal(portal) => {
                let fd = portal.proxy.selection_read(&portal.session, mime).await?;
                Clipboard::receive(kind, fd.into()).await
            }
            Self::Tools => {
                let data = timeout(
                    LIMIT,
                    super::tools::paste(&["--no-newline", "--type", mime], limit(kind)),
                )
                .await??;
                contents(kind, data)
            }
        }
    }
}

fn limit(kind: Kind) -> u64 {
    if kind == Kind::Png { PNG_MAX } else { TEXT_MAX }
}

impl Clipboard {
    pub fn format(available: impl Fn(&str) -> bool) -> Option<(Kind, &'static str)> {
        [(URI, Kind::Copy), (PNG, Kind::Png), (TEXT, Kind::Text)]
            .into_iter()
            .find_map(|(types, kind)| {
                types
                    .iter()
                    .find(|mime| available(mime))
                    .map(|&mime| (kind, mime))
            })
    }
    pub(crate) async fn receive(kind: Kind, fd: std::os::fd::OwnedFd) -> Result<Vec<Outgoing>> {
        let mut reader = pipe::Receiver::from_owned_fd(fd)?.take(limit(kind) + 1);
        let mut data = Vec::new();
        timeout(LIMIT, reader.read_to_end(&mut data)).await??;
        contents(kind, data)
    }
}
fn contents(kind: Kind, data: Vec<u8>) -> Result<Vec<Outgoing>> {
    ensure!(!data.is_empty(), t!("error.clipboard.empty"));
    ensure!(
        data.len() as u64 <= limit(kind),
        t!("error.transfer.too_large")
    );
    if kind == Kind::Copy {
        let paths = std::str::from_utf8(&data)?
            .lines()
            .filter(|v| !v.is_empty() && !v.starts_with('#'))
            .take(33)
            .map(|v| {
                Url::parse(v)?
                    .to_file_path()
                    .map_err(|_| anyhow::anyhow!(t!("error.clipboard.local_only")))
            })
            .collect::<Result<Vec<_>>>()?;
        return files(paths);
    }
    memory(kind, data)
}

// Some portal versions wrap the string array in a single-field D-Bus struct.
fn mime_types(v: OwnedVariant) -> Option<Vec<String>> {
    match Variant::from(v) {
        Variant::Structure(s) => <(Vec<String>,)>::try_from(s).ok().map(|a| a.0),
        v => Vec::try_from(v).ok(),
    }
}
