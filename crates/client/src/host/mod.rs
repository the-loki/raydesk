mod browser;
mod encode;

use crate::{
    access::Access,
    api::{Machine, Refused, Server, StatusCode, default_inbox_dir},
    codec::VideoFormat,
    gamepads::{GamepadDesk, gamepad_pair},
    input_wire::{Message, Sequence},
    native::{self, HostNativeHooks},
    platform::{self, Controls, Display, Ear},
    settings::Settings,
    signal::{Signal, StartNative, StartSession},
    sound::{self, MAX_WAITING, Packet},
    steering::Steering,
    transfer::wire::Wire,
    video_settings::{MAX_SCREENS, SettingsDesk, VideoSettings},
};
use anyhow::{Context, Result, anyhow};
use encode::{Source, produce};
use raydesk_shared::Enrollment;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};

#[derive(Clone)]
pub struct HostOptions {
    pub access: Access,
    pub fps: u32,
    pub mbps: u32,
    pub cpu: bool,
    pub inbox: PathBuf,
}

impl Default for HostOptions {
    fn default() -> Self {
        Self {
            access: Access::new(&Settings::default()),
            fps: 60,
            mbps: 15,
            cpu: false,
            inbox: default_inbox_dir(),
        }
    }
}

#[derive(Debug)]
pub enum HostEvent {
    /// Waiting for a caller, with what the server knows about this machine when that is new.
    Ready(Option<Machine>),
    Active(String),
    FileReceived {
        name: String,
        bytes: u64,
        path: PathBuf,
    },
}

/// How the time on the server ended, unless the server could not be reached or went away.
#[derive(Debug)]
pub enum Ended {
    /// After a caller, who may also have been turned away. The machine can go online again.
    Served,
    /// The session with a caller broke, which says nothing about the server.
    Failed(anyhow::Error),
    /// The server does not know the machine any more, which belongs to no organization.
    Forgotten,
}

/// Goes online and serves one caller.
pub async fn serve_once(
    machine: &Machine,
    options: HostOptions,
    events: mpsc::UnboundedSender<HostEvent>,
) -> Result<Ended> {
    let server = Server::new(&machine.server)?;
    let mut link = match Signal::connect_host(&server, &machine.enrollment.token).await {
        // A server that has lost its data may get it back, so a machine leaves its organization
        // only when its user says so.
        Err(e) if machine.is_free() && Refused::is(&e, StatusCode::UNAUTHORIZED) => {
            return Ok(Ended::Forgotten);
        }
        link => link?,
    };
    let news = link
        .wait_host_ready()
        .await?
        .map(|(id, organization, account)| Machine {
            server: machine.server.clone(),
            enrollment: Enrollment {
                id,
                token: machine.enrollment.token.clone(),
                organization,
                account,
            },
        });
    // By the time we re-register, both the capture worker and the previous
    // media connection have had a chance to release their large buffers.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    tokio::task::spawn_blocking(raydesk_shared::release_idle_memory).await?;
    events
        .send(HostEvent::Ready(news.filter(|news| {
            news != machine && (news.is_free() || !machine.is_free())
        })))
        .ok()
        .context(t!("error.session.window_closed"))?;
    let (user, own) = link.wait_host_request().await?;
    let welcome = if own {
        !machine.is_free()
    } else {
        let secret = link.wait_secret().await;
        secret.is_some_and(|secret| options.access.admit(&secret, Instant::now()))
    };
    if !welcome {
        // Callers who are already gone must not make this look like a broken connection, which
        // would keep the machine away for a while.
        let _ = link.refuse().await;
        return Ok(Ended::Served);
    }
    let user = match user.as_str() {
        "" => t!("access.guest").into(),
        _ => user,
    };
    let start = link.accept().await?;
    let host = Host {
        machine,
        options,
        events,
        user,
    };
    let served = match start {
        StartSession::Native(start) => host.serve_native(link, start).await,
        StartSession::WebRtc(start) => host.serve_webrtc(link, start).await,
    };
    Ok(served.map_or_else(Ended::Failed, |()| Ended::Served))
}

