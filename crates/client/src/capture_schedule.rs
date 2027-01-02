use crate::codec::{Picture, half, with_lines};
use anyhow::{Result, ensure};
use std::time::{Duration, Instant};

// A sparse comparison decides whether to spend extra frames on fine detail.
// Never suppress an update based on this estimate. Nothing is known about
// pictures that stay on the graphics card.
fn large_change(frame: &Picture, previous: &Picture) -> Option<bool> {
    const STEP: usize = 4 * 997;
    match (frame, previous) {
        (Picture::Memory(frame), Picture::Memory(previous)) => {
            let samples = frame.bgra.chunks(STEP).zip(previous.bgra.chunks(STEP));
            let count = samples.len();
            Some(samples.filter(|(a, b)| a[..3] != b[..3]).count() * 64 > count)
        }
        _ => None,
    }
}

pub(crate) struct FrameTicket {
    pub changed: bool,
    repaint: Option<bool>,
    full_size: Option<(u32, u32)>,
    pending_previous: Option<Picture>,
}

pub(crate) enum CapturePlan {
    WaitInitialPicture,
    Idle,
    Refresh {
        keyframe: bool,
        ticket: FrameTicket,
    },
    Encode {
        picture: Picture,
        bitrate: u32,
        bitrate_changed: bool,
        keyframe: bool,
        ticket: FrameTicket,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum EncodeOutcome {
    Skipped { retry_keyframe: bool },
    Ready { duration: Duration },
}

pub(crate) struct CaptureScheduler {
    fps: u32,
    limit: u32,
    period: Duration,
    next: Instant,
    last: Instant,
    budget: VideoBudget,
    scale: PictureScale,
    bitrate: u32,
    initial_rate: u32,
    probe_until: Instant,
    last_change: Instant,
    previous: Option<Picture>,
    refine: u32,
    /// The most lines of a sent picture.
    lines: u32,
    /// Whether the last picture has to be sent again, in the way that is wanted now.
    outdated: bool,
}

impl CaptureScheduler {
    pub fn new(start: Instant, fps: u32, mbps: u32, initial_bitrate: u32) -> Result<Self> {
        ensure!(
            (1..=120).contains(&fps) && (1..=100).contains(&mbps),
            t!("error.capture.video_parameters")
        );
        let period = Duration::from_secs_f64(1. / f64::from(fps));
        Ok(Self {
            fps,
            limit: mbps * 1_000_000,
            period,
            next: start,
            last: start - period,
            budget: VideoBudget::new(start, period),
            scale: PictureScale::default(),
            bitrate: initial_bitrate,
            initial_rate: initial_bitrate,
            probe_until: start + Duration::from_secs(2),
            last_change: start,
            previous: None,
            refine: 0,
            lines: u32::MAX,
            outdated: false,
        })
    }

    /// Goes on with other limits. The last picture counts as new, so a still screen follows too.
    pub fn adjust(&mut self, fps: u32, mbps: u32, lines: Option<u32>) {
        self.fps = fps;
        self.limit = mbps * 1_000_000;
        self.period = Duration::from_secs_f64(1. / f64::from(fps));
        self.budget.burst = VideoBudget::new(self.last, self.period).burst;
        self.scale = PictureScale::default();
        self.lines = lines.unwrap_or(u32::MAX);
        self.outdated = true;
    }

    /// The size of the whole screen in the last picture.
    pub fn screen(&self) -> Option<(u32, u32)> {
        self.previous.as_ref().map(Picture::size)
    }

    pub fn has_picture(&self) -> bool {
        self.previous.is_some()
    }

    pub fn wait_duration(&self, now: Instant) -> Duration {
        self.next.saturating_duration_since(now)
    }

    // Give applications time to repaint after input. Borrow at most half a frame
    // and keep the next deadline on the original clock to avoid an FPS burst.
    pub fn borrow_for_input(&self, input_at: Instant) -> Instant {
        self.next.min(
            (input_at + Duration::from_micros(850))
                .max(self.next - self.period / 2)
                .max(self.last + self.period / 2),
        )
    }

    pub fn begin_capture(&mut self, now: Instant) -> Duration {
        self.next = (self.next + self.period).max(now);
        let refining = self.refine > 0
            && now.saturating_duration_since(self.last_change) >= Duration::from_millis(500);
        if refining {
            Duration::ZERO
        } else {
            self.period
        }
    }

    pub fn plan(
        &mut self,
        now: Instant,
        captured: Option<Picture>,
        desired_bitrate: u32,
        forced_keyframe: bool,
    ) -> CapturePlan {
        let frame = captured.filter(|f| !self.previous.as_ref().is_some_and(|p| f.same(p)));
        if frame.is_none() && self.previous.is_none() {
            return CapturePlan::WaitInitialPicture;
        }
        let repaint = frame
            .as_ref()
            .zip(self.previous.as_ref())
            .map_or(Some(false), |(new, old)| large_change(new, old));
        let idle = now.saturating_duration_since(self.last_change);
        let restore = self.scale.restore(idle, desired_bitrate) || self.outdated;
        self.outdated = false;
        let moving = idle < (self.period * 2).max(Duration::from_millis(125));
        if frame.is_some() {
            self.last_change = now;
        }
        // Do not discard a sharp idle image to probe a higher bitrate.
        let bitrate_changed = frame.is_some()
            && desired_bitrate != self.bitrate
            && (moving || desired_bitrate < self.bitrate);
        if bitrate_changed {
            self.bitrate = desired_bitrate;
        }
        // Keep comparing full captures. The last full frame lets a stationary
        // desktop recover text detail without waiting for another repaint.
        let source = frame.as_ref().or(if restore {
            self.previous.as_ref()
        } else {
            None
        });
        let picture = source.map(|src| {
            let size = with_lines(src.size(), self.lines);
            if self.scale.reduced() && size.0.min(size.1) >= 540 {
                src.resized(half(size))
            } else {
                src.resized(size)
            }
        });
        let ticket = FrameTicket {
            changed: frame.is_some(),
            repaint,
            full_size: frame.as_ref().map(|f| with_lines(f.size(), self.lines)),
            pending_previous: frame,
        };
        if let Some(picture) = picture {
            return CapturePlan::Encode {
                picture,
                bitrate: self.bitrate,
                bitrate_changed,
                keyframe: forced_keyframe,
                ticket,
            };
        }
        let refine_due = self.refine > 0
            && now.saturating_duration_since(self.last_change) >= self.period + self.period / 2;
        let heartbeat_due = now.saturating_duration_since(self.last) >= Duration::from_secs(1);
        if forced_keyframe || refine_due || heartbeat_due {
            CapturePlan::Refresh {
                keyframe: forced_keyframe,
                ticket,
            }
        } else {
            CapturePlan::Idle
        }
    }

    pub fn complete_encode(
        &mut self,
        now: Instant,
        ticket: FrameTicket,
        keyframe: bool,
        encoded_bytes: usize,
    ) -> EncodeOutcome {
        let budget = (self.bitrate / (8 * self.fps)) as usize;
        // A picture that uses much of its share of the bitrate shows much that is new.
        let repaint = ticket.repaint.unwrap_or(encoded_bytes > budget / 2);
        let probing = now < self.probe_until
            && self.bitrate == self.initial_rate
            && self.initial_rate < self.limit;
        if let Some((w, h)) = ticket.full_size
            && !keyframe
            && !probing
            && w.min(h) >= 540
        {
            let pixels = if repaint { w * h } else { 0 };
            self.scale
                .observe(encoded_bytes, self.bitrate, self.fps, pixels);
        }
        if ticket.changed {
            self.previous = ticket.pending_previous;
        }
        if encoded_bytes == 0 {
            // OpenH264 can skip a picture to meet the bitrate. Retry the newest
            // screen on the next tick and keep the gap in the next RTP timestamp.
            self.refine = self.refine.max(2);
            return EncodeOutcome::Skipped {
                retry_keyframe: keyframe,
            };
        }
        // A single low-delay keyframe cannot carry a full desktop of small text.
        // Reuse the last input briefly, then return to the one-second heartbeat.
        self.refine = if keyframe && encoded_bytes < budget / 2 {
            1
        } else if (keyframe || repaint) && self.bitrate < 2_000_000 {
            self.fps * 4
        } else if keyframe || repaint {
            self.fps * 3 / 2
        } else if ticket.changed {
            self.refine.saturating_sub(1).max(2)
        } else {
            self.refine.saturating_sub(1)
        };
        self.next = self
            .next
            .max(self.budget.after_frame(now, encoded_bytes, self.bitrate));
        let duration = now.saturating_duration_since(self.last);
        self.last = now;
        EncodeOutcome::Ready { duration }
    }
}

// Some encoders exceed the target even at maximum quantization. Defer the
// next capture rather than dropping encoded frames other pictures depend on.
pub(crate) struct VideoBudget {
    until: Instant,
    burst: Duration,
}

impl VideoBudget {
    pub fn new(now: Instant, period: Duration) -> Self {
        Self {
            until: now,
            burst: (period * 2).max(Duration::from_millis(40)),
        }
    }

    pub fn after_frame(&mut self, at: Instant, bytes: usize, bitrate: u32) -> Instant {
        let cost = Duration::from_secs_f64(bytes as f64 * 8. / f64::from(bitrate));
        // Permit short keyframe bursts. One huge frame must not stall input
        // or keep the source asleep for seconds after the network recovers.
        self.until = (self.until.max(at) + cost).min(at + self.burst + Duration::from_millis(150));
        self.until - self.burst
    }
}

#[derive(Default)]
struct PictureScale {
    streak: u8,
    reduced_at: Option<u32>,
}

impl PictureScale {
    fn reduced(&self) -> bool {
        self.reduced_at.is_some()
    }

    fn observe(&mut self, bytes: usize, rate: u32, fps: u32, repaint_pixels: u32) {
        let coded = bytes as u64 * 8 * u64::from(fps);
        if self.reduced() {
            // A blinking caret or moving pointer can prevent complete idleness.
            self.streak = if repaint_pixels == 0 && coded < u64::from(rate) / 4 {
                self.streak.saturating_add(1)
            } else {
                0
            };
            return;
        }
        // Very little space per pixel can also cause the encoder to skip
        // detail entirely, even when no oversized packets make it out.
        let starved = u64::from(rate) * 80 < u64::from(repaint_pixels) * u64::from(fps);
        if starved || coded > u64::from(rate) * 3 / 2 {
            self.streak += 1;
            if self.streak >= 5 {
                self.reduced_at = Some(rate);
                self.streak = 0;
            }
        } else {
            self.streak = self.streak.saturating_sub(1);
        }
    }

    fn restore(&mut self, idle: Duration, rate: u32) -> bool {
        let quiet = idle >= Duration::from_millis(320) || self.streak >= 30;
        let restore = self.reduced_at.is_some_and(|r| quiet || rate >= r * 2);
        if quiet || restore {
            *self = Self::default();
        }
        restore
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::Captured;

    #[test]
    fn temporary_reduction_needs_repeated_pressure_and_restores_on_recovery() {
        let mut scale = PictureScale::default();
        let rate = 2_000_000;
        for bytes in [400_000, 1500, 8000, 1900, 4000] {
            scale.observe(bytes, rate, 60, 0);
            assert!(!scale.reduced());
        }
        for _ in 0..6 {
            scale.observe(12_000, rate, 60, 0);
        }
        assert!(scale.reduced());
        assert!(!scale.restore(Duration::from_millis(80), rate));
        assert!(scale.restore(Duration::from_millis(650), rate));
        assert!(!scale.reduced());
        assert!(!scale.restore(Duration::from_secs(1), rate));
        for _ in 0..6 {
            scale.observe(12_000, rate, 60, 0);
        }
        assert!(!scale.restore(Duration::ZERO, rate + 120_000));
        assert!(scale.restore(Duration::ZERO, rate * 3));
    }

    #[test]
    fn preserve_text_detail_outside_fast_motion_even_when_bits_are_scarce() {
        let mut scale = PictureScale::default();
        let rate = 1_000_000;
        for _ in 0..60 {
            scale.observe(300, rate, 60, 0);
        }
        assert!(!scale.reduced());
        for _ in 0..6 {
            scale.observe(300, rate, 60, 1920 * 1080);
        }
        assert!(scale.reduced());
        for _ in 0..120 {
            scale.observe(160, rate, 60, 0);
            scale.restore(Duration::from_millis(25), rate);
        }
        assert!(!scale.reduced());
    }

    #[test]
    fn oversized_frames_delay_capture_without_queuing_stale_pictures() {
        let period = Duration::from_millis(10);
        let rate = 8_000_000;
        let start = Instant::now();
        let mut now = start;
        let mut budget = VideoBudget::new(start, period);
        for bytes in [40_000, 1_000, 1_000, 1_000, 10_000] {
            let next = budget.after_frame(now, bytes, rate);
            assert!(next <= now + period);
            now += period;
        }
        let begins = now;
        for _ in 0..240 {
            now = (now + period).max(budget.after_frame(now, 30_000, rate));
        }
        assert!((7.0..7.3).contains(&(now - begins).as_secs_f64()));
        now += Duration::from_secs(5);
        assert!(budget.after_frame(now, 10_000, rate) <= now + period);
        assert!(budget.after_frame(now, 1 << 20, 500_000) <= now + Duration::from_millis(150));
    }

    fn solid_frame(width: u32, height: u32, fill: u8) -> Picture {
        Picture::Memory(Captured {
            width,
            height,
            bgra: vec![fill; width as usize * height as usize * 4].into(),
        })
    }

    #[test]
    fn startup_probe_grace_protects_initial_ramp_yields_on_cut_and_respects_540px_floor() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);

        // 1) Initial 4 Mbps (< 15 Mbps limit): heavy P-frames during the 2s probe window stay at
        // full 800x600 resolution until either 2s elapses or congestion cuts bitrate below 4 Mbps.
        let mut sched = CaptureScheduler::new(start, 50, 15, 4_000_000).unwrap();
        let _ = sched.begin_capture(at(0));
        let CapturePlan::Encode {
            picture,
            keyframe,
            ticket,
            ..
        } = sched.plan(at(0), Some(solid_frame(800, 600, 10)), 4_000_000, true)
        else {
            panic!("expected initial encode");
        };
        assert!(keyframe);
        assert_eq!(picture.size(), (800, 600));
        assert_eq!(
            sched.complete_encode(at(0), ticket, true, 40_000),
            EncodeOutcome::Ready {
                duration: Duration::from_millis(20)
            }
        );

        for step in 1..=8u64 {
            let now = at(step * 20);
            let _ = sched.begin_capture(now);
            let CapturePlan::Encode {
                picture, ticket, ..
            } = sched.plan(
                now,
                Some(solid_frame(800, 600, 10 + step as u8 * 5)),
                4_000_000,
                false,
            )
            else {
                panic!("expected full-size frame during probe grace");
            };
            assert_eq!(picture.size(), (800, 600));
            let _ = sched.complete_encode(now, ticket, false, 30_000);
        }

        // Congestion cuts target bitrate to 2 Mbps at 200ms (still inside 2s): probe grace ends
        // immediately, and 5 heavy frames reduce 800x600 -> 400x300.
        for step in 0..5u64 {
            let now = at(200 + step * 20);
            let _ = sched.begin_capture(now);
            let CapturePlan::Encode {
                picture,
                bitrate,
                keyframe,
                ticket,
                ..
            } = sched.plan(
                now,
                Some(solid_frame(800, 600, 80 + step as u8 * 5)),
                2_000_000,
                false,
            )
            else {
                panic!("expected encode under reduced bitrate");
            };
            assert_eq!(bitrate, 2_000_000);
            assert!(!keyframe);
            let _ = sched.complete_encode(now, ticket, keyframe, 20_000);
            if step == 4 {
                let next_now = at(300);
                let _ = sched.begin_capture(next_now);
                let CapturePlan::Encode {
                    picture: halved,
                    ticket: ht,
                    ..
                } = sched.plan(next_now, Some(solid_frame(800, 600, 150)), 2_000_000, false)
                else {
                    panic!("expected half-resolution picture");
                };
                assert_eq!(halved.size(), (400, 300));
                let _ = sched.complete_encode(next_now, ht, false, 4_000);
                assert_eq!(picture.size(), (800, 600));
            }
        }

        // After >= 320ms without desktop changes, full 800x600 restores from the cached frame even
        // when capture returns None.
        let idle_at = at(700);
        let _ = sched.begin_capture(idle_at);
        let CapturePlan::Encode {
            picture: restored,
            ticket: rt,
            ..
        } = sched.plan(idle_at, None, 2_000_000, false)
        else {
            panic!("expected full-resolution restore from cached frame");
        };
        assert_eq!(restored.size(), (800, 600));
        let _ = sched.complete_encode(idle_at, rt, true, 25_000);

        // 2) Short edge < 540px (e.g. 800x480) never downscales even after probe grace expires.
        let mut small = CaptureScheduler::new(start, 50, 4, 4_000_000).unwrap();
        for step in 0..10u64 {
            let now = at(2_500 + step * 20);
            let _ = small.begin_capture(now);
            let CapturePlan::Encode {
                picture,
                keyframe,
                ticket,
                ..
            } = small.plan(
                now,
                Some(solid_frame(800, 480, step as u8 * 7)),
                1_000_000,
                step == 0,
            )
            else {
                panic!("expected encode for 800x480");
            };
            assert_eq!(picture.size(), (800, 480));
            let _ = small.complete_encode(now, ticket, keyframe, 30_000);
        }
    }

    #[test]
    fn stationary_refine_and_input_borrow_transition_deterministically() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut sched = CaptureScheduler::new(start, 50, 10, 1_500_000).unwrap();

        // Before first frame arrives, forced keyframe is preserved.
        assert_eq!(sched.begin_capture(at(0)), Duration::from_millis(20));
        assert!(matches!(
            sched.plan(at(0), None, 1_500_000, true),
            CapturePlan::WaitInitialPicture
        ));

        // First frame arrives; simulate OpenH264 0-byte skipped keyframe requiring retry.
        let _ = sched.begin_capture(at(20));
        let CapturePlan::Encode {
            keyframe, ticket, ..
        } = sched.plan(at(20), Some(solid_frame(640, 480, 1)), 1_500_000, true)
        else {
            panic!("expected first picture encode");
        };
        assert!(keyframe);
        assert_eq!(
            sched.complete_encode(at(20), ticket, true, 0),
            EncodeOutcome::Skipped {
                retry_keyframe: true
            }
        );

        // Retry keyframe succeeds (within burst budget); low bitrate (< 2 Mbps) arms refine frames.
        let _ = sched.begin_capture(at(40));
        let CapturePlan::Refresh {
            keyframe: kf2,
            ticket: t2,
        } = sched.plan(at(40), None, 1_500_000, true)
        else {
            panic!("expected keyframe refresh on cached picture");
        };
        assert!(kf2);
        let _ = sched.complete_encode(at(40), t2, true, 6_000);

        // Input wake borrows at most half a frame (next=60ms, last=40ms, period=20ms -> earliest 50ms)
        // and adds 850us repaint allowance without shifting the periodic grid.
        assert_eq!(sched.borrow_for_input(at(42)), at(50));
        assert_eq!(
            sched.borrow_for_input(at(52)),
            at(52) + Duration::from_micros(850)
        );
        assert_eq!(sched.borrow_for_input(at(65)), at(60));

        // New change at 60ms updates last_change; 15ms later (75ms < 60ms + 1.5*period) idle tick skips.
        let _ = sched.begin_capture(at(60));
        let CapturePlan::Encode { ticket: t3, .. } =
            sched.plan(at(60), Some(solid_frame(640, 480, 9)), 1_500_000, false)
        else {
            panic!("expected change at 60ms");
        };
        let _ = sched.complete_encode(at(60), t3, false, 1_000);

        assert_eq!(sched.begin_capture(at(75)), Duration::from_millis(20));
        assert!(matches!(
            sched.plan(at(75), None, 1_500_000, false),
            CapturePlan::Idle
        ));

        // At >= 30ms since last_change (95ms), stationary refine emits a refresh frame; after 500ms
        // stationary (570ms), begin_capture switches to non-blocking Duration::ZERO polling.
        let _ = sched.begin_capture(at(95));
        let CapturePlan::Refresh {
            keyframe: rkf,
            ticket: rt,
        } = sched.plan(at(95), None, 1_500_000, false)
        else {
            panic!("expected stationary refine refresh");
        };
        assert!(!rkf);
        let _ = sched.complete_encode(at(95), rt, false, 1_200);
        assert_eq!(sched.begin_capture(at(570)), Duration::ZERO);

        // Idle upward bitrate probe (1.5 -> 4 Mbps after screen has been still > 125ms) does not
        // force a blurry re-encode on the first isolated update, whereas a downward cut applies.
        let CapturePlan::Encode {
            bitrate_changed: up_changed,
            ticket: ut,
            ..
        } = sched.plan(at(600), Some(solid_frame(640, 480, 2)), 4_000_000, false)
        else {
            panic!("expected encode");
        };
        assert!(!up_changed);
        let _ = sched.complete_encode(at(600), ut, false, 1_500);
    }

