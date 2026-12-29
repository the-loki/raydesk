mod reorder;
mod video;

use crate::input_wire;
use crate::{
    api::User,
    codec::Captured,
    peer::{self, Peer},
    platform::Input,
    signal::Signal,
    transfer::wire::Wire,
};
use anyhow::{Context, Result};
use serde::Deserialize;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, timeout};
use tokio_util::task::AbortOnDropHandle;
use webrtc::{
    data_channel::{RTCDataChannel, data_channel_init::RTCDataChannelInit},
    rtp_transceiver::{
        RTCRtpTransceiverInit, rtp_codec::RTPCodecType,
        rtp_transceiver_direction::RTCRtpTransceiverDirection,
    },
};

#[derive(Debug)]
pub enum Transfer {
    Upload(PathBuf),
    Download(String),
    List,
    Push,
    Paste(u64),
    #[cfg(target_os = "linux")]
    Selection {
        paste: Option<u64>,
        kind: crate::transfer::Kind,
        fd: std::os::fd::OwnedFd,
    },
    Pull,
}

#[derive(Debug, Deserialize)]
pub struct FileInfo {
    pub name: String,
    pub size: u64,
}

#[derive(Debug)]
pub enum Event {
    Ready {
        relay: bool,
    },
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
}

struct Session {
    input: mpsc::Receiver<Input>,
    files: mpsc::Receiver<Transfer>,
    events: mpsc::UnboundedSender<Event>,
    frame: Arc<Mutex<Picture>>,
}

struct Retry {
    next: Instant,
    created: Instant,
    text: String,
}

const RETRY_PERIOD: Duration = Duration::from_millis(90);
const RETRY_LIFETIME: Duration = Duration::from_millis(900);

