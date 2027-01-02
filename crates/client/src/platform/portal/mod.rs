mod pipewire;
use super::*;
use anyhow::Context;
use ashpd::desktop::{
    PersistMode, Session,
    remote_desktop::{Axis, DeviceType, KeyState, RemoteDesktop, SelectDevicesOptions},
    screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType},
};
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::runtime::Handle;
use tokio_util::task::AbortOnDropHandle;

struct Grant {
    remote: RemoteDesktop,
    session: Arc<Session<RemoteDesktop>>,
    runtime: Handle,
    stopped: Arc<AtomicBool>,
    _monitor: AbortOnDropHandle<()>,
}

impl Drop for Grant {
    fn drop(&mut self) {
        let session = self.session.clone();
        self.runtime.spawn(async move {
            let _ = session.close().await;
        });
    }
}

fn grant_path(key: &str) -> Option<PathBuf> {
    let hash = Sha256::digest(key.as_bytes());
    Some(
        dirs::config_dir()?
            .join("raydesk/grants")
            .join(format!("{hash:x}")),
    )
}

pub(crate) fn forget_grant(key: &str) -> Result<()> {
    if let Some(path) = grant_path(key)
        && let Err(error) = fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(error.into());
    }
    Ok(())
}

fn save_token(path: &std::path::Path, token: &str) -> Result<()> {
    let folder = path.parent().context(t!("error.portal.grant_directory"))?;
    fs::create_dir_all(folder)?;
    let mut f = tempfile::NamedTempFile::new_in(folder)?;
    f.write_all(token.as_bytes())?;
    f.as_file().sync_all()?;
    f.persist(path)?;
    Ok(())
}

pub(super) async fn open(key: &str, fps: u32) -> Result<Desktop> {
    let bus = ashpd::zbus::Connection::session().await?;
    let remote = RemoteDesktop::with_connection(bus.clone())
        .await
        .context(t!("error.portal.missing"))?;
    let screencast = Screencast::with_connection(bus.clone()).await?;
    let devices = DeviceType::KEYBOARD | DeviceType::POINTER;
    ensure!(
        remote.available_device_types().await?.contains(devices),
        t!("error.portal.no_input")
    );
    let session = Arc::new(remote.create_session(Default::default()).await?);
    let closed = Arc::new(AtomicBool::new(false));
    let flag = closed.clone();
    let monitor = session.clone();
    let task = tokio::spawn(async move {
        if let Ok(mut notifications) = monitor.receive_closed().await {
            let _ = notifications.next().await;
            flag.store(true, Ordering::Release);
        }
    });
    let grant = Arc::new(Grant {
        remote,
        session,
        runtime: Handle::current(),
        stopped: closed,
        _monitor: AbortOnDropHandle::new(task),
    });
    let mut select = SelectDevicesOptions::default().set_devices(devices);
    let path = grant_path(key).filter(|_| grant.remote.version() >= 2);
    if let Some(path) = &path {
        let saved = fs::read_to_string(path).ok().filter(|v| v.len() <= 8192);
        select = select
            .set_persist_mode(PersistMode::ExplicitlyRevoked)
            .set_restore_token(saved.as_deref());
    }
    grant
        .remote
        .select_devices(&grant.session, select)
        .await?
        .response()?;
    let mut sources = SelectSourcesOptions::default()
        .set_sources(SourceType::MONITOR)
        .set_multiple(false);
    if screencast
        .available_cursor_modes()
        .await
        .is_ok_and(|m| m.contains(CursorMode::EMBEDDED))
    {
        sources = sources.set_cursor_mode(CursorMode::EMBEDDED);
    }
    screencast
        .select_sources(&*grant.session, sources)
        .await?
        .response()?;
    let clipboard = crate::transfer::Clipboard::request(bus.clone(), grant.session.clone()).await;
    eprintln!("{}", t!("status.portal.waiting"));
    let response = grant
        .remote
        .start(&grant.session, None, Default::default())
        .await?
        .response()
        .map_err(|error| match error {
            ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled) => {
                anyhow::anyhow!(t!("error.portal.canceled"))
            }
            _ => anyhow::Error::new(error).context(t!("error.portal.recording")),
        })?;
    ensure!(
        response.devices().contains(devices),
        t!("error.portal.input_denied")
    );
    let output = response
        .streams()
        .first()
        .context(t!("error.portal.no_screen"))?;
    let node = output.pipe_wire_node_id();
    let (width, height) = output.size().context(t!("error.portal.no_size"))?;
    ensure!(width > 0 && height > 0, t!("error.portal.size"));
    let (shared, stopped) = (
        screens::Shared {
            at: output.position(),
            size: (width, height),
        },
        grant.stopped.clone(),
    );
    let screens = async {
        screens::leaves_mice_alone(&bus).await?;
        let terminal = screens::terminal().await?;
        let open = || screens::Screens::open(terminal, Some(shared), stopped);
        tokio::task::spawn_blocking(open).await?
    };
    let screens = screens.await;
    if let Some(path) = path {
        if let Some(token) = response.restore_token() {
            if let Err(err) = save_token(&path, token) {
                eprintln!("{}", t!("error.portal.save_grant", reason = err))
            }
        } else {
            let _ = fs::remove_file(path);
        }
    }
    let fd = screencast
        .open_pipe_wire_remote(&*grant.session, Default::default())
        .await?;
    let stream = pipewire::Stream::open(fd, node, fps)?;
    let capture = Box::new(Screen {
        grant: grant.clone(),
        stream,
        #[cfg(ffmpeg)]
        card_failed: false,
    });
    let input = PortalInput {
        grant,
        node,
        width: width as u32,
        height: height as u32,
    };
    let input = Controls::new(uinput::prefer(input, screens));
    eprintln!(
        "{}",
        t!("status.portal.granted", width = width, height = height)
    );
    Ok(Desktop {
        capture,
        input,
        display: None,
        clipboard: clipboard.authorize(response.is_clipboard_enabled()),
    })
}

