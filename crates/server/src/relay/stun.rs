//! STUN and TURN messages as bytes: parsing requests, building replies and framing relayed data.

use super::random_bytes;
use bytes::{BufMut, Bytes, BytesMut};
use hmac::{Hmac, Mac};
use sha1::Sha1;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};

const MAGIC_COOKIE: u32 = 0x2112_A442;
const FINGERPRINT_XOR: u32 = 0x5354_554E;

pub(super) const BINDING_REQUEST: u16 = 0x0001;
pub(super) const ALLOCATE_REQUEST: u16 = 0x0003;
pub(super) const REFRESH_REQUEST: u16 = 0x0004;
pub(super) const CREATE_PERM_REQUEST: u16 = 0x0008;
pub(super) const CHANNEL_BIND_REQUEST: u16 = 0x0009;
pub(super) const SEND_INDICATION: u16 = 0x0016;
const DATA_INDICATION: u16 = 0x0017;
/// Added to a request's type to answer it.
const SUCCESS_CLASS: u16 = 0x0100;
const ERROR_CLASS: u16 = 0x0110;

pub(super) const ATTR_USERNAME: u16 = 0x0006;
const ATTR_MESSAGE_INTEGRITY: u16 = 0x0008;
pub(super) const ATTR_ERROR_CODE: u16 = 0x0009;
pub(super) const ATTR_UNKNOWN_ATTRIBUTES: u16 = 0x000A;
pub(super) const ATTR_CHANNEL_NUMBER: u16 = 0x000C;
pub(super) const ATTR_LIFETIME: u16 = 0x000D;
pub(super) const ATTR_XOR_PEER_ADDRESS: u16 = 0x0012;
pub(super) const ATTR_DATA: u16 = 0x0013;
pub(super) const ATTR_REALM: u16 = 0x0014;
pub(super) const ATTR_NONCE: u16 = 0x0015;
pub(super) const ATTR_XOR_RELAYED_ADDRESS: u16 = 0x0016;
const ATTR_REQUESTED_ADDRESS_FAMILY: u16 = 0x0017;
const ATTR_EVEN_PORT: u16 = 0x0018;
pub(super) const ATTR_REQUESTED_TRANSPORT: u16 = 0x0019;
const ATTR_DONT_FRAGMENT: u16 = 0x001A;
pub(super) const ATTR_XOR_MAPPED_ADDRESS: u16 = 0x0020;
const ATTR_RESERVATION_TOKEN: u16 = 0x0022;
const ATTR_PRIORITY: u16 = 0x0024;
const ATTR_USE_CANDIDATE: u16 = 0x0025;
const ATTR_FINGERPRINT: u16 = 0x8028;

pub(super) struct ParsedStun<'a> {
    raw: &'a [u8],
    pub(super) msg_type: u16,
    pub(super) tx_id: [u8; 12],
    pub(super) username: Option<&'a str>,
    pub(super) realm: Option<&'a str>,
    pub(super) nonce: Option<&'a str>,
    /// Offset and value of MESSAGE-INTEGRITY.
    pub(super) integrity: Option<(usize, [u8; 20])>,
    pub(super) requested_transport: Option<u8>,
    pub(super) requested_addr_family: Option<u8>,
    pub(super) lifetime: Option<u32>,
    pub(super) channel_number: Option<u16>,
    pub(super) peer_addrs: Vec<SocketAddr>,
    pub(super) data: Option<&'a [u8]>,
    pub(super) unsupported_even_port: bool,
    pub(super) unknown_required: Vec<u16>,
}

impl ParsedStun<'_> {
    pub(super) fn is_signed_with(&self, ha1: &[u8; 16]) -> bool {
        let Some((offset, tag)) = &self.integrity else {
            return false;
        };
        let adj_len = ((offset - 20) + 24) as u16;
        let mut mac = Hmac::<Sha1>::new_from_slice(ha1).unwrap();
        mac.update(&self.raw[..2]);
        mac.update(&adj_len.to_be_bytes());
        mac.update(&self.raw[4..*offset]);
        mac.verify_slice(tag).is_ok()
    }

    pub(super) fn success(&self) -> StunBuilder {
        StunBuilder::new(self.msg_type | SUCCESS_CLASS, self.tx_id)
    }

    pub(super) fn error(&self, code: u16, reason: &str) -> StunBuilder {
        let mut b = StunBuilder::new(self.msg_type | ERROR_CLASS, self.tx_id);
        b.error_code(code, reason);
        b
    }
}

