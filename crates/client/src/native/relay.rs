use super::crypto::Role;
use anyhow::{Context, Result};
use bytes::{BufMut, Bytes, BytesMut};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::mpsc,
    time::timeout,
};
use tokio_util::task::AbortOnDropHandle;

pub(crate) const RELAY_MAGIC: u8 = 0xD2;
pub(crate) const RELAY_OP_REGISTER: u8 = 0x01;
pub(crate) const RELAY_OP_REG_ACK: u8 = 0x02;
pub(crate) const RELAY_OP_FORWARD: u8 = 0x03;
pub(crate) const RELAY_OP_KEEPALIVE: u8 = 0x04;
pub(crate) const MAX_RELAY_BODY: usize = 1320;

const STUN_BINDING_REQUEST: u16 = 0x0001;
const STUN_BINDING_SUCCESS: u16 = 0x0101;
const STUN_MAGIC_COOKIE: u32 = 0x2112_A442;
const STUN_FINGERPRINT_XOR: u32 = 0x5354_554E;
const STUN_ATTR_XOR_MAPPED: u16 = 0x0020;
const STUN_ATTR_FINGERPRINT: u16 = 0x8028;

pub(crate) fn encode_relay_register(session_id: &[u8; 16], role: Role, token: &[u8; 32]) -> Bytes {
    let mut buf = BytesMut::with_capacity(4 + 49);
    buf.put_u8(RELAY_MAGIC);
    buf.put_u8(RELAY_OP_REGISTER);
    buf.put_u16(49);
    buf.put_slice(session_id);
    buf.put_u8(role.as_byte());
    buf.put_slice(token);
    buf.freeze()
}

pub(crate) fn encode_relay_forward(session_id: &[u8; 16], role: Role, datagram: &[u8]) -> Bytes {
    let body_len = 17 + datagram.len();
    let mut buf = BytesMut::with_capacity(4 + body_len);
    buf.put_u8(RELAY_MAGIC);
    buf.put_u8(RELAY_OP_FORWARD);
    buf.put_u16(body_len as u16);
    buf.put_slice(session_id);
    buf.put_u8(role.as_byte());
    buf.put_slice(datagram);
    buf.freeze()
}

pub(crate) fn encode_relay_keepalive(session_id: &[u8; 16], role: Role) -> Bytes {
    let mut buf = BytesMut::with_capacity(4 + 17);
    buf.put_u8(RELAY_MAGIC);
    buf.put_u8(RELAY_OP_KEEPALIVE);
    buf.put_u16(17);
    buf.put_slice(session_id);
    buf.put_u8(role.as_byte());
    buf.freeze()
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RelayFrame<'a> {
    RegAck {
        session_id: [u8; 16],
        status: u8,
    },
    Forward {
        session_id: [u8; 16],
        sender_role: Role,
        datagram: &'a [u8],
    },
    Keepalive {
        session_id: [u8; 16],
        role: Role,
    },
}

pub(crate) fn decode_relay_frame(raw: &[u8]) -> Option<RelayFrame<'_>> {
    if raw.len() < 4 || raw[0] != RELAY_MAGIC {
        return None;
    }
    let op = raw[1];
    let len = u16::from_be_bytes([raw[2], raw[3]]) as usize;
    if len > MAX_RELAY_BODY || raw.len() != 4 + len {
        return None;
    }
    let body = &raw[4..];
    match op {
        RELAY_OP_REG_ACK if body.len() == 17 => Some(RelayFrame::RegAck {
            session_id: body[..16].try_into().ok()?,
            status: body[16],
        }),
        RELAY_OP_FORWARD if body.len() >= 18 => Some(RelayFrame::Forward {
            session_id: body[..16].try_into().ok()?,
            sender_role: Role::from_byte(body[16])?,
            datagram: &body[17..],
        }),
        RELAY_OP_KEEPALIVE if body.len() == 17 => Some(RelayFrame::Keepalive {
            session_id: body[..16].try_into().ok()?,
            role: Role::from_byte(body[16])?,
        }),
        _ => None,
    }
}

pub(crate) fn encode_stun_binding_request(tx_id: [u8; 12]) -> [u8; 20] {
    let mut out = [0u8; 20];
    out[0..2].copy_from_slice(&STUN_BINDING_REQUEST.to_be_bytes());
    out[4..8].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
    out[8..20].copy_from_slice(&tx_id);
    out
}

