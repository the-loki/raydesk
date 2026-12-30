use crate::platform::Input;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const COPY_LIMIT: usize = 64;
pub const POINTER_BUFFER_LIMIT: usize = 8192;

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
    fn browser_receiver_preserves_drag_barriers_deduplicates_early_copies_and_handles_refresh() {
        let mut receiver = Receiver::default();

        let down = serde_json::to_vec(&Input::Button {
            x: 100,
            y: 100,
            seq: 1,
            button: 0,
            down: true,
        })
        .unwrap();
        let move_new = serde_json::to_vec(&Copy {
            order: 1,
            input: Input::Move {
                x: 350,
                y: 250,
                seq: 3,
            },
        })
        .unwrap();
        let move_old = serde_json::to_vec(&Copy {
            order: 1,
            input: Input::Move {
                x: 200,
                y: 150,
                seq: 2,
            },
        })
        .unwrap();
        let up_early = serde_json::to_vec(&Copy {
            order: 2,
            input: Input::Button {
                x: 400,
                y: 300,
                seq: 4,
                button: 0,
                down: false,
            },
        })
        .unwrap();
        let up_control = serde_json::to_vec(&Input::Button {
            x: 400,
            y: 300,
            seq: 4,
            button: 0,
            down: false,
        })
        .unwrap();
        let move_after_up = serde_json::to_vec(&Copy {
            order: 2,
            input: Input::Move {
                x: 600,
                y: 500,
                seq: 5,
            },
        })
        .unwrap();

        assert!(receiver.receive_pointer(true, &move_new).events.is_empty());
        assert!(receiver.receive_pointer(true, &move_old).events.is_empty());
        assert!(
            receiver
                .receive_pointer(true, &move_after_up)
                .events
                .is_empty()
        );

        let early = receiver.receive_pointer(true, &up_early);
        assert!(early.events.is_empty());
        assert_eq!(early.ack.as_deref(), Some("2"));

        let flushed = receiver.receive_control(&down);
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
        assert!(receiver.receive_control(&up_control).is_empty());

        let refresh = receiver.receive_pointer(true, br#"{"type":"refresh"}"#);
        assert!(refresh.refresh_video && refresh.events.is_empty() && refresh.ack.is_none());
    }
}