/// An accepted session on this machine.
struct Host<'a> {
    machine: &'a Machine,
    options: HostOptions,
    events: mpsc::UnboundedSender<HostEvent>,
    user: String,
}

/// What the controller keeps telling this machine, and where the answers go.
struct Told {
    desk: SettingsDesk,
    gamepads: GamepadDesk,
    sound: mpsc::Sender<Packet>,
}

impl Host<'_> {
    /// Open the desktop once the transport is ready, then apply input, exchange files and
    /// deliver video until any part ends. Nothing here depends on the kind of transport.
    async fn share<V: Future<Output = Result<()>>>(
        &self,
        transport: impl Future<Output = Result<()>>,
        ready: oneshot::Receiver<()>,
        input: mpsc::Receiver<Message>,
        wire: impl Future<Output = Result<Wire>> + Send + 'static,
        told: Told,
        video: impl FnOnce(Source) -> V,
    ) -> Result<()> {
        let Told {
            desk,
            gamepads,
            sound,
        } = told;
        #[cfg(windows)]
        let _timers = platform::PreciseTimers::start();
        let run = async {
            ready.await?;
            // Asked early, as the picture does not wait for a sound server that hangs.
            let hears = tokio::task::spawn_blocking(Ear::exists);
            let desktop = platform::start(&self.machine.enrollment.token, self.options.fps).await?;
            self.events
                .send(HostEvent::Active(self.user.clone()))
                .ok()
                .context(t!("error.session.window_closed"))?;

            let stop = CancellationToken::new();
            let _release = stop.clone().drop_guard();
            let (redraw, wake) = std::sync::mpsc::sync_channel(1);
            let mut screens = Vec::new();
            if let Some(display) = desktop.display {
                screens = display.sizes();
                screens.truncate(MAX_SCREENS);
                let (settings, stop) = (desk.settings.clone(), stop.clone());
                tokio::task::spawn_blocking(move || follow_screen(display, settings, stop));
            }
            let controls = desktop.input;
            let mut inputs =
                tokio::task::spawn_blocking(move || apply_input(controls, input, stop, redraw));

            let inbox = self.options.inbox.clone();
            let events = self.events.clone();
            let files = AbortOnDropHandle::new(tokio::spawn(async move {
                wire.await?
                    .serve(inbox, desktop.clipboard, move |received| {
                        let _ = events.send(HostEvent::FileReceived {
                            name: received.name,
                            bytes: received.bytes,
                            path: received.path,
                        });
                    })
                    .await
            }));

            let gamepads = platform::gamepads(gamepads).await;
            let wanted = desk.settings.clone();
            let hears = match tokio::time::timeout(HEARING, hears).await {
                Ok(hears) => hears?,
                Err(_) => Err(anyhow!(t!("error.sound.no_answer"))),
            };
            if let Err(error) = &hears {
                let reason = format!("{error:#}");
                eprintln!("{}", t!("status.sound.silent", reason = reason));
            }
            let sounds = hears.is_ok();
            let source = Source {
                capture: desktop.capture,
                wake,
                desk,
                screens,
                gamepads: gamepads.is_some(),
                sound: sounds,
            };
            if sounds {
                tokio::task::spawn_blocking(move || sound::send(wanted, sound));
            }
            let _gamepads = gamepads.map(|serve| AbortOnDropHandle::new(tokio::spawn(serve)));
            tokio::select! {
                result = &mut inputs => result?,
                result = video(source) => result,
                result = files => result?,
            }
        };
        tokio::select! {
            result = transport => result,
            result = run => result,
            _ = self.events.closed() => Ok(()),
        }
    }

    async fn serve_native(self, link: Signal, start: StartNative) -> Result<()> {
        let (channel, stream) = native::stream_pair();
        let (ready_tx, ready) = oneshot::channel();
        let (encoded_tx, encoded_rx) = mpsc::channel(1);
        let (input_tx, input) = mpsc::channel(256);
        let (steering, desk) = Steering::new(Instant::now(), self.options.mbps);
        let (link_to_pads, gamepads) = gamepad_pair();
        let (sound, sound_rx) = mpsc::channel(MAX_WAITING as usize);
        let hooks = HostNativeHooks {
            ready_tx,
            encoded_rx,
            input_tx,
            steering: steering.clone(),
            gamepads: link_to_pads,
            sound_rx,
        };
        let options = self.options.clone();
        self.share(
            native::run_host(link, start, stream, hooks),
            ready,
            input,
            std::future::ready(Ok(Wire::from_channel(channel))),
            Told {
                desk,
                gamepads,
                sound,
            },
            |source| async move {
                tokio::task::spawn_blocking(move || {
                    produce(source, options, encoded_tx, steering, VideoFormat::H264)
                })
                .await?
            },
        )
        .await
    }
}

