use crate::platform::Input;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) mod feedback;

pub const COPY_LIMIT: usize = 64;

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
