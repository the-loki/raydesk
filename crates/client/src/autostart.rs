//! Starts the program in the tray whenever its user signs in to the desktop.

use anyhow::Result;

#[cfg(target_os = "linux")]
mod system {
    use anyhow::{Context, Result};
    use std::{fs, path::PathBuf};

    fn entry() -> Result<PathBuf> {
        Ok(dirs::config_dir()
            .context(t!("error.config.directory"))?
            .join("autostart/org.raydesk.Raydesk.desktop"))
    }

    pub fn is_on() -> bool {
        entry().is_ok_and(|path| path.exists())
    }

    pub fn set(on: bool) -> Result<()> {
        let path = entry()?;
        if !on {
            return match fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            };
        }
        let program = std::env::current_exe()?;
        let program = program.to_str().context("program path")?;
        let mut quoted = String::new();
        // The system adds this once an update has replaced the running program.
        for c in program.trim_end_matches(" (deleted)").chars() {
            match c {
                '\\' => quoted.push_str(r"\\\\"),
                '"' | '`' | '$' => quoted.extend(['\\', '\\', c]),
                '%' => quoted.push_str("%%"),
                _ => quoted.push(c),
            }
        }
        fs::create_dir_all(path.parent().unwrap())?;
        let text =
            format!("[Desktop Entry]\nType=Application\nName=Raydesk\nExec=\"{quoted}\" --tray\n");
        Ok(fs::write(path, text)?)
    }
}

#[cfg(windows)]
mod system {
    use anyhow::{Result, ensure};
    use std::{io::Error, os::windows::ffi::OsStrExt, ptr::null_mut};
    use windows_sys::{
        Win32::{
            Foundation::ERROR_FILE_NOT_FOUND,
            System::Registry::{
                HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
                RegSetKeyValueW,
            },
        },
        w,
    };

    const KEY: windows_sys::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    const NAME: windows_sys::core::PCWSTR = w!("Raydesk");

    pub fn is_on() -> bool {
        // SAFETY: the names are constant and nothing is read into memory.
        unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                KEY,
                NAME,
                RRF_RT_REG_SZ,
                null_mut(),
                null_mut(),
                null_mut(),
            ) == 0
        }
    }

    pub fn set(on: bool) -> Result<()> {
        let status = if on {
            let mut command = std::ffi::OsString::from("\"");
            command.push(std::env::current_exe()?);
            command.push("\" --tray");
            let text: Vec<u16> = command.encode_wide().chain([0]).collect();
            // SAFETY: the text ends with a zero and lives through the call, which gets its size.
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    KEY,
                    NAME,
                    REG_SZ,
                    text.as_ptr().cast(),
                    size_of_val(&text[..]) as u32,
                )
            }
        } else {
            // SAFETY: the names are constant.
            match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, NAME) } {
                ERROR_FILE_NOT_FOUND => 0,
                status => status,
            }
        };
        ensure!(status == 0, Error::from_raw_os_error(status as i32));
        Ok(())
    }
}

pub fn is_on() -> bool {
    system::is_on()
}

pub fn set(on: bool) -> Result<()> {
    system::set(on)
}
