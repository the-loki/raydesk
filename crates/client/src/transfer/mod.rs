mod clipboard;
pub(crate) mod wire;
use anyhow::{Context, Result, bail, ensure};
pub use clipboard::Clipboard;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub const CHUNK: usize = 16 * 1024;
const FILE_MAX: u64 = 8 * 1024 * 1024 * 1024;
const TEXT_MAX: u64 = 1024 * 1024;
const PNG_MAX: u64 = 16 * 1024 * 1024;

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
}

impl Offer {
    fn check(&self) -> Result<()> {
        ensure!(!self.more || self.kind == Kind::Copy, "无效的文件批次");
        let limit = match self.kind {
            Kind::File | Kind::Copy => {
                check_name(&self.name)?;
                FILE_MAX
            }
            Kind::Text => TEXT_MAX,
            Kind::Png => PNG_MAX,
        };
        ensure!(self.size <= limit, "内容超出大小限制");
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
        "文件名不安全或过长"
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
                    "收件箱不能是链接"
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
            "分片大小无效"
        );
        match &mut self.target {
            Sink::File(f) => f.write_all(data)?,
            Sink::Memory(v) => v.extend_from_slice(data),
        }
        self.bytes += data.len() as u64;
        Ok(())
    }

    pub fn finish(self) -> Result<Received> {
        ensure!(self.bytes == self.offer.size, "内容不完整");
        let mut file = match self.target {
            Sink::Memory(v) => return Ok(Received::Clipboard(v)),
            Sink::File(f) => f,
        };
        file.as_file().sync_all()?;
        let root = file.path().parent().context("无效的收件箱")?.to_path_buf();
        let name = &self.offer.name;
        let path = Path::new(name);
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .context("无效文件名")?;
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
        bail!("收件箱中同名文件过多")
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
            "收件箱不能是链接"
        );
        Self::local(&root.join(name), Kind::File)
    }

    fn local(path: &Path, kind: Kind) -> Result<Self> {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .context("文件名必须是 UTF-8")?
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
        ensure!(meta.is_file(), "仅可发送普通文件");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(meta.nlink() == 1, "不能发送硬链接");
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
                "不能发送链接"
            );
        }
        Self::new(
            Offer {
                kind,
                size: meta.len(),
                name,
                more: false,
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
