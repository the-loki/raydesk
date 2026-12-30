#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod command;
mod desk;
mod field;
mod hub;
mod login;
mod management;
mod remote;
mod sharing;
mod surface;
mod theme;
mod ui;

use clap::Parser;
use desk::Desk;
use gpui::{prelude::*, *};
use std::{borrow::Cow, time::Duration};
use theme::{LAUNCHER_HEIGHT, LAUNCHER_MIN_HEIGHT, LAUNCHER_MIN_WIDTH, LAUNCHER_WIDTH};

struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = theme::svg_asset(path) {
            return Ok(Some(Cow::Borrowed(bytes)));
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
    if let Some(result) = command::Args::parse().run() {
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
    let platform = gpui_platform::current_platform(false);
    Application::with_platform(platform.clone())
        .with_assets(Assets)
        .run(move |cx| {
            let bounds = Bounds::centered(None, size(px(LAUNCHER_WIDTH), px(LAUNCHER_HEIGHT)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(LAUNCHER_MIN_WIDTH), px(LAUNCHER_MIN_HEIGHT))),
                app_id: Some("org.raydesk.Raydesk".into()),
                ..Default::default()
            };
            let main_id = std::rc::Rc::new(std::cell::Cell::new(None));
            let main_id_closed = main_id.clone();
            cx.on_window_closed(move |cx, closed| {
                if Some(closed) == main_id_closed.get() || cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            cx.open_window(options, move |w, cx| {
                main_id.set(Some(w.window_handle().window_id()));
                w.set_window_title("Raydesk");
                cx.new(|cx| Desk::new(w, cx, platform))
            })
            .detach_and_log_err(cx);
            cx.activate(true)
        });
    drop(_guard);
    runtime.shutdown_timeout(Duration::from_secs(2));
    Ok(())
}
