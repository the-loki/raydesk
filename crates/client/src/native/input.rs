use super::wire::{INPUT_FLAG_BARRIER, INPUT_FLAG_ORDERED, InputFrame};
use crate::platform::Input;
use anyhow::Result;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

const MAX_INFLIGHT: usize = 64;
const FIRST_COPY_DELAY: Duration = Duration::from_millis(4);
const FAST_RETRY_PERIOD: Duration = Duration::from_millis(35);
const SLOW_RETRY_PERIOD: Duration = Duration::from_millis(90);
const RETRY_LIFETIME: Duration = Duration::from_millis(900);
const MOTION_FIRST_DELAY: Duration = Duration::from_millis(20);
const MOTION_RETRY_GAPS: &[u64] = &[80, 450];
const RECEIVER_GAP_TIMEOUT: Duration = Duration::from_millis(1000);

struct PendingOrdered {
    frame: InputFrame,
    created: Instant,
    next: Instant,
}

struct PendingMotion {
    frame: InputFrame,
    next: Instant,
    gaps: &'static [u64],
}

#[derive(Default)]
pub(crate) struct NativeInputSender {
    order: u64,
    after_pointer: u64,
    inflight: BTreeMap<u64, PendingOrdered>,
    motion: Option<PendingMotion>,
}

impl NativeInputSender {
    pub fn send(&mut self, input: Input, now: Instant, now_us: u64) -> InputFrame {
        if matches!(input, Input::Move { .. }) {
            let flags = if self.after_pointer > 0 {
                INPUT_FLAG_BARRIER
            } else {
                0
            };
            let frame = InputFrame {
                flags,
                order: self.after_pointer,
                sent_ts_us: now_us,
                input,
            };
            self.motion = Some(PendingMotion {
                frame: frame.clone(),
                next: now + MOTION_FIRST_DELAY,
                gaps: MOTION_RETRY_GAPS,
            });
            return frame;
        }

        if matches!(
            input,
            Input::Button { .. } | Input::WheelAt { .. } | Input::Reset
        ) {
            self.motion = None;
        }
        self.order += 1;
        if matches!(input, Input::Button { .. } | Input::WheelAt { .. }) {
            self.after_pointer = self.order;
        }
        let frame = InputFrame {
            flags: INPUT_FLAG_ORDERED,
            order: self.order,
            sent_ts_us: now_us,
            input,
        };
        if self.inflight.len() < MAX_INFLIGHT {
            self.inflight.insert(
                self.order,
                PendingOrdered {
                    frame: frame.clone(),
                    created: now,
                    next: now + FIRST_COPY_DELAY,
                },
            );
        }
        frame
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        let ord = self.inflight.values().map(|e| e.next).min();
        let mot = self.motion.as_ref().map(|m| m.next);
        match (ord, mot) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    pub fn poll(&mut self, now: Instant, now_us: u64) -> Vec<InputFrame> {
        let mut out = Vec::new();
        let retry_period = if self.inflight.len() <= 4 {
            FAST_RETRY_PERIOD
        } else {
            SLOW_RETRY_PERIOD
        };
        let keys: Vec<u64> = self
            .inflight
            .iter()
            .filter_map(|(&id, entry)| (entry.next <= now).then_some(id))
            .collect();
        for id in keys {
            let Some(entry) = self.inflight.get_mut(&id) else {
                continue;
            };
            if now.saturating_duration_since(entry.created) >= RETRY_LIFETIME {
                self.inflight.remove(&id);
                continue;
            }
            entry.frame.sent_ts_us = now_us;
            out.push(entry.frame.clone());
            entry.next = now + retry_period;
        }

        if let Some(motion) = &mut self.motion
            && motion.next <= now
        {
            motion.frame.sent_ts_us = now_us;
            out.push(motion.frame.clone());
            if let Some((&gap_ms, rest)) = motion.gaps.split_first() {
                motion.gaps = rest;
                motion.next = now + Duration::from_millis(gap_ms);
            } else {
                self.motion = None;
            }
        }
        out
    }

    pub fn on_ack(&mut self, ack_order: u64, echo_ts_us: u64, now_us: u64) -> Option<f32> {
        let removed = self.inflight.remove(&ack_order).is_some();
        if !removed || echo_ts_us == 0 || now_us < echo_ts_us {
            return None;
        }
        let rtt_us = now_us - echo_ts_us;
        (rtt_us < 10_000_000).then_some(rtt_us as f32 / 1000.0)
    }
}

#[derive(Default)]
pub(crate) struct NativeInputReceiver {
    applied: u64,
    pending: BTreeMap<u64, Input>,
    motion: BTreeMap<u64, Input>,
    gap_since: Option<Instant>,
}

impl NativeInputReceiver {
    pub fn next_deadline(&self) -> Option<Instant> {
        self.gap_since.map(|t| t + RECEIVER_GAP_TIMEOUT)
    }

