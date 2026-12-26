use crate::platform::Input;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const COPY_LIMIT: usize = 64;

#[derive(Deserialize, Serialize)]
pub struct Copy {
    pub order: u64,
    pub input: Input,
}

pub enum Message {
    Ordered(Input),
    Early(Copy),
    Motion(Input),
}

impl Message {
    pub fn parse(pointer: bool, data: &[u8]) -> Option<Self> {
        if data.len() > 512 {
            return None;
        }
        if let Ok(event) = serde_json::from_slice::<Input>(data) {
            return match (&event, pointer) {
                (Input::Move { .. }, true) => Some(Self::Motion(event)),
                (Input::Move { .. }, false) | (_, true) => None,
                (_, false) => Some(Self::Ordered(event)),
            };
        }
        if !pointer {
            return None;
        }
        let copy: Copy = serde_json::from_slice(data).ok()?;
        (!matches!(copy.input, Input::Move { .. })).then_some(Self::Early(copy))
    }
}

// The reliable channel defines the order. A copy may fill its slot earlier,
// but must never move a release ahead of a press or repeat an applied event.
#[derive(Default)]
pub struct Sequence {
    ordered: u64,
    applied: u64,
    pending: BTreeMap<u64, Input>,
}

impl Sequence {
    pub fn deliver(
        &mut self,
        message: Message,
        mut emit: impl FnMut(Input) -> Result<()>,
    ) -> Result<()> {
        let Copy { order, input } = match message {
            Message::Motion(event) => return emit(event),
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
        emit(input)?;
        self.applied += 1;
        while let Some(input) = self.pending.remove(&(self.applied + 1)) {
            emit(input)?;
            self.applied += 1;
        }
        Ok(())
    }
}
