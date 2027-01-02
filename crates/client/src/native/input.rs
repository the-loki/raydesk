use super::wire::{INPUT_FLAG_BARRIER, INPUT_FLAG_ORDERED, InputFrame};
use crate::{
    input_wire::{Copy, Message, Sequence, WINDOW},
    platform::Input,
};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

const FIRST_COPY_DELAY: Duration = Duration::from_millis(4);
const FAST_RETRY_PERIOD: Duration = Duration::from_millis(35);
const SLOW_RETRY_PERIOD: Duration = Duration::from_millis(90);
const RETRY_LIFETIME: Duration = Duration::from_millis(900);
const MOTION_COPY_GAPS: &[u64] = &[20, 80, 450];
const GAP_TIMEOUT: Duration = Duration::from_millis(1000);

struct PendingOrdered {
    input: Input,
    created: Instant,
    next: Instant,
    sent: bool,
}

struct PendingMotion {
    order: u64,
    input: Input,
    next: Instant,
    gaps: &'static [u64],
}

/// Keeps every ordered event until the host acknowledges it. The host applies
/// events strictly in order, so an order is never abandoned: an event that is
/// too old to be useful turns into a reset that releases all keys and buttons.
#[derive(Default)]
pub(crate) struct NativeInputSender {
    order: u64,
    after_pointer: u64,
    unacked: BTreeMap<u64, PendingOrdered>,
    motion: Option<PendingMotion>,
}

impl NativeInputSender {
    pub fn push(&mut self, input: Input, now: Instant) {
        if input.motion().is_some() {
            self.motion = Some(PendingMotion {
                order: self.after_pointer,
                input,
                next: now,
                gaps: MOTION_COPY_GAPS,
            });
            return;
        }

        let pointer = matches!(
            input,
            Input::Button { .. } | Input::WheelAt { .. } | Input::ButtonBy { .. }
        );
        if pointer || matches!(input, Input::Reset) {
            self.motion = None;
        }
        self.order += 1;
        if pointer {
            self.after_pointer = self.order;
        }
        self.unacked.insert(
            self.order,
            PendingOrdered {
                input,
                created: now,
                next: now,
                sent: false,
            },
        );
    }

    // The host stores at most one window of events beyond the last one it applied.
    fn window_end(&self) -> u64 {
        self.unacked
            .first_key_value()
            .map_or(0, |(&oldest, _)| oldest + WINDOW)
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.unacked
            .range(..self.window_end())
            .map(|(_, event)| event.next)
            .chain(self.motion.as_ref().map(|motion| motion.next))
            .min()
    }

    pub fn poll(&mut self, now: Instant, now_us: u64) -> Vec<InputFrame> {
        let mut out = Vec::new();
        let retry_period = if self.unacked.len() <= 4 {
            FAST_RETRY_PERIOD
        } else {
            SLOW_RETRY_PERIOD
        };
        let window_end = self.window_end();
        for (&order, event) in self.unacked.range_mut(..window_end) {
            if event.next > now {
                continue;
            }
            if now.saturating_duration_since(event.created) >= RETRY_LIFETIME {
                event.input = Input::Reset;
            }
            out.push(InputFrame {
                flags: INPUT_FLAG_ORDERED,
                order,
                sent_ts_us: now_us,
                input: event.input.clone(),
            });
            event.next = now
                + if event.sent {
                    retry_period
                } else {
                    FIRST_COPY_DELAY
                };
            event.sent = true;
        }

        if let Some(motion) = &mut self.motion
            && motion.next <= now
        {
            out.push(InputFrame {
                flags: if motion.order > 0 {
                    INPUT_FLAG_BARRIER
                } else {
                    0
                },
                order: motion.order,
                sent_ts_us: now_us,
                input: motion.input.clone(),
            });
            if let Some((&gap_ms, rest)) = motion.gaps.split_first() {
                motion.gaps = rest;
                motion.next = now + Duration::from_millis(gap_ms);
            } else {
                self.motion = None;
            }
        }
        out
    }

    /// Stop repeating the event. The first acknowledgement also measures the round trip.
    pub fn on_ack(&mut self, order: u64, echo_ts_us: u64, now_us: u64) -> Option<Duration> {
        self.unacked.remove(&order)?;
        now_us.checked_sub(echo_ts_us).map(Duration::from_micros)
    }
}