    #[test]
    fn a_still_screen_follows_new_limits_at_once_and_returns_to_the_old_ones() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut sched = CaptureScheduler::new(start, 60, 15, 4_000_000).unwrap();
        let send = |sched: &mut CaptureScheduler, ms, captured| {
            sched.begin_capture(at(ms));
            match sched.plan(at(ms), captured, 4_000_000, false) {
                CapturePlan::Encode {
                    picture, ticket, ..
                } => {
                    sched.complete_encode(at(ms), ticket, false, 900);
                    Some(picture.size())
                }
                _ => None,
            }
        };
        let screen = solid_frame(1600, 900, 20);
        assert_eq!(send(&mut sched, 0, Some(screen)), Some((1600, 900)));
        sched.adjust(30, 5, Some(720));
        assert_eq!(send(&mut sched, 20, None), Some((1280, 720)));
        assert_eq!(send(&mut sched, 54, None), None);
        sched.begin_capture(at(1_000));
        sched.begin_capture(at(1_000));
        let period = Duration::from_secs_f64(1. / 30.);
        assert_eq!(sched.wait_duration(at(1_000)), period);
        assert_eq!(sched.screen(), Some((1600, 900)));
        sched.adjust(60, 15, None);
        assert_eq!(send(&mut sched, 1_100, None), Some((1600, 900)));
    }

    #[cfg(ffmpeg)]
    #[test]
    fn pictures_on_the_card_are_always_sent_and_judged_by_their_encoded_size() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let card = std::sync::Arc::new(crate::codec::Card {
            width: 800,
            height: 600,
            device: None,
            modifier: 0,
            planes: vec![],
        });
        let screen = || {
            Some(Picture::Card {
                width: 800,
                height: 600,
                card: card.clone(),
            })
        };
        let mut sched = CaptureScheduler::new(start, 50, 2, 2_000_000).unwrap();
        let mut send = |ms, captured: Option<Picture>, bytes| {
            let now = at(ms);
            sched.begin_capture(now);
            match sched.plan(now, captured, 2_000_000, false) {
                CapturePlan::Encode {
                    picture, ticket, ..
                } => {
                    sched.complete_encode(now, ticket, false, bytes);
                    Some(picture.size())
                }
                CapturePlan::Refresh { ticket, .. } => {
                    sched.complete_encode(now, ticket, false, 100);
                    None
                }
                _ => None,
            }
        };
        // The same buffer holds every picture, so it never counts as unchanged.
        for n in 0..30 {
            assert_eq!(send(n * 20, screen(), 300), Some((800, 600)));
        }
        // Each frame may take 5000 bytes. More than that again and again is motion.
        for n in 30..35 {
            assert_eq!(send(n * 20, screen(), 20_000), Some((800, 600)));
        }
        assert_eq!(send(700, screen(), 4_000), Some((400, 300)));
        // The still screen gets its detail back without another capture.
        assert_eq!(send(1100, None, 4_000), Some((800, 600)));
    }
}
