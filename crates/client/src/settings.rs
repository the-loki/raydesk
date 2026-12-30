//! What this computer remembers between two starts of the program.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub server: String,
    /// The key that the server asks for before it lets anyone sign in.
    pub key: String,
    /// Share this computer whenever the program runs.
    pub share: bool,
    pub unattended: bool,
    pub fps: u32,
    pub mbps: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            server: String::new(),
            key: String::new(),
            share: false,
            unattended: false,
            fps: 60,
            mbps: 15,
        }
    }
}

pub fn settings_path() -> Result<PathBuf> {
    crate::api::config_file("settings.json")
}

impl Settings {
    /// Reads the saved settings. A computer without any gets the defaults, which share nothing.
    pub fn load(path: &Path) -> Result<Self> {
        let data = match fs::read(path) {
            Ok(data) => data,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e).with_context(|| format!("无法读取设置 {}", path.display())),
        };
        let mut settings: Self = serde_json::from_slice(&data)
            .with_context(|| format!("设置文件已损坏 {}", path.display()))?;
        settings.fps = settings.fps.clamp(1, 120);
        settings.mbps = settings.mbps.clamp(1, 100);
        Ok(settings)
    }

    /// Replaces the saved settings at once, readable by this user alone.
    pub fn save(&self, path: &Path) -> Result<()> {
        let parent = path.parent().context("未找到配置目录")?;
        fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(&mut file, self)?;
        file.persist(path)?;
        Ok(())
    }
}