    pub fn on_frame(
        &mut self,
        frame: InputFrame,
        now: Instant,
        mut emit: impl FnMut(Input) -> Result<()>,
    ) -> Result<Option<(u64, u64)>> {
        if matches!(frame.input, Input::Move { .. }) {
            let barrier = if (frame.flags & INPUT_FLAG_BARRIER) != 0 {
                frame.order
            } else {
                0
            };
            if barrier <= self.applied {
                emit(frame.input)?;
                return Ok(None);
            }
            if barrier - self.applied <= MAX_INFLIGHT as u64 {
                if let (Input::Move { seq, .. }, Some(Input::Move { seq: old, .. })) =
                    (&frame.input, self.motion.get(&barrier))
                    && seq.wrapping_sub(*old) as i32 <= 0
                {
                    return Ok(None);
                }
                self.motion.insert(barrier, frame.input);
            }
            return Ok(None);
        }

        if (frame.flags & INPUT_FLAG_ORDERED) == 0 || frame.order == 0 {
            return Ok(None);
        }
        let ack = Some((frame.order, frame.sent_ts_us));
        if frame.order <= self.applied || frame.order - self.applied > MAX_INFLIGHT as u64 {
            return Ok(ack);
        }
        if frame.order != self.applied + 1 {
            self.pending.entry(frame.order).or_insert(frame.input);
            self.gap_since.get_or_insert(now);
            return Ok(ack);
        }

        self.apply_from(frame.input, now, &mut emit)?;
        Ok(ack)
    }

    pub fn on_timeout(
        &mut self,
        now: Instant,
        mut emit: impl FnMut(Input) -> Result<()>,
    ) -> Result<()> {
        let Some(since) = self.gap_since else {
            return Ok(());
        };
        if now.saturating_duration_since(since) < RECEIVER_GAP_TIMEOUT {
            return Ok(());
        }
        let Some((&next_order, _)) = self.pending.first_key_value() else {
            self.gap_since = None;
            return Ok(());
        };
        // Drop obsolete motions behind skipped dead orders, then advance to the earliest live event.
        self.motion.retain(|&barrier, _| barrier >= next_order);
        self.applied = next_order - 1;
        let first = self.pending.remove(&next_order).unwrap();
        self.apply_from(first, now, &mut emit)
    }

