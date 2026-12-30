//! A STUN and TURN client written apart from the server's codec, so that it checks that codec.

use hmac::{Hmac, Mac};
use md5::{Digest as _, Md5};
use raydesk_server::relay::TurnCredential;
use sha1::Sha1;
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UdpSocket},
    time::timeout,
};

pub const MAGIC_COOKIE: u32 = 0x2112_A442;
pub const FINGERPRINT_XOR: u32 = 0x5354_554E;
pub const BINDING_REQUEST: u16 = 0x0001;
pub const BINDING_SUCCESS: u16 = 0x0101;
pub const ALLOCATE_REQUEST: u16 = 0x0003;
pub const ALLOCATE_SUCCESS: u16 = 0x0103;
pub const ALLOCATE_ERROR: u16 = 0x0113;
pub const REFRESH_REQUEST: u16 = 0x0004;
pub const REFRESH_SUCCESS: u16 = 0x0104;
pub const CREATE_PERM_REQUEST: u16 = 0x0008;
pub const CREATE_PERM_SUCCESS: u16 = 0x0108;
pub const CREATE_PERM_ERROR: u16 = 0x0118;
pub const CHANNEL_BIND_REQUEST: u16 = 0x0009;
pub const CHANNEL_BIND_SUCCESS: u16 = 0x0109;
pub const CHANNEL_BIND_ERROR: u16 = 0x0119;
pub const REFRESH_ERROR: u16 = 0x0114;
pub const SEND_INDICATION: u16 = 0x0016;
pub const DATA_INDICATION: u16 = 0x0017;
pub const ATTR_USERNAME: u16 = 0x0006;
pub const ATTR_MESSAGE_INTEGRITY: u16 = 0x0008;
pub const ATTR_ERROR_CODE: u16 = 0x0009;
pub const ATTR_CHANNEL_NUMBER: u16 = 0x000C;
pub const ATTR_LIFETIME: u16 = 0x000D;
pub const ATTR_XOR_PEER_ADDRESS: u16 = 0x0012;
pub const ATTR_DATA: u16 = 0x0013;
pub const ATTR_REALM: u16 = 0x0014;
pub const ATTR_NONCE: u16 = 0x0015;
pub const ATTR_XOR_RELAYED_ADDRESS: u16 = 0x0016;
pub const ATTR_REQUESTED_TRANSPORT: u16 = 0x0019;
pub const ATTR_XOR_MAPPED_ADDRESS: u16 = 0x0020;
pub const ATTR_FINGERPRINT: u16 = 0x8028;

#[derive(Debug)]
pub struct StunPacket {
    pub msg_type: u16,
    pub tx_id: [u8; 12],
    pub attrs: Vec<(u16, Vec<u8>)>,
    pub raw: Vec<u8>,
}

impl StunPacket {
    pub fn attr(&self, kind: u16) -> Option<&[u8]> {
        self.attrs
            .iter()
            .find(|(k, _)| *k == kind)
            .map(|(_, v)| v.as_slice())
    }

    pub fn error_code(&self) -> Option<u16> {
        let raw = self.attr(ATTR_ERROR_CODE)?;
        if raw.len() < 4 {
            return None;
        }
        Some(u16::from(raw[2] & 0x07) * 100 + u16::from(raw[3]))
    }

    pub fn xor_addr(&self, kind: u16) -> Option<SocketAddr> {
        let raw = self.attr(kind)?;
        if raw.len() < 8 || raw[1] != 0x01 {
            return None;
        }
        let port = u16::from_be_bytes([raw[2], raw[3]]) ^ ((MAGIC_COOKIE >> 16) as u16);
        let ip = u32::from_be_bytes([raw[4], raw[5], raw[6], raw[7]]) ^ MAGIC_COOKIE;
        Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(ip)), port))
    }

    pub fn verify_fingerprint(&self) -> bool {
        if self.raw.len() < 28 {
            return false;
        }
        let fp_off = self.raw.len() - 8;
        if u16::from_be_bytes([self.raw[fp_off], self.raw[fp_off + 1]]) != ATTR_FINGERPRINT {
            return false;
        }
        let expected = u32::from_be_bytes(self.raw[fp_off + 4..fp_off + 8].try_into().unwrap());
        let actual = crc32fast::hash(&self.raw[..fp_off]) ^ FINGERPRINT_XOR;
        expected == actual
    }
}