/// Orders incoming events and says which ones may be acknowledged.
#[derive(Default)]
pub(crate) struct NativeInputReceiver {
    sequence: Sequence,
    gap_since: Option<Instant>,
}

impl NativeInputReceiver {
    /// Returns the acknowledgement for an ordered event that `pop` will yield, or
    /// already did. Without one the viewer sends the event again.
    pub fn on_frame(&mut self, frame: InputFrame) -> Option<(u64, u64)> {
        let copy = Copy {
            order: frame.order,
            input: frame.input,
        };
        if copy.input.motion().is_some() {
            let barrier = (frame.flags & INPUT_FLAG_BARRIER) != 0;
            self.sequence.accept(Message::Motion(Copy {
                order: if barrier { copy.order } else { 0 },
                input: copy.input,
            }));
            return None;
        }
        if (frame.flags & INPUT_FLAG_ORDERED) == 0 || copy.order == 0 {
            return None;
        }
        let ack = (copy.order, frame.sent_ts_us);
        self.sequence.accept(Message::Numbered(copy)).then_some(ack)
    }

    /// The next event to apply. A gap that stays open turns into a reset.
    pub fn pop(&mut self, now: Instant) -> Option<Input> {
        let event = self.sequence.pop();
        if event.is_some() || !self.sequence.has_gap() {
            self.gap_since = None;
            return event;
        }
        let since = *self.gap_since.get_or_insert(now);
        if now.saturating_duration_since(since) < GAP_TIMEOUT {
            return None;
        }
        self.gap_since = None;
        self.sequence.skip_gap();
        Some(Input::Reset)
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.gap_since.map(|since| since + GAP_TIMEOUT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: &str, down: bool) -> Input {
        Input::Key {
            code: code.into(),
            down,
        }
    }

    fn button(x: u16, seq: u32, down: bool) -> Input {
        Input::Button {
            x,
            y: x,
            seq,
            button: 0,
            down,
        }
    }

    fn motion(x: u16, seq: u32) -> Input {
        Input::Move { x, y: x, seq }
    }

    /// Both ends of the input channel with a link that can be cut.
    struct Link {
        start: Instant,
        sender: NativeInputSender,
        receiver: NativeInputReceiver,
        applied: Vec<Input>,
    }

    impl Link {
        fn new() -> Self {
            Self {
                start: Instant::now(),
                sender: NativeInputSender::default(),
                receiver: NativeInputReceiver::default(),
                applied: Vec::new(),
            }
        }

        fn at(&self, ms: u64) -> Instant {
            self.start + Duration::from_millis(ms)
        }

        fn push(&mut self, ms: u64, input: Input) {
            self.sender.push(input, self.at(ms));
        }

        fn poll(&mut self, ms: u64) -> Vec<InputFrame> {
            self.sender.poll(self.at(ms), ms * 1000)
        }

        fn receive(&mut self, ms: u64, frame: InputFrame) -> Option<(u64, u64)> {
            let ack = self.receiver.on_frame(frame);
            self.apply(ms);
            ack
        }

        fn apply(&mut self, ms: u64) {
            while let Some(event) = self.receiver.pop(self.at(ms)) {
                self.applied.push(event);
            }
        }

        /// Exchange everything that falls due in the period, or lose it all while the link is down.
        fn run(&mut self, period: std::ops::Range<u64>, up: bool) {
            for ms in period {
                for frame in self.poll(ms) {
                    if up && let Some((order, echo)) = self.receive(ms, frame) {
                        self.sender.on_ack(order, echo, ms * 1000 + 500);
                    }
                }
                self.apply(ms);
            }
        }

        fn log(&self) -> Vec<String> {
            self.applied
                .iter()
                .map(|ev| match ev {
                    Input::Key { code, down } => format!("{code} {down}"),
                    Input::Button { down, .. } => format!("button {down}"),
                    Input::Move { x, .. } => format!("move {x}"),
                    Input::MoveBy { x, .. } => format!("by {x}"),
                    Input::ButtonBy { x, down, .. } => format!("button {down} by {x}"),
                    Input::Reset => "reset".into(),
                    other => format!("{other:?}"),
                })
                .collect()
        }
    }

    #[test]
    fn a_release_lost_in_an_outage_becomes_a_reset_once_the_link_returns() {
        let mut link = Link::new();
        link.push(0, key("KeyA", true));
        link.run(0..10, true);
        link.push(10, key("KeyA", false));
        link.run(10..3_000, false);
        link.run(3_000..3_200, true);
        assert_eq!(link.log(), ["KeyA true", "reset"]);
        assert_eq!(link.sender.next_deadline(), None);
    }

    #[test]
    fn events_newer_than_an_expired_one_apply_after_the_reset() {
        let mut link = Link::new();
        link.push(0, button(10, 1, true));
        link.run(0..10, true);
        link.push(10, button(20, 2, false));
        link.run(10..800, false);
        link.push(800, key("KeyB", true));
        link.run(800..1_000, false);
        link.run(1_000..1_200, true);
        assert_eq!(link.log(), ["button true", "reset", "KeyB true"]);
    }

    #[test]
    fn a_click_of_a_captured_mouse_brings_along_the_movement_before_it() {
        let by = |x, seq| Input::MoveBy { x, y: 0, seq };
        let click = |x, seq, down| Input::ButtonBy {
            x,
            y: 0,
            seq,
            button: 0,
            down,
        };
        let mut link = Link::new();
        link.push(0, by(10, 1));
        link.run(0..5, true);
        link.push(5, by(25, 2));
        link.run(5..7, false);
        link.push(7, click(25, 3, true));
        link.push(7, by(40, 4));
        // What follows the click may arrive first, and waits for it.
        let mut frames = link.poll(7);
        let motion = frames.pop().unwrap();
        link.receive(8, motion);
        assert_eq!(link.log(), ["by 10"]);
        link.receive(8, frames.pop().unwrap());
        link.run(8..600, true);
        let mut log = link.log();
        // Further copies of a movement change nothing where it is applied.
        log.dedup();
        assert_eq!(log, ["by 10", "button true by 25", "by 40"]);
    }

    #[test]
    fn a_skipped_gap_releases_whatever_the_missing_events_would_have_released() {
        let mut link = Link::new();
        link.push(0, key("KeyA", true));
        link.run(0..10, true);
        link.push(10, key("KeyA", false));
        let _lost = link.poll(10);
        link.push(20, key("KeyB", true));
        let next = link.poll(20).pop().unwrap();
        assert_eq!(next.order, 3);
        assert_eq!(link.receive(20, next), Some((3, 20_000)));
        link.sender = NativeInputSender::default();
        link.run(20..1_019, true);
        assert_eq!(link.log(), ["KeyA true"]);
        link.run(1_019..1_021, true);
        assert_eq!(link.log(), ["KeyA true", "reset", "KeyB true"]);
        assert_eq!(link.receiver.next_deadline(), None);
    }

    #[test]
    fn a_burst_larger_than_the_window_is_applied_completely_and_in_order() {
        let mut link = Link::new();
        for i in 0..150u32 {
            link.push(0, key(&format!("K{i}"), true));
        }
        let first = link.poll(0);
        assert_eq!(first.len(), 64);
        // The last one the receiver may store arrives first, the rest is lost.
        assert!(link.receive(1, first[63].clone()).is_some());
        link.run(1..300, true);
        let expected: Vec<_> = (0..150).map(|i| format!("K{i} true")).collect();
        assert_eq!(link.log(), expected);
    }

    #[test]
    fn retries_follow_the_copy_schedule_and_stop_when_acknowledged() {
        let mut link = Link::new();
        link.push(0, key("KeyA", true));
        let sent: Vec<u64> = (0..120).filter(|&ms| !link.poll(ms).is_empty()).collect();
        assert_eq!(sent, [0, 4, 39, 74, 109]);
        let rtt = link.sender.on_ack(1, 109_000, 109_850);
        assert_eq!(rtt, Some(Duration::from_micros(850)));
        assert_eq!(link.sender.on_ack(1, 109_000, 110_000), None);
        assert_eq!(link.sender.next_deadline(), None);

        link.push(200, motion(5, 1));
        let sent: Vec<u64> = (200..1_000)
            .filter(|&ms| !link.poll(ms).is_empty())
            .collect();
        assert_eq!(sent, [200, 220, 300, 750]);
    }
}
