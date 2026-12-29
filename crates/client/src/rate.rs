use crate::codec::Captured;
use anyhow::{Result, ensure};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use webrtc::rtcp::reception_report::ReceptionReport;

pub(crate) const BURST_PACKETS: usize = 2 * crate::repair::BLOCK;
const BURST_GAP: Duration = Duration::from_millis(1);
const REPAIR_WINDOW: Duration = Duration::from_secs(5);
const REFRESH_INTERVAL: Duration = Duration::from_millis(250);
const REPAIR_BUFFER_LIMIT: usize = 16 * 1024;

// A sparse comparison decides whether to spend extra frames on fine detail.
// Never suppress an update based on this estimate.
pub(crate) fn large_change(frame: &Captured, previous: &Captured) -> bool {
    const STEP: usize = 4 * 997;
    let samples = frame.bgra.chunks(STEP).zip(previous.bgra.chunks(STEP));
    let count = samples.len();
    samples.filter(|(a, b)| a[..3] != b[..3]).count() * 64 > count
}

pub(crate) struct FrameTicket {
    pub changed: bool,
    repaint: bool,
    full_size: Option<(u32, u32)>,
    pending_previous: Option<Captured>,
}

pub(crate) enum CapturePlan {
    WaitInitialPicture,
    Idle,
    Refresh {
        keyframe: bool,
        ticket: FrameTicket,
    },
    Encode {
        picture: Captured,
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
    previous: Option<Captured>,
    refine: u32,
}

impl CaptureScheduler {
    pub fn new(start: Instant, fps: u32, mbps: u32, initial_bitrate: u32) -> Result<Self> {
        ensure!(
            (1..=120).contains(&fps) && (1..=100).contains(&mbps),
            "无效的视频参数"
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
        })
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
        captured: Option<Captured>,
        desired_bitrate: u32,
        forced_keyframe: bool,
    ) -> CapturePlan {
        let frame = captured.filter(|f| Some(f) != self.previous.as_ref());
        if frame.is_none() && self.previous.is_none() {
            return CapturePlan::WaitInitialPicture;
        }
        let repaint = frame
            .as_ref()
            .zip(self.previous.as_ref())
            .is_some_and(|(new, old)| large_change(new, old));
        let idle = now.saturating_duration_since(self.last_change);
        let restore = self.scale.restore(idle, desired_bitrate);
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
            if self.scale.reduced() && src.width.min(src.height) >= 540 {
                Captured::half(src)
            } else {
                Captured {
                    width: src.width,
                    height: src.height,
                    bgra: src.bgra.clone(),
                }
            }
        });
        let ticket = FrameTicket {
            changed: frame.is_some(),
            repaint,
            full_size: frame.as_ref().map(|f| (f.width, f.height)),
            pending_previous: frame,
        };
        if let Some(picture) = picture {
            return CapturePlan::Encode {
                picture,
                bitrate: self.bitrate,
                bitrate_changed,
                keyframe: forced_keyframe || bitrate_changed,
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
        let probing = now < self.probe_until
            && self.bitrate == self.initial_rate
            && self.initial_rate < self.limit;
        if let Some((w, h)) = ticket.full_size
            && !keyframe
            && !probing
            && w.min(h) >= 540
        {
            let pixels = if ticket.repaint { w * h } else { 0 };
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
        let budget = (self.bitrate / (8 * self.fps)) as usize;
        self.refine = if keyframe && encoded_bytes < budget / 2 {
            1
        } else if (keyframe || ticket.repaint) && self.bitrate < 2_000_000 {
            self.fps * 4
        } else if keyframe || ticket.repaint {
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

#[derive(Default)]
pub(crate) struct SendPacer {
    repair_until: Option<Instant>,
    allow_refresh: Option<Instant>,
}

pub(crate) struct BurstClock {
    paced: bool,
    next_burst: Instant,
}

impl SendPacer {
    pub fn allow_browser_refresh(&mut self, now: Instant) -> bool {
        if self.allow_refresh.is_none_or(|allow| now >= allow) {
            self.allow_refresh = Some(now + REFRESH_INTERVAL);
            true
        } else {
            false
        }
    }

    pub fn on_nack(&mut self, now: Instant) {
        self.repair_until = Some(now + REPAIR_WINDOW);
    }

    pub fn repair_active(&self, now: Instant) -> bool {
        self.repair_until.is_some_and(|until| now < until)
    }

    pub fn can_send_repair(&self, now: Instant, buffered_bytes: usize) -> bool {
        buffered_bytes < REPAIR_BUFFER_LIMIT && self.repair_active(now)
    }

    pub fn needs_relay_check(packet_count: usize, has_repair_channel: bool) -> bool {
        packet_count > BURST_PACKETS && !has_repair_channel
    }

    pub fn plan_bursts(
        now: Instant,
        packet_count: usize,
        has_repair_channel: bool,
        uses_relay: Option<bool>,
    ) -> BurstClock {
        let paced =
            packet_count > BURST_PACKETS && (has_repair_channel || uses_relay.unwrap_or(true));
        BurstClock {
            paced,
            next_burst: now,
        }
    }
}

impl BurstClock {
    pub fn wait_until(&self, now: Instant) -> Option<Instant> {
        (self.paced && now < self.next_burst).then_some(self.next_burst)
    }

    pub fn mark_batch_started(&mut self, now: Instant) {
        self.next_burst = now + BURST_GAP;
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

struct Sample {
    at: Instant,
    sequence: u32,
    lost: u32,
}

#[derive(Default)]
pub(crate) struct PictureScale {
    streak: u8,
    reduced_at: Option<u32>,
}

impl PictureScale {
    pub fn reduced(&self) -> bool {
        self.reduced_at.is_some()
    }

    pub fn observe(&mut self, bytes: usize, rate: u32, fps: u32, repaint_pixels: u32) {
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

    pub fn restore(&mut self, idle: Duration, rate: u32) -> bool {
        let quiet = idle >= Duration::from_millis(320) || self.streak >= 30;
        let restore = self.reduced_at.is_some_and(|r| quiet || rate >= r * 2);
        if quiet || restore {
            *self = Self::default();
        }
        restore
    }
}

pub struct Rate {
    limit: u32,
    current: u32,
    baseline: u32,
    recent_min: u32,
    window: Instant,
    elevated: bool,
    previous: Option<Sample>,
    changed: Instant,
    pressure: Option<Instant>,
}

impl Rate {
    pub fn new(limit: u32) -> Self {
        let now = Instant::now();
        Self {
            limit,
            current: limit.min(4_000_000),
            baseline: u32::MAX,
            recent_min: u32::MAX,
            window: now,
            elevated: false,
            previous: None,
            changed: now,
            pressure: None,
        }
    }

    pub fn initial(&self) -> u32 {
        self.current
    }

    pub fn feedback(&mut self, report: &ReceptionReport) -> u32 {
        let now = Instant::now();
        let Some(loss) = self.loss(now, report) else {
            return self.current;
        };
        let rtt = round_trip(report);
        let previous = self.current;
        let target = self.update(now, loss, rtt);
        if previous != target {
            eprintln!(
                "视频目标 {} kbit/s，丢包 {:.1}%，往返 {}",
                target / 1000,
                loss as f32 * 100. / 256.,
                rtt.map(|ms| format!("{ms} ms"))
                    .unwrap_or_else(|| "未知".into())
            );
        }
        target
    }

    // A browser may attach a new report to every NACK. One missing packet
    // out of two then looks like 50% loss. Use cumulative counts over time.
    fn loss(&mut self, now: Instant, report: &ReceptionReport) -> Option<u8> {
        let sequence = report.last_sequence_number;
        let lost = report.total_lost;
        let mut loss = 0;
        if let Some(last) = &self.previous {
            let packets = sequence.wrapping_sub(last.sequence);
            if packets == 0
                || packets > i32::MAX as u32
                || now.duration_since(last.at) < Duration::from_millis(175)
            {
                return None;
            }
            // RTCP encodes a signed 24-bit counter. Late arrivals can reduce it.
            let missing = ((lost.wrapping_sub(last.lost) << 8) as i32 >> 8).max(0);
            loss = (missing as u32 * 256 / packets.max(64)).min(255) as u8;
        }
        self.previous = Some(Sample {
            at: now,
            sequence,
            lost,
        });
        Some(loss)
    }

    fn update(&mut self, now: Instant, loss: u8, rtt: Option<u32>) -> u32 {
        let queue = rtt.map_or(0, |ms| {
            // Age out the old route after a latency change.
            if now.duration_since(self.window) >= Duration::from_secs(4) {
                self.baseline = self.recent_min;
                self.recent_min = ms;
                self.window = now;
            }
            self.recent_min = self.recent_min.min(ms);
            self.baseline = self.baseline.min(ms);
            ms - self.baseline
        });
        let sustained = self.elevated && queue > 22;
        self.elevated = queue > 22;
        let prior = self.current;
        let since = now.duration_since(self.changed);
        if loss >= 8 || sustained || queue > 48 {
            // Ignore feedback still in flight from before a recent cut.
            let cut = self.pressure.is_none() || since >= Duration::from_millis(900);
            self.pressure = Some(now);
            if cut {
                let delivered = u64::from(self.current) * u64::from(256 - u16::from(loss)) / 256;
                let percent = if queue > 100 { 60 } else { 80 };
                self.current = ((delivered * percent / 100) as u32).clamp(500_000, self.limit);
            }
        } else if loss <= 3
            && queue <= 20
            && let Some(ms) = rtt
        {
            let clear = self.pressure.map(|t| now.duration_since(t));
            if clear.is_none() && ms <= 5 {
                self.current = self.limit;
            } else if clear.is_none_or(|d| d >= Duration::from_secs(8)) {
                let probe = clear.is_some_and(|d| d < Duration::from_secs(24));
                let interval = if probe { 3800 } else { 950 };
                if since >= Duration::from_millis(interval) {
                    let gain = if probe { 20 } else { 4 };
                    self.current =
                        (self.current + (self.current / gain).max(150_000)).min(self.limit);
                }
            }
        }
        if self.current != prior {
            self.changed = now;
        }
        self.current
    }
}

// RTCP reports carry the middle 32 bits of an NTP timestamp in 1/65536 s.
fn round_trip(report: &ReceptionReport) -> Option<u32> {
    if report.last_sender_report == 0 {
        return None;
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    let ntp = (((now.as_secs() + 2_208_988_800) << 16)
        + (u64::from(now.subsec_nanos()) << 16) / 1_000_000_000) as u32;
    let elapsed = ntp
        .wrapping_sub(report.last_sender_report)
        .wrapping_sub(report.delay);
    (elapsed < 65536 * 10).then(|| elapsed * 1000 / 65536)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn congestion_shrinks_the_rate_and_recovery_is_gradual_and_bounded() {
        let mut rate = Rate::new(30_000_000);
        let mut now = Instant::now();
        assert_eq!(rate.current, 4_000_000);
        assert_eq!(rate.update(now, 0, None), 4_000_000);
        assert_eq!(rate.update(now, 0, Some(2)), 30_000_000);
        now += Duration::from_secs(1);
        let reduced = rate.update(now, 160, Some(180));
        assert!(reduced < 10_000_000 && reduced > 5_000_000);
        assert_eq!(rate.update(now, 160, Some(195)), reduced);
        now += Duration::from_secs(1);
        assert_eq!(rate.update(now, 0, Some(20)), reduced);
        now += Duration::from_secs(9);
        assert!(rate.update(now, 0, Some(20)) > reduced);
        for _ in 0..60 {
            now += Duration::from_secs(2);
            rate.update(now, 1, Some(23));
        }
        assert_eq!(rate.update(now, 0, Some(23)), 30_000_000);
        for _ in 0..10 {
            now += Duration::from_secs(3);
            assert!(rate.update(now, 255, None) >= 500_000);
        }
    }

    #[test]
    fn a_single_delayed_report_never_restarts_the_encoder() {
        let mut rate = Rate::new(15_000_000);
        let mut now = Instant::now();
        let stable = rate.update(now, 0, Some(20));
        now += Duration::from_millis(250);
        assert_eq!(rate.update(now, 0, Some(58)), stable);
        now += Duration::from_millis(250);
        assert_eq!(rate.update(now, 0, Some(22)), stable);
        now += Duration::from_millis(200);
        assert_eq!(rate.update(now, 0, Some(55)), stable);
        now += Duration::from_millis(200);
        assert!(rate.update(now, 0, Some(60)) < stable);
    }

    #[test]
    fn severe_queueing_reduces_immediately_and_does_not_oscillate() {
        let mut rate = Rate::new(30_000_000);
        let mut now = Instant::now();
        let top = rate.update(now, 0, Some(2));
        now += Duration::from_millis(250);
        let cut = rate.update(now, 0, Some(138));
        assert!(cut <= top * 2 / 3);
        for _ in 0..25 {
            now += Duration::from_millis(250);
            assert_eq!(rate.update(now, 0, Some(3)), cut);
        }
        now += Duration::from_secs(2);
        let probe = rate.update(now, 0, Some(3));
        assert!(probe > cut && probe <= cut + cut / 10);
    }

    #[test]
    fn one_lost_packet_in_a_short_report_does_not_collapse_picture_quality() {
        let mut rate = Rate::new(30_000_000);
        let mut report = ReceptionReport {
            last_sequence_number: 1000,
            ..Default::default()
        };
        let initial = rate.feedback(&report);
        report.last_sequence_number += 3;
        report.fraction_lost = 85;
        report.total_lost = 1;
        assert_eq!(rate.feedback(&report), initial);
        report.last_sequence_number += 300;
        report.fraction_lost = 0;
        assert_eq!(rate.feedback(&report), initial);
    }

    #[test]
    fn feedback_uses_cumulative_loss_and_discounts_recovered_packets() {
        let mut rate = Rate::new(15_000_000);
        let mut now = Instant::now();
        let mut report = ReceptionReport {
            last_sequence_number: u32::MAX - 9,
            ..Default::default()
        };
        assert_eq!(rate.loss(now, &report), Some(0));
        report.last_sequence_number += 5;
        report.total_lost = 1;
        report.fraction_lost = 51;
        assert_eq!(rate.loss(now, &report), None);
        report.last_sequence_number = 90;
        report.total_lost = 10;
        now += Duration::from_millis(250);
        assert_eq!(rate.loss(now, &report), Some(25));
        report.last_sequence_number = 220;
        report.total_lost = 0xff_ffff;
        now += Duration::from_millis(250);
        assert_eq!(rate.loss(now, &report), Some(0));
        report.last_sequence_number = 420;
        report.total_lost = 1;
        now += Duration::from_millis(250);
        assert_eq!(rate.loss(now, &report), Some(2));
    }

    fn solid_frame(width: u32, height: u32, fill: u8) -> Captured {
        Captured {
            width,
            height,
            bgra: vec![fill; width as usize * height as usize * 4].into(),
        }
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
        assert_eq!((picture.width, picture.height), (800, 600));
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
            assert_eq!((picture.width, picture.height), (800, 600));
            let _ = sched.complete_encode(now, ticket, false, 30_000);
        }

        // Congestion cuts target bitrate to 2 Mbps at 200ms (still inside 2s): probe grace ends
        // immediately, and 5 heavy frames reduce 800x600 -> 400x300.
        for step in 0..6u64 {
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
            let _ = sched.complete_encode(now, ticket, keyframe, 20_000);
            if step == 5 {
                let next_now = at(320);
                let _ = sched.begin_capture(next_now);
                let CapturePlan::Encode {
                    picture: halved,
                    ticket: ht,
                    ..
                } = sched.plan(next_now, Some(solid_frame(800, 600, 150)), 2_000_000, false)
                else {
                    panic!("expected half-resolution picture");
                };
                assert_eq!((halved.width, halved.height), (400, 300));
                let _ = sched.complete_encode(next_now, ht, false, 4_000);
                assert_eq!((picture.width, picture.height), (800, 600));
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
        assert_eq!((restored.width, restored.height), (800, 600));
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
            assert_eq!((picture.width, picture.height), (800, 480));
            let _ = small.complete_encode(now, ticket, keyframe, 30_000);
        }
    }

    #[test]
    fn stationary_refine_input_borrow_and_burst_pacer_transition_deterministically() {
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

        // SendPacer: 250ms browser refresh cooldown, 5s NACK repair window, and 32-packet burst pacing.
        let mut pacer = SendPacer::default();
        assert!(pacer.allow_browser_refresh(at(0)));
        assert!(!pacer.allow_browser_refresh(at(249)));
        assert!(pacer.allow_browser_refresh(at(250)));

        assert!(!pacer.can_send_repair(at(0), 0));
        pacer.on_nack(at(100));
        assert!(pacer.can_send_repair(at(5_099), 16 * 1024 - 1));
        assert!(!pacer.can_send_repair(at(5_099), 16 * 1024));
        assert!(!pacer.can_send_repair(at(5_100), 0));

        assert!(!SendPacer::needs_relay_check(32, false));
        assert!(!SendPacer::needs_relay_check(64, true));
        assert!(SendPacer::needs_relay_check(33, false));

        // Direct browser session with >32 packets is unpaced; native/relay session paces at 1ms per 32-packet batch.
        let unpaced = SendPacer::plan_bursts(at(0), 80, false, Some(false));
        assert_eq!(unpaced.wait_until(at(0)), None);

        let mut paced = SendPacer::plan_bursts(at(0), 80, true, Some(false));
        assert_eq!(paced.wait_until(at(0)), None);
        paced.mark_batch_started(at(0));
        assert_eq!(
            paced.wait_until(start + Duration::from_micros(300)),
            Some(at(1))
        );
        paced.mark_batch_started(at(1));
        // If batch I/O already took >= 1ms, no additional wait is scheduled.
        assert_eq!(paced.wait_until(at(3)), None);
    }
}
