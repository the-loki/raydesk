use super::*;
use crate::codec::Decoder;
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

/// What the transport counts since the last statistics.
#[derive(Clone, Default)]
pub(super) struct Arrivals {
    pub wire_bytes: Arc<AtomicU64>,
    pub spread_us: Arc<AtomicU64>,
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
        arrivals: &Arrivals,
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
        let bytes = arrivals.wire_bytes.swap(0, Ordering::Relaxed);
        let spread = Duration::from_micros(arrivals.spread_us.swap(0, Ordering::Relaxed));
        let each = |total: Duration| total.as_secs_f32() * 1000. / self.count as f32;
        let event = Event::Stats {
            decoder,
            width,
            height,
            fps: (f64::from(self.count) / secs).round() as u32,
            receive_ms: each(spread + self.queue),
            decode_ms: each(self.decoding),
            bitrate_kbps: (bytes as f64 * 8.0 / (secs * 1000.0)).round() as u32,
        };
        *self = Self::new(now);
        Some(event)
    }
}

pub(super) struct DecoderHandle {
    pub frames: mpsc::Sender<(Vec<u8>, Instant)>,
    pub lost: mpsc::Receiver<()>,
    pub worker: tokio::task::JoinHandle<Result<()>>,
}

pub(super) fn spawn_decoder(
    frame: Arc<Mutex<Picture>>,
    events: mpsc::UnboundedSender<Event>,
    arrivals: Arrivals,
) -> DecoderHandle {
    let (tx, mut rx) = mpsc::channel::<(Vec<u8>, Instant)>(4);
    let (loss, lost) = mpsc::channel(1);
    let worker = tokio::task::spawn_blocking(move || {
        let mut decoder = Decoder::new()?;
        let log = std::env::var_os("RAYDESK_RENDER_LOG").is_some();
        let mut reported = "";
        let mut telemetry = Telemetry::new(Instant::now());
        while let Some((packet, queued)) = rx.blocking_recv() {
            let at = Instant::now();
            let (room, targets) = {
                let picture = frame.lock().unwrap();
                (picture.room, picture.targets.clone())
            };
            let decoded = decoder.decode_to_display(
                &packet,
                room,
                targets.as_ref().map_or(&[], |t| t.as_slice()),
            );
            match decoded {
                Ok(Some(image)) => {
                    let decode_time = at.elapsed();
                    telemetry.queue += at - queued;
                    if log
                        && let Some(buffers) = &targets
                        && buffers[0].byte_len() == image.bgra.len()
                    {
                        telemetry.eligible += 1;
                        if buffers.iter().any(|b| b.contains(&image.bgra)) {
                            telemetry.direct += 1;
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
                        &arrivals,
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
    DecoderHandle {
        frames: tx,
        lost,
        worker,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{Acceleration, Encoder};

    #[tokio::test]
    async fn decoder_worker_emits_frames_and_periodic_decode_and_bitrate_stats() {
        let (events_tx, mut events_rx) = mpsc::unbounded_channel();
        let frame = Arc::new(Mutex::new(Picture::default()));
        let arrivals = Arrivals::default();
        let handle = spawn_decoder(frame.clone(), events_tx, arrivals.clone());

        let mut enc = Encoder::new(320, 240, 60, 2_000_000, Acceleration::Software).unwrap();
        let sample = Captured {
            width: 320,
            height: 240,
            bgra: bytes::Bytes::from(vec![200u8; 320 * 240 * 4]),
        };

        let mut got_stats = None;
        for i in 0..20 {
            let encoded = enc.encode(&sample, i == 0).unwrap();
            arrivals
                .wire_bytes
                .fetch_add(encoded.len() as u64, Ordering::Relaxed);
            handle
                .frames
                .send((encoded.to_vec(), Instant::now()))
                .await
                .unwrap();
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

        drop(handle.frames);
        handle.worker.await.unwrap().unwrap();

        let Some(Event::Stats {
            decoder,
            width,
            height,
            fps,
            receive_ms,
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
        assert!(
            (0.0..200.0).contains(&receive_ms),
            "unexpected receive_ms {receive_ms}"
        );
        assert!(bitrate_kbps > 0, "expected positive bitrate_kbps");
    }

    #[test]
    fn stats_window_reports_once_per_second_and_resets_counters() {
        let start = Instant::now();
        let mut telemetry = Telemetry::new(start);
        let arrivals = Arrivals::default();
        let wire = arrivals.wire_bytes.clone();

        for i in 1..60 {
            wire.fetch_add(2_500, Ordering::Relaxed);
            arrivals.spread_us.fetch_add(800, Ordering::Relaxed);
            telemetry.queue += Duration::from_micros(200);
            assert!(
                telemetry
                    .sample(
                        "FFmpeg",
                        (1920, 1080),
                        Duration::from_micros(1_500),
                        &arrivals,
                        false,
                        start + Duration::from_millis(i * 16),
                    )
                    .is_none()
            );
        }

        wire.fetch_add(2_500, Ordering::Relaxed);
        arrivals.spread_us.fetch_add(800, Ordering::Relaxed);
        telemetry.queue += Duration::from_micros(200);
        let Some(Event::Stats {
            decoder,
            width,
            height,
            fps,
            receive_ms,
            decode_ms,
            bitrate_kbps,
        }) = telemetry.sample(
            "FFmpeg",
            (1920, 1080),
            Duration::from_micros(1_500),
            &arrivals,
            false,
            start + Duration::from_secs(1),
        )
        else {
            panic!("expected stats at one second");
        };
        assert_eq!(decoder, "FFmpeg");
        assert_eq!((width, height), (1920, 1080));
        assert_eq!(fps, 60);
        assert!((receive_ms - 1.).abs() < 0.01);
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
                    &arrivals,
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
            receive_ms,
            decode_ms,
            bitrate_kbps,
        }) = telemetry.sample(
            "NVDEC",
            (2560, 1440),
            Duration::from_micros(500),
            &arrivals,
            false,
            start + Duration::from_secs(2),
        )
        else {
            panic!("expected stats for second window");
        };
        assert_eq!(decoder, "NVDEC");
        assert_eq!((width, height), (2560, 1440));
        assert_eq!(fps, 2);
        assert_eq!(receive_ms, 0.);
        assert!((decode_ms - 0.5).abs() < 0.01);
        assert_eq!(bitrate_kbps, 400);
    }
}