struct Screen {
    grant: Arc<Grant>,
    stream: pipewire::Stream,
    #[cfg(ffmpeg)]
    card_failed: bool,
}
impl Capture for Screen {
    fn picture(&mut self, wait: Duration) -> Result<Option<Picture>> {
        ensure!(
            !self.grant.stopped.load(Ordering::Acquire),
            t!("error.portal.withdrawn")
        );
        self.stream.read(wait)
    }
    fn pace(&mut self, fps: u32) -> Result<()> {
        self.stream.pace(fps)
    }
    #[cfg(ffmpeg)]
    fn keep_on_card(&mut self, on: bool) {
        if let Err(error) = self.stream.keep_on_card(on && !self.card_failed) {
            eprintln!("{error:#}");
        }
    }
    #[cfg(ffmpeg)]
    fn leave_card(&mut self, reason: anyhow::Error) {
        eprintln!("the screen is read back into memory: {reason:#}");
        self.card_failed = true;
        self.keep_on_card(false);
    }
    fn take_waited(&mut self) -> Duration {
        std::mem::take(&mut self.stream.waited)
    }
    fn take_overwritten(&mut self) -> u32 {
        self.stream.take_overwritten()
    }
}

struct PortalInput {
    grant: Arc<Grant>,
    width: u32,
    height: u32,
    node: u32,
}

fn state(down: bool) -> KeyState {
    if down {
        KeyState::Pressed
    } else {
        KeyState::Released
    }
}

impl PortalInput {
    fn send(&self, request: impl Future<Output = ashpd::Result<()>>) -> Result<()> {
        ensure!(
            !self.grant.stopped.load(Ordering::Acquire),
            t!("error.portal.withdrawn")
        );
        self.grant
            .runtime
            .block_on(async { tokio::time::timeout(Duration::from_secs(2), request).await })??;
        Ok(())
    }
}

impl Inject for PortalInput {
    fn motion(&mut self, x: u16, y: u16) -> Result<()> {
        let g = &self.grant;
        self.send(g.remote.notify_pointer_motion_absolute(
            &g.session,
            self.node,
            f64::from(pixel(x, self.width)),
            f64::from(pixel(y, self.height)),
            Default::default(),
        ))
    }
    fn shift(&mut self, dx: i16, dy: i16) -> Result<()> {
        let g = &self.grant;
        self.send(g.remote.notify_pointer_motion(
            &g.session,
            dx.into(),
            dy.into(),
            Default::default(),
        ))
    }
    fn button(&mut self, button: u8, down: bool) -> Result<()> {
        let g = &self.grant;
        self.send(g.remote.notify_pointer_button(
            &g.session,
            button_code(button)? as i32,
            state(down),
            Default::default(),
        ))
    }
    fn key(&mut self, code: u16, down: bool) -> Result<()> {
        let g = &self.grant;
        self.send(g.remote.notify_keyboard_keycode(
            &g.session,
            code.into(),
            state(down),
            Default::default(),
        ))
    }
    fn scroll(&mut self, dx: i16, dy: i16) -> Result<()> {
        let g = &self.grant;
        for (axis, delta) in [(Axis::Horizontal, dx), (Axis::Vertical, dy)] {
            if delta != 0 {
                self.send(g.remote.notify_pointer_axis_discrete(
                    &g.session,
                    axis,
                    delta.into(),
                    Default::default(),
                ))?;
            }
        }
        Ok(())
    }
}