pub(super) fn parse_stun(raw: &[u8]) -> Option<ParsedStun<'_>> {
    if raw.len() < 20 || (raw[0] & 0xC0) != 0 {
        return None;
    }
    let msg_type = u16::from_be_bytes([raw[0], raw[1]]);
    let msg_len = u16::from_be_bytes([raw[2], raw[3]]) as usize;
    if (msg_len & 3) != 0 || raw.len() != 20 + msg_len {
        return None;
    }
    if u32::from_be_bytes(raw[4..8].try_into().ok()?) != MAGIC_COOKIE {
        return None;
    }
    let tx_id: [u8; 12] = raw[8..20].try_into().ok()?;
    let mut parsed = ParsedStun {
        raw,
        msg_type,
        tx_id,
        username: None,
        realm: None,
        nonce: None,
        integrity: None,
        requested_transport: None,
        requested_addr_family: None,
        lifetime: None,
        channel_number: None,
        peer_addrs: Vec::new(),
        data: None,
        unsupported_even_port: false,
        unknown_required: Vec::new(),
    };

    let mut off = 20usize;
    while off < raw.len() {
        if off + 4 > raw.len() {
            return None;
        }
        let kind = u16::from_be_bytes([raw[off], raw[off + 1]]);
        let len = u16::from_be_bytes([raw[off + 2], raw[off + 3]]) as usize;
        let padded = (len + 3) & !3;
        if off + 4 + padded > raw.len() {
            return None;
        }
        let val = &raw[off + 4..off + 4 + len];
        if kind == ATTR_FINGERPRINT {
            if len != 4 {
                return None;
            }
            let expected = u32::from_be_bytes(val.try_into().ok()?);
            let actual = crc32fast::hash(&raw[..off]) ^ FINGERPRINT_XOR;
            if expected != actual {
                return None;
            }
        } else if parsed.integrity.is_none() {
            match kind {
                ATTR_USERNAME => parsed.username = std::str::from_utf8(val).ok(),
                ATTR_REALM => parsed.realm = std::str::from_utf8(val).ok(),
                ATTR_NONCE => parsed.nonce = std::str::from_utf8(val).ok(),
                ATTR_MESSAGE_INTEGRITY => {
                    if len != 20 {
                        return None;
                    }
                    parsed.integrity = Some((off, val.try_into().ok()?));
                }
                ATTR_REQUESTED_TRANSPORT => {
                    if len != 4 {
                        return None;
                    }
                    parsed.requested_transport = Some(val[0]);
                }
                ATTR_REQUESTED_ADDRESS_FAMILY => {
                    if len != 4 {
                        return None;
                    }
                    parsed.requested_addr_family = Some(val[0]);
                }
                ATTR_LIFETIME => {
                    if len != 4 {
                        return None;
                    }
                    parsed.lifetime = Some(u32::from_be_bytes(val.try_into().ok()?));
                }
                ATTR_CHANNEL_NUMBER => {
                    if len != 4 || val[2] != 0 || val[3] != 0 {
                        return None;
                    }
                    parsed.channel_number = Some(u16::from_be_bytes([val[0], val[1]]));
                }
                ATTR_XOR_PEER_ADDRESS => {
                    parsed.peer_addrs.push(decode_xor_addr(val, &tx_id)?);
                }
                ATTR_DATA => parsed.data = Some(val),
                ATTR_EVEN_PORT | ATTR_RESERVATION_TOKEN => parsed.unsupported_even_port = true,
                ATTR_DONT_FRAGMENT | ATTR_PRIORITY | ATTR_USE_CANDIDATE => {}
                k if k < 0x8000 => parsed.unknown_required.push(k),
                _ => {}
            }
        }
        off += 4 + padded;
    }
    Some(parsed)
}

fn decode_xor_addr(val: &[u8], tx_id: &[u8; 12]) -> Option<SocketAddr> {
    if val.len() < 4 {
        return None;
    }
    let port = u16::from_be_bytes([val[2], val[3]]) ^ ((MAGIC_COOKIE >> 16) as u16);
    match val[1] {
        0x01 if val.len() == 8 => {
            let ip = u32::from_be_bytes(val[4..8].try_into().ok()?) ^ MAGIC_COOKIE;
            Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(ip)), port))
        }
        0x02 if val.len() == 20 => {
            let mut mask = [0u8; 16];
            mask[..4].copy_from_slice(&MAGIC_COOKIE.to_be_bytes());
            mask[4..16].copy_from_slice(tx_id);
            let mut octets = [0u8; 16];
            for i in 0..16 {
                octets[i] = val[4 + i] ^ mask[i];
            }
            Some(SocketAddr::new(IpAddr::V6(octets.into()), port))
        }
        _ => None,
    }
}

