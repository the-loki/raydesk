//! What this computer remembers between two starts of the program.

use crate::{access::RandomPassword, api::is_same_server};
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
    /// The random password of this computer, unless each is good for one caller only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub random: Option<RandomPassword>,
    pub single_use: bool,
    /// The hash of the password that the user chose. It lets callers in only while it is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    pub password_on: bool,
    /// The login that the program goes on with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
    /// Computers that were reached by their number, the latest first.
    pub recent: Vec<Recent>,
    /// What this computer sends at most while it is shared, unless a controller chooses otherwise.
    pub fps: u32,
    pub mbps: u32,
    pub picture: PictureSettings,
}

/// How other computers show here, and what is asked of them. What is left out stays as they have it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PictureSettings {
    pub fit: Fit,
    pub fps: Option<u32>,
    pub mbps: Option<u32>,
    pub lines: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    #[default]
    Contain,
    Stretch,
    /// One pixel of the picture on each of the screen.
    Original,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recent {
    pub id: i64,
    pub name: String,
    /// The one that opened the computer the last time.
    pub password: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            server: String::new(),
            key: String::new(),
            language: None,
            share: false,
            random: None,
            single_use: false,
            password: None,
            password_on: false,
            login: None,
            recent: Vec::new(),
            fps: 60,
            mbps: 15,
            picture: PictureSettings::default(),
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

/// The locales that the program speaks, and whether each is the one shown now.
pub fn languages() -> Vec<(Cow<'static, str>, bool)> {
    let shown = t!("language.name");
    rust_i18n::available_locales!()
        .into_iter()
        .map(|locale| {
            let holds = t!("language.name", locale = locale) == shown;
            (locale, holds)
        })
        .collect()
}

const RECENT: usize = 8;

impl Settings {
    /// Another server gets nothing that belonged to the one before, and does not find this computer
    /// shared until its user shares it there.
    pub fn choose_server(&mut self, address: String) {
        if !self.server.is_empty() && !is_same_server(&self.server, &address) {
            self.key.clear();
            self.login = None;
            self.recent.clear();
            self.share = false;
        }
        self.server = address;
    }

    pub fn remember_recent(&mut self, computer: Recent) {
        self.recent.retain(|known| known.id != computer.id);
        self.recent.insert(0, computer);
        self.recent.truncate(RECENT);
    }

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
