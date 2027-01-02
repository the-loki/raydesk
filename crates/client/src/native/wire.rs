use super::crypto::MAX_PLAINTEXT;
use crate::{
    gamepads::{Gamepads, Rumble},
    platform::Input,
    sound::{MAX_PIECE, MAX_PIECES, Packet},
    video_settings::{VideoReport, VideoSettings},
};
use anyhow::{Result, bail, ensure};
use bytes::{Buf, BufMut, Bytes, BytesMut};

pub(crate) const MAX_VIDEO_PAYLOAD: usize = 1148;
pub(crate) const MAX_STREAM_PAYLOAD: usize = 1152;
pub(crate) const MAX_STREAM_MSG_LEN: u32 = crate::transfer::CHUNK as u32;
pub(crate) const MAX_NACK_SEQS: usize = 32;
pub(crate) const MAX_SACKS: usize = 8;

pub(crate) const VIDEO_FLAG_IDR: u8 = 1 << 0;
pub(crate) const VIDEO_FLAG_LAST: u8 = 1 << 1;

pub(crate) const INPUT_FLAG_ORDERED: u8 = 1 << 0;
pub(crate) const INPUT_FLAG_BARRIER: u8 = 1 << 1;

pub(crate) const STREAM_FLAG_TEXT: u8 = 1 << 0;
pub(crate) const STREAM_FLAG_FIN: u8 = 1 << 1;

const TYPE_PING: u8 = 0x01;
const TYPE_PONG: u8 = 0x02;
const TYPE_VIDEO_FRAG: u8 = 0x10;
const TYPE_VIDEO_NACK: u8 = 0x12;
const TYPE_VIDEO_PLI: u8 = 0x13;
const TYPE_VIDEO_ACK: u8 = 0x14;
const TYPE_VIDEO_SETTINGS: u8 = 0x15;
const TYPE_VIDEO_REPORT: u8 = 0x16;
const TYPE_SOUND: u8 = 0x17;
/// 0x11 was the parity of versions up to 0.1.9.
const TYPE_VIDEO_PARITY: u8 = 0x18;
const TYPE_INPUT: u8 = 0x20;
const TYPE_INPUT_ACK: u8 = 0x21;
const TYPE_GAMEPADS: u8 = 0x22;
const TYPE_RUMBLE: u8 = 0x23;
const TYPE_STREAM_DATA: u8 = 0x30;
const TYPE_STREAM_ACK: u8 = 0x31;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VideoFrag {
    pub frame_id: u32,
    pub seq: u16,
    pub frag_idx: u16,
    pub frag_count: u16,
    pub flags: u8,
    pub capture_ts_us: u64,
    pub payload: Bytes,
}

/// One parity row of some consecutive fragments of a picture. All but the last one of them are as
/// long as the row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VideoParity {
    pub frame_id: u32,
    pub first_seq: u16,
    pub first_idx: u16,
    pub group_count: u8,
    pub row: u8,
    pub flags: u8,
    pub last_len: u16,
    pub frag_count: u16,
    pub capture_ts_us: u64,
    pub parity: Bytes,
}

impl VideoParity {
    fn is_valid(&self) -> bool {
        (1..=super::parity::GROUP).contains(&self.group_count.into())
            && self.row < 255 - self.group_count
            && self.first_idx.checked_add(self.group_count.into()) <= Some(self.frag_count)
            && (1..=self.parity.len()).contains(&self.last_len.into())
            && self.parity.len() <= MAX_VIDEO_PAYLOAD
    }
}

