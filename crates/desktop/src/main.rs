#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[macro_use]
extern crate rust_i18n;

i18n!("../../locales", fallback = "en");

mod account;
mod alarm;
mod command;
mod computers;
mod desk;
mod dialog;
mod field;
mod frame;
mod gamepads;
mod home;
mod hub;
mod instance;
mod invitation;
mod mouse;
mod pictures;
mod preferences;
mod presence;
mod remote;
mod server;
mod sharing;
mod side;
mod surface;
mod theme;
mod tray;
mod ui;

use clap::Parser;
use desk::Desk;
use gpui::{prelude::*, *};
use raydesk_client::settings::{settings_path, use_saved_language};
use std::{borrow::Cow, time::Duration};
use tray::Tray;

struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if let Some(svg) = theme::svg_asset(path) {
            return Ok(Some(svg.into_bytes().into()));
        }
        let bytes: &[u8] = match path {
            "logo.png" => include_bytes!("../../../web/logo.png"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(bytes)))
    }
    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(vec![])
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, meta: &log::Metadata) -> bool {
        ["gpui", "wgpu", "raydesk"]
            .iter()
            .any(|prefix| meta.target().starts_with(prefix))
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            eprintln!("{} {}", r.target(), r.args())
        }
    }
    fn flush(&self) {}
}

fn main() -> anyhow::Result<()> {
    // SAFETY: the runtime and desktop have not been started yet.
    unsafe { raydesk_client::configure_video_memory() };
    use_saved_language();
    let args = command::Args::parse();
    let window = !args.tray;
    if let Some(result) = args.run() {
        return result;
    }
    if std::env::var_os("RAYDESK_RENDER_LOG").is_some() {
        let _ = log::set_logger(&Diagnostics);
        log::set_max_level(log::LevelFilter::Info);
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let _guard = runtime.enter();
    let (requests, asked) = tokio::sync::mpsc::unbounded_channel();
    match settings_path().and_then(|path| {
        let dir = path.parent().unwrap_or(&path);
        instance::claim(dir, window, requests.clone())
    }) {
        Ok(true) => {}
        Ok(false) => return Ok(()),
        Err(e) => eprintln!("{e:#}"),
    }
    let quit = requests.clone();
    tokio::spawn(async move {
        if command::asked_to_stop().await.is_ok() {
            let _ = quit.send(tray::Request::Quit);
        }
    });
    let platform = gpui_platform::current_platform(false);
    Application::with_platform(platform.clone())
        .with_assets(Assets)
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            if let Err(e) = cx.text_system().add_fonts(theme::font_files()) {
                eprintln!("{e:#}");
            }
            let desk = cx.new(|cx| Desk::new(platform, Tray::new(requests), cx));
            desk.update(cx, |s, cx| {
                s.serve(asked, cx);
                if window {
                    s.show_main_window(cx);
                }
            });
        });
    drop(_guard);
    runtime.shutdown_timeout(Duration::from_secs(2));
    Ok(())
}
