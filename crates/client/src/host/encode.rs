use super::HostOptions;
use crate::{
    capture_schedule::{CapturePlan, CaptureScheduler, EncodeOutcome},
    codec::{Acceleration, Encoder, Picture, VideoFormat},
    native::EncodedFrame,
    platform::Capture,
    video_settings::{SettingsDesk, VideoReport},
};
use anyhow::{Result, bail};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

/// Where the pictures come from and how the controller wants them.
pub(super) struct Source {
    pub capture: Box<dyn Capture>,
    /// Input that may change the screen soon.
    pub wake: std::sync::mpsc::Receiver<Instant>,
    pub desk: SettingsDesk,
    pub screens: Vec<(u32, u32)>,
}

/// Between two changes of the settings, which may need a new encoder each time.
const SETTINGS_PAUSE: Duration = Duration::from_millis(250);

/// Capture and encode the desktop until the receiver closes.
pub(super) fn produce(
    source: Source,
    options: HostOptions,
    tx: mpsc::Sender<EncodedFrame>,
    force: Arc<AtomicBool>,
    target: Arc<AtomicU32>,
    format: VideoFormat,
) -> Result<()> {
    let Source {
        mut capture,
        wake,
        desk: SettingsDesk {
            mut settings,
            report,
        },
        screens,
    } = source;
    let start = Instant::now();
    let mut scheduler = CaptureScheduler::new(
        start,
        options.fps,
        options.mbps,
        target.load(Ordering::Relaxed),
    )?;
    let mut encoder: Option<Encoder> = None;
    let (mut fps, mut mbps, mut revision) = (options.fps, options.mbps, 0);
    let mut adjusted: Option<Instant> = None;
    let mut recent = Meter::new(start);
    let mut log = Meter::new(start);
    let (mut read, mut updates) = (0u32, 0u32);
    let mut card_refused = false;
    let runtime = tokio::runtime::Handle::current();
    while !tx.is_closed() {
        if settings.has_changed().unwrap_or(false)
            && adjusted.is_none_or(|at| at.elapsed() >= SETTINGS_PAUSE)
        {
            adjusted = Some(Instant::now());
            let wanted = *settings.borrow_and_update();
            let rate = wanted.fps.unwrap_or(options.fps);
            if rate != fps {
                encoder = None;
            }
            (fps, mbps) = (rate, wanted.mbps.unwrap_or(options.mbps));
            revision = wanted.revision;
            scheduler.adjust(fps, mbps, wanted.lines);
        }
        let wait = scheduler.wait_duration(Instant::now());
        if let Ok(input) = wake.recv_timeout(wait) {
            let before = scheduler.borrow_for_input(input);
            std::thread::sleep(before.saturating_duration_since(Instant::now()));
        }
        let Ok(slot) = runtime.block_on(tx.reserve()) else {
            break;
        };
        let now = Instant::now();
        let timeout = scheduler.begin_capture(now);
        let raw = capture.picture(timeout)?;
        read += u32::from(raw.is_some());
        let grabbed = Instant::now();
        if raw.is_none() && !scheduler.has_picture() {
            if start.elapsed() > Duration::from_secs(10) {
                bail!(t!("error.capture.no_picture"))
            }
            continue;
        }
        let desired = target.load(Ordering::Relaxed);
        let forced = force.swap(false, Ordering::Relaxed);
        let (data, keyframe, ticket) = match scheduler.plan(now, raw, desired, forced) {
            CapturePlan::WaitInitialPicture | CapturePlan::Idle => {
                continue;
            }
            CapturePlan::Refresh { keyframe, ticket } => {
                let Some(enc) = encoder.as_mut() else {
                    continue;
                };
                (enc.refresh(keyframe)?, keyframe, ticket)
            }
            CapturePlan::Encode {
                picture,
                bitrate,
                bitrate_changed,
                mut keyframe,
                ticket,
            } => {
                updates += u32::from(ticket.changed);
                let (width, height) = picture.size();
                if bitrate_changed
                    && let Some(enc) = encoder.as_mut()
                    && !enc.bitrate(bitrate)
                {
                    encoder = None;
                }
                if encoder.as_ref().is_none_or(|e| e.size() != (width, height)) {
                    let acc = if options.cpu {
                        Acceleration::Software
                    } else {
                        Acceleration::Auto
                    };
                    let enc =
                        Encoder::reopen(&mut encoder, (width, height), fps, bitrate, acc, format)?;
                    eprintln!(
                        "{} {} {width}x{height} {fps}fps",
                        format.name(),
                        enc.backend,
                    );
                    capture.keep_on_card(enc.backend == "VA-API" && !card_refused);
                    keyframe = true;
                }
                let enc = encoder.as_mut().unwrap();
                match enc.encode_picture(&picture, keyframe) {
                    Ok(data) => (data, keyframe, ticket),
                    // The encoder may run on another card than the screen.
                    Err(error) if matches!(picture, Picture::Card { .. }) => {
                        eprintln!("the encoder cannot read the screen on the card: {error:#}");
                        card_refused = true;
                        capture.keep_on_card(false);
                        force.store(true, Ordering::Relaxed);
                        continue;
                    }
                    Err(error) => return Err(error),
                }
            }
        };
        match scheduler.complete_encode(now, ticket, keyframe, data.len()) {
            EncodeOutcome::Skipped { retry_keyframe } => {
                if retry_keyframe {
                    force.store(true, Ordering::Relaxed);
                }
                continue;
            }
            EncodeOutcome::Ready { duration } => {
                let sample = Sample {
                    grab: (grabbed - now).saturating_sub(capture.take_waited()),
                    encode: grabbed.elapsed(),
                    bytes: data.len(),
                };
                recent.add(&sample);
                log.add(&sample);
                slot.send(EncodedFrame { data, duration });
            }
        }
        // The first report tells the controller that there are settings.
        let due = recent.since.elapsed() >= Duration::from_secs(1) || {
            let told = report.borrow();
            told.fps == 0 || told.revision != revision
        };
        if due {
            let (grab, encode) = recent.average();
            report.send_replace(VideoReport {
                revision,
                codec: format.name().into(),
                encoder: encoder.as_ref().map_or("", |enc| enc.backend).into(),
                encode_ms: encode,
                delay_ms: grab + encode,
                fps,
                mbps,
                picture: encoder.as_ref().map(Encoder::size).unwrap_or_default(),
                screen: scheduler.screen().unwrap_or_default(),
                screens: screens.clone(),
            });
            recent = Meter::new(Instant::now());
        }
        if log.since.elapsed() >= Duration::from_secs(5) {
            let elapsed = log.since.elapsed().as_secs_f64();
            let overwritten = capture.take_overwritten();
            let (grab, encode) = log.average();
            eprintln!(
                "fps={:.1} capture={grab:.2}ms encode={encode:.2}ms video={:.2}Mbit/s received={:.1} changed={:.1} overwritten={:.1}",
                f64::from(log.samples) / elapsed,
                log.bytes as f64 * 8e-6 / elapsed,
                f64::from(read + overwritten) / elapsed,
                f64::from(updates) / elapsed,
                f64::from(overwritten) / elapsed,
            );
            log = Meter::new(Instant::now());
            (read, updates) = (0, 0);
        }
    }
    Ok(())
}

