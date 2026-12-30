use super::crypto::MAX_PLAINTEXT;
use crate::platform::Input;
use anyhow::{Result, bail, ensure};
use bytes::{Buf, BufMut, Bytes, BytesMut};

pub(crate) const MAX_VIDEO_PAYLOAD: usize = 1148;
pub(crate) const MAX_STREAM_PAYLOAD: usize = 1152;
pub(crate) const MAX_STREAM_MSG_LEN: u32 = crate::transfer::CHUNK as u32;
pub(crate) const MAX_NACK_SEQS: usize = 32;
pub(crate) const MAX_FEC_GROUP: u8 = 16;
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
const TYPE_VIDEO_FEC: u8 = 0x11;
const TYPE_VIDEO_NACK: u8 = 0x12;
const TYPE_VIDEO_PLI: u8 = 0x13;
const TYPE_VIDEO_ACK: u8 = 0x14;
const TYPE_INPUT: u8 = 0x20;
const TYPE_INPUT_ACK: u8 = 0x21;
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VideoFec {
    pub frame_id: u32,
    pub first_seq: u16,
    pub group_count: u8,
    pub flags: u8,
    pub len_xor: u16,
    pub frag_idx_xor: u16,
    pub frag_count: u16,
    pub capture_ts_us: u64,
    pub parity: Bytes,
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
    VideoFec(VideoFec),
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
    Input(InputFrame),
    InputAck {
        ack_order: u64,
        echo_ts_us: u64,
    },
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
                    "视频分片长度无效"
                );
                ensure!(
                    f.frag_count > 0 && f.frag_idx < f.frag_count,
                    "视频分片索引无效"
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
            Frame::VideoFec(f) => {
                ensure!(
                    (1..=MAX_FEC_GROUP).contains(&f.group_count)
                        && !f.parity.is_empty()
                        && f.parity.len() <= MAX_VIDEO_PAYLOAD
                        && f.frag_count > 0,
                    "视频纠错分片无效"
                );
                buf.reserve(23 + f.parity.len());
                buf.put_u8(TYPE_VIDEO_FEC);
                buf.put_u32(f.frame_id);
                buf.put_u16(f.first_seq);
                buf.put_u8(f.group_count);
                buf.put_u8(f.flags);
                buf.put_u16(f.len_xor);
                buf.put_u16(f.frag_idx_xor);
                buf.put_u16(f.frag_count);
                buf.put_u64(f.capture_ts_us);
                buf.put_slice(&f.parity);
            }
            Frame::VideoNack(seqs) => {
                ensure!(
                    !seqs.is_empty() && seqs.len() <= MAX_NACK_SEQS,
                    "NACK 数量无效"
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
                        ensure!((1..=32).contains(&bytes.len()), "按键编码长度无效");
                        buf.put_u8(4);
                        buf.put_u8(u8::from(*down));
                        buf.put_u8(bytes.len() as u8);
                        buf.put_slice(bytes);
                    }
                    Input::Reset => {
                        buf.put_u8(5);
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
            Frame::StreamData(s) => {
                ensure!(s.msg_len <= MAX_STREAM_MSG_LEN, "流消息过大");
                ensure!(s.payload.len() <= MAX_STREAM_PAYLOAD, "流分片过大");
                if s.msg_len == 0 {
                    ensure!(s.offset == 0 && s.payload.is_empty(), "空流消息偏移无效");
                } else {
                    ensure!(
                        !s.payload.is_empty()
                            && s.offset
                                .checked_add(s.payload.len() as u32)
                                .is_some_and(|e| e <= s.msg_len),
                        "流分片范围无效"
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
                ensure!(ack.sacks.len() <= MAX_SACKS, "SACK 数量超出限制");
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
        ensure!(buf.len() <= MAX_PLAINTEXT, "内部帧超出 MTU 上限");
        Ok(buf.freeze())
    }

    pub fn decode(mut raw: Bytes) -> Result<Self> {
        ensure!(!raw.is_empty() && raw.len() <= MAX_PLAINTEXT, "帧长度无效");
        let kind = raw.get_u8();
        match kind {
            TYPE_PING => {
                ensure!(raw.len() == 13, "Ping 长度无效");
                Ok(Frame::Ping {
                    probe_id: raw.get_u32(),
                    sent_ts_us: raw.get_u64(),
                    path_tag: raw.get_u8(),
                })
            }
            TYPE_PONG => {
                ensure!(raw.len() == 13, "Pong 长度无效");
                Ok(Frame::Pong {
                    probe_id: raw.get_u32(),
                    echo_ts_us: raw.get_u64(),
                    path_tag: raw.get_u8(),
                })
            }
            TYPE_VIDEO_FRAG => {
                ensure!(raw.len() > 19, "视频分片过短");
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
                    "视频分片参数无效"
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
            TYPE_VIDEO_FEC => {
                ensure!(raw.len() > 22, "纠错分片过短");
                let frame_id = raw.get_u32();
                let first_seq = raw.get_u16();
                let group_count = raw.get_u8();
                let flags = raw.get_u8();
                let len_xor = raw.get_u16();
                let frag_idx_xor = raw.get_u16();
                let frag_count = raw.get_u16();
                let capture_ts_us = raw.get_u64();
                ensure!(
                    (1..=MAX_FEC_GROUP).contains(&group_count)
                        && frag_count > 0
                        && !raw.is_empty()
                        && raw.len() <= MAX_VIDEO_PAYLOAD,
                    "纠错分片参数无效"
                );
                Ok(Frame::VideoFec(VideoFec {
                    frame_id,
                    first_seq,
                    group_count,
                    flags,
                    len_xor,
                    frag_idx_xor,
                    frag_count,
                    capture_ts_us,
                    parity: raw,
                }))
            }
            TYPE_VIDEO_NACK => {
                ensure!(!raw.is_empty(), "NACK 过短");
                let count = usize::from(raw.get_u8());
                ensure!(
                    (1..=MAX_NACK_SEQS).contains(&count) && raw.len() == count * 2,
                    "NACK 长度无效"
                );
                let mut seqs = Vec::with_capacity(count);
                for _ in 0..count {
                    seqs.push(raw.get_u16());
                }
                Ok(Frame::VideoNack(seqs))
            }
            TYPE_VIDEO_PLI => {
                ensure!(raw.len() == 4, "PLI 长度无效");
                Ok(Frame::VideoPli {
                    last_good_frame_id: raw.get_u32(),
                })
            }
            TYPE_VIDEO_ACK => {
                ensure!(raw.len() == 16, "VideoAck 长度无效");
                Ok(Frame::VideoAck {
                    highest_seq: raw.get_u32(),
                    total_lost: raw.get_u32(),
                    rtt_us: raw.get_u32(),
                    recv_rate_kbps: raw.get_u32(),
                })
            }
            TYPE_INPUT => {
                ensure!(raw.len() >= 18, "输入帧过短");
                let flags = raw.get_u8();
                let order = raw.get_u64();
                let sent_ts_us = raw.get_u64();
                let kind = raw.get_u8();
                let input = match kind {
                    0 => {
                        ensure!(raw.len() == 8, "Move 长度无效");
                        Input::Move {
                            x: raw.get_u16(),
                            y: raw.get_u16(),
                            seq: raw.get_u32(),
                        }
                    }
                    1 => {
                        ensure!(raw.len() == 10, "Button 长度无效");
                        let x = raw.get_u16();
                        let y = raw.get_u16();
                        let seq = raw.get_u32();
                        let button = raw.get_u8();
                        let down = raw.get_u8();
                        ensure!(down <= 1, "按键状态无效");
                        Input::Button {
                            x,
                            y,
                            seq,
                            button,
                            down: down == 1,
                        }
                    }
                    2 => {
                        ensure!(raw.len() == 4, "Wheel 长度无效");
                        Input::Wheel {
                            dx: raw.get_i16(),
                            dy: raw.get_i16(),
                        }
                    }
                    3 => {
                        ensure!(raw.len() == 12, "WheelAt 长度无效");
                        Input::WheelAt {
                            x: raw.get_u16(),
                            y: raw.get_u16(),
                            seq: raw.get_u32(),
                            dx: raw.get_i16(),
                            dy: raw.get_i16(),
                        }
                    }
                    4 => {
                        ensure!(raw.len() >= 3, "Key 长度无效");
                        let down = raw.get_u8();
                        let code_len = usize::from(raw.get_u8());
                        ensure!(
                            down <= 1 && (1..=32).contains(&code_len) && raw.len() == code_len,
                            "Key 内容无效"
                        );
                        let code = std::str::from_utf8(&raw)?.to_owned();
                        Input::Key {
                            code,
                            down: down == 1,
                        }
                    }
                    5 => {
                        ensure!(raw.is_empty(), "Reset 长度无效");
                        Input::Reset
                    }
                    _ => bail!("未知输入类型"),
                };
                Ok(Frame::Input(InputFrame {
                    flags,
                    order,
                    sent_ts_us,
                    input,
                }))
            }
            TYPE_INPUT_ACK => {
                ensure!(raw.len() == 16, "InputAck 长度无效");
                Ok(Frame::InputAck {
                    ack_order: raw.get_u64(),
                    echo_ts_us: raw.get_u64(),
                })
            }
            TYPE_STREAM_DATA => {
                ensure!(raw.len() >= 13, "流帧过短");
                let msg_seq = raw.get_u32();
                let offset = raw.get_u32();
                let msg_len = raw.get_u32();
                let flags = raw.get_u8();
                ensure!(
                    msg_len <= MAX_STREAM_MSG_LEN && raw.len() <= MAX_STREAM_PAYLOAD,
                    "流分片长度无效"
                );
                if msg_len == 0 {
                    ensure!(offset == 0 && raw.is_empty(), "空流分片无效");
                } else {
                    ensure!(
                        !raw.is_empty()
                            && offset
                                .checked_add(raw.len() as u32)
                                .is_some_and(|e| e <= msg_len),
                        "流分片越界"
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
                ensure!(raw.len() >= 13, "StreamAck 过短");
                let cum_msg_seq = raw.get_u32();
                let next_offset = raw.get_u32();
                let window_bytes = raw.get_u32();
                let count = usize::from(raw.get_u8());
                ensure!(
                    count <= MAX_SACKS && raw.len() == count * 6,
                    "StreamAck 长度无效"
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
            _ => bail!("未知内部帧类型"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eleven_inner_frames_round_trip_within_mtu_and_reject_malformed_bytes() {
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
            Frame::VideoFec(VideoFec {
                frame_id: 42,
                first_seq: 65520,
                group_count: MAX_FEC_GROUP,
                flags: VIDEO_FLAG_IDR,
                len_xor: 1024,
                frag_idx_xor: 7,
                frag_count: 16,
                capture_ts_us: 999_999,
                parity: Bytes::from(vec![0x55; MAX_VIDEO_PAYLOAD]),
            }),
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

        assert!(Frame::decode(Bytes::new()).is_err());
        assert!(Frame::decode(Bytes::from_static(&[0xFF])).is_err());
        assert!(Frame::decode(Bytes::from_static(&[TYPE_VIDEO_NACK, 0])).is_err());
    }
}
