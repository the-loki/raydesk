use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use webrtc::rtcp::reception_report::ReceptionReport;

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
}
