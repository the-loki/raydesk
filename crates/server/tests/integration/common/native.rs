use raydesk_server::relay::{
    NATIVE_MAGIC, NATIVE_OP_FORWARD, NATIVE_OP_KEEPALIVE, NATIVE_OP_REGISTER, RelayRole,
};
use std::time::Duration;
use tokio::{io::AsyncReadExt, net::TcpStream, time::timeout};

pub fn build_native_register(session_id: &[u8; 16], role: RelayRole, token: &[u8; 32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(53);
    out.extend_from_slice(&[NATIVE_MAGIC, NATIVE_OP_REGISTER, 0x00, 0x31]);
    out.extend_from_slice(session_id);
    out.push(role as u8);
    out.extend_from_slice(token);
    out
}

pub fn build_native_forward(session_id: &[u8; 16], role: RelayRole, payload: &[u8]) -> Vec<u8> {
    let len = (17 + payload.len()) as u16;
    let mut out = Vec::with_capacity(4 + usize::from(len));
    out.extend_from_slice(&[NATIVE_MAGIC, NATIVE_OP_FORWARD]);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(session_id);
    out.push(role as u8);
    out.extend_from_slice(payload);
    out
}

pub fn build_native_keepalive(session_id: &[u8; 16], role: RelayRole) -> Vec<u8> {
    let mut out = Vec::with_capacity(21);
    out.extend_from_slice(&[NATIVE_MAGIC, NATIVE_OP_KEEPALIVE, 0x00, 0x11]);
    out.extend_from_slice(session_id);
    out.push(role as u8);
    out
}

pub async fn read_native_tcp_frame(stream: &mut TcpStream) -> Vec<u8> {
    let mut head = [0u8; 4];
    timeout(Duration::from_secs(2), stream.read_exact(&mut head))
        .await
        .expect("native tcp head timeout")
        .unwrap();
    assert_eq!(head[0], NATIVE_MAGIC);
    let len = u16::from_be_bytes([head[2], head[3]]) as usize;
    let mut full = vec![0u8; 4 + len];
    full[..4].copy_from_slice(&head);
    timeout(Duration::from_secs(2), stream.read_exact(&mut full[4..]))
        .await
        .expect("native tcp body timeout")
        .unwrap();
    full
}