/// Whoever sits at the screen can use it in between, for example to end the session.
/// How long a session waits to find out whether there is any sound.
const HEARING: Duration = Duration::from_millis(500);
const SCREEN_PAUSE: Duration = Duration::from_secs(1);

/// Gives the screen the resolution that the controller wants, and its own one after the session.
fn follow_screen(
    mut display: Box<dyn Display>,
    mut settings: watch::Receiver<VideoSettings>,
    stop: CancellationToken,
) {
    let runtime = tokio::runtime::Handle::current();
    let mut shown = None;
    while runtime
        .block_on(stop.run_until_cancelled(settings.changed()))
        .is_some_and(|change| change.is_ok())
    {
        let wanted = settings.borrow_and_update().screen;
        if wanted != shown {
            match display.resize(wanted) {
                Ok(()) => shown = wanted,
                Err(error) => eprintln!("{}", t!("error.capture.resolution", reason = error)),
            }
            runtime.block_on(stop.run_until_cancelled(tokio::time::sleep(SCREEN_PAUSE)));
        }
    }
}

/// How soon a desktop that left the screen loses what is held down there.
const WATCH: Duration = Duration::from_millis(250);

fn apply_input(
    mut controls: Controls,
    mut input: mpsc::Receiver<Message>,
    stop: CancellationToken,
    redraw: std::sync::mpsc::SyncSender<Instant>,
) -> Result<()> {
    let runtime = tokio::runtime::Handle::current();
    let mut sequence = Sequence::default();
    while let Some(message) = runtime.block_on(async {
        tokio::select! {
            biased;
            _ = stop.cancelled() => None,
            message = input.recv() => message.map(Some),
            _ = tokio::time::sleep(WATCH) => Some(None),
        }
    }) {
        let Some(message) = message else {
            controls.watch();
            continue;
        };
        sequence.accept(message);
        while let Some(event) = sequence.pop() {
            if controls.apply(event)? {
                let _ = redraw.try_send(Instant::now());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    type Changes = Arc<Mutex<Vec<(Option<(u32, u32)>, Instant)>>>;

    struct Screen(Changes);

    impl Display for Screen {
        fn sizes(&self) -> Vec<(u32, u32)> {
            vec![]
        }

        fn resize(&mut self, size: Option<(u32, u32)>) -> Result<()> {
            self.0.lock().unwrap().push((size, Instant::now()));
            Ok(())
        }
    }

    #[tokio::test]
    async fn whoever_sits_at_the_screen_can_use_it_between_two_resolutions() {
        let (settings, asked) = watch::channel(VideoSettings::default());
        let changes = Changes::default();
        let (screen, stop) = (Box::new(Screen(changes.clone())), CancellationToken::new());
        let ends = stop.clone();
        let task = tokio::task::spawn_blocking(move || follow_screen(screen, asked, ends));
        for revision in 1..60 {
            settings.send_modify(|wanted| {
                wanted.revision = revision;
                wanted.screen = Some((800 + revision, 600));
            });
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        stop.cancel();
        tokio::time::timeout(Duration::from_millis(500), task)
            .await
            .unwrap()
            .unwrap();
        let changes = changes.lock().unwrap();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].0, Some((801, 600)));
        assert!(changes[1].1 - changes[0].1 >= Duration::from_secs(1));
    }
}
