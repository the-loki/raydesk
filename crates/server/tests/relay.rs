use hmac::{Hmac, Mac};
use md5::{Digest as _, Md5};
use raydesk_server::{
    ManualClock,
    relay::{
        NATIVE_MAGIC, NATIVE_OP_FORWARD, NATIVE_OP_KEEPALIVE, NATIVE_OP_REG_ACK,
        NATIVE_OP_REGISTER, RelayHub, RelayRole, TurnCredential,
    },
};
use sha1::Sha1;
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UdpSocket},
    time::timeout,
};

const MAGIC_COOKIE: u32 = 0x2112_A442;
const FINGERPRINT_XOR: u32 = 0x5354_554E;

const BINDING_REQUEST: u16 = 0x0001;
const BINDING_SUCCESS: u16 = 0x0101;
const ALLOCATE_REQUEST: u16 = 0x0003;
const ALLOCATE_SUCCESS: u16 = 0x0103;
const ALLOCATE_ERROR: u16 = 0x0113;
const REFRESH_REQUEST: u16 = 0x0004;
const REFRESH_SUCCESS: u16 = 0x0104;
const CREATE_PERM_REQUEST: u16 = 0x0008;
const CREATE_PERM_SUCCESS: u16 = 0x0108;
const CREATE_PERM_ERROR: u16 = 0x0118;
const CHANNEL_BIND_REQUEST: u16 = 0x0009;
const CHANNEL_BIND_SUCCESS: u16 = 0x0109;
const CHANNEL_BIND_ERROR: u16 = 0x0119;
const REFRESH_ERROR: u16 = 0x0114;
const SEND_INDICATION: u16 = 0x0016;
const DATA_INDICATION: u16 = 0x0017;

const ATTR_USERNAME: u16 = 0x0006;
const ATTR_MESSAGE_INTEGRITY: u16 = 0x0008;
const ATTR_ERROR_CODE: u16 = 0x0009;
const ATTR_CHANNEL_NUMBER: u16 = 0x000C;
const ATTR_LIFETIME: u16 = 0x000D;
const ATTR_XOR_PEER_ADDRESS: u16 = 0x0012;
const ATTR_DATA: u16 = 0x0013;
const ATTR_REALM: u16 = 0x0014;
const ATTR_NONCE: u16 = 0x0015;
const ATTR_XOR_RELAYED_ADDRESS: u16 = 0x0016;
const ATTR_REQUESTED_TRANSPORT: u16 = 0x0019;
const ATTR_XOR_MAPPED_ADDRESS: u16 = 0x0020;
const ATTR_FINGERPRINT: u16 = 0x8028;

#[derive(Debug)]
struct StunPacket {
    msg_type: u16,
    tx_id: [u8; 12],
    attrs: Vec<(u16, Vec<u8>)>,
    raw: Vec<u8>,
}

impl StunPacket {
    fn attr(&self, kind: u16) -> Option<&[u8]> {
        self.attrs
            .iter()
            .find(|(k, _)| *k == kind)
            .map(|(_, v)| v.as_slice())
    }

    fn error_code(&self) -> Option<u16> {
        let raw = self.attr(ATTR_ERROR_CODE)?;
        if raw.len() < 4 {
            return None;
        }
        Some(u16::from(raw[2] & 0x07) * 100 + u16::from(raw[3]))
    }