pub fn connect(user: User, device: i64, inbox: PathBuf) -> Viewer {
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
            result = session.run(user,device,inbox) => result,
        };
        let message = match outcome {
            Ok(()) => "连接已结束".to_owned(),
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

fn opened(dc: &RTCDataChannel) -> oneshot::Receiver<()> {
    let (tx, rx) = oneshot::channel();
    dc.on_open(Box::new(move || {
        Box::pin(async move {
            let _ = tx.send(());
        })
    }));
    rx
}

impl Session {
    async fn run(mut self, user: User, device: i64, inbox: PathBuf) -> Result<()> {
        let mut signal = Signal::connect(
            &user.server,
            &format!("/api/control/{device}"),
            "cookie",
            &user.cookie,
        )
        .await
        .context("无法连接设备，可能已离线或正在使用")?;
        let start = signal.expect("start").await.context("远端未接受连接")?;
        let feedback = input_wire::feedback::Pending::default();
        let mut peer = Peer::new(
            start,
            &signal,
            crate::codec::VideoFormat::H264,
            Some(feedback.clone()),
        )
        .await?;
        let pc = peer.pc.clone();
        let (video, mut tracks) = mpsc::channel(1);
        pc.on_track(Box::new(move |track, receiver, _| {
            if track.kind() == RTPCodecType::Video {
                let _ = video.try_send((track, receiver));
            }
            Box::pin(async {})
        }));
        pc.add_transceiver_from_kind(
            RTPCodecType::Video,
            Some(RTCRtpTransceiverInit {
                direction: RTCRtpTransceiverDirection::Recvonly,
                send_encodings: vec![],
            }),
        )
        .await?;
        let control = pc.create_data_channel("control", None).await?;
        let pointer = pc
            .create_data_channel(
                "pointer",
                Some(RTCDataChannelInit {
                    ordered: Some(false),
                    max_packet_life_time: Some(35),
                    ..Default::default()
                }),
            )
            .await?;
        let (acks, mut confirmed) = mpsc::channel(input_wire::COPY_LIMIT);
        pointer.on_message(Box::new(move |msg| {
            if msg.is_string
                && msg.data.len() <= 20
                && let Ok(text) = std::str::from_utf8(&msg.data)
                && let Ok(id) = text.parse::<u64>()
            {
                let _ = acks.try_send(id);
            }
            Box::pin(async {})
        }));
        let repair = pc
            .create_data_channel(
                crate::repair::CHANNEL,
                Some(RTCDataChannelInit {
                    ordered: Some(false),
                    max_packet_life_time: Some(40),
                    ..Default::default()
                }),
            )
            .await?;
        let (tx, blocks) = mpsc::channel(64);
        repair.on_message(Box::new(move |message| {
            if !message.is_string && message.data.len() <= crate::repair::MAX_SIZE {
                let _ = tx.try_send(message.data);
            }
            Box::pin(async {})
        }));
        let dc = pc.create_data_channel("files", None).await?;
        let ready = (opened(&control), opened(&pointer), opened(&dc));
        let wire = Wire::open(dc).await;
        let caps = timeout(Duration::from_secs(30), peer.negotiate(&mut signal, None)).await??;
        let (connected, live) = oneshot::channel();
        let stream = async {
            let (track, receiver) = timeout(Duration::from_secs(90), tracks.recv())
                .await?
                .context("远端未提供桌面画面")?;
            tokio::select! {
                result=video::receive(track, pc.clone(), self.frame, self.events.clone(), blocks)=> result,
                // Let the report interceptor consume sender timing for RTT feedback.
                _=async {while receiver.read_rtcp().await.is_ok() {}}=>Ok(()),
            }
        };
        let interaction = async {
            live.await?;
            timeout(Duration::from_secs(12), async {
                tokio::try_join!(ready.0, ready.1, ready.2)
            })
            .await??;
            let relay = peer::uses_relay(pc.sctp().transport().ice_transport())
                .await
                .context("没有可用的连接路径")?;
            let _ = self.events.send(Event::Ready { relay });
            let mut files = AbortOnDropHandle::new(tokio::spawn(wire.client(
                inbox,
                self.files,
                self.events.clone(),
            )));
            let mut order = 0u64;
            let mut after_pointer = 0;
            let mut copies = std::collections::BTreeMap::<u64, Retry>::new();
            // Ordered actions start at one. Slot zero is superseded by every new position.
            const MOTION: u64 = 0;
            let mut gaps: &[u64] = &[];
            loop {
                let (id, deadline) = copies
                    .iter()
                    .map(|(&id, retry)| (id, retry.next))
                    .min_by_key(|(_, next)| *next)
                    .unwrap_or_else(|| (0, Instant::now()));
                tokio::select! {
                    result=&mut files=>return result?,
                    Some(id)=confirmed.recv()=>{
                        copies.remove(&id);
                        feedback.cancel(id);
                    }
                    _=tokio::time::sleep_until(deadline), if !copies.is_empty()=> {
                        let now=Instant::now();
                        let copy=copies.get_mut(&id).unwrap();
                        let age=now.duration_since(copy.created);
                        if age >= RETRY_LIFETIME {
                            copies.remove(&id);
                        } else {
                            // Bulk transfer can stall every stream on the SCTP association.
                            // Only repeat late actions and the last stationary pointer position.
                            if caps.input_feedback {
                                feedback.retry(id,&copy.text,copy.created+Duration::from_millis(20),copy.created+RETRY_LIFETIME);
                            }
                            if pointer.buffered_amount().await <= 8192 {
                                let _ = pointer.send_text(copy.text.clone()).await;
                            }
                            if id != MOTION {
                                copy.next=now+RETRY_PERIOD;
                            } else if let Some((&delay, rest))=gaps.split_first() {
                                gaps=rest;
                                copy.next=now+Duration::from_millis(delay);
                            } else {
                                copies.remove(&id);
                            }
                        }
                    }
                    event=self.input.recv()=> {
                        let Some(event)=event else {return Ok(())};
                        if matches!(&event,Input::Move{..}) {
                            feedback.cancel(MOTION);
                            let text = if after_pointer == 0 {
                                serde_json::to_string(&event)?
                            } else {
                                serde_json::to_string(&input_wire::Copy { order:after_pointer, input:event })?
                            };
                            if pointer.buffered_amount().await<=8192 {
                                pointer.send_text(text.clone()).await?;
                            }
                            let now = Instant::now();
                            gaps=&[80,450];
                            copies.insert(MOTION,Retry {
                                next:now+Duration::from_millis(20),
                                created:now,
                                text
                            });
                        } else {
                            if matches!(&event, Input::Button{..} | Input::WheelAt{..} | Input::Reset) {
                                copies.remove(&MOTION);
                                feedback.cancel(MOTION);
                            }
                            let event = match event {
                                Input::WheelAt { dx, dy, .. } if !caps.positioned_wheel => Input::Wheel { dx, dy },
                                event => event,
                            };
                            control.send_text(serde_json::to_string(&event)?).await?;
                            order+=1;
                            if caps.ordered_motion && matches!(&event, Input::Button{..} | Input::WheelAt{..}) {
                                after_pointer=order;
                            }
                            if copies.len()<input_wire::COPY_LIMIT {
                                let text = serde_json::to_string(&input_wire::Copy {order,input:event})?;
                                let now = Instant::now();
                                copies.insert(order,Retry {
                                    next:now+Duration::from_millis(4),
                                    created:now,
                                    text
                                });
                            }
                        }
                    }
                }
            }
        };
        tokio::select! {
            result=peer.monitor(&mut signal,connected)=>result,
            result=interaction=>result,
            result=stream=>result,
        }
    }
}
