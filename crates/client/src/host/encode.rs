use super::HostOptions;
use crate::{
    capture_schedule::{CapturePlan, CaptureScheduler, EncodeOutcome},
    codec::{Acceleration, Encoder, Picture, VideoFormat},
    native::EncodedFrame,
    platform::Capture,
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

/// Capture and encode the desktop until the receiver closes.
pub(super) fn produce(
    mut capture: Box<dyn Capture>,
    options: HostOptions,
    tx: mpsc::Sender<EncodedFrame>,
    force: Arc<AtomicBool>,
    wake: std::sync::mpsc::Receiver<Instant>,
    target: Arc<AtomicU32>,
    format: VideoFormat,
) -> Result<()> {
    let mut start = Instant::now();
    let mut scheduler = CaptureScheduler::new(
        start,
        options.fps,
        options.mbps,
        target.load(Ordering::Relaxed),
    )?;
    let mut encoder: Option<Encoder> = None;
    let mut samples = 0;
    let (mut read, mut updates) = (0u32, 0u32);
    let mut encoded = 0u64;
    let mut card_refused = false;
    let (mut grab, mut codec) = (Duration::ZERO, Duration::ZERO);
    let runtime = tokio::runtime::Handle::current();
    while !tx.is_closed() {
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
                    let enc = Encoder::reopen(
                        &mut encoder,
                        (width, height),
                        options.fps,
                        bitrate,
                        acc,
                        format,
                    )?;
                    eprintln!(
                        "{} {} {width}x{height} {}fps",
                        format.name(),
                        enc.backend,
                        options.fps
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
                encoded += data.len() as u64;
                slot.send(EncodedFrame { data, duration });
            }
        }
        samples += 1;
        grab += grabbed - now;
        codec += grabbed.elapsed();
        if start.elapsed() >= Duration::from_secs(5) {
            let elapsed = start.elapsed().as_secs_f64();
            let overwritten = capture.take_overwritten();
            eprintln!(
                "fps={:.1} capture={:.2}ms encode={:.2}ms video={:.2}Mbit/s received={:.1} changed={:.1} overwritten={:.1}",
                samples as f64 / elapsed,
                (grab / samples).as_secs_f64() * 1000.,
                (codec / samples).as_secs_f64() * 1000.,
                encoded as f64 * 8e-6 / elapsed,
                (read + overwritten) as f64 / elapsed,
                updates as f64 / elapsed,
                overwritten as f64 / elapsed,
            );
            start = Instant::now();
            encoded = 0;
            (read, updates) = (0, 0);
            (samples, grab, codec) = (0, Duration::ZERO, Duration::ZERO);
        }
    }
    Ok(())
}
