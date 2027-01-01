mod clipboard;
pub(crate) mod wire;
use anyhow::{Context, Result, bail, ensure};
pub use clipboard::{Clipboard, Contents, Copied, keep_secret};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub const CHUNK: usize = 16 * 1024;
pub const INBOX_LIMIT: usize = 1024;
pub const INBOX_PAGE: usize = 48;
const FILE_MAX: u64 = 8 * 1024 * 1024 * 1024;
const TEXT_MAX: u64 = 1024 * 1024;
const PNG_MAX: u64 = 16 * 1024 * 1024;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingFile {
    pub name: String,
    pub bytes: u64,
    pub path: PathBuf,
}

/// Why the clipboard here goes to the other computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// Someone asked for it in the menu.
    Menu,
    /// The session has the focus again. Nobody asked, so nobody hears about it.
    Return,
    Paste(u64),
}

#[derive(Debug)]
pub enum Transfer {
    Upload(PathBuf),
    Download(String),
    List,
    Push(Cause),
    #[cfg(target_os = "linux")]
    Selection {
        cause: Cause,
        kind: Kind,
        fd: std::os::fd::OwnedFd,
    },
    Pull,
}

impl Transfer {
    /// Why it sends the clipboard, if it does.
    fn cause(&self) -> Option<Cause> {
        match self {
            Self::Push(cause) => Some(*cause),
            #[cfg(target_os = "linux")]
            Self::Selection { cause, .. } => Some(*cause),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferEvent {
    Progress {
        name: String,
        transferred: u64,
        total: u64,
        upload: bool,
    },
    Complete(String),
    ClipboardReady(u64),
    /// The clipboard of the other computer is the newer one now.
    RemoteCopied,
    /// It has nothing any more.
    RemoteEmptied,
    Items(Vec<FileInfo>),
    Error(String),
}

#[derive(Debug, Clone)]
pub struct Inbox(PathBuf);

impl Inbox {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self(root.into())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn begin(&self, offer: Offer) -> Result<Incoming> {
        Incoming::begin(&self.0, offer)
    }

    pub fn open(&self, name: &str) -> Result<Outgoing> {
        Outgoing::inbox(&self.0, name)
    }

    pub fn list(&self) -> Result<Vec<FileInfo>> {
        let mut entries = Vec::new();
        if self.0.try_exists()? {
            ensure!(
                !fs::symlink_metadata(&self.0)?.is_symlink(),
                t!("error.transfer.inbox_link")
            );
            for file in fs::read_dir(&self.0)?.take(INBOX_LIMIT) {
                let entry = file?;
                let Some(name) = entry.file_name().to_str().map(String::from) else {
                    continue;
                };
                if check_name(&name).is_ok() && entry.file_type()?.is_file() {
                    entries.push(FileInfo {
                        name,
                        size: entry.metadata()?.len(),
                    });
                }
            }
        }
        Ok(entries)
    }
}

#[derive(Serialize, Deserialize, Debug, Copy, Clone, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    File,
    Copy,
    Text,
    Png,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Offer {
    pub kind: Kind,
    #[serde(default)]
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub more: bool,
    /// Gives way to anything newer in the clipboard.
    #[serde(default)]
    pub unasked: bool,
}

impl Offer {
    fn check(&self) -> Result<()> {
        ensure!(
            !self.more || self.kind == Kind::Copy,
            t!("error.transfer.batch")
        );
        let limit = match self.kind {
            Kind::File | Kind::Copy => {
                check_name(&self.name)?;
                FILE_MAX
            }
            Kind::Text => TEXT_MAX,
            Kind::Png => PNG_MAX,
        };
        ensure!(self.size <= limit, t!("error.transfer.too_large"));
        Ok(())
    }
}

fn check_name(name: &str) -> Result<()> {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "AUX" | "PRN" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|pre| {
        stem.strip_prefix(pre).is_some_and(|n| {
            n.chars().count() == 1 && n.chars().all(|c| c.is_ascii_digit() || "¹²³".contains(c))
        })
    });
    ensure!(
        !reserved
            && (1..=220).contains(&name.len())
            && !name.starts_with('.')
            && !name.ends_with('.')
            && name.trim() == name
            && !name.chars().any(|c| c.is_control()
                || "/\\:*?\"<>|".contains(c)
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')),
        t!("error.transfer.name_unsafe")
    );
    Ok(())
}

enum Sink {
    File(NamedTempFile),
    Memory(Vec<u8>),
}

pub struct Incoming {
    target: Sink,
    offer: Offer,
    bytes: u64,
}

pub enum Received {
    File(PathBuf),
    Clipboard(Vec<u8>),
}

impl Incoming {
    pub fn begin(root: &Path, offer: Offer) -> Result<Self> {
        offer.check()?;
        let target = match offer.kind {
            Kind::Text | Kind::Png => Sink::Memory(Vec::with_capacity(offer.size as usize)),
            Kind::File | Kind::Copy => {
                fs::create_dir_all(root)?;
                ensure!(
                    !fs::symlink_metadata(root)?.is_symlink(),
                    t!("error.transfer.inbox_link")
                );
                Sink::File(NamedTempFile::new_in(root)?)
            }
        };
        Ok(Self {
            target,
            offer,
            bytes: 0,
        })
    }

    pub fn push(&mut self, data: &[u8]) -> Result<()> {
        ensure!(
            !data.is_empty()
                && data.len() <= CHUNK
                && data.len() as u64 <= self.offer.size - self.bytes,
            t!("error.transfer.part_size")
        );
        match &mut self.target {
            Sink::File(f) => f.write_all(data)?,
            Sink::Memory(v) => v.extend_from_slice(data),
        }
        self.bytes += data.len() as u64;
        Ok(())
    }

    pub fn finish(self) -> Result<Received> {
        ensure!(
            self.bytes == self.offer.size,
            t!("error.transfer.incomplete")
        );
        let mut file = match self.target {
            Sink::Memory(v) => return Ok(Received::Clipboard(v)),
            Sink::File(f) => f,
        };
        file.as_file().sync_all()?;
        let root = file
            .path()
            .parent()
            .context(t!("error.transfer.inbox"))?
            .to_path_buf();
        let name = &self.offer.name;
        let path = Path::new(name);
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .context(t!("error.transfer.name"))?;
        let suffix = &name[stem.len()..];
        for i in 0..1000 {
            let dest = if i == 0 {
                root.join(name)
            } else {
                root.join(format!("{stem} ({i}){suffix}"))
            };
            match file.persist_noclobber(&dest) {
                Ok(_) => return Ok(Received::File(dest)),
                Err(e) if e.error.kind() == ErrorKind::AlreadyExists => file = e.file,
                Err(e) => return Err(e.error.into()),
            }
        }
        bail!(t!("error.transfer.same_names"))
    }
}

pub struct Outgoing {
    pub offer: Offer,
    reader: Box<dyn std::io::Read + Send>,
    left: u64,
}

impl Outgoing {
    pub fn inbox(root: &Path, name: &str) -> Result<Self> {
        check_name(name)?;
        ensure!(
            !fs::symlink_metadata(root)?.is_symlink(),
            t!("error.transfer.inbox_link")
        );
        Self::local(&root.join(name), Kind::File)
    }

    fn local(path: &Path, kind: Kind) -> Result<Self> {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .context(t!("error.transfer.name_encoding"))?
            .to_owned();
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(
                windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
            );
        }
        let file = options.open(path)?;
        let meta = file.metadata()?;
        ensure!(meta.is_file(), t!("error.transfer.regular_files"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(meta.nlink() == 1, t!("error.transfer.hard_link"));
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Storage::FileSystem::*;
            let mut info = BY_HANDLE_FILE_INFORMATION::default();
            ensure!(
                unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0
                    && info.nNumberOfLinks == 1
                    && info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0,
                t!("error.transfer.link")
            );
        }
        Self::new(
            Offer {
                kind,
                size: meta.len(),
                name,
                more: false,
                unasked: false,
            },
            file,
        )
    }

    fn new(offer: Offer, reader: impl std::io::Read + Send + 'static) -> Result<Self> {
        offer.check()?;
        Ok(Self {
            left: offer.size,
            offer,
            reader: Box::new(reader),
        })
    }

    pub fn next_chunk(&mut self) -> Result<Option<bytes::Bytes>> {
        if self.left == 0 {
            return Ok(None);
        }
        let mut buf = vec![0; self.left.min(CHUNK as u64) as usize];
        self.reader.read_exact(&mut buf)?;
        self.left -= buf.len() as u64;
        Ok(Some(buf.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inbox_listing_keeps_only_safe_regular_files_and_rejects_symlinked_root() {
        let dir = tempfile::tempdir().unwrap();
        let missing = Inbox::new(dir.path().join("nonexistent"));
        assert!(missing.list().unwrap().is_empty());

        let root = dir.path().join("inbox");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("report.pdf"), b"12345").unwrap();
        fs::write(root.join(".hidden"), b"secret").unwrap();
        fs::write(root.join("CON.txt"), b"reserved").unwrap();
        fs::create_dir(root.join("nested")).unwrap();

        #[cfg(unix)]
        {
            let outside = dir.path().join("outside.txt");
            fs::write(&outside, b"outside").unwrap();
            std::os::unix::fs::symlink(&outside, root.join("shortcut.txt")).unwrap();
        }

        let items = Inbox::new(&root).list().unwrap();
        assert_eq!(
            items,
            vec![FileInfo {
                name: "report.pdf".into(),
                size: 5,
            }]
        );

        #[cfg(unix)]
        {
            let linked_root = dir.path().join("linked_inbox");
            std::os::unix::fs::symlink(&root, &linked_root).unwrap();
            assert!(Inbox::new(linked_root).list().is_err());
        }
    }
}
