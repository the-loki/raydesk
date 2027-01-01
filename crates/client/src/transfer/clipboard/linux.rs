//! The clipboards of Linux desktops. All of them offer contents in named formats, which are read
//! one at a time.
use super::*;
use std::time::Duration;
use tokio::{io::AsyncReadExt, net::unix::pipe, task::spawn_blocking, time::timeout};
use url::Url;
use wl_clipboard_rs::{copy, paste, utils};

const TEXT: &[&str] = &["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
const PNG: &[&str] = &["image/png"];
const FILES: &[&str] = &["text/uri-list"];
/// Password managers offer this beside what nobody else should keep.
const SECRET: &str = "x-kde-passwordManagerHint";
/// Several file managers paste nothing but their own format.
const FILE_MANAGERS: [&str; 2] = [
    "x-special/gnome-copied-files",
    "x-special/mate-copied-files",
];
pub(super) const LIMIT: Duration = Duration::from_secs(5);

/// The same contents in every format that applications ask for.
pub(super) type Formats = Vec<(&'static str, Vec<u8>)>;

#[derive(Default)]
pub(super) enum Access {
    #[default]
    Local,
    Disabled,
    Portal(portal::Portal),
    Controller,
}

enum Desktop<'a> {
    X11,
    Wayland,
    Portal(&'a portal::Portal),
    Tools,
}

impl Access {
    fn desktop(&self) -> Result<Desktop<'_>> {
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
        Ok(match self {
            Self::Disabled => bail!(t!("error.clipboard.denied")),
            Self::Portal(portal) => Desktop::Portal(portal),
            _ if wayland && utils::is_primary_selection_supported().is_ok() => Desktop::Wayland,
            // The tools take the focus for a moment, so only explicit local actions use them.
            Self::Controller if wayland && !x11::is_available() => Desktop::Tools,
            _ => Desktop::X11,
        })
    }

    pub async fn set(&self, contents: Contents) -> Result<()> {
        let paths = match contents {
            Contents::Memory(kind, data) => {
                let names = if kind == Kind::Png { PNG } else { TEXT };
                let formats = names.iter().map(|&name| (name, data.clone()));
                return self.offer(formats.collect()).await;
            }
            Contents::Files(paths) => paths,
            Contents::Other => bail!(t!("error.clipboard.unsupported")),
        };
        let urls = paths
            .iter()
            .map(|path| {
                Url::from_file_path(path.canonicalize()?)
                    .map(String::from)
                    .map_err(|_| anyhow::anyhow!(t!("error.clipboard.path")))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut formats = vec![(FILES[0], (urls.join("\r\n") + "\r\n").into_bytes())];
        let copied = format!("copy\n{}", urls.join("\n")).into_bytes();
        formats.extend(FILE_MANAGERS.map(|name| (name, copied.clone())));
        self.offer(formats).await
    }

    async fn offer(&self, formats: Formats) -> Result<()> {
        match self.desktop()? {
            Desktop::X11 => x11::offer(formats),
            Desktop::Wayland => {
                let sources = formats.into_iter().map(|(name, data)| copy::MimeSource {
                    source: copy::Source::Bytes(data.into()),
                    mime_type: copy::MimeType::Specific(name.into()),
                });
                copy::Options::new()
                    .copy_multi(sources.collect())
                    .context(t!("error.clipboard.write_wayland"))
            }
            Desktop::Portal(portal) => portal.offer(formats).await,
            // One process of this tool offers one format.
            Desktop::Tools => {
                let (name, data) = &formats[0];
                timeout(LIMIT, tools::copy(name, data)).await?
            }
        }
    }

    pub fn watch(&self) -> Result<watch::Receiver<()>> {
        match self.desktop()? {
            Desktop::X11 => x11::watch(),
            Desktop::Wayland => wayland::watch(),
            Desktop::Portal(portal) => Ok(portal.watch()),
            Desktop::Tools => bail!(t!("error.clipboard.unsupported")),
        }
    }

    pub fn is_quiet(&self) -> bool {
        !matches!(self.desktop(), Err(_) | Ok(Desktop::Tools))
    }

    async fn offered(&self, desktop: &Desktop<'_>) -> Result<Vec<String>> {
        Ok(match desktop {
            Desktop::X11 => spawn_blocking(x11::formats).await??,
            Desktop::Wayland => {
                match paste::get_mime_types(paste::ClipboardType::Regular, paste::Seat::Unspecified)
                {
                    Err(paste::Error::ClipboardEmpty) => vec![],
                    names => names
                        .context(t!("error.clipboard.read_wayland"))?
                        .into_iter()
                        .collect(),
                }
            }
            Desktop::Portal(portal) => portal.formats(),
            Desktop::Tools => {
                let names = timeout(LIMIT, tools::paste(&["--list-types"], 16 * 1024)).await??;
                String::from_utf8(names)?
                    .lines()
                    .map(str::to_owned)
                    .collect()
            }
        })
    }

    pub async fn read(&self) -> Result<Option<Copied>> {
        let desktop = self.desktop()?;
        let offered = self.offered(&desktop).await?;
        if offered.is_empty() {
            return Ok(None);
        }
        let Some((kind, name)) = Clipboard::format(|name| offered.iter().any(|v| v == name)) else {
            let (contents, secret) = (Contents::Other, false);
            return Ok(Some(Copied { contents, secret }));
        };
        let contents = match &desktop {
            Desktop::X11 => {
                let data = spawn_blocking(move || x11::read(name, limit(kind))).await??;
                contents(kind, data)?
            }
            Desktop::Wayland => {
                let (pipe, _) = paste::get_contents(
                    paste::ClipboardType::Regular,
                    paste::Seat::Unspecified,
                    paste::MimeType::Specific(name),
                )
                .context(t!("error.clipboard.read_wayland"))?;
                Clipboard::receive(kind, pipe.into()).await?
            }
            Desktop::Portal(portal) => portal.read(kind, name).await?,
            Desktop::Tools => {
                let args = ["--no-newline", "--type", name];
                let data = timeout(LIMIT, tools::paste(&args, limit(kind))).await??;
                contents(kind, data)?
            }
        };
        let is_secret =
            |names: &[String]| Clipboard::is_secret(|name| names.iter().any(|v| v == name));
        // Someone may have copied a secret just before the contents were read. The tools would take
        // the focus once more, and nobody uses them unasked.
        let secret = is_secret(&offered)
            || !matches!(desktop, Desktop::Tools)
                && self
                    .offered(&desktop)
                    .await
                    .map_or(true, |now| is_secret(&now));
        Ok(Some(Copied { contents, secret }))
    }
}

fn limit(kind: Kind) -> u64 {
    if kind == Kind::Png { PNG_MAX } else { TEXT_MAX }
}

impl Clipboard {
    /// Chooses what to read. Cells of a spreadsheet are offered as a picture too, while a copied
    /// picture is not offered as text.
    pub fn format(available: impl Fn(&str) -> bool) -> Option<(Kind, &'static str)> {
        [(FILES, Kind::Copy), (TEXT, Kind::Text), (PNG, Kind::Png)]
            .into_iter()
            .find_map(|(names, kind)| {
                let name = names.iter().find(|name| available(name))?;
                Some((kind, *name))
            })
    }

    /// Whether an application asks to keep what it offers from spreading.
    pub fn is_secret(available: impl Fn(&str) -> bool) -> bool {
        available(SECRET)
    }

    pub(crate) async fn receive(kind: Kind, fd: std::os::fd::OwnedFd) -> Result<Contents> {
        let mut reader = pipe::Receiver::from_owned_fd(fd)?.take(limit(kind) + 1);
        let mut data = Vec::new();
        timeout(LIMIT, reader.read_to_end(&mut data)).await??;
        contents(kind, data)
    }
}

pub(super) fn contents(kind: Kind, data: Vec<u8>) -> Result<Contents> {
    ensure!(!data.is_empty(), t!("error.clipboard.empty"));
    ensure!(
        data.len() as u64 <= limit(kind),
        t!("error.transfer.too_large")
    );
    if kind != Kind::Copy {
        return Ok(Contents::Memory(kind, data));
    }
    let list = std::str::from_utf8(&data)?;
    let entries: Vec<_> = list
        .lines()
        .filter(|v| !v.is_empty() && !v.starts_with('#'))
        .take(33)
        .collect();
    // The address of a web page is text.
    if !entries.iter().any(|entry| entry.starts_with("file:")) {
        return Ok(Contents::Memory(
            Kind::Text,
            entries.join("\n").into_bytes(),
        ));
    }
    let paths = entries
        .into_iter()
        .map(|entry| {
            Url::parse(entry)?
                .to_file_path()
                .map_err(|_| anyhow::anyhow!(t!("error.clipboard.local_only")))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Contents::Files(paths))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chosen(offered: &[&str]) -> Option<Kind> {
        Clipboard::format(|name| offered.contains(&name)).map(|(kind, _)| kind)
    }

    #[test]
    fn cells_are_read_as_text_and_pictures_and_files_as_themselves() {
        let cells = ["image/png", "text/html", "UTF8_STRING"];
        assert_eq!(chosen(&cells), Some(Kind::Text));
        assert_eq!(chosen(&["text/html", "image/png"]), Some(Kind::Png));
        let files = ["text/plain", "text/uri-list", "image/png"];
        assert_eq!(chosen(&files), Some(Kind::Copy));
        assert_eq!(chosen(&["text/html"]), None);
    }

    #[test]
    fn a_list_without_files_is_sent_as_text() {
        let list = b"# a comment\r\nhttps://example.org/a\r\nhttps://example.org/b\r\n".to_vec();
        let Contents::Memory(Kind::Text, text) = contents(Kind::Copy, list).unwrap() else {
            panic!("the list is not sent as text");
        };
        assert_eq!(text, b"https://example.org/a\nhttps://example.org/b");
        let mixed = b"file:///etc/hostname\r\nsmb://server/a\r\n".to_vec();
        assert!(contents(Kind::Copy, mixed).is_err());
    }
}
