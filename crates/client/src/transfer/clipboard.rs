use super::*;
use image::{ImageFormat, ImageReader};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    io::Cursor,
    sync::Mutex,
};
use tokio::sync::watch;

/// Tells contents apart. It is the same for what the other computer sent and for what the clipboard
/// here makes of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Mark {
    /// What someone copied.
    pub copied: u64,
    /// Files can change afterwards.
    version: u64,
}

/// The last text that this program copied for a single person.
static OWN_SECRET: Mutex<Option<Mark>> = Mutex::new(None);

/// Keeps a text that is about to be copied from going to other computers unasked.
pub fn keep_secret(text: &str) {
    let text = Contents::Memory(Kind::Text, text.as_bytes().to_vec());
    *OWN_SECRET.lock().unwrap() = Some(text.mark());
}

/// The start of the name of the directory with files that only the clipboard knows about.
pub(super) const PLACE: &str = "raydesk-";

/// What a clipboard has.
#[derive(Clone)]
pub enum Contents {
    Memory(Kind, Vec<u8>),
    Files(Vec<PathBuf>),
    /// Something that cannot go to another computer.
    Other,
}

#[derive(Clone)]
pub struct Copied {
    pub contents: Contents,
    /// Whether an application asks to keep it from spreading.
    pub secret: bool,
}

impl Copied {
    /// Whether it may go to another computer although nobody asked for it.
    pub(super) fn spreads(&self) -> bool {
        // Two computers that control each other would pass these files on forever.
        let brought = |path: &PathBuf| {
            path.parent().is_some_and(|place| {
                let name = place.file_name().unwrap_or_default().to_string_lossy();
                let real = |dir: &Path| dir.canonicalize().ok();
                name.starts_with(PLACE)
                    && place.parent().and_then(real) == real(&std::env::temp_dir())
            })
        };
        !self.secret
            && *OWN_SECRET.lock().unwrap() != Some(self.contents.mark())
            && !matches!(&self.contents, Contents::Files(paths) if paths.iter().any(brought))
    }
}

impl Contents {
    pub(super) fn mark(&self) -> Mark {
        let (mut hash, mut version) = (DefaultHasher::new(), DefaultHasher::new());
        match self {
            Self::Memory(Kind::Text, text) => text
                .split(|byte| *byte == b'\n')
                .for_each(|line| line.strip_suffix(b"\r").unwrap_or(line).hash(&mut hash)),
            // This system keeps the pixels of a picture and not its file.
            Self::Memory(Kind::Png, data) if cfg!(windows) => picture(data)
                .map(|picture| picture.into_rgb8().into_raw())
                .unwrap_or_default()
                .hash(&mut hash),
            Self::Memory(_, data) => data.hash(&mut hash),
            Self::Files(paths) => {
                for path in paths {
                    if is_elsewhere(path) {
                        path.hash(&mut hash);
                        continue;
                    }
                    let real = path.canonicalize();
                    real.as_ref().unwrap_or(path).hash(&mut hash);
                    let meta = path.metadata().ok();
                    meta.map(|meta| (meta.len(), meta.modified().ok()))
                        .hash(&mut version);
                }
            }
            Self::Other => {}
        }
        Mark {
            copied: hash.finish(),
            version: version.finish(),
        }
    }

    pub fn offers(self) -> Result<Vec<Outgoing>> {
        let (kind, data) = match self {
            Self::Files(paths) => return files(paths),
            Self::Other => bail!(t!("error.clipboard.nothing")),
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

    #[cfg(test)]
    pub(crate) fn empty(&self) {
        self.fake.as_ref().unwrap().0.send_replace(None);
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
                // Applications only get pictures that are known to be complete.
                picture(data)?;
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

    /// Nothing if the clipboard is empty.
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

fn picture(png: &[u8]) -> Result<image::DynamicImage> {
    let (w, h) = ImageReader::with_format(Cursor::new(png), ImageFormat::Png).into_dimensions()?;
    ensure!(
        w <= 8192 && h <= 8192 && u64::from(w) * u64::from(h) <= 16_777_216,
        t!("error.clipboard.picture_pixels")
    );
    Ok(image::load_from_memory_with_format(png, ImageFormat::Png)?)
}

/// Looking at a file of another computer in the network can take very long.
fn is_elsewhere(path: &Path) -> bool {
    cfg!(windows) && path.to_string_lossy().starts_with(r"\\")
}

fn files(paths: Vec<PathBuf>) -> Result<Vec<Outgoing>> {
    ensure!(!paths.is_empty(), t!("error.clipboard.no_files"));
    ensure!(paths.len() <= 32, t!("error.clipboard.file_count"));
    let mut result = Vec::new();
    for path in &paths {
        ensure!(path.is_absolute(), t!("error.clipboard.file_path"));
        ensure!(!is_elsewhere(path), t!("error.clipboard.local_only"));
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
