use crate::common::{native::*, stun::*};
use raydesk_server::{
    ManualClock,
    relay::{NATIVE_MAGIC, NATIVE_OP_FORWARD, NATIVE_OP_REG_ACK, RelayHub, RelayRole},
};
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UdpSocket},
    time::timeout,
};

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