struct Sample {
    grab: Duration,
    encode: Duration,
    bytes: usize,
}

/// What the pictures of a period cost.
struct Meter {
    since: Instant,
    samples: u32,
    grab: Duration,
    encode: Duration,
    bytes: u64,
}

impl Meter {
    fn new(since: Instant) -> Self {
        Self {
            since,
            samples: 0,
            grab: Duration::ZERO,
            encode: Duration::ZERO,
            bytes: 0,
        }
    }

    fn add(&mut self, sample: &Sample) {
        self.samples += 1;
        self.grab += sample.grab;
        self.encode += sample.encode;
        self.bytes += sample.bytes as u64;
    }

    /// The milliseconds that one picture took to capture and to encode.
    fn average(&self) -> (f32, f32) {
        let each = |total: Duration| total.as_secs_f32() * 1000. / self.samples.max(1) as f32;
        (each(self.grab), each(self.encode))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        codec::Captured,
        video_settings::{VideoSettings, settings_pair},
    };

    /// A screen that is different each time.
    struct Flicker(u8);

    impl Capture for Flicker {
        fn frame(&mut self) -> Result<Option<Captured>> {
            self.0 = self.0.wrapping_add(40);
            Ok(Some(Captured {
                width: 320,
                height: 240,
                bgra: vec![self.0; 320 * 240 * 4].into(),
            }))
        }
    }

    #[tokio::test]
    async fn settings_that_change_all_the_time_do_not_keep_the_encoder_from_working() {
        let (link, desk) = settings_pair();
        let (_redraw, wake) = std::sync::mpsc::sync_channel(1);
        let (tx, mut pictures) = mpsc::channel(1);
        let source = Source {
            capture: Box::new(Flicker(0)),
            wake,
            desk,
            screens: vec![],
        };
        let options = HostOptions {
            cpu: true,
            ..Default::default()
        };
        let (force, target) = (Arc::default(), Arc::new(AtomicU32::new(4_000_000)));
        let task = tokio::task::spawn_blocking(move || {
            produce(source, options, tx, force, target, VideoFormat::H264)
        });
        pictures.recv().await.unwrap();
        let (start, mut told, mut applied) = (Instant::now(), 0, 0);
        for revision in 1.. {
            let fps = Some(if revision % 2 == 0 { 60 } else { 90 });
            link.ask(VideoSettings {
                revision,
                fps,
                ..Default::default()
            });
            pictures.recv().await.unwrap();
            let now = link.report.borrow().revision;
            applied += u32::from(now != told);
            told = now;
            if start.elapsed() > Duration::from_millis(1100) {
                break;
            }
        }
        assert!((2..=6).contains(&applied), "{applied} changes in a second");
        drop(pictures);
        task.await.unwrap().unwrap();
    }
}
