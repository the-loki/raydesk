//! The Windows clipboard.
#[cfg(windows)]
pub(super) use access::Access;

/// Applications here expect both characters at the end of a line, and those elsewhere only one.
fn with_windows_lines(text: &str) -> String {
    with_plain_lines(text).replace('\n', "\r\n")
}

fn with_plain_lines(text: &str) -> String {
    text.replace("\r\n", "\n")
}

#[cfg(windows)]
mod access {
    use super::{super::*, *};
    use image::{DynamicImage, RgbaImage};
    use std::time::Duration;
    use windows_sys::Win32::System::DataExchange::{
        GetClipboardSequenceNumber, IsClipboardFormatAvailable, RegisterClipboardFormatW,
    };

    /// Between two looks at the number that grows with every change.
    const PAUSE: Duration = Duration::from_millis(200);

    #[derive(Default)]
    pub(in super::super) struct Access(Option<arboard::Clipboard>);

    impl Access {
        fn system(&mut self) -> Result<&mut arboard::Clipboard> {
            if self.0.is_none() {
                self.0 = Some(arboard::Clipboard::new()?);
            }
            Ok(self.0.as_mut().unwrap())
        }

        pub async fn set(&mut self, contents: Contents) -> Result<()> {
            let system = self.system()?;
            match contents {
                Contents::Files(paths) => system.set().file_list(&paths)?,
                Contents::Memory(Kind::Text, data) => {
                    system.set_text(with_windows_lines(std::str::from_utf8(&data)?))?
                }
                Contents::Memory(_, data) => {
                    let pixels =
                        image::load_from_memory_with_format(&data, ImageFormat::Png)?.into_rgba8();
                    system.set_image(arboard::ImageData {
                        width: pixels.width() as usize,
                        height: pixels.height() as usize,
                        bytes: pixels.into_raw().into(),
                    })?
                }
            }
            Ok(())
        }

        pub fn watch(&self) -> Result<watch::Receiver<()>> {
            let (changes, watched) = watch::channel(());
            let count = || unsafe { GetClipboardSequenceNumber() };
            let (mut told, mut last) = (count(), count());
            tokio::spawn(async move {
                while !changes.is_closed() {
                    tokio::time::sleep(PAUSE).await;
                    let now = count();
                    // Applications add one format after the other.
                    if now != told && now == last {
                        told = now;
                        changes.send_replace(());
                    }
                    last = now;
                }
            });
            Ok(watched)
        }

        pub fn is_quiet(&self) -> bool {
            true
        }

        pub async fn read(&mut self) -> Result<Option<Copied>> {
            let secret = unsafe {
                IsClipboardFormatAvailable(RegisterClipboardFormatW(windows_sys::w!(
                    "ExcludeClipboardContentFromMonitorProcessing"
                ))) != 0
            };
            let found = |contents| Ok(Some(Copied { contents, secret }));
            let system = self.system()?;
            if let Ok(paths) = system.get().file_list()
                && !paths.is_empty()
            {
                return found(Contents::Files(paths));
            }
            // Cells of a spreadsheet are offered as a picture too.
            if let Ok(text) = system.get_text()
                && !text.is_empty()
            {
                let text = with_plain_lines(&text).into_bytes();
                return found(Contents::Memory(Kind::Text, text));
            }
            let picture = match system.get_image() {
                Err(arboard::Error::ContentNotAvailable) => return Ok(None),
                picture => picture?,
            };
            ensure!(
                picture.width <= 8192
                    && picture.height <= 8192
                    && picture.width * picture.height <= 16_777_216,
                t!("error.clipboard.picture_pixels")
            );
            let (width, height) = (picture.width as u32, picture.height as u32);
            let pixels = RgbaImage::from_raw(width, height, picture.bytes.into_owned())
                .context(t!("error.clipboard.read"))?;
            let mut picture = DynamicImage::from(pixels);
            // Without transparency a large picture stays below the limit that it had as a file.
            if picture
                .as_bytes()
                .iter()
                .skip(3)
                .step_by(4)
                .all(|a| *a == 255)
            {
                picture = picture.into_rgb8().into();
            }
            let mut data = Cursor::new(vec![]);
            picture.write_to(&mut data, ImageFormat::Png)?;
            found(Contents::Memory(Kind::Png, data.into_inner()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_ends_change_with_the_system() {
        assert_eq!(with_windows_lines("a\nb\r\nc"), "a\r\nb\r\nc");
        assert_eq!(with_plain_lines("a\r\nb\nc\r"), "a\nb\nc\r");
    }
}