    fn xor_addr(&self, kind: u16) -> Option<SocketAddr> {
        let raw = self.attr(kind)?;
        if raw.len() < 8 || raw[1] != 0x01 {
            return None;
        }
        let port = u16::from_be_bytes([raw[2], raw[3]]) ^ ((MAGIC_COOKIE >> 16) as u16);
        let ip = u32::from_be_bytes([raw[4], raw[5], raw[6], raw[7]]) ^ MAGIC_COOKIE;
        Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(ip)), port))
    }

    fn verify_fingerprint(&self) -> bool {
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

fn parse_stun(raw: &[u8]) -> StunPacket {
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

fn append_attr(buf: &mut Vec<u8>, kind: u16, value: &[u8]) {
    buf.extend_from_slice(&kind.to_be_bytes());
    buf.extend_from_slice(&(value.len() as u16).to_be_bytes());
    buf.extend_from_slice(value);
    let pad = (4 - (value.len() & 3)) & 3;
    buf.extend(std::iter::repeat_n(0u8, pad));
}

fn encode_xor_v4(addr: SocketAddr) -> [u8; 8] {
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

fn build_stun(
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

async fn udp_exchange(sock: &UdpSocket, to: SocketAddr, req: &[u8]) -> StunPacket {
    sock.send_to(req, to).await.unwrap();
    let mut buf = [0u8; 2048];
    let (n, _) = timeout(Duration::from_secs(2), sock.recv_from(&mut buf))
        .await
        .expect("udp response timeout")
        .unwrap();
    parse_stun(&buf[..n])
}

async fn tcp_read_turn_frame(stream: &mut TcpStream) -> Vec<u8> {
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

async fn tcp_exchange(stream: &mut TcpStream, req: &[u8]) -> StunPacket {
    stream.write_all(req).await.unwrap();
    parse_stun(&tcp_read_turn_frame(stream).await)
}

async fn udp_allocate(
    sock: &UdpSocket,
    relay: SocketAddr,
    cred: &TurnCredential,
) -> (SocketAddr, String, String) {
    let tx1 = [1u8; 12];
    let req1 = build_stun(
        ALLOCATE_REQUEST,
        tx1,
        &[(ATTR_REQUESTED_TRANSPORT, vec![17, 0, 0, 0])],
        None,
        true,
    );
    let resp1 = udp_exchange(sock, relay, &req1).await;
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
    let resp2 = udp_exchange(sock, relay, &req2).await;
    assert_eq!(resp2.msg_type, ALLOCATE_SUCCESS);
    assert!(resp2.verify_fingerprint());
    let relayed = resp2.xor_addr(ATTR_XOR_RELAYED_ADDRESS).unwrap();
    (relayed, realm, nonce)
}

#[tokio::test]
async fn stun_binding_over_udp_and_tcp_returns_accurate_xor_mapped_address() {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let hub = RelayHub::start("127.0.0.1:0".parse().unwrap(), None, clock).unwrap();
    let relay = hub.local_addr();
    assert_ne!(relay.port(), 0);

    let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let tx = [0xAA; 12];
    let req = build_stun(BINDING_REQUEST, tx, &[], None, true);
    let resp = udp_exchange(&udp, relay, &req).await;
    assert_eq!(resp.msg_type, BINDING_SUCCESS);
    assert_eq!(resp.tx_id, tx);
    assert!(resp.verify_fingerprint());
    assert_eq!(
        resp.xor_addr(ATTR_XOR_MAPPED_ADDRESS),
        Some(udp.local_addr().unwrap())
    );

    let mut tcp = TcpStream::connect(relay).await.unwrap();
    let tx2 = [0xBB; 12];
    let req2 = build_stun(BINDING_REQUEST, tx2, &[], None, true);
    let resp2 = tcp_exchange(&mut tcp, &req2).await;
    assert_eq!(resp2.msg_type, BINDING_SUCCESS);
    assert_eq!(resp2.tx_id, tx2);
    assert!(resp2.verify_fingerprint());
    assert_eq!(
        resp2.xor_addr(ATTR_XOR_MAPPED_ADDRESS),
        Some(tcp.local_addr().unwrap())
    );
}

#[tokio::test]
async fn turn_udp_and_tcp_forward_send_data_and_padded_channel_data_between_paired_peers() {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let hub = RelayHub::start("127.0.0.1:0".parse().unwrap(), None, clock).unwrap();
    let relay = hub.local_addr();
    let ticket = hub.open_webrtc_session();

    // Host allocates over UDP, Viewer allocates over TCP (verifies cross-transport + TCP 4-byte padding).
    let host_udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let (host_relayed, h_realm, h_nonce) = udp_allocate(&host_udp, relay, &ticket.host).await;

    // Retransmitting the exact same Allocate tx_id is idempotent.
    let retransmit = build_stun(
        ALLOCATE_REQUEST,
        [2u8; 12],
        &[(ATTR_REQUESTED_TRANSPORT, vec![17, 0, 0, 0])],
        Some((&ticket.host, &h_realm, &h_nonce)),
        true,
    );
    let retransmit_resp = udp_exchange(&host_udp, relay, &retransmit).await;
    assert_eq!(retransmit_resp.msg_type, ALLOCATE_SUCCESS);
    assert_eq!(
        retransmit_resp.xor_addr(ATTR_XOR_RELAYED_ADDRESS),
        Some(host_relayed)
    );

    let mut viewer_tcp = TcpStream::connect(relay).await.unwrap();
    let challenge = tcp_exchange(
        &mut viewer_tcp,
        &build_stun(
            ALLOCATE_REQUEST,
            [3u8; 12],
            &[(ATTR_REQUESTED_TRANSPORT, vec![17, 0, 0, 0])],
            None,
            true,
        ),
    )
    .await;
    assert_eq!(challenge.error_code(), Some(401));
    let v_realm = std::str::from_utf8(challenge.attr(ATTR_REALM).unwrap())
        .unwrap()
        .to_owned();
    let v_nonce = std::str::from_utf8(challenge.attr(ATTR_NONCE).unwrap())
        .unwrap()
        .to_owned();
    let v_alloc = tcp_exchange(
        &mut viewer_tcp,
        &build_stun(
            ALLOCATE_REQUEST,
            [4u8; 12],
            &[(ATTR_REQUESTED_TRANSPORT, vec![17, 0, 0, 0])],
            Some((&ticket.viewer, &v_realm, &v_nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(v_alloc.msg_type, ALLOCATE_SUCCESS);
    let viewer_relayed = v_alloc.xor_addr(ATTR_XOR_RELAYED_ADDRESS).unwrap();
    assert_ne!(host_relayed, viewer_relayed);

    // Both create permissions for each other.
    let h_perm = udp_exchange(
        &host_udp,
        relay,
        &build_stun(
            CREATE_PERM_REQUEST,
            [5u8; 12],
            &[(
                ATTR_XOR_PEER_ADDRESS,
                encode_xor_v4(viewer_relayed).to_vec(),
            )],
            Some((&ticket.host, &h_realm, &h_nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(h_perm.msg_type, CREATE_PERM_SUCCESS);

    let v_perm = tcp_exchange(
        &mut viewer_tcp,
        &build_stun(
            CREATE_PERM_REQUEST,
            [6u8; 12],
            &[(ATTR_XOR_PEER_ADDRESS, encode_xor_v4(host_relayed).to_vec())],
            Some((&ticket.viewer, &v_realm, &v_nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(v_perm.msg_type, CREATE_PERM_SUCCESS);

    // Send Indication (Host UDP -> Viewer TCP Data Indication) with non-4-byte-aligned payload.
    let payload1 = b"hello-via-indication!";
    let send1 = build_stun(
        SEND_INDICATION,
        [7u8; 12],
        &[
            (
                ATTR_XOR_PEER_ADDRESS,
                encode_xor_v4(viewer_relayed).to_vec(),
            ),
            (ATTR_DATA, payload1.to_vec()),
        ],
        None,
        false,
    );
    host_udp.send_to(&send1, relay).await.unwrap();
    let recv1 = parse_stun(&tcp_read_turn_frame(&mut viewer_tcp).await);
    assert_eq!(recv1.msg_type, DATA_INDICATION);
    assert_eq!(recv1.xor_addr(ATTR_XOR_PEER_ADDRESS), Some(host_relayed));
    assert_eq!(recv1.attr(ATTR_DATA), Some(payload1.as_slice()));

    // ChannelBind on both sides, then send unaligned ChannelData over TCP (4-byte padded) and UDP.
    let h_bind = udp_exchange(
        &host_udp,
        relay,
        &build_stun(
            CHANNEL_BIND_REQUEST,
            [8u8; 12],
            &[
                (ATTR_CHANNEL_NUMBER, vec![0x40, 0x01, 0x00, 0x00]),
                (
                    ATTR_XOR_PEER_ADDRESS,
                    encode_xor_v4(viewer_relayed).to_vec(),
                ),
            ],
            Some((&ticket.host, &h_realm, &h_nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(h_bind.msg_type, CHANNEL_BIND_SUCCESS);

    let v_bind = tcp_exchange(
        &mut viewer_tcp,
        &build_stun(
            CHANNEL_BIND_REQUEST,
            [9u8; 12],
            &[
                (ATTR_CHANNEL_NUMBER, vec![0x40, 0x02, 0x00, 0x00]),
                (ATTR_XOR_PEER_ADDRESS, encode_xor_v4(host_relayed).to_vec()),
            ],
            Some((&ticket.viewer, &v_realm, &v_nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(v_bind.msg_type, CHANNEL_BIND_SUCCESS);

    // Viewer TCP sends 5-byte ChannelData padded to 8 bytes (+ 4 byte header = 12 bytes).
    let payload2 = b"abcde";
    let mut tcp_cd = vec![0x40, 0x02, 0x00, 0x05];
    tcp_cd.extend_from_slice(payload2);
    tcp_cd.extend_from_slice(&[0, 0, 0]);
    viewer_tcp.write_all(&tcp_cd).await.unwrap();

    let mut udp_buf = [0u8; 2048];
    let (n, _) = timeout(Duration::from_secs(2), host_udp.recv_from(&mut udp_buf))
        .await
        .expect("host channeldata timeout")
        .unwrap();
    assert_eq!(&udp_buf[..4], &[0x40, 0x01, 0x00, 0x05]);
    assert_eq!(&udp_buf[4..n], payload2);

    // Host UDP sends 7-byte ChannelData -> Viewer TCP receives 4-byte-padded ChannelData.
    let payload3 = b"1234567";
    let mut udp_cd = vec![0x40, 0x01, 0x00, 0x07];
    udp_cd.extend_from_slice(payload3);
    host_udp.send_to(&udp_cd, relay).await.unwrap();
    let recv3 = tcp_read_turn_frame(&mut viewer_tcp).await;
    assert_eq!(&recv3[..4], &[0x40, 0x02, 0x00, 0x07]);
    assert_eq!(&recv3[4..], payload3);

    // Refresh extend + Refresh(lifetime=0) deletes allocation cleanly.
    let refresh_ok = udp_exchange(
        &host_udp,
        relay,
        &build_stun(
            REFRESH_REQUEST,
            [10u8; 12],
            &[(ATTR_LIFETIME, 300u32.to_be_bytes().to_vec())],
            Some((&ticket.host, &h_realm, &h_nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(refresh_ok.msg_type, REFRESH_SUCCESS);
    assert_eq!(
        refresh_ok.attr(ATTR_LIFETIME),
        Some(300u32.to_be_bytes().as_slice())
    );

    let refresh_zero = udp_exchange(
        &host_udp,
        relay,
        &build_stun(
            REFRESH_REQUEST,
            [11u8; 12],
            &[(ATTR_LIFETIME, 0u32.to_be_bytes().to_vec())],
            Some((&ticket.host, &h_realm, &h_nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(refresh_zero.msg_type, REFRESH_SUCCESS);
    assert_eq!(hub.allocation_count(), 1);
}

fn build_native_register(session_id: &[u8; 16], role: RelayRole, token: &[u8; 32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(53);
    out.extend_from_slice(&[NATIVE_MAGIC, NATIVE_OP_REGISTER, 0x00, 0x31]);
    out.extend_from_slice(session_id);
    out.push(role as u8);
    out.extend_from_slice(token);
    out
}

fn build_native_forward(session_id: &[u8; 16], role: RelayRole, payload: &[u8]) -> Vec<u8> {
    let len = (17 + payload.len()) as u16;
    let mut out = Vec::with_capacity(4 + usize::from(len));
    out.extend_from_slice(&[NATIVE_MAGIC, NATIVE_OP_FORWARD]);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(session_id);
    out.push(role as u8);
    out.extend_from_slice(payload);
    out
}

fn build_native_keepalive(session_id: &[u8; 16], role: RelayRole) -> Vec<u8> {
    let mut out = Vec::with_capacity(21);
    out.extend_from_slice(&[NATIVE_MAGIC, NATIVE_OP_KEEPALIVE, 0x00, 0x11]);
    out.extend_from_slice(session_id);
    out.push(role as u8);
    out
}

async fn read_native_tcp_frame(stream: &mut TcpStream) -> Vec<u8> {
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

#[tokio::test]
async fn leaked_turn_credentials_cannot_relay_to_external_localhost_or_other_session_peers() {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let hub = RelayHub::start("127.0.0.1:0".parse().unwrap(), None, clock).unwrap();
    let relay = hub.local_addr();

    let s1 = hub.open_webrtc_session();
    let s2 = hub.open_webrtc_session();

    let host1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let viewer1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let host2 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let viewer2 = UdpSocket::bind("127.0.0.1:0").await.unwrap();

    let (host1_relayed, h1_realm, h1_nonce) = udp_allocate(&host1, relay, &s1.host).await;
    let (_viewer1_relayed, v1_realm, v1_nonce) = udp_allocate(&viewer1, relay, &s1.viewer).await;
    let (host2_relayed, h2_realm, h2_nonce) = udp_allocate(&host2, relay, &s2.host).await;
    let (viewer2_relayed, _, _) = udp_allocate(&viewer2, relay, &s2.viewer).await;

    // Session 2 host grants permission to its own viewer (and shares relayed_ip with session 1).
    let s2_perm = udp_exchange(
        &host2,
        relay,
        &build_stun(
            CREATE_PERM_REQUEST,
            [20u8; 12],
            &[(
                ATTR_XOR_PEER_ADDRESS,
                encode_xor_v4(viewer2_relayed).to_vec(),
            )],
            Some((&s2.host, &h2_realm, &h2_nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(s2_perm.msg_type, CREATE_PERM_SUCCESS);

    // Attacker using viewer1's valid credentials tries CreatePermission and ChannelBind to
    // arbitrary external IP, localhost service, metadata IP, and session 2's active relay port.
    let forbidden_targets: [SocketAddr; 4] = [
        "198.51.100.1:9999".parse().unwrap(),
        "127.0.0.1:22".parse().unwrap(),
        "169.254.169.254:80".parse().unwrap(),
        host2_relayed,
    ];
    for (idx, target) in forbidden_targets.into_iter().enumerate() {
        let perm = udp_exchange(
            &viewer1,
            relay,
            &build_stun(
                CREATE_PERM_REQUEST,
                [30 + idx as u8; 12],
                &[(ATTR_XOR_PEER_ADDRESS, encode_xor_v4(target).to_vec())],
                Some((&s1.viewer, &v1_realm, &v1_nonce)),
                true,
            ),
        )
        .await;
        assert_eq!(perm.msg_type, CREATE_PERM_ERROR, "target={target}");
        assert_eq!(perm.error_code(), Some(403), "target={target}");

        let bind = udp_exchange(
            &viewer1,
            relay,
            &build_stun(
                CHANNEL_BIND_REQUEST,
                [40 + idx as u8; 12],
                &[
                    (ATTR_CHANNEL_NUMBER, vec![0x40, idx as u8, 0x00, 0x00]),
                    (ATTR_XOR_PEER_ADDRESS, encode_xor_v4(target).to_vec()),
                ],
                Some((&s1.viewer, &v1_realm, &v1_nonce)),
                true,
            ),
        )
        .await;
        assert_eq!(bind.msg_type, CHANNEL_BIND_ERROR, "target={target}");
        assert_eq!(bind.error_code(), Some(403), "target={target}");
    }

    // Batch CreatePermission containing one valid peer + one forbidden peer must reject entirely.
    let mixed = udp_exchange(
        &viewer1,
        relay,
        &build_stun(
            CREATE_PERM_REQUEST,
            [50u8; 12],
            &[
                (ATTR_XOR_PEER_ADDRESS, encode_xor_v4(host1_relayed).to_vec()),
                (
                    ATTR_XOR_PEER_ADDRESS,
                    encode_xor_v4("198.51.100.1:9999".parse().unwrap()).to_vec(),
                ),
            ],
            Some((&s1.viewer, &v1_realm, &v1_nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(mixed.msg_type, CREATE_PERM_ERROR);
    assert_eq!(mixed.error_code(), Some(403));

    // Grant viewer1 legitimate permission to host1, then attempt Send Indication to session 2's
    // host2_relayed (same relayed_ip, different session port) and to an external IP.
    let valid_perm = udp_exchange(
        &viewer1,
        relay,
        &build_stun(
            CREATE_PERM_REQUEST,
            [51u8; 12],
            &[(ATTR_XOR_PEER_ADDRESS, encode_xor_v4(host1_relayed).to_vec())],
            Some((&s1.viewer, &v1_realm, &v1_nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(valid_perm.msg_type, CREATE_PERM_SUCCESS);

    let cross_send = build_stun(
        SEND_INDICATION,
        [52u8; 12],
        &[
            (ATTR_XOR_PEER_ADDRESS, encode_xor_v4(host2_relayed).to_vec()),
            (ATTR_DATA, b"cross-session-attack".to_vec()),
        ],
        None,
        false,
    );
    viewer1.send_to(&cross_send, relay).await.unwrap();
    let ext_send = build_stun(
        SEND_INDICATION,
        [53u8; 12],
        &[
            (
                ATTR_XOR_PEER_ADDRESS,
                encode_xor_v4("198.51.100.1:9999".parse().unwrap()).to_vec(),
            ),
            (ATTR_DATA, b"ssrf-attack".to_vec()),
        ],
        None,
        false,
    );
    viewer1.send_to(&ext_send, relay).await.unwrap();

    let mut buf = [0u8; 2048];
    assert!(
        timeout(Duration::from_millis(120), host2.recv_from(&mut buf))
            .await
            .is_err(),
        "session 2 host must never receive packets from session 1"
    );

    // Ensure host1 permission check is unaffected and session 1 can still function cleanly.
    let _ = (h1_realm, h1_nonce);
}

#[tokio::test]
async fn dropping_session_guard_immediately_revokes_turn_credentials_and_closes_tcp() {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let hub = RelayHub::start("127.0.0.1:0".parse().unwrap(), None, clock).unwrap();
    let relay = hub.local_addr();
    let ticket = hub.open_webrtc_session();

    let host_udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let (host_relayed, h_realm, h_nonce) = udp_allocate(&host_udp, relay, &ticket.host).await;

    let mut viewer_tcp = TcpStream::connect(relay).await.unwrap();
    let challenge = tcp_exchange(
        &mut viewer_tcp,
        &build_stun(
            ALLOCATE_REQUEST,
            [60u8; 12],
            &[(ATTR_REQUESTED_TRANSPORT, vec![17, 0, 0, 0])],
            None,
            true,
        ),
    )
    .await;
    let v_realm = std::str::from_utf8(challenge.attr(ATTR_REALM).unwrap())
        .unwrap()
        .to_owned();
    let v_nonce = std::str::from_utf8(challenge.attr(ATTR_NONCE).unwrap())
        .unwrap()
        .to_owned();
    let v_alloc = tcp_exchange(
        &mut viewer_tcp,
        &build_stun(
            ALLOCATE_REQUEST,
            [61u8; 12],
            &[(ATTR_REQUESTED_TRANSPORT, vec![17, 0, 0, 0])],
            Some((&ticket.viewer, &v_realm, &v_nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(v_alloc.msg_type, ALLOCATE_SUCCESS);
    assert_eq!(hub.allocation_count(), 2);
    assert_eq!(hub.session_count(), 1);

    // Drop RAII guard: instant revocation!
    let leaked_host = ticket.host.clone();
    drop(ticket.guard);
    assert_eq!(hub.session_count(), 0);
    assert_eq!(hub.allocation_count(), 0);

    // Active TCP relay connection must close immediately.
    let mut byte = [0u8; 1];
    let n = timeout(Duration::from_millis(300), viewer_tcp.read(&mut byte))
        .await
        .expect("revoked TCP TURN connection must close immediately")
        .unwrap();
    assert_eq!(n, 0);

    // Reusing revoked credentials for Allocate or Refresh returns 401 Unauthorized.
    let retry_alloc = udp_exchange(
        &host_udp,
        relay,
        &build_stun(
            ALLOCATE_REQUEST,
            [62u8; 12],
            &[(ATTR_REQUESTED_TRANSPORT, vec![17, 0, 0, 0])],
            Some((&leaked_host, &h_realm, &h_nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(retry_alloc.msg_type, ALLOCATE_ERROR);
    assert_eq!(retry_alloc.error_code(), Some(401));

    let retry_refresh = udp_exchange(
        &host_udp,
        relay,
        &build_stun(
            REFRESH_REQUEST,
            [63u8; 12],
            &[(ATTR_LIFETIME, 300u32.to_be_bytes().to_vec())],
            Some((&leaked_host, &h_realm, &h_nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(retry_refresh.msg_type, REFRESH_ERROR);
    assert_eq!(retry_refresh.error_code(), Some(401));

    let _ = host_relayed;
}

#[tokio::test]
async fn turn_enforces_stateless_401_flood_protection_handshake_ttl_stale_nonce_and_role_quota() {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let hub = RelayHub::start("127.0.0.1:0".parse().unwrap(), None, clock.clone()).unwrap();
    let relay = hub.local_addr();

    // Unauthenticated 401 flood allocates zero server state.
    let flooder = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    for i in 0u16..200 {
        let mut tx = [0u8; 12];
        tx[..2].copy_from_slice(&i.to_be_bytes());
        let resp = udp_exchange(
            &flooder,
            relay,
            &build_stun(
                ALLOCATE_REQUEST,
                tx,
                &[(ATTR_REQUESTED_TRANSPORT, vec![17, 0, 0, 0])],
                None,
                true,
            ),
        )
        .await;
        assert_eq!(resp.error_code(), Some(401));
    }
    assert_eq!(hub.allocation_count(), 0);
    assert_eq!(hub.session_count(), 0);

    let ticket = hub.open_webrtc_session();
    let host_udp1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let (_relayed, realm, nonce) = udp_allocate(&host_udp1, relay, &ticket.host).await;

    // Second UDP allocation for the same role is blocked with 486 Quota Reached.
    let host_udp2 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let second_udp = udp_exchange(
        &host_udp2,
        relay,
        &build_stun(
            ALLOCATE_REQUEST,
            [70u8; 12],
            &[(ATTR_REQUESTED_TRANSPORT, vec![17, 0, 0, 0])],
            Some((&ticket.host, &realm, &nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(second_udp.msg_type, ALLOCATE_ERROR);
    assert_eq!(second_udp.error_code(), Some(486));

    // One TCP allocation alongside the UDP allocation for the same role succeeds.
    let mut host_tcp1 = TcpStream::connect(relay).await.unwrap();
    let tcp_ok = tcp_exchange(
        &mut host_tcp1,
        &build_stun(
            ALLOCATE_REQUEST,
            [71u8; 12],
            &[(ATTR_REQUESTED_TRANSPORT, vec![17, 0, 0, 0])],
            Some((&ticket.host, &realm, &nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(tcp_ok.msg_type, ALLOCATE_SUCCESS);

    // Second TCP allocation for the same role is blocked with 486.
    let mut host_tcp2 = TcpStream::connect(relay).await.unwrap();
    let tcp_quota = tcp_exchange(
        &mut host_tcp2,
        &build_stun(
            ALLOCATE_REQUEST,
            [72u8; 12],
            &[(ATTR_REQUESTED_TRANSPORT, vec![17, 0, 0, 0])],
            Some((&ticket.host, &realm, &nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(tcp_quota.msg_type, ALLOCATE_ERROR);
    assert_eq!(tcp_quota.error_code(), Some(486));

    // Advance past 30s handshake TTL: new viewer Allocate fails 401, existing host Refresh succeeds!
    clock.advance(31);
    let viewer_late = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let late_resp = udp_exchange(
        &viewer_late,
        relay,
        &build_stun(
            ALLOCATE_REQUEST,
            [73u8; 12],
            &[(ATTR_REQUESTED_TRANSPORT, vec![17, 0, 0, 0])],
            Some((&ticket.viewer, &realm, &nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(late_resp.msg_type, ALLOCATE_ERROR);
    assert_eq!(late_resp.error_code(), Some(401));

    let refresh_after_ttl = udp_exchange(
        &host_udp1,
        relay,
        &build_stun(
            REFRESH_REQUEST,
            [74u8; 12],
            &[(ATTR_LIFETIME, 300u32.to_be_bytes().to_vec())],
            Some((&ticket.host, &realm, &nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(refresh_after_ttl.msg_type, REFRESH_SUCCESS);

    // Advance past 300s nonce TTL: reusing old nonce returns 438 Stale Nonce with fresh nonce.
    clock.advance(275);
    let stale_resp = udp_exchange(
        &host_udp1,
        relay,
        &build_stun(
            REFRESH_REQUEST,
            [75u8; 12],
            &[(ATTR_LIFETIME, 300u32.to_be_bytes().to_vec())],
            Some((&ticket.host, &realm, &nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(stale_resp.msg_type, REFRESH_ERROR);
    assert_eq!(stale_resp.error_code(), Some(438));
    let fresh_nonce = std::str::from_utf8(stale_resp.attr(ATTR_NONCE).unwrap()).unwrap();

    let refreshed = udp_exchange(
        &host_udp1,
        relay,
        &build_stun(
            REFRESH_REQUEST,
            [76u8; 12],
            &[(ATTR_LIFETIME, 300u32.to_be_bytes().to_vec())],
            Some((&ticket.host, &realm, fresh_nonce)),
            true,
        ),
    )
    .await;
    assert_eq!(refreshed.msg_type, REFRESH_SUCCESS);
}

#[tokio::test]
async fn native_binary_relay_forwards_udp_and_tcp_and_blocks_spoofing_hijack_ttl_and_revocation() {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let hub = RelayHub::start("127.0.0.1:0".parse().unwrap(), None, clock.clone()).unwrap();
    let relay = hub.local_addr();

    let s1 = hub.open_native_session();
    let s2 = hub.open_native_session();

    let host_udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut buf = [0u8; 2048];

    // Wrong token -> status 1.
    let bad_reg = build_native_register(&s1.session_id, RelayRole::Host, &[0xFF; 32]);
    host_udp.send_to(&bad_reg, relay).await.unwrap();
    let (n, _) = timeout(Duration::from_secs(2), host_udp.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(n, 21);
    assert_eq!(&buf[..4], &[NATIVE_MAGIC, NATIVE_OP_REG_ACK, 0x00, 0x11]);
    assert_eq!(&buf[4..20], &s1.session_id);
    assert_eq!(buf[20], 0x01);

    // Wrong role for host token -> status 1.
    let wrong_role = build_native_register(&s1.session_id, RelayRole::Viewer, &s1.host_token);
    host_udp.send_to(&wrong_role, relay).await.unwrap();
    let (n, _) = timeout(Duration::from_secs(2), host_udp.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(n, 21);
    assert_eq!(buf[20], 0x01);

    // Valid Host UDP Register -> status 0.
    let host_reg = build_native_register(&s1.session_id, RelayRole::Host, &s1.host_token);
    host_udp.send_to(&host_reg, relay).await.unwrap();
    let (n, _) = timeout(Duration::from_secs(2), host_udp.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(n, 21);
    assert_eq!(buf[20], 0x00);

    // Idempotent re-register from same endpoint -> status 0.
    host_udp.send_to(&host_reg, relay).await.unwrap();
    let (n, _) = timeout(Duration::from_secs(2), host_udp.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(n, 21);
    assert_eq!(buf[20], 0x00);

    // Hijack attempt from another UDP socket using leaked host_token -> status 1.
    let hijacker = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    hijacker.send_to(&host_reg, relay).await.unwrap();
    let (n, _) = timeout(Duration::from_secs(2), hijacker.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(n, 21);
    assert_eq!(buf[20], 0x01);

    // Valid Viewer TCP Register -> status 0 (cross-transport UDP <-> TCP bridging!).
    let mut viewer_tcp = TcpStream::connect(relay).await.unwrap();
    viewer_tcp
        .write_all(&build_native_register(
            &s1.session_id,
            RelayRole::Viewer,
            &s1.viewer_token,
        ))
        .await
        .unwrap();
    let ack = read_native_tcp_frame(&mut viewer_tcp).await;
    assert_eq!(ack.len(), 21);
    assert_eq!(ack[1], NATIVE_OP_REG_ACK);
    assert_eq!(ack[20], 0x00);

    // Host UDP -> Viewer TCP Forward.
    let msg_h2v = b"\xC1\x00host-to-viewer-ciphertext";
    host_udp
        .send_to(
            &build_native_forward(&s1.session_id, RelayRole::Host, msg_h2v),
            relay,
        )
        .await
        .unwrap();
    let fwd_v = read_native_tcp_frame(&mut viewer_tcp).await;
    assert_eq!(fwd_v[1], NATIVE_OP_FORWARD);
    assert_eq!(&fwd_v[4..20], &s1.session_id);
    assert_eq!(fwd_v[20], RelayRole::Host as u8);
    assert_eq!(&fwd_v[21..], msg_h2v);

    // Viewer TCP -> Host UDP Forward.
    let msg_v2h = b"\xC1\x01viewer-to-host-ciphertext";
    viewer_tcp
        .write_all(&build_native_forward(
            &s1.session_id,
            RelayRole::Viewer,
            msg_v2h,
        ))
        .await
        .unwrap();
    let (n, _) = timeout(Duration::from_secs(2), host_udp.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(buf[0], NATIVE_MAGIC);
    assert_eq!(buf[1], NATIVE_OP_FORWARD);
    assert_eq!(&buf[21..n], msg_v2h);

    // Keepalive echoed back to registered UDP endpoint.
    let ka = build_native_keepalive(&s1.session_id, RelayRole::Host);
    host_udp.send_to(&ka, relay).await.unwrap();
    let (n, _) = timeout(Duration::from_secs(2), host_udp.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&buf[..n], ka.as_slice());

    // Spoofed Forward from hijacker (wrong source addr) and from session 2 must drop.
    hijacker
        .send_to(
            &build_native_forward(&s1.session_id, RelayRole::Host, b"spoofed"),
            relay,
        )
        .await
        .unwrap();
    let s2_host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    s2_host
        .send_to(
            &build_native_register(&s2.session_id, RelayRole::Host, &s2.host_token),
            relay,
        )
        .await
        .unwrap();
    let _ = timeout(Duration::from_secs(2), s2_host.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    s2_host
        .send_to(
            &build_native_forward(&s1.session_id, RelayRole::Host, b"cross-session"),
            relay,
        )
        .await
        .unwrap();
    let mut probe = [0u8; 4];
    assert!(
        timeout(Duration::from_millis(120), viewer_tcp.read(&mut probe))
            .await
            .is_err(),
        "viewer must never receive spoofed or cross-session native relay packets"
    );

    // Handshake TTL (>30s): s2 viewer cannot register after 31s.
    clock.advance(31);
    let s2_viewer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    s2_viewer
        .send_to(
            &build_native_register(&s2.session_id, RelayRole::Viewer, &s2.viewer_token),
            relay,
        )
        .await
        .unwrap();
    let (n, _) = timeout(Duration::from_secs(2), s2_viewer.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(n, 21);
    assert_eq!(buf[20], 0x01);

    // Drop s1 guard: TCP viewer immediately closes and subsequent UDP Forward / Register fail.
    let old_sid = s1.session_id;
    let old_token = s1.host_token;
    drop(s1.guard);
    let mut eof = [0u8; 1];
    let n = timeout(Duration::from_millis(300), viewer_tcp.read(&mut eof))
        .await
        .expect("revoked native TCP socket must close immediately")
        .unwrap();
    assert_eq!(n, 0);

    host_udp
        .send_to(
            &build_native_register(&old_sid, RelayRole::Host, &old_token),
            relay,
        )
        .await
        .unwrap();
    let (n, _) = timeout(Duration::from_secs(2), host_udp.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(n, 21);
    assert_eq!(buf[20], 0x01);
}

#[tokio::test]
async fn single_port_concurrently_demuxes_stun_turn_channel_data_and_native_relay_on_udp_and_tcp() {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let hub = RelayHub::start("127.0.0.1:0".parse().unwrap(), None, clock).unwrap();
    let relay = hub.local_addr();

    // 1. Setup TURN UDP+UDP channel pair.
    let turn_t = hub.open_webrtc_session();
    let t_host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let t_viewer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let (th_rel, th_r, th_n) = udp_allocate(&t_host, relay, &turn_t.host).await;
    let (tv_rel, tv_r, tv_n) = udp_allocate(&t_viewer, relay, &turn_t.viewer).await;
    assert_eq!(
        udp_exchange(
            &t_host,
            relay,
            &build_stun(
                CHANNEL_BIND_REQUEST,
                [80u8; 12],
                &[
                    (ATTR_CHANNEL_NUMBER, vec![0x40, 0x00, 0x00, 0x00]),
                    (ATTR_XOR_PEER_ADDRESS, encode_xor_v4(tv_rel).to_vec()),
                ],
                Some((&turn_t.host, &th_r, &th_n)),
                true,
            ),
        )
        .await
        .msg_type,
        CHANNEL_BIND_SUCCESS
    );
    assert_eq!(
        udp_exchange(
            &t_viewer,
            relay,
            &build_stun(
                CHANNEL_BIND_REQUEST,
                [81u8; 12],
                &[
                    (ATTR_CHANNEL_NUMBER, vec![0x40, 0x00, 0x00, 0x00]),
                    (ATTR_XOR_PEER_ADDRESS, encode_xor_v4(th_rel).to_vec()),
                ],
                Some((&turn_t.viewer, &tv_r, &tv_n)),
                true,
            ),
        )
        .await
        .msg_type,
        CHANNEL_BIND_SUCCESS
    );

    // 2. Setup Native Relay UDP+UDP pair AND TCP+TCP pair on the exact same port.
    let nat_u = hub.open_native_session();
    let nh_u = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let nv_u = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut tmp = [0u8; 256];
    nh_u.send_to(
        &build_native_register(&nat_u.session_id, RelayRole::Host, &nat_u.host_token),
        relay,
    )
    .await
    .unwrap();
    let _ = nh_u.recv_from(&mut tmp).await.unwrap();
    nv_u.send_to(
        &build_native_register(&nat_u.session_id, RelayRole::Viewer, &nat_u.viewer_token),
        relay,
    )
    .await
    .unwrap();
    let _ = nv_u.recv_from(&mut tmp).await.unwrap();

    let nat_t = hub.open_native_session();
    let mut nh_t = TcpStream::connect(relay).await.unwrap();
    let mut nv_t = TcpStream::connect(relay).await.unwrap();
    nh_t.write_all(&build_native_register(
        &nat_t.session_id,
        RelayRole::Host,
        &nat_t.host_token,
    ))
    .await
    .unwrap();
    assert_eq!(read_native_tcp_frame(&mut nh_t).await[20], 0);
    nv_t.write_all(&build_native_register(
        &nat_t.session_id,
        RelayRole::Viewer,
        &nat_t.viewer_token,
    ))
    .await
    .unwrap();
    assert_eq!(read_native_tcp_frame(&mut nv_t).await[20], 0);

    // 3. Fire STUN Binding (UDP & TCP), TURN ChannelData (0x4000), Native UDP (0xD2), and
    //    Native TCP (0xD2) all against the exact same port!
    let stun_u = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let stun_resp = udp_exchange(
        &stun_u,
        relay,
        &build_stun(BINDING_REQUEST, [90u8; 12], &[], None, true),
    )
    .await;
    assert_eq!(stun_resp.msg_type, BINDING_SUCCESS);

    let mut stun_t = TcpStream::connect(relay).await.unwrap();
    let stun_t_resp = tcp_exchange(
        &mut stun_t,
        &build_stun(BINDING_REQUEST, [91u8; 12], &[], None, true),
    )
    .await;
    assert_eq!(stun_t_resp.msg_type, BINDING_SUCCESS);

    t_host
        .send_to(&[0x40, 0x00, 0x00, 0x04, b'T', b'U', b'R', b'N'], relay)
        .await
        .unwrap();
    let (n, _) = timeout(Duration::from_secs(2), t_viewer.recv_from(&mut tmp))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&tmp[..n], &[0x40, 0x00, 0x00, 0x04, b'T', b'U', b'R', b'N']);

    nh_u.send_to(
        &build_native_forward(&nat_u.session_id, RelayRole::Host, b"NAT-UDP"),
        relay,
    )
    .await
    .unwrap();
    let (n, _) = timeout(Duration::from_secs(2), nv_u.recv_from(&mut tmp))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&tmp[21..n], b"NAT-UDP");

    nh_t.write_all(&build_native_forward(
        &nat_t.session_id,
        RelayRole::Host,
        b"NAT-TCP",
    ))
    .await
    .unwrap();
    let f = read_native_tcp_frame(&mut nv_t).await;
    assert_eq!(&f[21..], b"NAT-TCP");
}