#[derive(Clone, Debug)]
pub(crate) struct InputFrame {
    pub flags: u8,
    pub order: u64,
    pub sent_ts_us: u64,
    pub input: Input,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StreamData {
    pub msg_seq: u32,
    pub offset: u32,
    pub msg_len: u32,
    pub flags: u8,
    pub payload: Bytes,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StreamAck {
    pub cum_msg_seq: u32,
    pub next_offset: u32,
    pub window_bytes: u32,
    pub sacks: Vec<(u32, u16)>,
}

#[derive(Clone, Debug)]
pub(crate) enum Frame {
    Ping {
        probe_id: u32,
        sent_ts_us: u64,
        path_tag: u8,
    },
    Pong {
        probe_id: u32,
        echo_ts_us: u64,
        path_tag: u8,
    },
    VideoFrag(VideoFrag),
    VideoParity(VideoParity),
    VideoNack(Vec<u16>),
    VideoPli {
        last_good_frame_id: u32,
    },
    VideoAck {
        highest_seq: u32,
        total_lost: u32,
        rtt_us: u32,
        recv_rate_kbps: u32,
    },
    VideoSettings(VideoSettings),
    VideoReport(VideoReport),
    Sound(Packet),
    Input(InputFrame),
    InputAck {
        ack_order: u64,
        echo_ts_us: u64,
    },
    Gamepads(Gamepads),
    Rumble(Rumble),
    StreamData(StreamData),
    StreamAck(StreamAck),
}

impl Frame {
    pub fn encode(&self) -> Result<Bytes> {
        let mut buf = BytesMut::with_capacity(64);
        match self {
            Frame::Ping {
                probe_id,
                sent_ts_us,
                path_tag,
            } => {
                buf.put_u8(TYPE_PING);
                buf.put_u32(*probe_id);
                buf.put_u64(*sent_ts_us);
                buf.put_u8(*path_tag);
            }
            Frame::Pong {
                probe_id,
                echo_ts_us,
                path_tag,
            } => {
                buf.put_u8(TYPE_PONG);
                buf.put_u32(*probe_id);
                buf.put_u64(*echo_ts_us);
                buf.put_u8(*path_tag);
            }
            Frame::VideoFrag(f) => {
                ensure!(
                    !f.payload.is_empty() && f.payload.len() <= MAX_VIDEO_PAYLOAD,
                    t!("error.wire.video_length")
                );
                ensure!(
                    f.frag_count > 0 && f.frag_idx < f.frag_count,
                    t!("error.wire.video_index")
                );
                buf.reserve(20 + f.payload.len());
                buf.put_u8(TYPE_VIDEO_FRAG);
                buf.put_u32(f.frame_id);
                buf.put_u16(f.seq);
                buf.put_u16(f.frag_idx);
                buf.put_u16(f.frag_count);
                buf.put_u8(f.flags);
                buf.put_u64(f.capture_ts_us);
                buf.put_slice(&f.payload);
            }
            Frame::VideoParity(f) => {
                ensure!(f.is_valid(), t!("error.wire.repair"));
                buf.reserve(24 + f.parity.len());
                buf.put_u8(TYPE_VIDEO_PARITY);
                buf.put_u32(f.frame_id);
                buf.put_u16(f.first_seq);
                buf.put_u16(f.first_idx);
                buf.put_u8(f.group_count);
                buf.put_u8(f.row);
                buf.put_u8(f.flags);
                buf.put_u16(f.last_len);
                buf.put_u16(f.frag_count);
                buf.put_u64(f.capture_ts_us);
                buf.put_slice(&f.parity);
            }
            Frame::VideoNack(seqs) => {
                ensure!(
                    !seqs.is_empty() && seqs.len() <= MAX_NACK_SEQS,
                    t!("error.wire.nack_count")
                );
                buf.put_u8(TYPE_VIDEO_NACK);
                buf.put_u8(seqs.len() as u8);
                for &seq in seqs {
                    buf.put_u16(seq);
                }
            }
            Frame::VideoPli { last_good_frame_id } => {
                buf.put_u8(TYPE_VIDEO_PLI);
                buf.put_u32(*last_good_frame_id);
            }
            Frame::VideoAck {
                highest_seq,
                total_lost,
                rtt_us,
                recv_rate_kbps,
            } => {
                buf.put_u8(TYPE_VIDEO_ACK);
                buf.put_u32(*highest_seq);
                buf.put_u32(*total_lost);
                buf.put_u32(*rtt_us);
                buf.put_u32(*recv_rate_kbps);
            }
            Frame::VideoSettings(settings) => {
                buf.put_u8(TYPE_VIDEO_SETTINGS);
                serde_json::to_writer((&mut buf).writer(), settings)?;
            }
            Frame::VideoReport(report) => {
                buf.put_u8(TYPE_VIDEO_REPORT);
                serde_json::to_writer((&mut buf).writer(), report)?;
            }
            Frame::Sound(packet) => {
                buf.put_u8(TYPE_SOUND);
                buf.put_u32(packet.seq);
                for piece in &packet.pieces {
                    buf.put_u16(piece.len() as u16);
                    buf.put_slice(piece);
                }
            }
            Frame::Input(ev) => {
                buf.put_u8(TYPE_INPUT);
                buf.put_u8(ev.flags);
                buf.put_u64(ev.order);
                buf.put_u64(ev.sent_ts_us);
                match &ev.input {
                    Input::Move { x, y, seq } => {
                        buf.put_u8(0);
                        buf.put_u16(*x);
                        buf.put_u16(*y);
                        buf.put_u32(*seq);
                    }
                    Input::Button {
                        x,
                        y,
                        seq,
                        button,
                        down,
                    } => {
                        buf.put_u8(1);
                        buf.put_u16(*x);
                        buf.put_u16(*y);
                        buf.put_u32(*seq);
                        buf.put_u8(*button);
                        buf.put_u8(u8::from(*down));
                    }
                    Input::Wheel { dx, dy } => {
                        buf.put_u8(2);
                        buf.put_i16(*dx);
                        buf.put_i16(*dy);
                    }
                    Input::WheelAt { x, y, seq, dx, dy } => {
                        buf.put_u8(3);
                        buf.put_u16(*x);
                        buf.put_u16(*y);
                        buf.put_u32(*seq);
                        buf.put_i16(*dx);
                        buf.put_i16(*dy);
                    }
                    Input::Key { code, down } => {
                        let bytes = code.as_bytes();
                        ensure!((1..=32).contains(&bytes.len()), t!("error.wire.key_code"));
                        buf.put_u8(4);
                        buf.put_u8(u8::from(*down));
                        buf.put_u8(bytes.len() as u8);
                        buf.put_slice(bytes);
                    }
                    Input::Reset => {
                        buf.put_u8(5);
                    }
                    Input::MoveBy { x, y, seq } => {
                        buf.put_u8(6);
                        buf.put_i32(*x);
                        buf.put_i32(*y);
                        buf.put_u32(*seq);
                    }
                    Input::ButtonBy {
                        x,
                        y,
                        seq,
                        button,
                        down,
                    } => {
                        buf.put_u8(7);
                        buf.put_i32(*x);
                        buf.put_i32(*y);
                        buf.put_u32(*seq);
                        buf.put_u8(*button);
                        buf.put_u8(u8::from(*down));
                    }
                }
            }
            Frame::InputAck {
                ack_order,
                echo_ts_us,
            } => {
                buf.put_u8(TYPE_INPUT_ACK);
                buf.put_u64(*ack_order);
                buf.put_u64(*echo_ts_us);
            }
            Frame::Gamepads(state) => {
                buf.put_u8(TYPE_GAMEPADS);
                serde_json::to_writer((&mut buf).writer(), state)?;
            }
            Frame::Rumble(rumble) => {
                buf.put_u8(TYPE_RUMBLE);
                serde_json::to_writer((&mut buf).writer(), rumble)?;
            }
            Frame::StreamData(s) => {
                ensure!(
                    s.msg_len <= MAX_STREAM_MSG_LEN,
                    t!("error.wire.stream_message_large")
                );
                ensure!(
                    s.payload.len() <= MAX_STREAM_PAYLOAD,
                    t!("error.wire.stream_part_large")
                );
                if s.msg_len == 0 {
                    ensure!(
                        s.offset == 0 && s.payload.is_empty(),
                        t!("error.wire.empty_offset")
                    );
                } else {
                    ensure!(
                        !s.payload.is_empty()
                            && s.offset
                                .checked_add(s.payload.len() as u32)
                                .is_some_and(|e| e <= s.msg_len),
                        t!("error.wire.stream_range")
                    );
                }
                buf.reserve(14 + s.payload.len());
                buf.put_u8(TYPE_STREAM_DATA);
                buf.put_u32(s.msg_seq);
                buf.put_u32(s.offset);
                buf.put_u32(s.msg_len);
                buf.put_u8(s.flags);
                buf.put_slice(&s.payload);
            }
            Frame::StreamAck(ack) => {
                ensure!(ack.sacks.len() <= MAX_SACKS, t!("error.wire.sack_count"));
                buf.put_u8(TYPE_STREAM_ACK);
                buf.put_u32(ack.cum_msg_seq);
                buf.put_u32(ack.next_offset);
                buf.put_u32(ack.window_bytes);
                buf.put_u8(ack.sacks.len() as u8);
                for &(off, len) in &ack.sacks {
                    buf.put_u32(off);
                    buf.put_u16(len);
                }
            }
        }
        ensure!(buf.len() <= MAX_PLAINTEXT, t!("error.wire.frame_large"));
        Ok(buf.freeze())
    }

    pub fn decode(mut raw: Bytes) -> Result<Self> {
        ensure!(
            !raw.is_empty() && raw.len() <= MAX_PLAINTEXT,
            t!("error.wire.frame_length")
        );
        let kind = raw.get_u8();
        match kind {
            TYPE_PING => {
                ensure!(raw.len() == 13, t!("error.wire.ping"));
                Ok(Frame::Ping {
                    probe_id: raw.get_u32(),
                    sent_ts_us: raw.get_u64(),
                    path_tag: raw.get_u8(),
                })
            }
            TYPE_PONG => {
                ensure!(raw.len() == 13, t!("error.wire.pong"));
                Ok(Frame::Pong {
                    probe_id: raw.get_u32(),
                    echo_ts_us: raw.get_u64(),
                    path_tag: raw.get_u8(),
                })
            }
            TYPE_VIDEO_FRAG => {
                ensure!(raw.len() > 19, t!("error.wire.video_short"));
                let frame_id = raw.get_u32();
                let seq = raw.get_u16();
                let frag_idx = raw.get_u16();
                let frag_count = raw.get_u16();
                let flags = raw.get_u8();
                let capture_ts_us = raw.get_u64();
                ensure!(
                    frag_count > 0
                        && frag_idx < frag_count
                        && !raw.is_empty()
                        && raw.len() <= MAX_VIDEO_PAYLOAD,
                    t!("error.wire.video_part")
                );
                Ok(Frame::VideoFrag(VideoFrag {
                    frame_id,
                    seq,
                    frag_idx,
                    frag_count,
                    flags,
                    capture_ts_us,
                    payload: raw,
                }))
            }
            TYPE_VIDEO_PARITY => {
                ensure!(raw.len() > 23, t!("error.wire.repair_short"));
                let parity = VideoParity {
                    frame_id: raw.get_u32(),
                    first_seq: raw.get_u16(),
                    first_idx: raw.get_u16(),
                    group_count: raw.get_u8(),
                    row: raw.get_u8(),
                    flags: raw.get_u8(),
                    last_len: raw.get_u16(),
                    frag_count: raw.get_u16(),
                    capture_ts_us: raw.get_u64(),
                    parity: raw,
                };
                ensure!(parity.is_valid(), t!("error.wire.repair_part"));
                Ok(Frame::VideoParity(parity))
            }
            TYPE_VIDEO_NACK => {
                ensure!(!raw.is_empty(), t!("error.wire.nack_short"));
                let count = usize::from(raw.get_u8());
                ensure!(
                    (1..=MAX_NACK_SEQS).contains(&count) && raw.len() == count * 2,
                    t!("error.wire.nack_length")
                );
                let mut seqs = Vec::with_capacity(count);
                for _ in 0..count {
                    seqs.push(raw.get_u16());
                }
                Ok(Frame::VideoNack(seqs))
            }
            TYPE_VIDEO_PLI => {
                ensure!(raw.len() == 4, t!("error.wire.pli"));
                Ok(Frame::VideoPli {
                    last_good_frame_id: raw.get_u32(),
                })
            }
            TYPE_VIDEO_ACK => {
                ensure!(raw.len() == 16, t!("error.wire.video_ack"));
                Ok(Frame::VideoAck {
                    highest_seq: raw.get_u32(),
                    total_lost: raw.get_u32(),
                    rtt_us: raw.get_u32(),
                    recv_rate_kbps: raw.get_u32(),
                })
            }
            TYPE_VIDEO_SETTINGS => Ok(Frame::VideoSettings(serde_json::from_slice(&raw)?)),
            TYPE_VIDEO_REPORT => Ok(Frame::VideoReport(serde_json::from_slice(&raw)?)),
            TYPE_SOUND => {
                ensure!(raw.len() >= 4, t!("error.wire.sound"));
                let seq = raw.get_u32();
                let mut pieces = Vec::with_capacity(MAX_PIECES);
                while !raw.is_empty() {
                    let fits = pieces.len() < MAX_PIECES && raw.len() >= 2;
                    let len = if fits { raw.get_u16().into() } else { 0 };
                    ensure!(
                        (1..=MAX_PIECE).contains(&len) && len <= raw.len(),
                        t!("error.wire.sound")
                    );
                    pieces.push(raw.split_to(len));
                }
                Ok(Frame::Sound(Packet { seq, pieces }))
            }
            TYPE_INPUT => {
                ensure!(raw.len() >= 18, t!("error.wire.input_short"));
                let flags = raw.get_u8();
                let order = raw.get_u64();
                let sent_ts_us = raw.get_u64();
                let kind = raw.get_u8();
                let input = match kind {
                    0 => {
                        ensure!(raw.len() == 8, t!("error.wire.move"));
                        Input::Move {
                            x: raw.get_u16(),
                            y: raw.get_u16(),
                            seq: raw.get_u32(),
                        }
                    }
                    1 => {
                        ensure!(raw.len() == 10, t!("error.wire.button"));
                        let x = raw.get_u16();
                        let y = raw.get_u16();
                        let seq = raw.get_u32();
                        let button = raw.get_u8();
                        let down = raw.get_u8();
                        ensure!(down <= 1, t!("error.wire.button_state"));
                        Input::Button {
                            x,
                            y,
                            seq,
                            button,
                            down: down == 1,
                        }
                    }
                    2 => {
                        ensure!(raw.len() == 4, t!("error.wire.wheel"));
                        Input::Wheel {
                            dx: raw.get_i16(),
                            dy: raw.get_i16(),
                        }
                    }
                    3 => {
                        ensure!(raw.len() == 12, t!("error.wire.wheel_at"));
                        Input::WheelAt {
                            x: raw.get_u16(),
                            y: raw.get_u16(),
                            seq: raw.get_u32(),
                            dx: raw.get_i16(),
                            dy: raw.get_i16(),
                        }
                    }
                    4 => {
                        ensure!(raw.len() >= 3, t!("error.wire.key_length"));
                        let down = raw.get_u8();
                        let code_len = usize::from(raw.get_u8());
                        ensure!(
                            down <= 1 && (1..=32).contains(&code_len) && raw.len() == code_len,
                            t!("error.wire.key_content")
                        );
                        let code = std::str::from_utf8(&raw)?.to_owned();
                        Input::Key {
                            code,
                            down: down == 1,
                        }
                    }
                    5 => {
                        ensure!(raw.is_empty(), t!("error.wire.reset"));
                        Input::Reset
                    }
                    6 => {
                        ensure!(raw.len() == 12, t!("error.wire.move"));
                        Input::MoveBy {
                            x: raw.get_i32(),
                            y: raw.get_i32(),
                            seq: raw.get_u32(),
                        }
                    }
                    7 => {
                        ensure!(raw.len() == 14, t!("error.wire.button"));
                        let (x, y) = (raw.get_i32(), raw.get_i32());
                        let seq = raw.get_u32();
                        let button = raw.get_u8();
                        let down = raw.get_u8();
                        ensure!(down <= 1, t!("error.wire.button_state"));
                        Input::ButtonBy {
                            x,
                            y,
                            seq,
                            button,
                            down: down == 1,
                        }
                    }
                    _ => bail!(t!("error.wire.input_type")),
                };
                Ok(Frame::Input(InputFrame {
                    flags,
                    order,
                    sent_ts_us,
                    input,
                }))
            }
            TYPE_INPUT_ACK => {
                ensure!(raw.len() == 16, t!("error.wire.input_ack"));
                Ok(Frame::InputAck {
                    ack_order: raw.get_u64(),
                    echo_ts_us: raw.get_u64(),
                })
            }
            TYPE_GAMEPADS => Ok(Frame::Gamepads(serde_json::from_slice(&raw)?)),
            TYPE_RUMBLE => Ok(Frame::Rumble(serde_json::from_slice(&raw)?)),
            TYPE_STREAM_DATA => {
                ensure!(raw.len() >= 13, t!("error.wire.stream_short"));
                let msg_seq = raw.get_u32();
                let offset = raw.get_u32();
                let msg_len = raw.get_u32();
                let flags = raw.get_u8();
                ensure!(
                    msg_len <= MAX_STREAM_MSG_LEN && raw.len() <= MAX_STREAM_PAYLOAD,
                    t!("error.wire.stream_part_length")
                );
                if msg_len == 0 {
                    ensure!(offset == 0 && raw.is_empty(), t!("error.wire.empty_part"));
                } else {
                    ensure!(
                        !raw.is_empty()
                            && offset
                                .checked_add(raw.len() as u32)
                                .is_some_and(|e| e <= msg_len),
                        t!("error.wire.stream_part_range")
                    );
                }
                Ok(Frame::StreamData(StreamData {
                    msg_seq,
                    offset,
                    msg_len,
                    flags,
                    payload: raw,
                }))
            }
            TYPE_STREAM_ACK => {
                ensure!(raw.len() >= 13, t!("error.wire.stream_ack_short"));
                let cum_msg_seq = raw.get_u32();
                let next_offset = raw.get_u32();
                let window_bytes = raw.get_u32();
                let count = usize::from(raw.get_u8());
                ensure!(
                    count <= MAX_SACKS && raw.len() == count * 6,
                    t!("error.wire.stream_ack_length")
                );
                let mut sacks = Vec::with_capacity(count);
                for _ in 0..count {
                    sacks.push((raw.get_u32(), raw.get_u16()));
                }
                Ok(Frame::StreamAck(StreamAck {
                    cum_msg_seq,
                    next_offset,
                    window_bytes,
                    sacks,
                }))
            }
            _ => bail!(t!("error.wire.frame_type")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gamepads::{Gamepad, MAX_GAMEPADS},
        video_settings::MAX_SCREENS,
    };

    fn parity() -> VideoParity {
        VideoParity {
            frame_id: 42,
            first_seq: 65520,
            first_idx: 64,
            group_count: 64,
            row: 9,
            flags: VIDEO_FLAG_IDR,
            last_len: 7,
            frag_count: 128,
            capture_ts_us: 999_999,
            parity: Bytes::from(vec![0x55; MAX_VIDEO_PAYLOAD]),
        }
    }

    #[test]
    fn parity_that_does_not_fit_its_picture_is_refused() {
        let wrong: [fn(&mut VideoParity); 6] = [
            |p| p.group_count = 0,
            |p| p.group_count = 65,
            |p| p.row = 191,
            |p| p.first_idx = 65,
            |p| p.last_len = 0,
            |p| p.last_len = MAX_VIDEO_PAYLOAD as u16 + 1,
        ];
        for change in wrong {
            let mut parity = parity();
            change(&mut parity);
            assert!(!parity.is_valid(), "{parity:?}");
        }
        assert!(parity().is_valid());
    }

    #[test]
    fn all_inner_frames_round_trip_within_mtu_and_reject_malformed_bytes() {
        let frames = vec![
            Frame::Ping {
                probe_id: 7,
                sent_ts_us: 123_456,
                path_tag: 1,
            },
            Frame::Pong {
                probe_id: 7,
                echo_ts_us: 123_456,
                path_tag: 1,
            },
            Frame::VideoFrag(VideoFrag {
                frame_id: 42,
                seq: 65535,
                frag_idx: 3,
                frag_count: 10,
                flags: VIDEO_FLAG_IDR | VIDEO_FLAG_LAST,
                capture_ts_us: 999_999,
                payload: Bytes::from(vec![0xAA; MAX_VIDEO_PAYLOAD]),
            }),
            Frame::VideoParity(parity()),
            Frame::VideoNack((0..MAX_NACK_SEQS as u16).collect()),
            Frame::VideoPli {
                last_good_frame_id: 41,
            },
            Frame::VideoAck {
                highest_seq: 123456,
                total_lost: 3,
                rtt_us: 1200,
                recv_rate_kbps: 15_000,
            },
            Frame::VideoSettings(VideoSettings {
                revision: u32::MAX,
                fps: Some(120),
                mbps: Some(100),
                lines: Some(1080),
                screen: Some((2560, 1440)),
                sound: true,
            }),
            Frame::VideoReport(VideoReport {
                revision: u32::MAX,
                codec: "H.264".into(),
                encoder: "OpenH264".into(),
                encode_ms: 1234.567,
                delay_ms: 1234.567,
                fps: 120,
                mbps: 100,
                picture: (4096, 2304),
                screen: (4096, 2304),
                screens: vec![(4096, 2304); MAX_SCREENS],
                full_mouse: false,
                gamepads: false,
                pointer_hidden: Some(false),
                sound: false,
            }),
            Frame::Input(InputFrame {
                flags: INPUT_FLAG_BARRIER,
                order: 5,
                sent_ts_us: 555,
                input: Input::Move {
                    x: 100,
                    y: 200,
                    seq: 9,
                },
            }),
            Frame::Input(InputFrame {
                flags: INPUT_FLAG_ORDERED,
                order: 6,
                sent_ts_us: 556,
                input: Input::Button {
                    x: 10,
                    y: 20,
                    seq: 10,
                    button: 2,
                    down: true,
                },
            }),
            Frame::Input(InputFrame {
                flags: INPUT_FLAG_ORDERED,
                order: 7,
                sent_ts_us: 557,
                input: Input::Wheel { dx: -2, dy: 3 },
            }),
            Frame::Input(InputFrame {
                flags: INPUT_FLAG_ORDERED,
                order: 8,
                sent_ts_us: 558,
                input: Input::WheelAt {
                    x: 50,
                    y: 60,
                    seq: 11,
                    dx: 1,
                    dy: -4,
                },
            }),
            Frame::Input(InputFrame {
                flags: INPUT_FLAG_ORDERED,
                order: 8,
                sent_ts_us: 558,
                input: Input::ButtonBy {
                    x: -70_000,
                    y: 70_000,
                    seq: 12,
                    button: 1,
                    down: true,
                },
            }),
            Frame::Input(InputFrame {
                flags: INPUT_FLAG_BARRIER,
                order: 8,
                sent_ts_us: 558,
                input: Input::MoveBy {
                    x: i32::MIN,
                    y: i32::MAX,
                    seq: 13,
                },
            }),
            Frame::Input(InputFrame {
                flags: INPUT_FLAG_ORDERED,
                order: 9,
                sent_ts_us: 559,
                input: Input::Key {
                    code: "ControlLeft".into(),
                    down: false,
                },
            }),
            Frame::Input(InputFrame {
                flags: INPUT_FLAG_ORDERED,
                order: 10,
                sent_ts_us: 560,
                input: Input::Reset,
            }),
            Frame::InputAck {
                ack_order: 10,
                echo_ts_us: 560,
            },
            Frame::Gamepads(Gamepads {
                seq: u32::MAX,
                pads: [Some(Gamepad {
                    buttons: 0x1_ffff,
                    sticks: [i16::MIN; 4],
                    triggers: [255; 2],
                }); MAX_GAMEPADS],
            }),
            Frame::Rumble(Rumble {
                motors: [[255; 2]; MAX_GAMEPADS],
            }),
            Frame::Sound(Packet {
                seq: 5,
                pieces: vec![Bytes::from(vec![7; MAX_PIECE]); MAX_PIECES],
            }),
            Frame::StreamData(StreamData {
                msg_seq: 99,
                offset: 0,
                msg_len: MAX_STREAM_MSG_LEN,
                flags: STREAM_FLAG_TEXT | STREAM_FLAG_FIN,
                payload: Bytes::from(vec![0x33; MAX_STREAM_PAYLOAD]),
            }),
            Frame::StreamAck(StreamAck {
                cum_msg_seq: 99,
                next_offset: 1152,
                window_bytes: 65536,
                sacks: vec![(2304, 1152); MAX_SACKS],
            }),
        ];

        for frame in frames {
            let encoded = frame.encode().unwrap();
            assert!(
                encoded.len() <= MAX_PLAINTEXT,
                "exceeded MTU: {}",
                encoded.len()
            );
            let decoded = Frame::decode(encoded.clone()).unwrap();
            assert_eq!(decoded.encode().unwrap(), encoded);
        }

        // Numbers that are cut off, a piece without an end, an empty one, and too many.
        let piece = [0, 1, 9];
        let many = piece.repeat(MAX_PIECES + 1);
        for wrong in [&[0, 0][..], &[0, 9, 1], &[0, 0], &[0], &many] {
            let whole = [&[TYPE_SOUND, 0, 0, 0, 1], wrong].concat();
            assert!(Frame::decode(whole.into()).is_err(), "{wrong:?}");
        }
        assert!(Frame::decode(Bytes::from_static(&[TYPE_SOUND, 0])).is_err());
        assert!(Frame::decode(Bytes::new()).is_err());
        assert!(Frame::decode(Bytes::from_static(&[0xFF])).is_err());
        assert!(Frame::decode(Bytes::from_static(&[TYPE_VIDEO_NACK, 0])).is_err());
    }
}
