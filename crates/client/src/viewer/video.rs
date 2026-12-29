use super::*;
use crate::codec::Decoder;
use anyhow::{bail, ensure};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};
use webrtc::{
    peer_connection::RTCPeerConnection,
    rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication,
    track::track_remote::TrackRemote,
};

#[derive(Default)]
struct AccessUnit {
    data: Vec<u8>,
    fragment: bool,
    idr: bool,
}

impl AccessUnit {
    fn nal(&mut self, bytes: &[u8]) -> Result<()> {
        ensure!(!self.fragment && !bytes.is_empty(), "无效视频分片");
        self.idr |= bytes[0] & 31 == 5;
        self.data.extend_from_slice(&[0, 0, 0, 1]);
        self.data.extend_from_slice(bytes);
        Ok(())
    }

    // RFC 6184 non-interleaved mode. Finish at the marker without waiting a frame for a timestamp change.
    fn push(&mut self, packet: &[u8], marker: bool) -> Result<()> {
        ensure!(
            !packet.is_empty() && self.data.len() + packet.len() <= 8 << 20,
            "无效视频包"
        );
        match packet[0] & 31 {
            1..=23 => self.nal(packet)?,
            24 => {
                let mut rest = &packet[1..];
                while !rest.is_empty() {
                    ensure!(rest.len() >= 2, "无效聚合包");
                    let len = u16::from_be_bytes([rest[0], rest[1]]) as usize;
                    self.nal(rest.get(2..2 + len).context("聚合包不完整")?)?;
                    rest = &rest[2 + len..];
                }
            }
            28 if packet.len() > 2 => {
                if packet[1] & 128 != 0 {
                    self.nal(&[(packet[0] & 0xe0) | (packet[1] & 31)])?;
                    self.fragment = true;
                }
                ensure!(self.fragment, "视频帧缺少起始包");
                self.data.extend_from_slice(&packet[2..]);
                self.fragment = packet[1] & 64 == 0;
            }
            _ => bail!("不支持的视频包"),
        }
        ensure!(
            !marker || (!self.fragment && !self.data.is_empty()),
            "视频帧不完整"
        );
        Ok(())
    }
}

struct Telemetry {
    started: Instant,
    count: u32,
    decoding: Duration,
    queue: Duration,
    direct: u32,
    eligible: u32,
}

impl Telemetry {
    fn new(now: Instant) -> Self {
        Self {
            started: now,
            count: 0,
            decoding: Duration::ZERO,
            queue: Duration::ZERO,
            direct: 0,
            eligible: 0,
        }
    }

    fn sample(
        &mut self,
        decoder: &'static str,
        (width, height): (u32, u32),
        decode_time: Duration,
        wire_bytes: &AtomicU64,
        log: bool,
        now: Instant,
    ) -> Option<Event> {
        self.count += 1;
        self.decoding += decode_time;
        let elapsed = now.saturating_duration_since(self.started);
        if elapsed < Duration::from_secs(1) {
            return None;
        }
        if log {
            eprintln!(
                "decoded={} decode_us={} queue_us={} direct={} eligible={}",
                self.count,
                self.decoding.as_micros(),
                self.queue.as_micros(),
                self.direct,
                self.eligible
            );
        }
        let secs = elapsed.as_secs_f64();
        let bytes = wire_bytes.swap(0, Ordering::Relaxed);
        let event = Event::Stats {
            decoder,
            width,
            height,
            fps: (f64::from(self.count) / secs).round() as u32,
            decode_ms: (self.decoding.as_secs_f64() * 1000.0 / f64::from(self.count)) as f32,
            bitrate_kbps: (bytes as f64 * 8.0 / (secs * 1000.0)).round() as u32,
        };
        *self = Self::new(now);
        Some(event)
    }
}

