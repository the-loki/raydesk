mod video;

pub use crate::transfer::{Cause, FileInfo, Transfer, TransferEvent};
use crate::{
    api::User,
    codec::{Captured, Room},
    gamepads::{Gamepads, Rumble},
    native::{self, ViewerSessionIo, ViewerSinks},
    platform::Input,
    signal::Signal,
    sound,
    transfer::wire::Wire,
    video_settings::{VideoReport, VideoSettings},
};
use anyhow::Result;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{mpsc, watch};
use tokio_util::task::AbortOnDropHandle;
use video::Arrivals;

#[derive(Debug)]
pub enum Event {
    Ready {
        relay: bool,
    },
    /// The machine accepted, which has this name.
    Accepted(String),
    /// The machine did not take the secret.
    Refused,
    Frame,
    Stats {
        decoder: &'static str,
        width: u32,
        height: u32,
        fps: u32,
        /// From the first packet of a picture until its decoding starts.
        receive_ms: f32,
        decode_ms: f32,
        bitrate_kbps: u32,
    },
    /// What the host does. Older ones never tell, and take no settings either.
    Report(VideoReport),
    /// How strong the motors of the gamepads turn for the next moment.
    Rumble(Rumble),
    Transfer(TransferEvent),
    Closed(String),
}

#[derive(Default)]
struct Picture {
    latest: Option<Captured>,
    room: Room,
    targets: Option<[crate::codec::DisplayBuffer; 2]>,
    rtt_ms: Option<f32>,
}

pub struct Viewer {
    pub input: mpsc::Sender<Input>,
    pub files: mpsc::Sender<Transfer>,
    /// The state of the gamepads here, which goes to hosts that can emulate them.
    pub gamepads: watch::Sender<Gamepads>,
    settings: watch::Sender<VideoSettings>,
    frame: Arc<Mutex<Picture>>,
}

impl Viewer {
    // An unread frame is replaced in place. Slow redraws never build a video queue.
    pub fn take_frame(&self) -> Option<Captured> {
        self.frame.lock().unwrap().latest.take()
    }

    pub fn set_room(&self, room: Room) {
        self.frame.lock().unwrap().room = room;
    }

    /// Asks the host for other settings. They are in force when it reports the same revision.
    pub fn ask(&self, wanted: VideoSettings) {
        self.settings.send_replace(wanted);
    }

    pub fn set_targets(&self, targets: Option<[crate::codec::DisplayBuffer; 2]>) {
        self.frame.lock().unwrap().targets = targets;
    }

    pub fn rtt_ms(&self) -> Option<f32> {
        self.frame.lock().unwrap().rtt_ms
    }
}

struct Session {
    input: mpsc::Receiver<Input>,
    files: mpsc::Receiver<Transfer>,
    events: mpsc::UnboundedSender<Event>,
    settings: watch::Receiver<VideoSettings>,
    gamepads: watch::Receiver<Gamepads>,
    frame: Arc<Mutex<Picture>>,
}

/// Opens a session, which lasts until its events are dropped.
pub fn connect(
    user: User,
    device: i64,
    secret: Option<String>,
    inbox: PathBuf,
) -> (Viewer, mpsc::UnboundedReceiver<Event>) {
    let (input, keys) = mpsc::channel(256);
    let (files, commands) = mpsc::channel(32);
    let (tx, events) = mpsc::unbounded_channel();
    let (settings, wanted) = watch::channel(VideoSettings::default());
    let (gamepads, state) = watch::channel(Gamepads::default());
    let frame = Arc::new(Mutex::new(Picture::default()));
    let session = Session {
        input: keys,
        files: commands,
        events: tx.clone(),
        settings: wanted,
        gamepads: state,
        frame: frame.clone(),
    };
    tokio::spawn(async move {
        let outcome = tokio::select! {
            _ = tx.closed() => return,
            result = session.run(user, device, secret, inbox) => result,
        };
        let message = match outcome {
            Ok(false) => {
                let _ = tx.send(Event::Refused);
                return;
            }
            Ok(true) => t!("status.session.ended").into(),
            Err(err) => err.to_string(),
        };
        let _ = tx.send(Event::Closed(message));
    });
    let viewer = Viewer {
        input,
        files,
        gamepads,
        settings,
        frame,
    };
    (viewer, events)
}

impl Session {
    /// Whether the machine let the caller in.
    async fn run(
        self,
        user: User,
        device: i64,
        secret: Option<String>,
        inbox: PathBuf,
    ) -> Result<bool> {
        let mut signal = Signal::connect_viewer(&user, device, secret).await?;
        let Some((start, name)) = signal.wait_viewer_start().await? else {
            return Ok(false);
        };
        let _ = self.events.send(Event::Accepted(name));

        #[cfg(windows)]
        let _timers = crate::platform::PreciseTimers::start();
        let (stream_channel, stream_engine) = native::stream_pair();
        let wire = Wire::from_channel(stream_channel);
        let arrivals = Arrivals::default();
        let mut decoder =
            video::spawn_decoder(self.frame.clone(), self.events.clone(), arrivals.clone());

        let transfer_events = self.events.clone();
        let mut files =
            AbortOnDropHandle::new(tokio::spawn(wire.client(inbox, self.files, move |event| {
                transfer_events.send(Event::Transfer(event)).is_ok()
            })));

        let ready_events = self.events.clone();
        let rtt_frame = self.frame.clone();
        let reports = self.events.clone();
        let rumbles = self.events.clone();
        let (sounds, heard) = std::sync::mpsc::sync_channel(sound::MAX_WAITING as usize);
        std::thread::spawn(move || {
            if let Err(error) = sound::play(heard) {
                eprintln!("{}", t!("status.sound.mute", reason = format!("{error:#}")));
            }
        });
        let io = ViewerSessionIo {
            input_rx: self.input,
            decode_loss_rx: decoder.lost,
            settings: self.settings,
            gamepads: self.gamepads,
            on_ready: Box::new(move |relay| {
                let _ = ready_events.send(Event::Ready { relay });
            }),
            sinks: ViewerSinks {
                frame_tx: decoder.frames,
                wire_bytes: arrivals.wire_bytes,
                spread_us: arrivals.spread_us,
                on_rtt: Box::new(move |ms| {
                    rtt_frame.lock().unwrap().rtt_ms = Some(ms);
                }),
                on_report: Box::new(move |report| {
                    let _ = reports.send(Event::Report(report));
                }),
                on_rumble: Box::new(move |rumble| {
                    let _ = rumbles.send(Event::Rumble(rumble));
                }),
                on_sound: Box::new(move |packet| {
                    let _ = sounds.try_send(packet);
                }),
            },
        };

        let result = {
            let transport = native::run_viewer(signal, start, stream_engine, io);
            tokio::pin!(transport);
            tokio::select! {
                res = &mut transport => res,
                res = &mut files => res?,
                res = &mut decoder.worker => res?,
            }
        };
        drop(files);
        let _ = tokio::time::timeout(Duration::from_millis(200), decoder.worker).await;
        result.map(|()| true)
    }
}
