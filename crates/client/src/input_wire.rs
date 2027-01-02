use crate::{gamepads::Gamepads, platform::Input, video_settings::VideoSettings};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How many events may be stored beyond the last one that was applied.
pub const WINDOW: u64 = 64;
pub const POINTER_BUFFER_LIMIT: usize = 8192;

#[derive(Deserialize, Serialize)]
pub struct Copy {
    pub order: u64,
    pub input: Input,
}

pub enum Message {
    /// An event from a reliable channel or queue, which defines the order by itself.
    Ordered(Input),
    /// A copy that carries its place in the order.
    Numbered(Copy),
    /// The pointer position after the numbered event it follows.
    Motion(Copy),
}

impl Message {
    fn parse(pointer: bool, data: &[u8]) -> Option<Self> {
        if data.len() > 512 {
            return None;
        }
        if let Ok(event) = serde_json::from_slice::<Input>(data) {
            return match (event.motion().is_some(), pointer) {
                (true, true) => Some(Self::Motion(Copy {
                    order: 0,
                    input: event,
                })),
                (false, false) => Some(Self::Ordered(event)),
                _ => None,
            };
        }
        if !pointer {
            return None;
        }
        let copy: Copy = serde_json::from_slice(data).ok()?;
        Some(if copy.input.motion().is_some() {
            Self::Motion(copy)
        } else {
            Self::Numbered(copy)
        })
    }
}

/// Puts events from any mix of channels and copies back into causal order. A copy
/// may fill its slot early, but a release never moves ahead of its press, a motion
/// never ahead of the action it follows, and nothing is applied twice.
#[derive(Default)]
pub struct Sequence {
    ordered: u64,
    applied: u64,
    pending: BTreeMap<u64, Input>,
    motion: BTreeMap<u64, Input>,
}

impl Sequence {
    /// True means the event will come out of `pop`, or already did. An event too far
    /// ahead of the last applied one is refused and has to be sent again.
    pub fn accept(&mut self, message: Message) -> bool {
        let Copy { order, input } = match message {
            Message::Motion(Copy { order, input }) => {
                let slot = order.max(self.applied);
                if slot - self.applied > WINDOW {
                    return false;
                }
                // Only the latest position matters, even if the datagrams were reordered.
                let held = self.motion.get(&slot).and_then(Input::motion);
                if let (Some(seq), Some(old)) = (input.motion(), held)
                    && seq.wrapping_sub(old) as i32 <= 0
                {
                    return true;
                }
                self.motion.insert(slot, input);
                return true;
            }
            Message::Numbered(copy) => copy,
            Message::Ordered(input) => {
                self.ordered += 1;
                Copy {
                    order: self.ordered,
                    input,
                }
            }
        };
        if order <= self.applied {
            return true;
        }
        if order - self.applied > WINDOW {
            return false;
        }
        self.pending.entry(order).or_insert(input);
        true
    }

    /// The next event whose predecessors have all been popped.
    pub fn pop(&mut self) -> Option<Input> {
        if let Some(motion) = self.motion.remove(&self.applied) {
            return Some(motion);
        }
        let event = self.pending.remove(&(self.applied + 1))?;
        self.applied += 1;
        Some(event)
    }

    /// Whether stored events wait for one that has not arrived.
    pub fn has_gap(&self) -> bool {
        self.pending
            .first_key_value()
            .is_some_and(|(&order, _)| order > self.applied + 1)
    }

    /// Give up on the missing events. They may include releases, so the caller has
    /// to let go of everything that is held before it pops the next event.
    pub fn skip_gap(&mut self) {
        if let Some((&order, _)) = self.pending.first_key_value() {
            self.applied = order - 1;
            self.motion.retain(|&after, _| after >= order);
        }
    }
}

pub enum InboundFrame {
    RefreshVideo,
    Video(VideoSettings),
    Gamepads(Gamepads),
    Event {
        message: Message,
        ack: Option<String>,
    },
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum State {
    Video(VideoSettings),
    Gamepads(Gamepads),
}

/// Decode a message from the browser's `control` or `pointer` data channel.
pub fn decode_frame(pointer: bool, is_string: bool, data: &[u8]) -> Option<InboundFrame> {
    if pointer && is_string && data == br#"{"type":"refresh"}"# {
        return Some(InboundFrame::RefreshVideo);
    }
    if data.len() <= 512 {
        match serde_json::from_slice(data) {
            Ok(State::Video(wanted)) if !pointer => return Some(InboundFrame::Video(wanted)),
            Ok(State::Gamepads(state)) if pointer => return Some(InboundFrame::Gamepads(state)),
            _ => {}
        }
    }
    let message = Message::parse(pointer, data)?;
    let ack = match &message {
        Message::Numbered(copy) => Some(copy.order.to_string()),
        _ => None,
    };
    Some(InboundFrame::Event { message, ack })
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn numbered(order: u64, input: Input) -> Message {
        Message::Numbered(Copy { order, input })
    }