pub(crate) fn decode_stun_binding_response(
    raw: &[u8],
    expected_tx_id: &[u8; 12],
) -> Option<SocketAddr> {
    if raw.len() < 20 || (raw[0] & 0xC0) != 0 {
        return None;
    }
    let msg_type = u16::from_be_bytes([raw[0], raw[1]]);
    let msg_len = u16::from_be_bytes([raw[2], raw[3]]) as usize;
    if msg_type != STUN_BINDING_SUCCESS || (msg_len & 3) != 0 || raw.len() != 20 + msg_len {
        return None;
    }
    if u32::from_be_bytes(raw[4..8].try_into().ok()?) != STUN_MAGIC_COOKIE {
        return None;
    }
    if &raw[8..20] != expected_tx_id {
        return None;
    }

    let mut mapped = None;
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
        match kind {
            STUN_ATTR_FINGERPRINT => {
                if len != 4 {
                    return None;
                }
                let expected = u32::from_be_bytes(val.try_into().ok()?);
                let actual = crc32fast::hash(&raw[..off]) ^ STUN_FINGERPRINT_XOR;
                if expected != actual {
                    return None;
                }
            }
            STUN_ATTR_XOR_MAPPED if val.len() >= 4 => {
                let port =
                    u16::from_be_bytes([val[2], val[3]]) ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
                match val[1] {
                    0x01 if val.len() == 8 => {
                        let ip = u32::from_be_bytes(val[4..8].try_into().ok()?) ^ STUN_MAGIC_COOKIE;
                        mapped = Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(ip)), port));
                    }
                    0x02 if val.len() == 20 => {
                        let mut mask = [0u8; 16];
                        mask[..4].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
                        mask[4..16].copy_from_slice(expected_tx_id);
                        let mut octets = [0u8; 16];
                        for i in 0..16 {
                            octets[i] = val[4 + i] ^ mask[i];
                        }
                        mapped = Some(SocketAddr::new(IpAddr::V6(octets.into()), port));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        off += 4 + padded;
    }
    mapped
}

pub(crate) async fn resolve_relay_addr(addr: &str) -> Result<SocketAddr> {
    let mut fallback = None;
    for resolved in tokio::net::lookup_host(addr)
        .await
        .with_context(|| format!("无法解析中继地址 {addr}"))?
    {
        if resolved.is_ipv4() {
            return Ok(resolved);
        }
        fallback.get_or_insert(resolved);
    }
    fallback.with_context(|| format!("中继地址 {addr} 没有可用 IP"))
}

pub(crate) struct TcpRelayHandle {
    pub tx: mpsc::Sender<Bytes>,
    pub rx: mpsc::Receiver<Bytes>,
    _tasks: [AbortOnDropHandle<()>; 2],
}

