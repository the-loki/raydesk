//! Frames between a desktop client and the server's binary relay. Every frame is a
//! four-byte head (magic, opcode, body length) followed by the session id, one byte and
//! a payload.

const MAGIC: u8 = 0xD2;
const REGISTER: u8 = 0x01;
const REG_ACK: u8 = 0x02;
const FORWARD: u8 = 0x03;
const KEEPALIVE: u8 = 0x04;
const MAX_BODY_LEN: usize = 1320;

pub const HEAD_LEN: usize = 4;

/// One end of a control session, as numbered on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RelayRole {
    Host = 0,
    Viewer = 1,
}

impl RelayRole {
    pub fn opposite(self) -> Self {
        match self {
            Self::Host => Self::Viewer,
            Self::Viewer => Self::Host,
        }
    }

    fn from_byte(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Host),
            1 => Some(Self::Viewer),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayFrame<'a> {
    Register {
        session_id: [u8; 16],
        role: RelayRole,
        token: [u8; 32],
    },
    RegAck {
        session_id: [u8; 16],
        accepted: bool,
    },
    Forward {
        session_id: [u8; 16],
        /// Who sent the datagram.
        role: RelayRole,
        datagram: &'a [u8],
    },
    Keepalive {
        session_id: [u8; 16],
        role: RelayRole,
    },
}

impl<'a> RelayFrame<'a> {
    /// Whether a packet or stream starting with this byte speaks this protocol.
    pub fn starts_with(first: u8) -> bool {
        first == MAGIC
    }

    /// How many bytes follow a frame's head on a stream. None for anything else.
    pub fn body_len(head: [u8; HEAD_LEN]) -> Option<usize> {
        let len = usize::from(u16::from_be_bytes([head[2], head[3]]));
        (head[0] == MAGIC && len <= MAX_BODY_LEN).then_some(len)
    }

    pub fn encode(&self) -> Vec<u8> {
        let (opcode, session_id, byte, payload): (_, _, _, &[u8]) = match self {
            Self::Register {
                session_id,
                role,
                token,
            } => (REGISTER, session_id, *role as u8, token),
            Self::RegAck {
                session_id,
                accepted,
            } => (REG_ACK, session_id, u8::from(!accepted), &[]),
            Self::Forward {
                session_id,
                role,
                datagram,
            } => (FORWARD, session_id, *role as u8, datagram),
            Self::Keepalive { session_id, role } => (KEEPALIVE, session_id, *role as u8, &[]),
        };
        let [len_hi, len_lo] = ((17 + payload.len()) as u16).to_be_bytes();
        [
            &[MAGIC, opcode, len_hi, len_lo][..],
            session_id,
            &[byte],
            payload,
        ]
        .concat()
    }

    /// Decodes exactly one whole frame.
    pub fn decode(raw: &'a [u8]) -> Option<Self> {
        let (&head, body) = raw.split_first_chunk()?;
        if Self::body_len(head)? != body.len() {
            return None;
        }
        let (&session_id, [byte, payload @ ..]) = body.split_first_chunk()? else {
            return None;
        };
        let role = RelayRole::from_byte(*byte);
        match head[1] {
            REGISTER => Some(Self::Register {
                session_id,
                role: role?,
                token: payload.try_into().ok()?,
            }),
            REG_ACK if payload.is_empty() => Some(Self::RegAck {
                session_id,
                accepted: *byte == 0,
            }),
            FORWARD if !payload.is_empty() => Some(Self::Forward {
                session_id,
                role: role?,
                datagram: payload,
            }),
            KEEPALIVE if payload.is_empty() => Some(Self::Keepalive {
                session_id,
                role: role?,
            }),
            _ => None,
        }
    }
}