pub fn parse_stun(raw: &[u8]) -> StunPacket {
    assert!(raw.len() >= 20, "short stun packet");
    let msg_type = u16::from_be_bytes([raw[0], raw[1]]);
    let msg_len = u16::from_be_bytes([raw[2], raw[3]]) as usize;
    assert_eq!(
        u32::from_be_bytes(raw[4..8].try_into().unwrap()),
        MAGIC_COOKIE
    );
    assert_eq!(raw.len(), 20 + msg_len);
    let tx_id: [u8; 12] = raw[8..20].try_into().unwrap();
    let mut attrs = Vec::new();
    let mut off = 20;
    while off + 4 <= raw.len() {
        let kind = u16::from_be_bytes([raw[off], raw[off + 1]]);
        let len = u16::from_be_bytes([raw[off + 2], raw[off + 3]]) as usize;
        attrs.push((kind, raw[off + 4..off + 4 + len].to_vec()));
        off += 4 + ((len + 3) & !3);
    }
    StunPacket {
        msg_type,
        tx_id,
        attrs,
        raw: raw.to_vec(),
    }
}

pub fn append_attr(buf: &mut Vec<u8>, kind: u16, value: &[u8]) {
    buf.extend_from_slice(&kind.to_be_bytes());
    buf.extend_from_slice(&(value.len() as u16).to_be_bytes());
    buf.extend_from_slice(value);
    let pad = (4 - (value.len() & 3)) & 3;
    buf.extend(std::iter::repeat_n(0u8, pad));
}

pub fn encode_xor_v4(addr: SocketAddr) -> [u8; 8] {
    let IpAddr::V4(ip) = addr.ip() else {
        panic!("ipv4 only in helper");
    };
    let port = addr.port() ^ ((MAGIC_COOKIE >> 16) as u16);
    let ip_x = u32::from(ip) ^ MAGIC_COOKIE;
    let mut out = [0u8; 8];
    out[1] = 0x01;
    out[2..4].copy_from_slice(&port.to_be_bytes());
    out[4..8].copy_from_slice(&ip_x.to_be_bytes());
    out
}

pub fn build_stun(
    msg_type: u16,
    tx_id: [u8; 12],
    attrs: &[(u16, Vec<u8>)],
    auth: Option<(&TurnCredential, &str, &str)>,
    fingerprint: bool,
) -> Vec<u8> {
    let mut buf = Vec::with_capacity(128);
    buf.extend_from_slice(&msg_type.to_be_bytes());
    buf.extend_from_slice(&0u16.to_be_bytes());
    buf.extend_from_slice(&MAGIC_COOKIE.to_be_bytes());
    buf.extend_from_slice(&tx_id);
    for (kind, value) in attrs {
        append_attr(&mut buf, *kind, value);
    }
    if let Some((cred, realm, nonce)) = auth {
        append_attr(&mut buf, ATTR_USERNAME, cred.username.as_bytes());
        append_attr(&mut buf, ATTR_REALM, realm.as_bytes());
        append_attr(&mut buf, ATTR_NONCE, nonce.as_bytes());
        let adj_len = ((buf.len() - 20) + 24) as u16;
        buf[2..4].copy_from_slice(&adj_len.to_be_bytes());
        let ha1: [u8; 16] =
            Md5::digest(format!("{}:{realm}:{}", cred.username, cred.password)).into();
        let mut mac = Hmac::<Sha1>::new_from_slice(&ha1).unwrap();
        mac.update(&buf);
        let tag = mac.finalize().into_bytes();
        append_attr(&mut buf, ATTR_MESSAGE_INTEGRITY, &tag);
    }
    if fingerprint {
        let len = ((buf.len() - 20) + 8) as u16;
        buf[2..4].copy_from_slice(&len.to_be_bytes());
        let crc = crc32fast::hash(&buf) ^ FINGERPRINT_XOR;
        append_attr(&mut buf, ATTR_FINGERPRINT, &crc.to_be_bytes());
    } else {
        let len = (buf.len() - 20) as u16;
        buf[2..4].copy_from_slice(&len.to_be_bytes());
    }
    buf
}

