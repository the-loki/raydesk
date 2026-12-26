// Native peers can repair one missing RTP payload per group. The extra messages
// are carried on a separate, unordered WebRTC data channel only after loss.
use bytes::{Buf, BufMut, Bytes, BytesMut};
use webrtc::rtp::{header::Header, packet::Packet};

pub const CHANNEL: &str = "repair-v1";
pub const BLOCK: usize = 16;
const WINDOW: usize = 512;
const HEADER: usize = 9;
pub const MAX_SIZE: usize = HEADER + 1200;

fn combine(out: &mut [u8], part: &[u8]) {
    for (dst, &byte) in out.iter_mut().zip(part) {
        *dst ^= byte;
    }
}

// The group stays within one video frame. Only its final packet can have a marker.
pub fn encode(group: &[Packet]) -> Bytes {
    let first = &group[0].header;
    let marker = group.last().unwrap().header.marker;
    let mut buffer = BytesMut::new();
    buffer.put_u16(first.sequence_number);
    buffer.put_u32(first.timestamp);
    buffer.put_u8(group.len() as u8 | ((marker as u8) << 7));
    let mut len = 0;
    let mut size = 0;
    for p in group {
        len ^= p.payload.len();
        size = size.max(p.payload.len());
    }
    buffer.put_u16(len as u16);
    buffer.resize(HEADER + size, 0);
    for p in group {
        combine(&mut buffer[HEADER..], &p.payload);
    }
    buffer.freeze()
}

pub struct History(Vec<Option<(u16, u32, Bytes)>>);

impl Default for History {
    fn default() -> Self {
        Self(vec![None; WINDOW])
    }
}

impl History {
    pub fn remember(&mut self, p: &Packet) {
        let seq = p.header.sequence_number;
        self.0[seq as usize % WINDOW] = Some((seq, p.header.timestamp, p.payload.clone()));
    }

    pub fn recover(&self, mut data: &[u8]) -> Option<Packet> {
        if !(HEADER + 1..=MAX_SIZE).contains(&data.len()) {
            return None;
        }
        let start = data.get_u16();
        let timestamp = data.get_u32();
        let flags = data.get_u8();
        let count = usize::from(flags & 0x7f);
        if !(1..=BLOCK).contains(&count) {
            return None;
        }
        let mut length = data.get_u16() as usize;
        let mut missing = None;
        let mut parts = [None; BLOCK];
        for (i, slot) in parts.iter_mut().take(count).enumerate() {
            let seq = start.wrapping_add(i as u16);
            match &self.0[seq as usize % WINDOW] {
                Some((s, t, payload)) if seq == *s && timestamp == *t => {
                    if payload.len() > data.len() {
                        return None;
                    }
                    length ^= payload.len();
                    *slot = Some(payload);
                }
                _ if missing.is_some() => return None,
                _ => missing = Some((seq, i + 1 == count && flags & 0x80 != 0)),
            }
        }
        let (sequence_number, marker) = missing?;
        if length == 0 || length > data.len() {
            return None;
        }
        let mut bytes = data[..length].to_vec();
        for part in parts.iter().flatten() {
            combine(&mut bytes, part);
        }
        Some(Packet {
            header: Header {
                sequence_number,
                timestamp,
                marker,
                ..Default::default()
            },
            payload: bytes.into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group() -> Vec<Packet> {
        (0..BLOCK)
            .map(|i| {
                let mut p = Packet::default();
                p.header.sequence_number = 65530u16.wrapping_add(i as u16);
                p.header.timestamp = 45;
                p.header.marker = i + 1 == BLOCK;
                p.payload = Bytes::from(vec![i as u8 + 1; 1170 - 63 * i]);
                p
            })
            .collect()
    }

    #[test]
    fn repair_recovers_any_one_missing_payload_including_a_wrapped_final_marker() {
        let packets = group();
        let parity = encode(&packets);
        for (missing, expected) in packets.iter().enumerate() {
            let mut history = History::default();
            for (i, p) in packets.iter().enumerate() {
                if i != missing {
                    history.remember(p)
                }
            }
            let found = history.recover(&parity).unwrap();
            assert_eq!(
                found.header.sequence_number,
                expected.header.sequence_number
            );
            assert_eq!(found.header.timestamp, expected.header.timestamp);
            assert_eq!(found.header.marker, expected.header.marker);
            assert_eq!(found.payload, expected.payload);
            history.remember(&found);
            assert!(history.recover(&parity).is_none());
        }
    }

    #[test]
    fn repair_ignores_multiple_losses_stale_frames_and_invalid_lengths() {
        let packets = group();
        let parity = encode(&packets);
        let mut history = History::default();
        for p in &packets[2..] {
            history.remember(p);
        }
        let mut stale = packets[1].clone();
        stale.header.timestamp -= 1;
        history.remember(&stale);
        assert!(history.recover(&parity).is_none());
        history.remember(&packets[1]);
        for len in [0, 1, 8, 10, 100, parity.len() - 1] {
            assert!(history.recover(&parity[..len]).is_none());
        }
    }
}
