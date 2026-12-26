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
}

impl Access {
    pub fn get(&self) -> Result<Option<&Portal>> {
        match self {
            Self::Local => Ok(None),
            Self::Disabled => bail!("本次桌面会话未授权访问剪贴板"),
            Self::Remote(portal) => Ok(Some(portal)),
        }
    }
}

impl Clipboard {
    pub(crate) async fn request(bus: Connection, session: Remote) -> Self {
        let access = match Portal::request(bus, session).await {
            Ok(portal) => Access::Remote(portal),
            Err(ashpd::Error::PortalNotFound(_)) => Access::Local,
            Err(ashpd::Error::Zbus(zbus::Error::FDO(err))) if matches!(*err, zbus::fdo::Error::InvalidArgs(ref reason) if reason.contains("org.freedesktop.portal.Clipboard")) => {
                Access::Local
            }
            Err(error) => {
                eprintln!("无法请求桌面剪贴板授权，{error}");
                Access::Disabled
            }
        };
        Self {
            local: None,
            access,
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
                    let value = value.context("剪贴板为空")?;
                    ensure!(value.types.contains(&mime.as_str()), "剪贴板格式不符");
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

    pub async fn set_files(&self, paths: &[PathBuf]) -> Result<()> {
        let mut list = String::new();
        for path in paths {
            let url = Url::from_file_path(path.canonicalize()?)
                .map_err(|_| anyhow::anyhow!("无效文件路径"))?;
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
            _ => bail!("剪贴板格式无效"),
        };
        let old = self
            .selection
            .send_replace(Some(Arc::new(Selection { types, data })));
        let options = SetSelectionOptions::default().set_mime_types(types);
        if let Err(err) = self.proxy.set_selection(&self.session, options).await {
            self.selection.send_replace(old);
            return Err(err.into());
        }
        Ok(())
    }

    pub async fn read(&self) -> Result<Vec<Outgoing>> {
        let offered = self.formats.borrow().clone();
        for (types, kind, max) in [
            (URI, Kind::Copy, TEXT_MAX),
            (PNG, Kind::Png, PNG_MAX),
            (TEXT, Kind::Text, TEXT_MAX),
        ] {
            for &mime in types {
                if !offered.iter().any(|v| v == mime) {
                    continue;
                }
                let Ok(fd) = self.proxy.selection_read(&self.session, mime).await else {
                    continue;
                };
                let mut reader = pipe::Receiver::from_owned_fd(fd.into())?.take(max + 1);
                let mut data = Vec::new();
                timeout(LIMIT, reader.read_to_end(&mut data)).await??;
                if data.is_empty() {
                    continue;
                }
                ensure!(data.len() as u64 <= max, "内容超出大小限制");
                if kind == Kind::Copy {
                    let paths = std::str::from_utf8(&data)?
                        .lines()
                        .filter(|v| !v.is_empty() && !v.starts_with('#'))
                        .take(33)
                        .map(|v| {
                            Url::parse(v)?
                                .to_file_path()
                                .map_err(|_| anyhow::anyhow!("只允许本地文件"))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    return files(paths);
                }
                return memory(kind, data);
            }
        }
        bail!("剪贴板中没有文本、图片或文件")
    }
}

// Some portal versions wrap the string array in a single-field D-Bus struct.
fn mime_types(v: OwnedVariant) -> Option<Vec<String>> {
    match Variant::from(v) {
        Variant::Structure(s) => <(Vec<String>,)>::try_from(s).ok().map(|a| a.0),
        v => Vec::try_from(v).ok(),
    }
}
