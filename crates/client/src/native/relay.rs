use super::crypto::Role;
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use raydesk_shared::relay::{HEAD_LEN, RelayFrame};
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

const STUN_BINDING_REQUEST: u16 = 0x0001;
const STUN_BINDING_SUCCESS: u16 = 0x0101;
const STUN_MAGIC_COOKIE: u32 = 0x2112_A442;
const STUN_FINGERPRINT_XOR: u32 = 0x5354_554E;
const STUN_ATTR_XOR_MAPPED: u16 = 0x0020;
const STUN_ATTR_FINGERPRINT: u16 = 0x8028;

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
        .with_context(|| t!("error.relay.resolve", address = addr))?
    {
        if resolved.is_ipv4() {
            return Ok(resolved);
        }
        fallback.get_or_insert(resolved);
    }
    fallback.with_context(|| t!("error.relay.no_ip", address = addr))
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
        .context(t!("error.relay.tcp_timeout"))?
        .context(t!("error.relay.tcp"))?;
    let _ = stream.set_nodelay(true);
    let register = RelayFrame::Register {
        session_id,
        role,
        token,
    };
    timeout(Duration::from_secs(3), stream.write_all(&register.encode()))
        .await
        .context(t!("error.relay.register_timeout"))??;

    let mut ack_buf = [0u8; 21];
    timeout(Duration::from_secs(3), stream.read_exact(&mut ack_buf))
        .await
        .context(t!("error.relay.confirm_timeout"))??;
    let accepted = RelayFrame::RegAck {
        session_id,
        accepted: true,
    };
    ensure!(
        RelayFrame::decode(&ack_buf) == Some(accepted),
        t!("error.relay.refused")
    );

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
        let mut head = [0u8; HEAD_LEN];
        loop {
            if reader.read_exact(&mut head).await.is_err() {
                break;
            }
            let Some(body_len) = RelayFrame::body_len(head) else {
                break;
            };
            let mut full = vec![0u8; HEAD_LEN + body_len];
            full[..HEAD_LEN].copy_from_slice(&head);
            if reader.read_exact(&mut full[HEAD_LEN..]).await.is_err() {
                break;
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
    use bytes::{BufMut, BytesMut};

    #[test]
    fn stun_binding_codec_checks_the_transaction_and_the_fingerprint() {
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
