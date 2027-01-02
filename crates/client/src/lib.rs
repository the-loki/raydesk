#[macro_use]
extern crate rust_i18n;

i18n!("../../locales", fallback = "en");

pub mod access;
pub mod api;
pub mod autostart;
mod capture_schedule;
pub mod codec;
pub mod gamepads;
pub mod host;
mod input_wire;
mod native;
mod peer;
pub mod platform;
mod rate;
pub mod settings;
mod signal;
mod sound;
mod steering;
pub mod transfer;
pub mod video_settings;
pub mod viewer;

/// Keep successive video sessions from growing the allocator's large-block
/// threshold to the size of a 4K frame. Respect allocator settings from the OS.
///
/// # Safety
/// Call once on entry to the binary, before starting any threads.
pub unsafe fn configure_video_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        let configured = ["MALLOC_MMAP_THRESHOLD_", "MALLOC_TRIM_THRESHOLD_"]
            .iter()
            .any(|key| std::env::var_os(key).is_some())
            || std::env::var("GLIBC_TUNABLES").is_ok_and(|s| s.contains("glibc.malloc."));
        if !configured {
            // SAFETY: the caller has not yet started the runtime or GUI threads.
            unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, 512 * 1024) };
        }
    }
}
