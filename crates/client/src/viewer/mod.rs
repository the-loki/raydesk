mod video;

pub use crate::transfer::{FileInfo, Transfer};
use crate::{
    api::User,
    codec::Captured,
    native::{self, ViewerSessionIo, ViewerSinks},
    platform::Input,
    signal::Signal,
    transfer::{TransferEvent, wire::Wire},
};
use anyhow::Result;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, atomic::AtomicU64},
    time::Duration,
};
use tokio::sync::mpsc;
use tokio_util::task::AbortOnDropHandle;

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
        decode_ms: f32,
        bitrate_kbps: u32,
    },
    Progress {
        name: String,
        transferred: u64,
        total: u64,
        upload: bool,
    },
    Complete(String),
    ClipboardReady(u64),
    Items(Vec<FileInfo>),
    Error(String),
    Closed(String),
}

#[derive(Default)]
struct Picture {
    latest: Option<Captured>,
    viewport: (u32, u32),
    targets: Option<[crate::codec::DisplayBuffer; 2]>,
    rtt_ms: Option<f32>,
}

pub struct Viewer {
    pub input: mpsc::Sender<Input>,
    pub files: mpsc::Sender<Transfer>,
    pub events: mpsc::UnboundedReceiver<Event>,
    frame: Arc<Mutex<Picture>>,
}

impl Viewer {
    // An unread frame is replaced in place. Slow redraws never build a video queue.
    pub fn take_frame(&self) -> Option<Captured> {
        self.frame.lock().unwrap().latest.take()
    }

    pub fn set_viewport(&self, width: u32, height: u32) {
        self.frame.lock().unwrap().viewport = (width, height);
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
    frame: Arc<Mutex<Picture>>,
}

pub fn connect(user: User, device: i64, secret: Option<String>, inbox: PathBuf) -> Viewer {
    let (input, keys) = mpsc::channel(256);
    let (files, commands) = mpsc::channel(32);
    let (tx, events) = mpsc::unbounded_channel();
    let frame = Arc::new(Mutex::new(Picture::default()));
    let session = Session {
        input: keys,
        files: commands,
        events: tx.clone(),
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
    Viewer {
        input,
        files,
        events,
        frame,
    }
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

        let (stream_channel, stream_engine) = native::stream_pair();
        let wire = Wire::from_channel(stream_channel);
        let wire_bytes = Arc::new(AtomicU64::new(0));
        let mut decoder =
            video::spawn_decoder(self.frame.clone(), self.events.clone(), wire_bytes.clone());

        let transfer_events = self.events.clone();
        let mut files =
            AbortOnDropHandle::new(tokio::spawn(wire.client(inbox, self.files, move |event| {
                let mapped = match event {
                    TransferEvent::Progress {
                        name,
                        transferred,
                        total,
                        upload,
                    } => Event::Progress {
                        name,
                        transferred,
                        total,
                        upload,
                    },
                    TransferEvent::Complete(msg) => Event::Complete(msg),
                    TransferEvent::ClipboardReady(id) => Event::ClipboardReady(id),
                    TransferEvent::Items(items) => Event::Items(items),
                    TransferEvent::Error(err) => Event::Error(err),
                };
                transfer_events.send(mapped).is_ok()
            })));

        let ready_events = self.events.clone();
        let rtt_frame = self.frame.clone();
        let io = ViewerSessionIo {
            input_rx: self.input,
            decode_loss_rx: decoder.lost,
            on_ready: Box::new(move |relay| {
                let _ = ready_events.send(Event::Ready { relay });
            }),
            sinks: ViewerSinks {
                frame_tx: decoder.frames,
                wire_bytes,
                on_rtt: Box::new(move |ms| {
                    rtt_frame.lock().unwrap().rtt_ms = Some(ms);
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