pub async fn udp_exchange(sock: &UdpSocket, to: SocketAddr, req: &[u8]) -> StunPacket {
    sock.send_to(req, to).await.unwrap();
    let mut buf = [0u8; 2048];
    let (n, _) = timeout(Duration::from_secs(2), sock.recv_from(&mut buf))
        .await
        .expect("udp response timeout")
        .unwrap();
    parse_stun(&buf[..n])
}

pub async fn tcp_read_turn_frame(stream: &mut TcpStream) -> Vec<u8> {
    let mut head = [0u8; 4];
    timeout(Duration::from_secs(2), stream.read_exact(&mut head))
        .await
        .expect("tcp head timeout")
        .unwrap();
    if head[0] <= 0x03 {
        let len = u16::from_be_bytes([head[2], head[3]]) as usize;
        let mut full = vec![0u8; 20 + len];
        full[..4].copy_from_slice(&head);
        timeout(Duration::from_secs(2), stream.read_exact(&mut full[4..]))
            .await
            .expect("tcp stun body timeout")
            .unwrap();
        full
    } else {
        let data_len = u16::from_be_bytes([head[2], head[3]]) as usize;
        let padded = (data_len + 3) & !3;
        let mut full = vec![0u8; 4 + padded];
        full[..4].copy_from_slice(&head);
        timeout(Duration::from_secs(2), stream.read_exact(&mut full[4..]))
            .await
            .expect("tcp channeldata body timeout")
            .unwrap();
        full.truncate(4 + data_len);
        full
    }
}

pub async fn tcp_exchange(stream: &mut TcpStream, req: &[u8]) -> StunPacket {
    stream.write_all(req).await.unwrap();
    parse_stun(&tcp_read_turn_frame(stream).await)
}

type Allocated = (SocketAddr, String, String);

/// Allocates after answering the relay's challenge. Returns the relayed address, realm and nonce.
pub async fn udp_allocate(sock: &UdpSocket, relay: SocketAddr, cred: &TurnCredential) -> Allocated {
    allocate(cred, async |req| udp_exchange(sock, relay, &req).await).await
}

pub async fn tcp_allocate(stream: &mut TcpStream, cred: &TurnCredential) -> Allocated {
    allocate(cred, async |req| tcp_exchange(stream, &req).await).await
}

async fn allocate(
    cred: &TurnCredential,
    mut exchange: impl AsyncFnMut(Vec<u8>) -> StunPacket,
) -> Allocated {
    let tx1 = [1u8; 12];
    let req1 = build_stun(
        ALLOCATE_REQUEST,
        tx1,
        &[(ATTR_REQUESTED_TRANSPORT, vec![17, 0, 0, 0])],
        None,
        true,
    );
    let resp1 = exchange(req1).await;
    assert_eq!(resp1.msg_type, ALLOCATE_ERROR);
    assert_eq!(resp1.error_code(), Some(401));
    assert!(resp1.verify_fingerprint());
    let realm = std::str::from_utf8(resp1.attr(ATTR_REALM).unwrap())
        .unwrap()
        .to_owned();
    let nonce = std::str::from_utf8(resp1.attr(ATTR_NONCE).unwrap())
        .unwrap()
        .to_owned();

    let tx2 = [2u8; 12];
    let req2 = build_stun(
        ALLOCATE_REQUEST,
        tx2,
        &[(ATTR_REQUESTED_TRANSPORT, vec![17, 0, 0, 0])],
        Some((cred, &realm, &nonce)),
        true,
    );
    let resp2 = exchange(req2).await;
    assert_eq!(resp2.msg_type, ALLOCATE_SUCCESS);
    assert!(resp2.verify_fingerprint());
    let relayed = resp2.xor_addr(ATTR_XOR_RELAYED_ADDRESS).unwrap();
    (relayed, realm, nonce)
}