pub(super) struct StunBuilder {
    buf: BytesMut,
}

impl StunBuilder {
    pub(super) fn new(msg_type: u16, tx_id: [u8; 12]) -> Self {
        let mut buf = BytesMut::with_capacity(128);
        buf.put_u16(msg_type);
        buf.put_u16(0);
        buf.put_u32(MAGIC_COOKIE);
        buf.put_slice(&tx_id);
        Self { buf }
    }

    pub(super) fn attr(&mut self, kind: u16, value: &[u8]) {
        self.buf.put_u16(kind);
        self.buf.put_u16(value.len() as u16);
        self.buf.put_slice(value);
        let pad = (4 - (value.len() & 3)) & 3;
        for _ in 0..pad {
            self.buf.put_u8(0);
        }
    }

    pub(super) fn xor_addr(&mut self, kind: u16, addr: SocketAddr) {
        let xport = addr.port() ^ ((MAGIC_COOKIE >> 16) as u16);
        match addr.ip() {
            IpAddr::V4(v4) => {
                let mut val = [0u8; 8];
                val[1] = 0x01;
                val[2..4].copy_from_slice(&xport.to_be_bytes());
                val[4..8].copy_from_slice(&(u32::from(v4) ^ MAGIC_COOKIE).to_be_bytes());
                self.attr(kind, &val);
            }
            IpAddr::V6(v6) => {
                let mut val = [0u8; 20];
                val[1] = 0x02;
                val[2..4].copy_from_slice(&xport.to_be_bytes());
                // The mask is the magic cookie and the transaction id, just as the header has them.
                for (i, octet) in v6.octets().into_iter().enumerate() {
                    val[4 + i] = octet ^ self.buf[4 + i];
                }
                self.attr(kind, &val);
            }
        }
    }

    fn error_code(&mut self, code: u16, reason: &str) {
        let mut val = Vec::with_capacity(4 + reason.len());
        val.push(0);
        val.push(0);
        val.push((code / 100) as u8);
        val.push((code % 100) as u8);
        val.extend_from_slice(reason.as_bytes());
        self.attr(ATTR_ERROR_CODE, &val);
    }

    pub(super) fn finish(mut self, ha1: Option<&[u8; 16]>) -> Bytes {
        if let Some(key) = ha1 {
            let adj_len = ((self.buf.len() - 20) + 24) as u16;
            self.buf[2..4].copy_from_slice(&adj_len.to_be_bytes());
            let mut mac = Hmac::<Sha1>::new_from_slice(key).unwrap();
            mac.update(&self.buf);
            let tag = mac.finalize().into_bytes();
            self.attr(ATTR_MESSAGE_INTEGRITY, &tag);
        }
        let fp_len = ((self.buf.len() - 20) + 8) as u16;
        self.buf[2..4].copy_from_slice(&fp_len.to_be_bytes());
        let crc = crc32fast::hash(&self.buf) ^ FINGERPRINT_XOR;
        self.attr(ATTR_FINGERPRINT, &crc.to_be_bytes());
        self.buf.freeze()
    }

    fn finish_indication(mut self) -> Bytes {
        let len = (self.buf.len() - 20) as u16;
        self.buf[2..4].copy_from_slice(&len.to_be_bytes());
        self.buf.freeze()
    }
}

pub(super) fn encode_channel_data(channel: u16, payload: &[u8], padded: bool) -> Bytes {
    let pad = if padded {
        (4 - (payload.len() & 3)) & 3
    } else {
        0
    };
    let mut buf = BytesMut::with_capacity(4 + payload.len() + pad);
    buf.put_u16(channel);
    buf.put_u16(payload.len() as u16);
    buf.put_slice(payload);
    for _ in 0..pad {
        buf.put_u8(0);
    }
    buf.freeze()
}

pub(super) fn encode_data_indication(peer: SocketAddrV4, payload: &[u8]) -> Bytes {
    let mut b = StunBuilder::new(DATA_INDICATION, random_bytes());
    b.xor_addr(ATTR_XOR_PEER_ADDRESS, SocketAddr::V4(peer));
    b.attr(ATTR_DATA, payload);
    b.finish_indication()
}
