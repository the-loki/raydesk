//! How other computers looked when they were last seen, kept between two starts of the program.

use crate::theme::PICTURE_WIDTH;
use gpui::RenderImage;
use raydesk_client::settings::save_privately;
use std::{collections::HashMap, fs, io::Cursor, path::PathBuf, sync::Arc};

type Picture = image::RgbaImage;

pub(crate) struct LastPictures {
    /// Without it they are only kept while the program runs.
    folder: Option<PathBuf>,
    shown: HashMap<i64, Arc<RenderImage>>,
    latest: Option<i64>,
}

/// How high the last picture is kept. The other side chooses the shape, which no screen makes higher
/// than this.
pub(crate) fn small_height(width: u32, height: u32) -> u32 {
    (PICTURE_WIDTH * height)
        .div_ceil(width)
        .min(4 * PICTURE_WIDTH)
}

fn shown(picture: Picture) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![image::Frame::new(picture)]))
}

/// The screen wants blue first, a file red.
fn swap_red_and_blue(picture: &mut Picture) {
    for pixel in picture.pixels_mut() {
        pixel.0.swap(0, 2);
    }
}

impl LastPictures {
    pub(crate) fn load(folder: Option<PathBuf>) -> Self {
        let files = folder.iter().filter_map(|folder| fs::read_dir(folder).ok());
        let read = |file: fs::DirEntry| {
            let path = file.path();
            let id: i64 = path.file_stem()?.to_str()?.parse().ok()?;
            let mut picture = image::open(&path).ok()?.into_rgba8();
            swap_red_and_blue(&mut picture);
            Some((file.metadata().ok()?.modified().ok()?, id, shown(picture)))
        };
        let mut known: Vec<_> = files.flatten().flatten().filter_map(read).collect();
        known.sort_by_key(|(taken, ..)| *taken);
        Self {
            latest: known.last().map(|(_, id, _)| *id),
            shown: known
                .into_iter()
                .map(|(_, id, shown)| (id, shown))
                .collect(),
            folder,
        }
    }

    /// The computer that was seen last.
    pub(crate) fn latest(&self) -> Option<i64> {
        self.latest
    }

    pub(crate) fn get(&self, id: i64) -> Option<Arc<RenderImage>> {
        self.shown.get(&id).cloned()
    }

    fn file(&self, id: i64) -> Option<PathBuf> {
        Some(self.folder.as_ref()?.join(format!("{id}.png")))
    }

    /// Takes a picture with blue first, and returns the one that it replaces.
    pub(crate) fn keep(&mut self, id: i64, picture: Picture) -> Option<Arc<RenderImage>> {
        if let Some(path) = self.file(id) {
            let mut picture = picture.clone();
            swap_red_and_blue(&mut picture);
            let mut png = Vec::new();
            let kept = picture
                .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
                .map_err(anyhow::Error::from)
                .and_then(|()| save_privately(&path, &png));
            if let Err(e) = kept {
                log::warn!(target: "raydesk", "the last picture is not kept: {e:#}");
            }
        }
        self.latest = Some(id);
        self.shown.insert(id, shown(picture))
    }

    /// Forgets all but these, and returns what is not shown any more.
    pub(crate) fn keep_only(&mut self, ids: &[i64]) -> Vec<Arc<RenderImage>> {
        let gone: Vec<_> = self
            .shown
            .keys()
            .filter(|id| !ids.contains(id))
            .copied()
            .collect();
        gone.into_iter()
            .filter_map(|id| {
                if let Some(path) = self.file(id) {
                    let _ = fs::remove_file(path);
                }
                self.shown.remove(&id)
            })
            .collect()
    }

    pub(crate) fn forget_all(&mut self) -> Vec<Arc<RenderImage>> {
        if let Some(folder) = &self.folder {
            let _ = fs::remove_dir_all(folder);
        }
        self.shown.drain().map(|(_, picture)| picture).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{LastPictures, Picture, small_height};

    #[test]
    fn a_picture_keeps_its_shape_unless_no_screen_has_it() {
        assert_eq!(small_height(1920, 1080), 270);
        assert_eq!(small_height(1080, 1920), 854);
        assert_eq!(small_height(8192, 16), 1);
        assert_eq!(small_height(16, 8192), 1920);
    }

    #[test]
    fn a_picture_looks_the_same_after_a_restart_until_it_is_forgotten() {
        let folder = std::env::temp_dir().join(format!("raydesk-pictures-{}", std::process::id()));
        let load = || LastPictures::load(Some(folder.clone()));
        let blue_first = Picture::from_pixel(4, 2, image::Rgba([200, 30, 10, 255]));

        let mut pictures = load();
        assert!(pictures.get(7).is_none());
        assert!(pictures.keep(7, blue_first.clone()).is_none());
        assert!(pictures.keep(7, blue_first.clone()).is_some());
        std::thread::sleep(std::time::Duration::from_millis(20));
        pictures.keep(8, blue_first.clone());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file = std::fs::metadata(folder.join("7.png")).unwrap();
            assert_eq!(file.permissions().mode() & 0o077, 0);
        }

        let mut pictures = load();
        assert_eq!(pictures.latest(), Some(8));
        let kept = pictures.get(7).unwrap();
        assert_eq!(kept.as_bytes(0).unwrap(), blue_first.as_raw().as_slice());
        assert!(pictures.keep_only(&[7, 8, 9]).is_empty());
        assert_eq!(pictures.keep_only(&[8]).len(), 1);
        assert!(load().get(7).is_none() && load().get(8).is_some());
        assert_eq!(pictures.forget_all().len(), 1);
        assert!(load().get(8).is_none());
    }
}
