//! What this computer remembers between two starts of the program.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub server: String,
    /// The key that the server asks for before it lets anyone sign in.
    pub key: String,
    /// The locale chosen in the program. Without a choice it follows the system.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Share this computer whenever the program runs.
    pub share: bool,
    /// The hash of the password that lets callers from other accounts in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    pub fps: u32,
    pub mbps: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            server: String::new(),
            key: String::new(),
            language: None,
            share: false,
            password: None,
            fps: 60,
            mbps: 15,
        }
    }
}

pub fn settings_path() -> Result<PathBuf> {
    crate::api::config_file("settings.json")
}

/// Shows the texts of this program in the chosen language, or in the one of the system.
pub fn use_saved_language() {
    let chosen = settings_path()
        .and_then(|path| Settings::load(&path))
        .ok()
        .and_then(|settings| settings.language);
    rust_i18n::set_locale(&chosen.or_else(sys_locale::get_locale).unwrap_or_default());
}

/// The locales of the languages that the program does not show now.
pub fn other_languages() -> Vec<Cow<'static, str>> {
    let shown = t!("language.name");
    let mut locales = rust_i18n::available_locales!();
    locales.retain(|locale| t!("language.name", locale = locale) != shown);
    locales
}

impl Settings {
    /// Reads the saved settings. A computer without any gets the defaults, which share nothing.
    pub fn load(path: &Path) -> Result<Self> {
        let data = match fs::read(path) {
            Ok(data) => data,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => {
                return Err(e).with_context(|| t!("error.config.settings", path = path.display()));
            }
        };
        let mut settings: Self = serde_json::from_slice(&data)
            .with_context(|| t!("error.config.settings_damaged", path = path.display()))?;
        settings.fps = settings.fps.clamp(1, 120);
        settings.mbps = settings.mbps.clamp(1, 100);
        Ok(settings)
    }

    /// Replaces the saved settings at once, readable by this user alone.
    pub fn save(&self, path: &Path) -> Result<()> {
        let parent = path.parent().context(t!("error.config.directory"))?;
        fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(&mut file, self)?;
        file.persist(path)?;
        Ok(())
    }
}
