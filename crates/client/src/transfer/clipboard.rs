use super::*;
use image::{ImageFormat, ImageReader};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    io::Cursor,
};
use tokio::sync::watch;

/// What a clipboard has.
#[derive(Clone)]
pub enum Contents {
    Memory(Kind, Vec<u8>),
    Files(Vec<PathBuf>),
}

#[derive(Clone)]
pub struct Copied {
    pub contents: Contents,
    /// Whether an application asks to keep it from spreading.
    pub secret: bool,
}

impl Contents {
    /// Tells contents apart. It is the same for what the other computer sent and for what the
    /// clipboard here makes of it.
    pub(super) fn mark(&self) -> u64 {
        let mut hash = DefaultHasher::new();
        match self {
            Self::Memory(Kind::Text, text) => text
                .split(|byte| *byte == b'\n')
                .for_each(|line| line.strip_suffix(b"\r").unwrap_or(line).hash(&mut hash)),
            // This system keeps the pixels of a picture and not its file.
            Self::Memory(Kind::Png, data) if cfg!(windows) => {
                image::load_from_memory_with_format(data, ImageFormat::Png)
                    .map(|picture| picture.into_rgb8().into_raw())
                    .unwrap_or_default()
                    .hash(&mut hash)
            }
            Self::Memory(_, data) => data.hash(&mut hash),
            Self::Files(paths) => {
                for path in paths {
                    path.canonicalize().ok().hash(&mut hash);
                    let meta = path.metadata().ok();
                    meta.map(|meta| (meta.len(), meta.modified().ok()))
                        .hash(&mut hash);
                }
            }
        }
        hash.finish()
    }

    pub fn offers(self) -> Result<Vec<Outgoing>> {
        let (kind, data) = match self {
            Self::Files(paths) => return files(paths),
            Self::Memory(kind, data) => (kind, data),
        };
        let offer = Offer {
            kind,
            size: data.len() as u64,
            name: String::new(),
            more: false,
            unasked: false,
        };
        Ok(vec![Outgoing::new(offer, Cursor::new(data))?])
    }
}

#[cfg(test)]
#[derive(Clone, Default)]
pub(crate) struct FakeClipboard(watch::Sender<Option<Copied>>);

#[derive(Default)]
pub struct Clipboard {
    #[cfg(target_os = "linux")]
    access: linux::Access,
    #[cfg(windows)]
    access: windows::Access,
    #[cfg(test)]
    fake: Option<FakeClipboard>,
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(target_os = "linux")]
mod tools;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(any(windows, test))]
mod windows;
#[cfg(target_os = "linux")]
mod x11;

impl Clipboard {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn for_viewer() -> Self {
        Self {
            #[cfg(target_os = "linux")]
            access: linux::Access::Controller,
            #[cfg(windows)]
            access: Default::default(),
            #[cfg(test)]
            fake: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn memory() -> Self {
        Self {
            fake: Some(FakeClipboard::default()),
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(crate) fn share_memory(&self) -> Self {
        Self {
            fake: self.fake.clone(),
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(crate) fn set_secret(&self, contents: Contents) {
        let secret = true;
        let fake = self.fake.as_ref().unwrap();
        fake.0.send_replace(Some(Copied { contents, secret }));
    }

    pub async fn set(&mut self, contents: Contents) -> Result<()> {
        match &contents {
            Contents::Files(paths) => ensure!(
                !paths.is_empty() && paths.len() <= 32,
                t!("error.clipboard.file_count")
            ),
            Contents::Memory(Kind::Text, data) => {
                ensure!(
                    data.len() as u64 <= TEXT_MAX,
                    t!("error.clipboard.text_long")
                );
                let text = std::str::from_utf8(data)?;
                ensure!(!text.contains('\0'), t!("error.clipboard.text_null"));
            }
            Contents::Memory(Kind::Png, data) => {
                ensure!(
                    data.len() as u64 <= PNG_MAX,
                    t!("error.clipboard.picture_large")
                );
                let (w, h) = ImageReader::with_format(Cursor::new(data), ImageFormat::Png)
                    .into_dimensions()?;
                ensure!(
                    w <= 8192 && h <= 8192 && u64::from(w) * u64::from(h) <= 16_777_216,
                    t!("error.clipboard.picture_pixels")
                );
                // Applications only get pictures that are known to be complete.
                image::load_from_memory_with_format(data, ImageFormat::Png)?;
            }
            _ => bail!(t!("error.clipboard.unsupported")),
        }
        #[cfg(test)]
        if let Some(fake) = &self.fake {
            let secret = false;
            fake.0.send_replace(Some(Copied { contents, secret }));
            return Ok(());
        }
        self.access.set(contents).await
    }

    pub async fn read(&mut self) -> Result<Option<Copied>> {
        #[cfg(test)]
        if let Some(fake) = &self.fake {
            return Ok(fake.0.borrow().clone());
        }
        self.access.read().await
    }

    /// Learns of every change of the clipboard from now on.
    pub(crate) fn watch(&self) -> Result<watch::Receiver<()>> {
        #[cfg(test)]
        if let Some(fake) = &self.fake {
            let mut contents = fake.0.subscribe();
            let (changes, watched) = watch::channel(());
            tokio::spawn(async move {
                while contents.changed().await.is_ok() && changes.send(()).is_ok() {}
            });
            return Ok(watched);
        }
        self.access.watch()
    }

    /// Whether nobody notices that the clipboard is used.
    pub(crate) fn is_quiet(&self) -> bool {
        #[cfg(test)]
        if self.fake.is_some() {
            return true;
        }
        self.access.is_quiet()
    }
}

fn files(paths: Vec<PathBuf>) -> Result<Vec<Outgoing>> {
    ensure!(!paths.is_empty(), t!("error.clipboard.no_files"));
    ensure!(paths.len() <= 32, t!("error.clipboard.file_count"));
    let mut result = Vec::new();
    for path in &paths {
        ensure!(path.is_absolute(), t!("error.clipboard.file_path"));
        #[cfg(windows)]
        ensure!(
            !path.to_string_lossy().starts_with(r"\\"),
            t!("error.clipboard.local_only")
        );
        let mut file = Outgoing::local(path, Kind::Copy)?;
        file.offer.more = result.len() + 1 < paths.len();
        result.push(file);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::time::timeout;

    #[tokio::test]
    #[ignore = "needs an isolated clipboard"]
    async fn the_system_tells_about_changes_and_keeps_contents_recognizable() {
        let mut clipboard = Clipboard::new();
        let mut changes = clipboard.watch().unwrap();
        let mut png = Cursor::new(vec![]);
        let pixels =
            image::RgbaImage::from_fn(40, 30, |x, y| image::Rgba([x as u8, y as u8, 9, 255]));
        pixels.write_to(&mut png, ImageFormat::Png).unwrap();
        for contents in [
            Contents::Memory(Kind::Text, b"one\r\ntwo\nthree ".to_vec()),
            Contents::Memory(Kind::Png, png.into_inner()),
        ] {
            let mark = contents.mark();
            clipboard.set(contents).await.unwrap();
            let change = timeout(Duration::from_secs(3), changes.changed()).await;
            change.unwrap().unwrap();
            let copied = clipboard.read().await.unwrap().unwrap();
            assert_eq!(copied.contents.mark(), mark);
        }
        let more = timeout(Duration::from_secs(1), changes.changed()).await;
        assert!(more.is_err(), "the same change was told twice");
    }
}