pub(crate) async fn connect_tcp_relay(
    relay_addr: SocketAddr,
    session_id: [u8; 16],
    role: Role,
    token: [u8; 32],
) -> Result<TcpRelayHandle> {
    let mut stream = timeout(Duration::from_secs(4), TcpStream::connect(relay_addr))
        .await
        .context("中继 TCP 连接超时")?
        .context("无法连接中继 TCP")?;
    let _ = stream.set_nodelay(true);
    let reg = encode_relay_register(&session_id, role, &token);
    timeout(Duration::from_secs(3), stream.write_all(&reg))
        .await
        .context("发送中继注册超时")??;

    let mut ack_buf = [0u8; 21];
    timeout(Duration::from_secs(3), stream.read_exact(&mut ack_buf))
        .await
        .context("等待中继确认超时")??;
    match decode_relay_frame(&ack_buf) {
        Some(RelayFrame::RegAck {
            session_id: ack_sid,
            status: 0,
        }) if ack_sid == session_id => {}
        _ => anyhow::bail!("中继注册被拒绝"),
    }

    let (mut reader, mut writer) = stream.into_split();
    let (out_tx, mut out_rx) = mpsc::channel::<Bytes>(256);
    let (in_tx, in_rx) = mpsc::channel::<Bytes>(256);

    let write_task = AbortOnDropHandle::new(tokio::spawn(async move {
        while let Some(frame) = out_rx.recv().await {
            if writer.write_all(&frame).await.is_err() {
                break;
            }
        }
    }));

    let read_task = AbortOnDropHandle::new(tokio::spawn(async move {
        let mut head = [0u8; 4];
        loop {
            if reader.read_exact(&mut head).await.is_err() {
                break;
            }
            if head[0] != RELAY_MAGIC {
                break;
            }
            let body_len = u16::from_be_bytes([head[2], head[3]]) as usize;
            if body_len > MAX_RELAY_BODY {
                break;
            }
            let mut full = vec![0u8; 4 + body_len];
            full[..4].copy_from_slice(&head);
            if reader.read_exact(&mut full[4..]).await.is_err() {
                break;
            }
            if head[1] == RELAY_OP_REG_ACK {
                continue;
            }
            if in_tx.send(Bytes::from(full)).await.is_err() {
                break;
            }
        }
    }));

    Ok(TcpRelayHandle {
        tx: out_tx,
        rx: in_rx,
        _tasks: [write_task, read_task],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_envelopes_and_stun_binding_codec_match_server_wire_layout() {
        let sid = [0x11u8; 16];
        let tok = [0x22u8; 32];
        let reg = encode_relay_register(&sid, Role::Viewer, &tok);
        assert_eq!(reg.len(), 53);
        assert_eq!(&reg[..4], &[RELAY_MAGIC, RELAY_OP_REGISTER, 0, 49]);
        assert_eq!(reg[20], 1);

        let fwd = encode_relay_forward(&sid, Role::Host, b"ciphertext");
        assert_eq!(
            decode_relay_frame(&fwd),
            Some(RelayFrame::Forward {
                session_id: sid,
                sender_role: Role::Host,
                datagram: b"ciphertext",
            })
        );

        let ka = encode_relay_keepalive(&sid, Role::Viewer);
        assert_eq!(
            decode_relay_frame(&ka),
            Some(RelayFrame::Keepalive {
                session_id: sid,
                role: Role::Viewer,
            })
        );

        let mut ack = BytesMut::new();
        ack.put_u8(RELAY_MAGIC);
        ack.put_u8(RELAY_OP_REG_ACK);
        ack.put_u16(17);
        ack.put_slice(&sid);
        ack.put_u8(0);
        assert_eq!(
            decode_relay_frame(&ack),
            Some(RelayFrame::RegAck {
                session_id: sid,
                status: 0,
            })
        );

        // STUN Binding request & response with XOR-MAPPED-ADDRESS + FINGERPRINT.
        let tx = [0x99u8; 12];
        let req = encode_stun_binding_request(tx);
        assert_eq!(req.len(), 20);
        assert_eq!(
            &req[0..8],
            &[0x00, 0x01, 0x00, 0x00, 0x21, 0x12, 0xA4, 0x42]
        );

        let expected_addr: SocketAddr = "203.0.113.7:54321".parse().unwrap();
        let mut resp = BytesMut::new();
        resp.put_u16(STUN_BINDING_SUCCESS);
        resp.put_u16(20); // 12B XOR-MAPPED + 8B FINGERPRINT
        resp.put_u32(STUN_MAGIC_COOKIE);
        resp.put_slice(&tx);
        resp.put_u16(STUN_ATTR_XOR_MAPPED);
        resp.put_u16(8);
        resp.put_u8(0);
        resp.put_u8(1);
        resp.put_u16(54321 ^ ((STUN_MAGIC_COOKIE >> 16) as u16));
        resp.put_u32(u32::from(Ipv4Addr::new(203, 0, 113, 7)) ^ STUN_MAGIC_COOKIE);
        let fp = crc32fast::hash(&resp) ^ STUN_FINGERPRINT_XOR;
        resp.put_u16(STUN_ATTR_FINGERPRINT);
        resp.put_u16(4);
        resp.put_u32(fp);

        assert_eq!(
            decode_stun_binding_response(&resp, &tx),
            Some(expected_addr)
        );
        assert_eq!(decode_stun_binding_response(&resp, &[0u8; 12]), None);
        resp[35] ^= 1;
        assert_eq!(decode_stun_binding_response(&resp, &tx), None);
    }
}