    fn after(order: u64, input: Input) -> Message {
        Message::Motion(Copy { order, input })
    }

    fn drain(sequence: &mut Sequence) -> Vec<String> {
        std::iter::from_fn(|| sequence.pop())
            .map(|ev| match ev {
                Input::Button { x, down, .. } => format!("button {x} {down}"),
                Input::Move { x, .. } => format!("move {x}"),
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn a_drag_arriving_out_of_order_keeps_its_barriers_and_latest_motion() {
        let mut sequence = Sequence::default();
        for message in [
            after(2, motion(600, 5)),
            after(1, motion(350, 3)),
            after(1, motion(200, 2)),
            numbered(2, button(400, 4, false)),
        ] {
            assert!(sequence.accept(message));
        }
        assert!(sequence.has_gap());
        assert!(drain(&mut sequence).is_empty());

        assert!(sequence.accept(numbered(1, button(100, 1, true))));
        let expected = [
            "button 100 true",
            "move 350",
            "button 400 false",
            "move 600",
        ];
        assert_eq!(drain(&mut sequence), expected);

        // Repeated copies are safe to acknowledge and have no effect.
        assert!(sequence.accept(numbered(1, button(100, 1, true))));
        assert!(drain(&mut sequence).is_empty());
        assert!(!sequence.has_gap());
    }

    #[test]
    fn events_beyond_the_window_are_refused_until_earlier_ones_are_applied() {
        let mut sequence = Sequence::default();
        let press = |order| numbered(order, button(order as u16, order as u32, true));
        assert!(sequence.accept(press(64)));
        assert!(!sequence.accept(press(65)));
        assert!(!sequence.accept(after(65, motion(1, 1))));
        assert!(sequence.accept(press(1)));
        assert_eq!(drain(&mut sequence), ["button 1 true"]);
        assert!(sequence.accept(press(65)));

        // Events that nobody pops stay stored and keep the window closed.
        for order in 2..64 {
            assert!(sequence.accept(press(order)));
        }
        assert!(!sequence.accept(press(66)));
        assert_eq!(drain(&mut sequence).len(), 64);
        assert!(sequence.accept(press(66)));
    }

    #[test]
    fn browser_messages_fill_reliable_slots_early_and_only_copies_are_acknowledged() {
        let decode = |pointer, input: &serde_json::Value| match decode_frame(
            pointer,
            true,
            input.to_string().as_bytes(),
        ) {
            Some(InboundFrame::Event { message, ack }) => (message, ack),
            _ => panic!("expected an event"),
        };
        let json = |input: Input| serde_json::to_value(input).unwrap();
        let down = json(button(100, 1, true));
        let up = json(button(400, 3, false));
        let early_up = serde_json::json!({"order": 2, "input": up});
        let drag = serde_json::json!({"order": 1, "input": json(motion(350, 2))});

        let mut sequence = Sequence::default();
        let (message, ack) = decode(true, &early_up);
        assert_eq!(ack.as_deref(), Some("2"));
        assert!(sequence.accept(message));
        let (message, ack) = decode(true, &drag);
        assert_eq!(ack, None);
        assert!(sequence.accept(message));
        assert!(drain(&mut sequence).is_empty());

        let (message, ack) = decode(false, &down);
        assert_eq!(ack, None);
        assert!(sequence.accept(message));
        let expected = ["button 100 true", "move 350", "button 400 false"];
        assert_eq!(drain(&mut sequence), expected);
        assert!(sequence.accept(decode(false, &up).0));
        assert!(drain(&mut sequence).is_empty());

        let captured = br#"{"order":2,"input":{"type":"moveBy","x":-3,"y":70000,"seq":5}}"#;
        let Some(InboundFrame::Event { message, ack }) = decode_frame(true, true, captured) else {
            panic!("expected a movement");
        };
        assert_eq!(ack, None);
        assert!(sequence.accept(message));
        assert!(matches!(
            sequence.pop(),
            Some(Input::MoveBy {
                x: -3,
                y: 70_000,
                seq: 5
            })
        ));

        // Motion belongs on the pointer channel, bare actions on the reliable one.
        let position = json(motion(5, 4)).to_string();
        assert!(decode_frame(false, true, position.as_bytes()).is_none());
        assert!(decode_frame(true, true, down.to_string().as_bytes()).is_none());
        assert!(matches!(
            decode_frame(true, true, br#"{"type":"refresh"}"#),
            Some(InboundFrame::RefreshVideo)
        ));
    }

    #[test]
    fn video_settings_come_over_the_reliable_channel_only() {
        let text = br#"{"type":"video","revision":4,"fps":30,"screen":[1920,1080]}"#;
        let Some(InboundFrame::Video(wanted)) = decode_frame(false, true, text) else {
            panic!("expected settings");
        };
        let expected = VideoSettings {
            revision: 4,
            fps: Some(30),
            screen: Some((1920, 1080)),
            ..Default::default()
        };
        assert_eq!(wanted, expected);
        assert!(decode_frame(true, true, text).is_none());
    }
}
