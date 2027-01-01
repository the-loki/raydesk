use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use webrtc::rtcp::reception_report::ReceptionReport;

struct Sample {
    at: Instant,
    sequence: u32,
    lost: u32,
}

pub(crate) struct Rate {
    limit: u32,
    current: u32,
    baseline: u32,
    recent_min: u32,
    window: Instant,
    elevated: bool,
    unused_rtt: Option<u32>,
    previous: Option<Sample>,
    changed: Instant,
    pressure: Option<Instant>,
}

impl Rate {
    pub fn new(now: Instant, limit: u32) -> Self {
        Self {
            limit,
            current: Self::initial(limit),
            baseline: u32::MAX,
            recent_min: u32::MAX,
            window: now,
            elevated: false,
            unused_rtt: None,
            previous: None,
            changed: now,
            pressure: None,
        }
    }

    /// Changes the highest bitrate and returns the one to use now.
    pub fn set_limit(&mut self, limit: u32) -> u32 {
        self.limit = limit;
        self.current = self.current.min(limit);
        self.current
    }

    /// The bitrate to start with before there is any feedback.
    pub fn initial(limit: u32) -> u32 {
        limit.min(4_000_000)
    }

    pub fn feedback(&mut self, now: Instant, report: &ReceptionReport) -> u32 {
        self.feedback_stats(
            now,
            report.last_sequence_number,
            report.total_lost,
            round_trip(report),
        )
    }

    pub fn feedback_stats(
        &mut self,
        now: Instant,
        sequence: u32,
        total_lost: u32,
        rtt: Option<u32>,
    ) -> u32 {
        // A report may come too soon to judge losses. Its round trip still counts.
        let rtt = self.unused_rtt.into_iter().chain(rtt).min();
        self.unused_rtt = rtt;
        let Some(loss) = self.loss(now, sequence, total_lost) else {
            return self.current;
        };
        self.unused_rtt = None;
        let previous = self.current;
        let target = self.update(now, loss, rtt);
        if previous != target {
            eprintln!(
                "{}",
                t!("status.video.rate", rate = target / 1000, loss = loss as f32 * 100. / 256. : {:.1}, rtt = rtt.map(|ms| format!("{ms} ms"))
                        .unwrap_or_else(|| t!("status.video.unknown").into()))
            );
        }
        target
    }

    // A peer may send frequent reports during loss. One missing packet out of
    // two then looks like 50% loss. Use cumulative counts over time.
    fn loss(&mut self, now: Instant, sequence: u32, lost: u32) -> Option<u8> {
        let mut loss = 0;
        if let Some(last) = &self.previous {
            let packets = sequence.wrapping_sub(last.sequence);
            if packets == 0
                || packets > i32::MAX as u32
                || now.duration_since(last.at) < Duration::from_millis(175)
            {
                return None;
            }
            // Signed 24-bit counter delta. Late/FEC-recovered arrivals can reduce it.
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
        if rtt.is_some() {
            self.elevated = queue > 22;
        }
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
    fn congestion_shrinks_the_rate_and_recovery_is_gradual_and_bounded() {
        let mut rate = Rate::new(Instant::now(), 30_000_000);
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
        let mut rate = Rate::new(Instant::now(), 15_000_000);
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
        let mut rate = Rate::new(Instant::now(), 30_000_000);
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
        let mut rate = Rate::new(Instant::now(), 30_000_000);
        let mut report = ReceptionReport {
            last_sequence_number: 1000,
            ..Default::default()
        };
        let initial = rate.feedback(Instant::now(), &report);
        report.last_sequence_number += 3;
        report.fraction_lost = 85;
        report.total_lost = 1;
        assert_eq!(rate.feedback(Instant::now(), &report), initial);
        report.last_sequence_number += 300;
        report.fraction_lost = 0;
        assert_eq!(rate.feedback(Instant::now(), &report), initial);
    }

    #[test]
    fn feedback_uses_cumulative_loss_and_discounts_recovered_packets() {
        let mut rate = Rate::new(Instant::now(), 15_000_000);
        let mut now = Instant::now();
        assert_eq!(rate.loss(now, u32::MAX - 9, 0), Some(0));
        assert_eq!(rate.loss(now, u32::MAX - 4, 1), None);
        now += Duration::from_millis(250);
        assert_eq!(rate.loss(now, 90, 10), Some(25));
        now += Duration::from_millis(250);
        assert_eq!(rate.loss(now, 220, 0xff_ffff), Some(0));
        now += Duration::from_millis(250);
        assert_eq!(rate.loss(now, 420, 1), Some(2));

        let mut native = Rate::new(Instant::now(), 30_000_000);
        assert_eq!(native.feedback_stats(now, 100, 0, Some(2)), 30_000_000);
    }
}
