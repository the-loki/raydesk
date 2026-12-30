mod assembler;
mod video;

pub use crate::transfer::{FileInfo, Transfer};
use crate::{
    api::User,
    codec::Captured,
    input_wire,
    peer::{self, Peer},
    platform::Input,
    signal::Signal,
    transfer::{TransferEvent, wire::Wire},
};
use anyhow::{Context, Result};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;
use tokio_util::task::AbortOnDropHandle;
use webrtc::{
    data_channel::{RTCDataChannel, data_channel_init::RTCDataChannelInit},
    rtp_transceiver::{
        RTCRtpTransceiverInit, rtp_codec::RTPCodecType,
        rtp_transceiver_direction::RTCRtpTransceiverDirection,
    },
};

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

fn extract_rtt_ms(report: &webrtc::stats::StatsReport) -> Option<f32> {
    use webrtc::stats::StatsReportType;
    let mut fallback = None;
    for entry in report.reports.values() {
        if let StatsReportType::CandidatePair(pair) = entry {
            let secs = pair.current_round_trip_time;
            if secs.is_finite() && secs > 0.0 {
                let ms = (secs * 1000.0) as f32;
                if pair.nominated {
                    return Some(ms);
                }
                fallback.get_or_insert(ms);
            }
        }
    }
    fallback
}

struct Session {
    input: mpsc::Receiver<Input>,
    files: mpsc::Receiver<Transfer>,
    events: mpsc::UnboundedSender<Event>,
    frame: Arc<Mutex<Picture>>,
}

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
        let mut signal = Signal::connect_viewer(&user, device)
            .await
            .context("无法连接设备，可能已离线或正在使用")?;
        let start = signal.wait_viewer_start().await.context("远端未接受连接")?;
        let mut inputs = input_wire::Sender::new();
        let mut peer = Peer::new(
            start,
            &signal,
            crate::codec::VideoFormat::H264,
            Some(inputs.feedback()),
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
            if let Some(id) = input_wire::Sender::parse_ack(msg.is_string, &msg.data) {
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
        inputs.set_capabilities(caps);
        let (connected, live) = oneshot::channel();
        let rtt_frame = self.frame.clone();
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
            let transfer_events = self.events.clone();
            let mut files = AbortOnDropHandle::new(tokio::spawn(wire.client(
                inbox,
                self.files,
                move |event| {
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
                },
            )));
            let mut rtt_interval = tokio::time::interval(Duration::from_secs(1));
            rtt_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut last_input_rtt = None;
            loop {
                let deadline = inputs.next_deadline();
                tokio::select! {
                    result=&mut files=>return result?,
                    _=rtt_interval.tick()=> {
                        let sampled = extract_rtt_ms(&pc.get_stats().await).or(last_input_rtt);
                        rtt_frame.lock().unwrap().rtt_ms = sampled;
                    }
                    Some(id)=confirmed.recv()=>{
                        if let Some(dur) = inputs.ack(id, Instant::now()) {
                            let ms = dur.as_secs_f32() * 1000.0;
                            last_input_rtt = Some(ms);
                            rtt_frame.lock().unwrap().rtt_ms = Some(ms);
                        }
                    }
                    _=async {
                        tokio::time::sleep_until(tokio::time::Instant::from_std(deadline.unwrap())).await
                    }, if deadline.is_some()=> {
                        for copy in inputs.poll(Instant::now()) {
                            if pointer.buffered_amount().await <= input_wire::POINTER_BUFFER_LIMIT {
                                let _ = pointer.send_text(copy).await;
                            }
                        }
                    }
                    event=self.input.recv()=> {
                        let Some(event)=event else {return Ok(())};
                        let outbound = inputs.send(event, Instant::now())?;
                        if let Some(text) = outbound.control {
                            control.send_text(text).await?;
                        }
                        if let Some(text) = outbound.pointer
                            && pointer.buffered_amount().await <= input_wire::POINTER_BUFFER_LIMIT
                        {
                            pointer.send_text(text).await?;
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

#[cfg(test)]
mod tests {
    use super::extract_rtt_ms;
    use std::collections::HashMap;
    use tokio::time::Instant;
    use webrtc::ice::candidate::CandidatePairState;
    use webrtc::stats::{ICECandidatePairStats, RTCStatsType, StatsReport, StatsReportType};

    fn pair(nominated: bool, rtt_secs: f64) -> StatsReportType {
        let now = Instant::now();
        StatsReportType::CandidatePair(ICECandidatePairStats {
            timestamp: now,
            stats_type: RTCStatsType::CandidatePair,
            id: "pair".into(),
            local_candidate_id: "l".into(),
            remote_candidate_id: "r".into(),
            state: CandidatePairState::Succeeded,
            nominated,
            packets_sent: 0,
            packets_received: 0,
            bytes_sent: 0,
            bytes_received: 0,
            last_packet_sent_timestamp: now,
            last_packet_received_timestamp: now,
            total_round_trip_time: rtt_secs,
            current_round_trip_time: rtt_secs,
            available_outgoing_bitrate: 0.0,
            available_incoming_bitrate: 0.0,
            requests_received: 0,
            requests_sent: 0,
            responses_received: 0,
            responses_sent: 0,
            consent_requests_sent: 0,
            circuit_breaker_trigger_count: 0,
            consent_expired_timestamp: now,
            first_request_timestamp: now,
            last_request_timestamp: now,
            retransmissions_sent: 0,
        })
    }

    #[test]
    fn extract_rtt_prefers_nominated_positive_pair_and_omits_unsampled() {
        let empty = StatsReport {
            reports: HashMap::new(),
        };
        assert_eq!(extract_rtt_ms(&empty), None);

        let unsampled = StatsReport {
            reports: HashMap::from([("p".into(), pair(true, 0.0))]),
        };
        assert_eq!(extract_rtt_ms(&unsampled), None);

        let mut both = HashMap::new();
        both.insert("unnom".into(), pair(false, 0.045));
        both.insert("nom".into(), pair(true, 0.0065));
        let ms = extract_rtt_ms(&StatsReport { reports: both }).unwrap();
        assert!((ms - 6.5).abs() < 0.01);
    }
}
