use crate::platform::Input;
use anyhow::Result;
use raydesk_shared::signal::SessionCapabilities;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use webrtc::rtcp::{
    packet::Packet as RtcpPacket, raw_packet::RawPacket, receiver_report::ReceiverReport,
};

pub(crate) mod feedback;

pub const COPY_LIMIT: usize = 64;
pub const POINTER_BUFFER_LIMIT: usize = 8192;
const MOTION_SLOT: u64 = 0;
const FIRST_COPY_DELAY: Duration = Duration::from_millis(4);
const MOTION_FIRST_DELAY: Duration = Duration::from_millis(20);
const MOTION_RETRY_GAPS: &[u64] = &[80, 450];
const RETRY_PERIOD: Duration = Duration::from_millis(90);
const RETRY_LIFETIME: Duration = Duration::from_millis(900);

#[derive(Deserialize, Serialize)]
pub struct Copy {
    pub order: u64,
    pub input: Input,
}

pub enum Message {
    Ordered(Input),
    Early(Copy),
    Motion(Copy),
}

impl Message {
    pub fn parse(pointer: bool, data: &[u8]) -> Option<Self> {
        if data.len() > 512 {
            return None;
        }
        if let Ok(event) = serde_json::from_slice::<Input>(data) {
            return match (&event, pointer) {
                (Input::Move { .. }, true) => Some(Self::Motion(Copy {
                    order: 0,
                    input: event,
                })),
                (Input::Move { .. }, false) | (_, true) => None,
                (_, false) => Some(Self::Ordered(event)),
            };
        }
        if !pointer {
            return None;
        }
        let copy: Copy = serde_json::from_slice(data).ok()?;
        Some(match copy.input {
            Input::Move { .. } => Self::Motion(copy),
            _ => Self::Early(copy),
        })
    }
}

// The reliable channel defines the order. A copy may fill its slot earlier,
// but must never move a release ahead of a press or repeat an applied event.
#[derive(Default)]
pub struct Sequence {
    ordered: u64,
    applied: u64,
    pending: BTreeMap<u64, Input>,
    motion: BTreeMap<u64, Input>,
}

