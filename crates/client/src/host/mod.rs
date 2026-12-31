mod browser;
mod encode;

use crate::{
    access::Access,
    api::{Machine, Server, default_inbox_dir},
    codec::VideoFormat,
    input_wire::{Message, Sequence},
    native::{self, HostControls, HostNativeHooks},
    platform::{self, Capture, Controls},
    rate::Rate,
    settings::Settings,
    signal::{Signal, StartNative, StartSession},
    transfer::wire::Wire,
};
use anyhow::{Context, Result};
use encode::produce;
use raydesk_shared::Enrollment;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32},
    },
    time::Instant,
};
use tokio::sync::{mpsc, oneshot};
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

impl HostOptions {
    fn max_bitrate(&self) -> u32 {
        self.mbps.clamp(1, 100) * 1_000_000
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

pub async fn serve_once(
    machine: &Machine,
    options: HostOptions,
    events: mpsc::UnboundedSender<HostEvent>,
) -> Result<()> {
    let server = Server::new(&machine.server)?;
    let mut link = Signal::connect_host(&server, &machine.enrollment.token).await?;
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
        return Ok(());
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
    match start {
        StartSession::Native(start) => host.serve_native(link, start).await,
        StartSession::WebRtc(start) => host.serve_webrtc(link, start).await,
    }
}

/// An accepted session on this machine.
struct Host<'a> {
    machine: &'a Machine,
    options: HostOptions,
    events: mpsc::UnboundedSender<HostEvent>,
    user: String,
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
        video: impl FnOnce(Box<dyn Capture>, std::sync::mpsc::Receiver<Instant>) -> V,
    ) -> Result<()> {
        let run = async {
            ready.await?;
            let desktop = platform::start(&self.machine.enrollment.token, self.options.fps).await?;
            self.events
                .send(HostEvent::Active(self.user.clone()))
                .ok()
                .context(t!("error.session.window_closed"))?;

            let stop = CancellationToken::new();
            let _release = stop.clone().drop_guard();
            let (redraw, wake) = std::sync::mpsc::sync_channel(1);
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

            tokio::select! {
                result = &mut inputs => result?,
                result = video(desktop.capture, wake) => result,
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
        let max_bitrate = self.options.max_bitrate();
        let force_keyframe = Arc::new(AtomicBool::new(true));
        let target_bitrate = Arc::new(AtomicU32::new(Rate::initial(max_bitrate)));
        let hooks = HostNativeHooks {
            ready_tx,
            encoded_rx,
            controls: HostControls {
                input_tx,
                force_keyframe: force_keyframe.clone(),
                target_bitrate: target_bitrate.clone(),
                max_bitrate,
            },
        };
        let options = self.options.clone();
        self.share(
            native::run_host(link, start, stream, hooks),
            ready,
            input,
            std::future::ready(Ok(Wire::from_channel(channel))),
            |capture, wake| async move {
                tokio::task::spawn_blocking(move || {
                    produce(
                        capture,
                        options,
                        encoded_tx,
                        force_keyframe,
                        wake,
                        target_bitrate,
                        VideoFormat::H264,
                    )
                })
                .await?
            },
        )
        .await
    }
}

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
            message = input.recv() => message,
        }
    }) {
        sequence.accept(message);
        while let Some(event) = sequence.pop() {
            if controls.apply(event)? {
                let _ = redraw.try_send(Instant::now());
            }
        }
    }
    Ok(())
}
