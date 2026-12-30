use super::*;
use image::{ExtendedColorType, ImageEncoder, ImageFormat, ImageReader, codecs::png::PngEncoder};
use std::io::Cursor;

#[cfg(test)]
#[derive(Clone, Default)]
pub(crate) struct FakeClipboard(std::sync::Arc<std::sync::Mutex<FakeClipboardData>>);

#[cfg(test)]
#[derive(Default)]
enum FakeClipboardData {
    #[default]
    Empty,
    Memory(Kind, Vec<u8>),
    Files(Vec<PathBuf>),
}

#[derive(Default)]
pub struct Clipboard {
    local: Option<arboard::Clipboard>,
    #[cfg(target_os = "linux")]
    access: portal::Access,
    #[cfg(test)]
    fake: Option<FakeClipboard>,
}

#[cfg(target_os = "linux")]
mod portal;
#[cfg(target_os = "linux")]
mod tools;

impl Clipboard {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn for_viewer() -> Self {
        Self {
            local: None,
            #[cfg(target_os = "linux")]
            access: portal::Access::Controller,
            #[cfg(test)]
            fake: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn memory() -> Self {
        Self {
            local: None,
            #[cfg(target_os = "linux")]
            access: portal::Access::Local,
            fake: Some(FakeClipboard::default()),
        }
    }

    #[cfg(test)]
    pub(crate) fn share_memory(&self) -> Self {
        Self {
            local: None,
            #[cfg(target_os = "linux")]
            access: portal::Access::Local,
            fake: self.fake.clone(),
        }
    }

    fn system(&mut self) -> Result<&mut arboard::Clipboard> {
        if self.local.is_none() {
            self.local = Some(arboard::Clipboard::new()?);
        }
        Ok(self.local.as_mut().unwrap())
    }

    pub async fn set_files(&mut self, paths: &[PathBuf]) -> Result<()> {
        ensure!(
            !paths.is_empty() && paths.len() <= 32,
            t!("error.clipboard.file_count")
        );
        #[cfg(test)]
        if let Some(fake) = &self.fake {
            *fake.0.lock().unwrap() = FakeClipboardData::Files(paths.to_vec());
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        if let Some(selection) = self.selection()? {
            return selection.set_files(paths).await;
        }
        self.system()?.set().file_list(paths)?;
        Ok(())
    }

    pub async fn set(&mut self, kind: Kind, data: Vec<u8>) -> Result<()> {
        match kind {
            Kind::Text => {
                ensure!(
                    data.len() as u64 <= TEXT_MAX,
                    t!("error.clipboard.text_long")
                );
                let text = String::from_utf8(data)?;
                ensure!(!text.contains('\0'), t!("error.clipboard.text_null"));
                #[cfg(test)]
                if let Some(fake) = &self.fake {
                    *fake.0.lock().unwrap() =
                        FakeClipboardData::Memory(Kind::Text, text.into_bytes());
                    return Ok(());
                }
                #[cfg(target_os = "linux")]
                if let Some(selection) = self.selection()? {
                    return selection.set(kind, text.into_bytes()).await;
                }
                self.system()?.set_text(text)?;
            }
            Kind::Png => {
                ensure!(
                    data.len() as u64 <= PNG_MAX,
                    t!("error.clipboard.picture_large")
                );
                let (w, h) = ImageReader::with_format(Cursor::new(&data), ImageFormat::Png)
                    .into_dimensions()?;
                ensure!(
                    w <= 8192 && h <= 8192 && u64::from(w) * u64::from(h) <= 16_777_216,
                    t!("error.clipboard.picture_pixels")
                );
                let rgba =
                    image::load_from_memory_with_format(&data, ImageFormat::Png)?.into_rgba8();
                #[cfg(test)]
                if let Some(fake) = &self.fake {
                    *fake.0.lock().unwrap() = FakeClipboardData::Memory(Kind::Png, data);
                    return Ok(());
                }
                #[cfg(target_os = "linux")]
                if let Some(selection) = self.selection()? {
                    return selection.set(kind, data).await;
                }
                self.system()?.set_image(arboard::ImageData {
                    width: w as usize,
                    height: h as usize,
                    bytes: rgba.into_raw().into(),
                })?;
            }
            _ => bail!(t!("error.clipboard.unsupported")),
        }
        Ok(())
    }

    pub async fn read(&mut self) -> Result<Vec<Outgoing>> {
        #[cfg(test)]
        if let Some(fake) = &self.fake {
            let snapshot = match &*fake.0.lock().unwrap() {
                FakeClipboardData::Empty => bail!(t!("error.clipboard.nothing")),
                FakeClipboardData::Memory(kind, bytes) => Ok((*kind, bytes.clone())),
                FakeClipboardData::Files(paths) => Err(paths.clone()),
            };
            return match snapshot {
                Ok((kind, bytes)) => memory(kind, bytes),
                Err(paths) => files(paths),
            };
        }
        #[cfg(target_os = "linux")]
        if let Some(selection) = self.selection()? {
            return selection.read().await;
        }
        let system = self.system()?;
        if let Ok(paths) = system.get().file_list()
            && !paths.is_empty()
        {
            return files(paths);
        }
        let (kind, data) = if let Ok(pixels) = system.get_image() {
            ensure!(
                pixels.width <= 8192
                    && pixels.height <= 8192
                    && pixels.width * pixels.height <= 16_777_216,
                t!("error.clipboard.picture_pixels")
            );
            let mut data = vec![];
            PngEncoder::new(&mut data).write_image(
                &pixels.bytes,
                pixels.width as u32,
                pixels.height as u32,
                ExtendedColorType::Rgba8,
            )?;
            (Kind::Png, data)
        } else {
            (
                Kind::Text,
                system
                    .get_text()
                    .context(t!("error.clipboard.nothing"))?
                    .into_bytes(),
            )
        };
        memory(kind, data)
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

fn memory(kind: Kind, data: Vec<u8>) -> Result<Vec<Outgoing>> {
    let offer = Offer {
        kind,
        size: data.len() as u64,
        name: String::new(),
        more: false,
    };
    Ok(vec![Outgoing::new(offer, Cursor::new(data))?])
}
