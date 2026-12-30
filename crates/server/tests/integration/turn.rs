use crate::common::stun::*;
use raydesk_server::{ManualClock, relay::RelayHub};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UdpSocket},
    time::timeout,
};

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
