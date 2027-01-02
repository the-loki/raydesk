use super::HostOptions;
use crate::{
    capture_schedule::{CapturePlan, CaptureScheduler, EncodeOutcome},
    codec::{Acceleration, Encoder, Picture, VideoFormat},
    native::EncodedFrame,
    platform::Capture,
    steering::Steering,
    video_settings::{SettingsDesk, VideoReport},
};
use anyhow::{Result, bail};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Where the pictures come from and how the controller wants them.
pub(super) struct Source {
    pub capture: Box<dyn Capture>,
    /// Input that may change the screen soon.
    pub wake: std::sync::mpsc::Receiver<Instant>,
    pub desk: SettingsDesk,
    pub screens: Vec<(u32, u32)>,
    pub gamepads: bool,
    pub sound: bool,
}

/// Between two changes of the settings, which may need a new encoder each time.
const SETTINGS_PAUSE: Duration = Duration::from_millis(250);

/// Capture and encode the desktop until the receiver closes.
pub(super) fn produce(
    source: Source,
    options: HostOptions,
    tx: mpsc::Sender<EncodedFrame>,
    steering: Steering,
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
        gamepads,
        sound,
    } = source;
    let start = Instant::now();
    let mut scheduler =
        CaptureScheduler::new(start, options.fps, options.mbps, steering.bitrate())?;
    let mut encoder: Option<Encoder> = None;
    let (mut fps, mut mbps, mut revision) = (options.fps, options.mbps, 0);
    let mut adjusted: Option<Instant> = None;
    let mut recent = Meter::new(start);
    let mut log = Meter::new(start);
    let (mut read, mut updates) = (0u32, 0u32);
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
                capture.pace(rate)?;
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
        let (desired, forced) = (steering.bitrate(), steering.take_keyframe());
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
                    capture.keep_on_card(enc.reads_card());
                    keyframe = true;
                }
                let enc = encoder.as_mut().unwrap();
                match enc.encode_picture(&picture, keyframe) {
                    Ok(data) => (data, keyframe, ticket),
                    // The encoder may run on another card than the screen.
                    Err(error) if matches!(picture, Picture::Card { .. }) => {
                        let reason = "the encoder cannot read the screen on the card";
                        capture.leave_card(error.context(reason));
                        steering.ask_keyframe();
                        continue;
                    }
                    Err(error) => return Err(error),
                }
            }
        };
        match scheduler.complete_encode(now, ticket, keyframe, data.len()) {
            EncodeOutcome::Skipped { retry_keyframe } => {
                if retry_keyframe {
                    steering.ask_keyframe();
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
            told.fps == 0
                || told.revision != revision
                || told.pointer_hidden != capture.pointer_hidden()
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
                full_mouse: true,
                pointer_hidden: capture.pointer_hidden(),
                gamepads,
                sound,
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
    use crate::{codec::Captured, video_settings::VideoSettings};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    /// A screen that is different each time.
    struct Flicker {
        shade: u8,
        pointer_hidden: Arc<AtomicBool>,
        #[cfg(ffmpeg)]
        card: bool,
    }

    impl Flicker {
        fn new() -> Box<Self> {
            Box::new(Self {
                shade: 0,
                pointer_hidden: Default::default(),
                #[cfg(ffmpeg)]
                card: false,
            })
        }
    }

    const SIZE: (u32, u32) = (320, 240);

    impl Capture for Flicker {
        fn picture(&mut self, _wait: Duration) -> Result<Option<Picture>> {
            let (width, height) = SIZE;
            #[cfg(ffmpeg)]
            if self.card {
                // No encoder runs on this card.
                let card = crate::codec::Card {
                    width,
                    height,
                    device: Some(1),
                    modifier: 0,
                    planes: vec![],
                };
                return Ok(Some(Picture::Card {
                    width,
                    height,
                    card: std::sync::Arc::new(card),
                }));
            }
            self.shade = self.shade.wrapping_add(40);
            Ok(Some(Picture::Memory(Captured {
                width,
                height,
                bgra: vec![self.shade; (width * height * 4) as usize].into(),
            })))
        }

        #[cfg(ffmpeg)]
        fn leave_card(&mut self, _reason: anyhow::Error) {
            self.card = false;
        }

        fn pointer_hidden(&self) -> Option<bool> {
            Some(self.pointer_hidden.load(Ordering::Relaxed))
        }
    }

    struct Host {
        steering: Steering,
        pictures: mpsc::Receiver<EncodedFrame>,
        task: tokio::task::JoinHandle<Result<()>>,
    }

    fn host(screen: Box<Flicker>) -> Host {
        let options = HostOptions {
            cpu: true,
            ..Default::default()
        };
        let (steering, desk) = Steering::new(Instant::now(), options.mbps);
        let (tx, pictures) = mpsc::channel(1);
        let encoder = steering.clone();
        let task = tokio::task::spawn_blocking(move || {
            let (_redraw, wake) = std::sync::mpsc::sync_channel(1);
            let source = Source {
                capture: screen,
                wake,
                desk,
                screens: vec![],
                gamepads: false,
                sound: false,
            };
            produce(source, options, tx, encoder, VideoFormat::H264)
        });
        Host {
            steering,
            pictures,
            task,
        }
    }

    #[tokio::test]
    async fn settings_that_change_all_the_time_do_not_keep_the_encoder_from_working() {
        let mut host = host(Flicker::new());
        let reports = host.steering.reports();
        host.pictures.recv().await.unwrap();
        let (start, mut told, mut applied) = (Instant::now(), 0, 0);
        for revision in 1.. {
            let fps = Some(if revision % 2 == 0 { 60 } else { 90 });
            host.steering.ask(VideoSettings {
                revision,
                fps,
                ..Default::default()
            });
            host.pictures.recv().await.unwrap();
            let now = reports.borrow().revision;
            applied += u32::from(now != told);
            told = now;
            if start.elapsed() > Duration::from_millis(1100) {
                break;
            }
        }
        assert!((2..=6).contains(&applied), "{applied} changes in a second");
        drop(host.pictures);
        host.task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn the_controller_learns_at_once_that_the_pointer_is_gone() {
        let screen = Flicker::new();
        let hidden = screen.pointer_hidden.clone();
        let mut host = host(screen);
        let mut reports = host.steering.reports();
        host.pictures.recv().await.unwrap();
        reports.changed().await.unwrap();
        let first = reports.borrow_and_update().clone();
        assert_eq!(
            (first.full_mouse, first.pointer_hidden),
            (true, Some(false))
        );

        hidden.store(true, Ordering::Relaxed);
        let start = Instant::now();
        while reports.borrow().pointer_hidden != Some(true) {
            host.pictures.recv().await.unwrap();
        }
        assert!(start.elapsed() < Duration::from_millis(500));
        drop(host.pictures);
        host.task.await.unwrap().unwrap();
    }

    #[cfg(ffmpeg)]
    #[tokio::test]
    async fn pictures_that_the_encoder_cannot_read_on_the_card_arrive_through_memory() {
        let mut screen = Flicker::new();
        screen.card = true;
        let mut host = host(screen);
        let first = host.pictures.recv().await.unwrap();
        let mut decoder = crate::codec::Decoder::new().unwrap();
        let shown = decoder.decode(&first.data).unwrap().unwrap();
        assert_eq!((shown.width, shown.height), SIZE);
        drop(host.pictures);
        host.task.await.unwrap().unwrap();
    }
}