impl Sequence {
    pub fn deliver(
        &mut self,
        message: Message,
        mut emit: impl FnMut(Input) -> Result<()>,
    ) -> Result<()> {
        let Copy { order, input } = match message {
            Message::Motion(Copy { order, input }) => {
                if order <= self.applied {
                    return emit(input);
                }
                // Coalesce motion behind the pointer action it follows, even if the
                // datagrams themselves arrived out of sequence.
                if order - self.applied <= COPY_LIMIT as u64 {
                    if let (Input::Move { seq, .. }, Some(Input::Move { seq: old, .. })) =
                        (&input, self.motion.get(&order))
                        && seq.wrapping_sub(*old) as i32 <= 0
                    {
                        return Ok(());
                    }
                    self.motion.insert(order, input);
                }
                return Ok(());
            }
            Message::Early(copy) => copy,
            Message::Ordered(input) => {
                self.ordered += 1;
                Copy {
                    order: self.ordered,
                    input,
                }
            }
        };
        if order <= self.applied || order - self.applied > COPY_LIMIT as u64 {
            return Ok(());
        }
        if order != self.applied + 1 {
            self.pending.entry(order).or_insert(input);
            return Ok(());
        }
        let mut next = Some(input);
        while let Some(input) = next {
            emit(input)?;
            self.applied += 1;
            if let Some(motion) = self.motion.remove(&self.applied) {
                emit(motion)?;
            }
            next = self.pending.remove(&(self.applied + 1));
        }
        Ok(())
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outbound {
    pub control: Option<String>,
    pub pointer: Option<String>,
}

struct RetryEntry {
    next: Instant,
    created: Instant,
    text: String,
}

pub(crate) struct Sender {
    capabilities: SessionCapabilities,
    feedback: feedback::Pending,
    order: u64,
    after_pointer: u64,
    copies: BTreeMap<u64, RetryEntry>,
    motion_gaps: &'static [u64],
    last_rtt: Option<Duration>,
}

impl Default for Sender {
    fn default() -> Self {
        Self::new()
    }
}

impl Sender {
    pub fn new() -> Self {
        Self {
            capabilities: SessionCapabilities::default(),
            feedback: feedback::Pending::default(),
            order: 0,
            after_pointer: 0,
            copies: BTreeMap::new(),
            motion_gaps: &[],
            last_rtt: None,
        }
    }

    #[cfg(test)]
    pub fn with_capabilities(capabilities: SessionCapabilities) -> Self {
        let mut s = Self::new();
        s.set_capabilities(capabilities);
        s
    }

    pub fn set_capabilities(&mut self, capabilities: SessionCapabilities) {
        self.capabilities = capabilities;
    }

    pub fn feedback(&self) -> feedback::Pending {
        self.feedback.clone()
    }

    #[cfg(test)]
    pub fn rtt(&self) -> Option<Duration> {
        self.last_rtt
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.copies.values().map(|copy| copy.next).min()
    }

    pub fn send(&mut self, event: Input, now: Instant) -> Result<Outbound> {
        if matches!(&event, Input::Move { .. }) {
            self.feedback.cancel(MOTION_SLOT);
            let text = if self.after_pointer == 0 {
                serde_json::to_string(&event)?
            } else {
                serde_json::to_string(&Copy {
                    order: self.after_pointer,
                    input: event,
                })?
            };
            self.motion_gaps = MOTION_RETRY_GAPS;
            self.copies.insert(
                MOTION_SLOT,
                RetryEntry {
                    next: now + MOTION_FIRST_DELAY,
                    created: now,
                    text: text.clone(),
                },
            );
            return Ok(Outbound {
                control: None,
                pointer: Some(text),
            });
        }

        if matches!(
            &event,
            Input::Button { .. } | Input::WheelAt { .. } | Input::Reset
        ) {
            self.copies.remove(&MOTION_SLOT);
            self.feedback.cancel(MOTION_SLOT);
        }
        let event = match event {
            Input::WheelAt { dx, dy, .. } if !self.capabilities.positioned_wheel => {
                Input::Wheel { dx, dy }
            }
            event => event,
        };
        let control = serde_json::to_string(&event)?;
        self.order += 1;
        if self.capabilities.ordered_motion
            && matches!(&event, Input::Button { .. } | Input::WheelAt { .. })
        {
            self.after_pointer = self.order;
        }
        if self.copies.len() < COPY_LIMIT {
            let text = serde_json::to_string(&Copy {
                order: self.order,
                input: event,
            })?;
            self.copies.insert(
                self.order,
                RetryEntry {
                    next: now + FIRST_COPY_DELAY,
                    created: now,
                    text,
                },
            );
        }
        Ok(Outbound {
            control: Some(control),
            pointer: None,
        })
    }

    pub fn poll(&mut self, now: Instant) -> Vec<String> {
        let ready: Vec<u64> = self
            .copies
            .iter()
            .filter_map(|(&id, copy)| (copy.next <= now).then_some(id))
            .collect();
        let mut datagrams = Vec::new();
        for id in ready {
            let Some(copy) = self.copies.get_mut(&id) else {
                continue;
            };
            if now.saturating_duration_since(copy.created) >= RETRY_LIFETIME {
                self.copies.remove(&id);
                self.feedback.cancel(id);
                continue;
            }
            // Bulk transfer can stall every stream on the SCTP association.
            // Only repeat late actions and the last stationary pointer position.
            if self.capabilities.input_feedback {
                self.feedback.retry(
                    id,
                    &copy.text,
                    tokio::time::Instant::from_std(copy.created + MOTION_FIRST_DELAY),
                    tokio::time::Instant::from_std(copy.created + RETRY_LIFETIME),
                );
            }
            datagrams.push(copy.text.clone());
            if id != MOTION_SLOT {
                copy.next = now + RETRY_PERIOD;
            } else if let Some((&delay, rest)) = self.motion_gaps.split_first() {
                self.motion_gaps = rest;
                copy.next = now + Duration::from_millis(delay);
            } else {
                self.copies.remove(&id);
            }
        }
        datagrams
    }

    pub fn parse_ack(is_string: bool, data: &[u8]) -> Option<u64> {
        if !is_string || data.len() > 20 {
            return None;
        }
        std::str::from_utf8(data)
            .ok()?
            .parse::<u64>()
            .ok()
            .filter(|&id| id != MOTION_SLOT)
    }

    pub fn ack(&mut self, id: u64, now: Instant) -> Option<Duration> {
        self.feedback.cancel(id);
        if id == MOTION_SLOT {
            return None;
        }
        let copy = self.copies.remove(&id)?;
        let rtt = now.saturating_duration_since(copy.created);
        self.last_rtt = Some(rtt);
        Some(rtt)
    }
}

pub enum InboundFrame {
    RefreshVideo,
    Event {
        message: Message,
        ack: Option<String>,
    },
}

#[cfg(test)]
#[derive(Debug, Default)]
pub struct ReceiveStep {
    pub events: Vec<Input>,
    pub ack: Option<String>,
    pub refresh_video: bool,
}

#[derive(Default)]
pub struct Receiver {
    sequence: Sequence,
}

impl Receiver {
    pub fn decode_frame(pointer: bool, is_string: bool, data: &[u8]) -> Option<InboundFrame> {
        if pointer && is_string && data == br#"{"type":"refresh"}"# {
            return Some(InboundFrame::RefreshVideo);
        }
        let message = Message::parse(pointer, data)?;
        let ack = match (&message, pointer) {
            (Message::Early(copy), true) => Some(copy.order.to_string()),
            _ => None,
        };
        Some(InboundFrame::Event { message, ack })
    }

    pub fn recover_rtcp(packets: &[Box<dyn RtcpPacket + Send + Sync>]) -> Option<Vec<Message>> {
        if let [rr, app] = packets
            && let Some(rr) = rr.as_any().downcast_ref::<ReceiverReport>()
            && let Some(app) = app.as_any().downcast_ref::<RawPacket>()
        {
            return feedback::recover(app, rr.ssrc);
        }
        None
    }

    pub fn deliver(
        &mut self,
        message: Message,
        emit: impl FnMut(Input) -> Result<()>,
    ) -> Result<()> {
        self.sequence.deliver(message, emit)
    }

    #[cfg(test)]
    pub fn receive_control(&mut self, data: &[u8]) -> Vec<Input> {
        let mut out = Vec::new();
        if let Some(InboundFrame::Event { message, .. }) = Self::decode_frame(false, true, data) {
            let _ = self.deliver(message, |ev| {
                out.push(ev);
                Ok(())
            });
        }
        out
    }

    #[cfg(test)]
    pub fn receive_pointer(&mut self, is_string: bool, data: &[u8]) -> ReceiveStep {
        let mut step = ReceiveStep::default();
        match Self::decode_frame(true, is_string, data) {
            Some(InboundFrame::RefreshVideo) => step.refresh_video = true,
            Some(InboundFrame::Event { message, ack }) => {
                step.ack = ack;
                let _ = self.deliver(message, |ev| {
                    step.events.push(ev);
                    Ok(())
                });
            }
            None => {}
        }
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sender_retransmits_unacked_copies_samples_rtt_on_decimal_ack_and_expires_after_900ms() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let caps = SessionCapabilities::host_answer(SessionCapabilities::viewer_offer());
        let mut sender = Sender::with_capabilities(caps);
        let mut receiver = Receiver::default();

        // Key press sent at t=0: reliable control frame emitted immediately, first pointer copy scheduled at +4ms.
        let out = sender
            .send(
                Input::Key {
                    code: "KeyA".into(),
                    down: true,
                },
                at(0),
            )
            .unwrap();
        assert!(out.control.is_some());
        assert!(out.pointer.is_none());
        assert_eq!(sender.next_deadline(), Some(at(4)));
        assert!(sender.poll(at(3)).is_empty());

        // Drop the +4ms first copy; next pointer retry fires at +94ms (4 + 90).
        let first_copy = sender.poll(at(4));
        assert_eq!(first_copy.len(), 1);
        assert_eq!(sender.next_deadline(), Some(at(94)));
        assert!(sender.poll(at(93)).is_empty());

        // Deliver the +94ms retry over pointer before reliable control arrives: receiver applies
        // KeyA once and emits decimal ack "1".
        let retry_copy = sender.poll(at(94));
        assert_eq!(retry_copy.len(), 1);
        let step = receiver.receive_pointer(true, retry_copy[0].as_bytes());
        assert_eq!(step.events.len(), 1);
        assert_eq!(step.ack.as_deref(), Some("1"));
        assert!(!step.refresh_video);

        // Late reliable control message and duplicate pointer copy are deduplicated.
        assert!(
            receiver
                .receive_control(out.control.unwrap().as_bytes())
                .is_empty()
        );
        assert!(
            receiver
                .receive_pointer(true, retry_copy[0].as_bytes())
                .events
                .is_empty()
        );

        // Ack arrives at t=112ms: Sender parses decimal "1", records 112ms RTT, and cancels retries.
        let ack_id = Sender::parse_ack(true, step.ack.unwrap().as_bytes()).unwrap();
        assert_eq!(ack_id, 1);
        assert_eq!(
            sender.ack(ack_id, at(112)),
            Some(Duration::from_millis(112))
        );
        assert_eq!(sender.rtt(), Some(Duration::from_millis(112)));
        assert_eq!(sender.next_deadline(), None);

        // Unacknowledged key release expires after 900ms without leaking retry slots.
        let _ = sender
            .send(
                Input::Key {
                    code: "KeyA".into(),
                    down: false,
                },
                at(200),
            )
            .unwrap();
        let _ = sender.poll(at(204));
        assert!(!sender.poll(at(294)).is_empty());
        assert!(sender.poll(at(1_100)).is_empty());
        assert_eq!(sender.next_deadline(), None);
    }

    #[test]
    fn ordered_motion_barrier_wheel_downgrade_slot_overflow_and_refresh_frame_cooperate() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let caps = SessionCapabilities {
            ordered_motion: true,
            positioned_wheel: true,
            refresh_video: true,
            input_feedback: true,
        };
        let mut sender = Sender::with_capabilities(caps);
        let mut receiver = Receiver::default();

        // 1) Drag barrier: mouse down (order 1) and mouse up (order 2) stall on control while
        // pointer moves arrive early and out of seq order.
        let down = sender
            .send(
                Input::Button {
                    x: 100,
                    y: 100,
                    seq: 1,
                    button: 0,
                    down: true,
                },
                at(0),
            )
            .unwrap();
        let move_new = sender
            .send(
                Input::Move {
                    x: 350,
                    y: 250,
                    seq: 3,
                },
                at(1),
            )
            .unwrap();
        let move_old = sender
            .send(
                Input::Move {
                    x: 200,
                    y: 150,
                    seq: 2,
                },
                at(1),
            )
            .unwrap();
        let up = sender
            .send(
                Input::Button {
                    x: 400,
                    y: 300,
                    seq: 4,
                    button: 0,
                    down: false,
                },
                at(2),
            )
            .unwrap();
        let move_after_up = sender
            .send(
                Input::Move {
                    x: 600,
                    y: 500,
                    seq: 5,
                },
                at(3),
            )
            .unwrap();

        // Deliver pointer moves BEFORE reliable button down/up: moves wait behind their button orders,
        // and stale seq=2 does not overwrite seq=3.
        assert!(
            receiver
                .receive_pointer(true, move_new.pointer.unwrap().as_bytes())
                .events
                .is_empty()
        );
        assert!(
            receiver
                .receive_pointer(true, move_old.pointer.unwrap().as_bytes())
                .events
                .is_empty()
        );
        assert!(
            receiver
                .receive_pointer(true, move_after_up.pointer.unwrap().as_bytes())
                .events
                .is_empty()
        );

        // Button release early copy arrives before button press: still held until press (order 1) arrives!
        let early_copies = sender.poll(at(10));
        let up_copy = early_copies
            .iter()
            .find(|c| c.contains(r#""order":2"#))
            .unwrap();
        assert!(
            receiver
                .receive_pointer(true, up_copy.as_bytes())
                .events
                .is_empty()
        );

        // Now button press arrives on control: flushes press -> coalesced drag move (350,250) ->
        // buffered release -> post-release move (600,500) in exact causal order!
        let flushed = receiver.receive_control(down.control.unwrap().as_bytes());
        assert_eq!(flushed.len(), 4);
        assert!(matches!(flushed[0], Input::Button { down: true, .. }));
        assert!(matches!(
            flushed[1],
            Input::Move {
                x: 350,
                y: 250,
                seq: 3
            }
        ));
        assert!(matches!(flushed[2], Input::Button { down: false, .. }));
        assert!(matches!(
            flushed[3],
            Input::Move {
                x: 600,
                y: 500,
                seq: 5
            }
        ));
        // Late reliable button release is a no-op.
        assert!(
            receiver
                .receive_control(up.control.unwrap().as_bytes())
                .is_empty()
        );

        // 2) Browser video refresh frame on pointer channel sets refresh_video without consuming sequence order.
        let refresh = receiver.receive_pointer(true, br#"{"type":"refresh"}"#);
        assert!(refresh.refresh_video && refresh.events.is_empty() && refresh.ack.is_none());

        // 3) Legacy peer without positioned_wheel downgrades WheelAt to Wheel; slot table caps at 64 entries.
        let mut legacy = Sender::with_capabilities(SessionCapabilities::default());
        let wheel = legacy
            .send(
                Input::WheelAt {
                    x: 100,
                    y: 200,
                    seq: 9,
                    dx: 0,
                    dy: -1,
                },
                at(20),
            )
            .unwrap();
        assert!(wheel.control.unwrap().contains(r#""type":"wheel""#));

        for i in 0..80 {
            let _ = legacy
                .send(
                    Input::Key {
                        code: "KeyX".into(),
                        down: i % 2 == 0,
                    },
                    at(30),
                )
                .unwrap();
        }
        assert_eq!(legacy.poll(at(40)).len(), COPY_LIMIT);
    }
}