    fn apply_from(
        &mut self,
        first: Input,
        now: Instant,
        emit: &mut impl FnMut(Input) -> Result<()>,
    ) -> Result<()> {
        let mut next = Some(first);
        while let Some(ev) = next {
            emit(ev)?;
            self.applied += 1;
            if let Some(motion) = self.motion.remove(&self.applied) {
                emit(motion)?;
            }
            next = self.pending.remove(&(self.applied + 1));
        }
        self.gap_since = if self.pending.is_empty() {
            None
        } else {
            Some(now)
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn causal_drag_barrier_out_of_order_motion_and_input_ack_rtt_work_end_to_end() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut sender = NativeInputSender::default();
        let mut receiver = NativeInputReceiver::default();

        let down = sender.send(
            Input::Button {
                x: 100,
                y: 100,
                seq: 1,
                button: 0,
                down: true,
            },
            at(0),
            1_000,
        );
        let mv_new = sender.send(
            Input::Move {
                x: 350,
                y: 250,
                seq: 3,
            },
            at(1),
            2_000,
        );
        let mv_old = sender.send(
            Input::Move {
                x: 200,
                y: 150,
                seq: 2,
            },
            at(1),
            2_100,
        );
        let up = sender.send(
            Input::Button {
                x: 400,
                y: 300,
                seq: 4,
                button: 0,
                down: false,
            },
            at(2),
            3_000,
        );
        let mv_after = sender.send(
            Input::Move {
                x: 600,
                y: 500,
                seq: 5,
            },
            at(3),
            4_000,
        );

        let mut applied = Vec::new();
        // Motions and button-up arrive BEFORE button-down: all wait in causal order.
        assert!(
            receiver
                .on_frame(mv_new, at(4), |ev| {
                    applied.push(ev);
                    Ok(())
                })
                .unwrap()
                .is_none()
        );
        assert!(
            receiver
                .on_frame(mv_old, at(4), |ev| {
                    applied.push(ev);
                    Ok(())
                })
                .unwrap()
                .is_none()
        );
        assert!(
            receiver
                .on_frame(mv_after, at(4), |ev| {
                    applied.push(ev);
                    Ok(())
                })
                .unwrap()
                .is_none()
        );
        let up_ack = receiver
            .on_frame(up.clone(), at(4), |ev| {
                applied.push(ev);
                Ok(())
            })
            .unwrap();
        assert_eq!(up_ack, Some((2, 3_000)));
        assert!(applied.is_empty());

        // Button-down arrives -> flushes press, coalesced drag move (seq=3), release, post-up move!
        let down_ack = receiver
            .on_frame(down.clone(), at(5), |ev| {
                applied.push(ev);
                Ok(())
            })
            .unwrap();
        assert_eq!(down_ack, Some((1, 1_000)));
        assert_eq!(applied.len(), 4);
        assert!(matches!(applied[0], Input::Button { down: true, .. }));
        assert!(matches!(
            applied[1],
            Input::Move {
                x: 350,
                y: 250,
                seq: 3
            }
        ));
        assert!(matches!(applied[2], Input::Button { down: false, .. }));
        assert!(matches!(
            applied[3],
            Input::Move {
                x: 600,
                y: 500,
                seq: 5
            }
        ));

        // Duplicate button-down still emits InputAck so sender cancels retries, without reapplying.
        let mut dup = Vec::new();
        let dup_ack = receiver
            .on_frame(down, at(6), |ev| {
                dup.push(ev);
                Ok(())
            })
            .unwrap();
        assert_eq!(dup_ack, Some((1, 1_000)));
        assert!(dup.is_empty());

        // Sender computes sub-ms RTT and stops retrying acked entries.
        let rtt1 = sender.on_ack(1, 1_000, 1_850).unwrap();
        assert!((rtt1 - 0.85).abs() < 0.01);
        let rtt2 = sender.on_ack(2, 3_000, 3_500).unwrap();
        assert!((rtt2 - 0.5).abs() < 0.01);
    }

    #[test]
    fn sender_retries_at_4ms_and_35ms_expires_at_900ms_and_receiver_unblocks_dead_gaps() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut sender = NativeInputSender::default();
        let mut receiver = NativeInputReceiver::default();

        // Key #1 is dropped permanently; Key #2 arrives.
        let _lost = sender.send(
            Input::Key {
                code: "KeyA".into(),
                down: true,
            },
            at(0),
            0,
        );
        assert_eq!(sender.next_deadline(), Some(at(4)));
        assert_eq!(sender.poll(at(4), 4_000).len(), 1);
        assert_eq!(sender.next_deadline(), Some(at(39)));
        assert_eq!(sender.poll(at(39), 39_000).len(), 1);
        // After 900ms, Key #1 expires cleanly from sender.
        assert!(sender.poll(at(900), 900_000).is_empty());
        assert_eq!(sender.next_deadline(), None);

        let key2 = sender.send(
            Input::Key {
                code: "KeyB".into(),
                down: true,
            },
            at(10),
            10_000,
        );
        let mut applied = Vec::new();
        receiver
            .on_frame(key2, at(10), |ev| {
                applied.push(ev);
                Ok(())
            })
            .unwrap();
        assert!(applied.is_empty());
        assert_eq!(receiver.next_deadline(), Some(at(1010)));

        receiver
            .on_timeout(at(1009), |ev| {
                applied.push(ev);
                Ok(())
            })
            .unwrap();
        assert!(applied.is_empty());

        receiver
            .on_timeout(at(1010), |ev| {
                applied.push(ev);
                Ok(())
            })
            .unwrap();
        assert_eq!(applied.len(), 1);
        assert!(matches!(&applied[0], Input::Key { code, down: true } if code == "KeyB"));
        assert_eq!(receiver.next_deadline(), None);
    }
}