pub(super) async fn receive(
    track: Arc<TrackRemote>,
    pc: Arc<RTCPeerConnection>,
    frame: Arc<Mutex<Picture>>,
    events: mpsc::UnboundedSender<Event>,
    mut blocks: mpsc::Receiver<bytes::Bytes>,
) -> Result<()> {
    let (tx, mut rx) = mpsc::channel::<(Vec<u8>, Instant)>(4);
    let (loss, mut lost) = mpsc::channel(1);
    let wire_bytes = Arc::new(AtomicU64::new(0));
    let incoming_bytes = wire_bytes.clone();
    let mut worker = tokio::task::spawn_blocking(move || {
        let mut decoder = Decoder::new()?;
        let log = std::env::var_os("RAYDESK_RENDER_LOG").is_some();
        let mut reported = "";
        let mut telemetry = Telemetry::new(Instant::now());
        while let Some((packet, queued)) = rx.blocking_recv() {
            let at = Instant::now();
            let ((w, h), targets) = {
                let picture = frame.lock().unwrap();
                (picture.viewport, picture.targets.clone())
            };
            let decoded = decoder.decode_to_display(
                &packet,
                w,
                h,
                targets.as_ref().map_or(&[], |t| t.as_slice()),
            );
            match decoded {
                Ok(Some(image)) => {
                    let decode_time = at.elapsed();
                    if log {
                        telemetry.queue += at - queued;
                        if let Some(buffers) = &targets
                            && buffers[0].byte_len() == image.bgra.len()
                        {
                            telemetry.eligible += 1;
                            if buffers.iter().any(|b| b.contains(&image.bgra)) {
                                telemetry.direct += 1;
                            }
                        }
                    }
                    let backend = decoder.backend();
                    if log && reported != backend {
                        reported = backend;
                        eprintln!("Video decoder {reported}");
                    }
                    let stats = telemetry.sample(
                        backend,
                        (image.width, image.height),
                        decode_time,
                        &incoming_bytes,
                        log,
                        Instant::now(),
                    );
                    if frame.lock().unwrap().latest.replace(image).is_none()
                        && events.send(Event::Frame).is_err()
                    {
                        break;
                    }
                    if let Some(stats) = stats
                        && events.send(stats).is_err()
                    {
                        break;
                    }
                }
                Ok(None) => {}
                Err(_) => {
                    let _ = loss.try_send(());
                }
            }
        }
        drop(decoder);
        drop(frame);
        raydesk_shared::release_idle_memory();
        Ok::<(), anyhow::Error>(())
    });
    let mut packets = super::reorder::Reorder::default();
    let mut unit = AccessUnit::default();
    let mut next = None;
    let mut stamp = None;
    let mut wait_idr = true;
    let mut last_pli = Instant::now() - Duration::from_secs(1);
    loop {
        let packet = tokio::select! {
            result=&mut worker=>return result?,
            Some(())=lost.recv()=>{wait_idr=true;continue},
            packet=packets.read(&track, &pc, &mut blocks)=>packet?,
        };
        wire_bytes.fetch_add((12 + packet.payload.len()) as u64, Ordering::Relaxed);
        let h = packet.header;
        if next.is_some_and(|seq| seq != h.sequence_number)
            || stamp.is_some_and(|ts| ts != h.timestamp)
        {
            unit = AccessUnit::default();
            wait_idr = true;
        }
        next = Some(h.sequence_number.wrapping_add(1));
        stamp = (!h.marker).then_some(h.timestamp);
        if unit.push(&packet.payload, h.marker).is_err() {
            unit = AccessUnit::default();
            wait_idr = true;
        } else if h.marker {
            let finished = std::mem::take(&mut unit);
            if !wait_idr || finished.idr {
                wait_idr = tx.try_send((finished.data, Instant::now())).is_err();
            }
        }
        if wait_idr && h.marker && last_pli.elapsed() >= Duration::from_millis(250) {
            last_pli = Instant::now();
            pc.write_rtcp(&[Box::new(PictureLossIndication {
                sender_ssrc: 0,
                media_ssrc: track.ssrc(),
            })])
            .await?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        codec::{Acceleration, Encoder, VideoFormat},
        peer::video_codec,
    };
    use webrtc::{
        api::{APIBuilder, media_engine::MediaEngine},
        peer_connection::configuration::RTCConfiguration,
        rtp::{self, packetizer::Packetizer},
        rtp_transceiver::{
            RTCRtpTransceiverInit,
            rtp_codec::{RTCRtpCodecParameters, RTPCodecType},
            rtp_transceiver_direction::RTCRtpTransceiverDirection,
        },
        track::track_local::{
            TrackLocal, TrackLocalWriter, track_local_static_rtp::TrackLocalStaticRTP,
        },
    };

    fn peer_api() -> webrtc::api::API {
        let mut media = MediaEngine::default();
        media
            .register_codec(
                RTCRtpCodecParameters {
                    capability: video_codec(VideoFormat::H264),
                    payload_type: 106,
                    ..Default::default()
                },
                RTPCodecType::Video,
            )
            .unwrap();
        APIBuilder::new().with_media_engine(media).build()
    }

    #[tokio::test]
    async fn video_receiver_emits_periodic_decode_and_bitrate_stats() {
        let api = peer_api();
        let sender = Arc::new(
            api.new_peer_connection(RTCConfiguration::default())
                .await
                .unwrap(),
        );
        let viewer = Arc::new(
            api.new_peer_connection(RTCConfiguration::default())
                .await
                .unwrap(),
        );
        let (tracks_tx, mut tracks_rx) = mpsc::channel(1);
        viewer.on_track(Box::new(move |track, _, _| {
            let _ = tracks_tx.try_send(track);
            Box::pin(async {})
        }));
        viewer
            .add_transceiver_from_kind(
                RTPCodecType::Video,
                Some(RTCRtpTransceiverInit {
                    direction: RTCRtpTransceiverDirection::Recvonly,
                    send_encodings: vec![],
                }),
            )
            .await
            .unwrap();

        let codec = video_codec(VideoFormat::H264);
        let local_track = Arc::new(TrackLocalStaticRTP::new(
            codec.clone(),
            "screen".into(),
            "raydesk".into(),
        ));
        sender
            .add_track(Arc::clone(&local_track) as Arc<dyn TrackLocal + Send + Sync>)
            .await
            .unwrap();
        let (connected_tx, connected_rx) = tokio::sync::oneshot::channel();
        let mut ready = Some(connected_tx);
        sender.on_peer_connection_state_change(Box::new(move |state| {
            if state
                == webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState::Connected
                && let Some(tx) = ready.take()
            {
                let _ = tx.send(());
            }
            Box::pin(async {})
        }));

        let offer = viewer.create_offer(None).await.unwrap();
        let mut gather_viewer = viewer.gathering_complete_promise().await;
        viewer.set_local_description(offer).await.unwrap();
        let _ = gather_viewer.recv().await;
        sender
            .set_remote_description(viewer.local_description().await.unwrap())
            .await
            .unwrap();
        let answer = sender.create_answer(None).await.unwrap();
        let mut gather_sender = sender.gathering_complete_promise().await;
        sender.set_local_description(answer).await.unwrap();
        let _ = gather_sender.recv().await;
        viewer
            .set_remote_description(sender.local_description().await.unwrap())
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), connected_rx)
            .await
            .unwrap()
            .unwrap();

        let (events_tx, mut events_rx) = mpsc::unbounded_channel();
        let (_blocks_tx, blocks_rx) = mpsc::channel(8);
        let frame = Arc::new(Mutex::new(Picture::default()));
        let viewer_pc = viewer.clone();
        let frame_out = frame.clone();
        let recv_task = tokio::spawn(async move {
            let remote_track = tracks_rx.recv().await.unwrap();
            receive(remote_track, viewer_pc, frame_out, events_tx, blocks_rx).await
        });

        let mut enc = Encoder::new(320, 240, 60, 2_000_000, Acceleration::Software).unwrap();
        let mut packetizer = rtp::packetizer::new_packetizer(
            1200,
            106,
            0x1234_5678,
            codec.payloader_for_codec().unwrap(),
            Box::new(rtp::sequence::new_random_sequencer()),
            codec.clock_rate,
        );
        let bgra = bytes::Bytes::from(vec![200u8; 320 * 240 * 4]);
        let sample = Captured {
            width: 320,
            height: 240,
            bgra,
        };

        let mut got_stats = None;
        for i in 0..20 {
            let encoded = enc.encode(&sample, i == 0).unwrap();
            packetizer.skip_samples(7200);
            for pkt in packetizer.packetize(&encoded, 0).unwrap() {
                local_track.write_rtp(&pkt).await.unwrap();
            }
            while let Ok(ev) = events_rx.try_recv() {
                match ev {
                    Event::Frame => {
                        let _ = frame.lock().unwrap().latest.take();
                    }
                    Event::Stats { .. } => got_stats = Some(ev),
                    _ => {}
                }
            }
            if got_stats.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
        if got_stats.is_none()
            && let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(300), events_rx.recv()).await
            && matches!(ev, Event::Stats { .. })
        {
            got_stats = Some(ev);
        }

        recv_task.abort();
        let _ = sender.close().await;
        let _ = viewer.close().await;

        let Some(Event::Stats {
            decoder,
            width,
            height,
            fps,
            decode_ms,
            bitrate_kbps,
        }) = got_stats
        else {
            panic!("expected 1Hz telemetry stats event");
        };
        assert!(matches!(decoder, "NVDEC" | "FFmpeg" | "OpenH264"));
        assert_eq!((width, height), (320, 240));
        assert!((8..=25).contains(&fps), "unexpected fps {fps}");
        assert!(
            (0.0..200.0).contains(&decode_ms),
            "unexpected decode_ms {decode_ms}"
        );
        assert!(bitrate_kbps > 0, "expected positive bitrate_kbps");
    }

    #[test]
    fn stats_window_reports_once_per_second_and_resets_counters() {
        let start = Instant::now();
        let mut telemetry = Telemetry::new(start);
        let wire = AtomicU64::new(0);

        for i in 1..60 {
            wire.fetch_add(2_500, Ordering::Relaxed);
            assert!(
                telemetry
                    .sample(
                        "FFmpeg",
                        (1920, 1080),
                        Duration::from_micros(1_500),
                        &wire,
                        false,
                        start + Duration::from_millis(i * 16),
                    )
                    .is_none()
            );
        }

        wire.fetch_add(2_500, Ordering::Relaxed);
        let Some(Event::Stats {
            decoder,
            width,
            height,
            fps,
            decode_ms,
            bitrate_kbps,
        }) = telemetry.sample(
            "FFmpeg",
            (1920, 1080),
            Duration::from_micros(1_500),
            &wire,
            false,
            start + Duration::from_secs(1),
        )
        else {
            panic!("expected stats at one second");
        };
        assert_eq!(decoder, "FFmpeg");
        assert_eq!((width, height), (1920, 1080));
        assert_eq!(fps, 60);
        assert!((decode_ms - 1.5).abs() < 0.01);
        assert_eq!(bitrate_kbps, 1_200);
        assert_eq!(wire.load(Ordering::Relaxed), 0);

        wire.fetch_add(50_000, Ordering::Relaxed);
        assert!(
            telemetry
                .sample(
                    "NVDEC",
                    (2560, 1440),
                    Duration::from_micros(500),
                    &wire,
                    false,
                    start + Duration::from_millis(1_500),
                )
                .is_none()
        );
        let Some(Event::Stats {
            decoder,
            width,
            height,
            fps,
            decode_ms,
            bitrate_kbps,
        }) = telemetry.sample(
            "NVDEC",
            (2560, 1440),
            Duration::from_micros(500),
            &wire,
            false,
            start + Duration::from_secs(2),
        )
        else {
            panic!("expected stats for second window");
        };
        assert_eq!(decoder, "NVDEC");
        assert_eq!((width, height), (2560, 1440));
        assert_eq!(fps, 2);
        assert!((decode_ms - 0.5).abs() < 0.01);
        assert_eq!(bitrate_kbps, 400);
    }
}
