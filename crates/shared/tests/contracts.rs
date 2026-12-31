use raydesk_shared::{
    CreatedEntity, Credentials, Device, IssuedCode, Member, Named, Org, PairRequest,
    PasswordChange, Profile, RedeemCode, Role,
    relay::{RelayFrame, RelayRole},
    signal::{IceCandidate, IceServer, SessionCapabilities, SignalMessage, TransportMode},
    validate_account_name, validate_label, validate_password,
};
use serde_json::{Value, json};

#[test]
fn role_and_profile_serialize_wire_compatible_lowercase_roles() {
    assert!(Role::Owner.is_owner());
    assert!(!Role::Member.is_owner());
    assert_eq!("owner".parse::<Role>().unwrap(), Role::Owner);
    assert_eq!("member".parse::<Role>().unwrap(), Role::Member);
    assert!("admin".parse::<Role>().is_err());

    let profile = Profile {
        id: 1,
        name: "alice".into(),
        orgs: vec![Org {
            id: 10,
            name: "研发组".into(),
            role: Role::Owner,
            devices: vec![Device {
                id: 7,
                name: "Workstation".into(),
                online: true,
                busy: false,
                own: true,
            }],
            members: vec![Member {
                id: 2,
                name: "bob".into(),
                role: Role::Member,
            }],
        }],
    };
    let encoded = serde_json::to_value(&profile).unwrap();
    assert_eq!(encoded["orgs"][0]["role"], "owner");
    assert_eq!(encoded["orgs"][0]["members"][0]["role"], "member");

    let decoded: Profile = serde_json::from_value(encoded).unwrap();
    assert_eq!(decoded.orgs[0].role, Role::Owner);
    assert_eq!(decoded.orgs[0].members[0].role, Role::Member);
}

#[test]
fn management_payloads_match_camel_case_and_optional_field_wire_contracts() {
    let login = Credentials {
        name: "alice".into(),
        password: "test-passphrase-long".into(),
        server_key: None,
        remember: false,
    };
    let login_json = serde_json::to_value(&login).unwrap();
    assert_eq!(
        login_json,
        json!({"name": "alice", "password": "test-passphrase-long", "remember": false})
    );

    let signup: Credentials = serde_json::from_value(
        json!({"name": "alice", "password": "test-passphrase-long", "serverKey": "invite-1"}),
    )
    .unwrap();
    assert_eq!(signup.server_key.as_deref(), Some("invite-1"));

    let change = PasswordChange {
        current_password: "old-password-1".into(),
        new_password: "new-password-2".into(),
    };
    assert_eq!(
        serde_json::to_value(&change).unwrap(),
        json!({"currentPassword": "old-password-1", "newPassword": "new-password-2"})
    );

    assert_eq!(
        serde_json::to_value(&Named {
            name: "测试组".into()
        })
        .unwrap(),
        json!({"name": "测试组"})
    );
    assert_eq!(
        serde_json::to_value(&RedeemCode { code: "abc".into() }).unwrap(),
        json!({"code": "abc"})
    );
    assert_eq!(
        serde_json::to_value(&PairRequest {
            name: "Studio".into(),
            code: "xyz".into(),
        })
        .unwrap(),
        json!({"name": "Studio", "code": "xyz"})
    );

    let issued: IssuedCode =
        serde_json::from_value(json!({"code": "token-1", "expires": 1_700_000_600_i64})).unwrap();
    assert_eq!(issued.code, "token-1");
    assert_eq!(issued.expires, 1_700_000_600);

    let entity: CreatedEntity = serde_json::from_value(json!({"id": 42})).unwrap();
    assert_eq!(entity.id, 42);
}

#[test]
fn domain_validators_enforce_account_password_and_label_bounds() {
    assert_eq!(
        validate_account_name("  alice_01.测试-机 "),
        Ok("alice_01.测试-机")
    );
    assert!(validate_account_name("ab").is_err());
    assert!(validate_account_name(&"a".repeat(33)).is_err());
    assert!(validate_account_name("alice smith").is_err());
    assert!(validate_account_name("alice@example").is_err());

    assert!(validate_password("  passphrase  ").is_ok());
    assert!(validate_password("十一字密码不够长abc").is_err());
    assert!(validate_password("十二个字符的中文密码ok").is_ok());
    assert!(validate_password(&"a".repeat(256)).is_ok());
    assert!(validate_password(&"a".repeat(257)).is_err());

    assert_eq!(validate_label("  Studio Node 01  "), Ok("Studio Node 01"));
    assert_eq!(
        validate_label(&"机".repeat(64)).unwrap().chars().count(),
        64
    );
    assert!(validate_label("   ").is_err());
    assert!(validate_label(&"x".repeat(65)).is_err());
    assert!(validate_label("Studio\nNode").is_err());
    assert!(validate_label("Studio\0Node").is_err());
}

#[test]
fn signaling_messages_round_trip_wire_json_with_capabilities_and_candidates() {
    for (msg, expected) in [
        (
            SignalMessage::Ready {
                id: 123_456_789,
                organization: "Lab".into(),
                account: "alice".into(),
            },
            json!({"type": "ready", "id": 123_456_789, "organization": "Lab", "account": "alice"}),
        ),
        (
            SignalMessage::Request {
                user: "alice".into(),
                own: true,
            },
            json!({"type": "request", "user": "alice", "own": true}),
        ),
        (
            SignalMessage::Unlock {
                secret: "12345678".into(),
            },
            json!({"type": "unlock", "secret": "12345678"}),
        ),
        (SignalMessage::Refused, json!({"type": "refused"})),
        (SignalMessage::Accept, json!({"type": "accept"})),
    ] {
        let raw = serde_json::to_value(&msg).unwrap();
        assert_eq!(raw, expected);
        assert_eq!(serde_json::from_value::<SignalMessage>(raw).unwrap(), msg);
    }

    let start = SignalMessage::Start {
        ice_servers: vec![
            IceServer {
                urls: vec!["stun:turn.example:3478".into()],
                username: None,
                credential: None,
            },
            IceServer {
                urls: vec!["turn:turn.example:3478?transport=udp".into()],
                username: Some("1700003600:nonce".into()),
                credential: Some("secret-hmac".into()),
            },
        ],
        relay: true,
    };
    let start_json = serde_json::to_value(&start).unwrap();
    assert!(start_json["iceServers"][0].get("username").is_none());
    assert!(start_json["iceServers"][0].get("credential").is_none());
    assert_eq!(start_json["iceServers"][1]["username"], "1700003600:nonce");
    assert_eq!(start_json["relay"], true);
    assert_eq!(
        serde_json::from_value::<SignalMessage>(start_json).unwrap(),
        start
    );

    let browser_offer_json = json!({"type": "offer", "sdp": "v=0"});
    let browser_offer: SignalMessage = serde_json::from_value(browser_offer_json.clone()).unwrap();
    assert_eq!(
        browser_offer,
        SignalMessage::Offer {
            sdp: "v=0".into(),
            capabilities: SessionCapabilities::default(),
        }
    );
    assert_eq!(
        serde_json::to_value(&browser_offer).unwrap(),
        browser_offer_json
    );

    let browser_answer = SignalMessage::Answer {
        sdp: "v=0\r\na=answer".into(),
        capabilities: SessionCapabilities::host_answer(),
    };
    let browser_answer_json = serde_json::to_value(&browser_answer).unwrap();
    assert_eq!(
        browser_answer_json,
        json!({
            "type": "answer",
            "sdp": "v=0\r\na=answer",
            "orderedMotion": true,
            "positionedWheel": true,
            "refreshVideo": true,
        })
    );
    assert_eq!(
        serde_json::from_value::<SignalMessage>(browser_answer_json).unwrap(),
        browser_answer
    );

    let unknown_cap: SignalMessage =
        serde_json::from_value(json!({"type": "offer", "sdp": "v=0", "unknownCapability": 1}))
            .unwrap();
    assert_eq!(
        unknown_cap,
        SignalMessage::Offer {
            sdp: "v=0".into(),
            capabilities: SessionCapabilities::default(),
        }
    );

    let candidate_with_nulls: Value = json!({
        "type": "candidate",
        "candidate": {
            "candidate": "candidate:1 1 UDP 2122260223 127.0.0.1 50000 typ host",
            "sdpMid": null,
            "sdpMLineIndex": 0,
            "usernameFragment": "ufrag1"
        }
    });
    let parsed_candidate: SignalMessage = serde_json::from_value(candidate_with_nulls).unwrap();
    assert_eq!(
        parsed_candidate,
        SignalMessage::Candidate {
            candidate: IceCandidate {
                candidate: "candidate:1 1 UDP 2122260223 127.0.0.1 50000 typ host".into(),
                sdp_mid: None,
                sdp_mline_index: Some(0),
                username_fragment: Some("ufrag1".into()),
            }
        }
    );
    assert_eq!(
        serde_json::to_value(&parsed_candidate).unwrap(),
        json!({
            "type": "candidate",
            "candidate": {
                "candidate": "candidate:1 1 UDP 2122260223 127.0.0.1 50000 typ host",
                "sdpMLineIndex": 0,
                "usernameFragment": "ufrag1"
            }
        })
    );
}

#[test]
fn native_signaling_messages_and_transport_mode_round_trip_wire_json() {
    assert_eq!(TransportMode::default(), TransportMode::WebRtc);
    assert_eq!(
        serde_json::to_value(TransportMode::WebRtc).unwrap(),
        json!("webrtc")
    );
    assert_eq!(
        serde_json::to_value(TransportMode::Native).unwrap(),
        json!("native")
    );
    assert_eq!(
        serde_json::from_value::<TransportMode>(json!("native")).unwrap(),
        TransportMode::Native
    );

    let start_native = SignalMessage::StartNative {
        name: String::new(),
        session_id: "abc123session".into(),
        relay_addr: Some("203.0.113.5:3478".into()),
        relay_token: Some("secret-token".into()),
        relay: true,
    };
    let start_json = serde_json::to_value(&start_native).unwrap();
    assert_eq!(
        start_json,
        json!({
            "type": "startNative",
            "sessionId": "abc123session",
            "relayAddr": "203.0.113.5:3478",
            "relayToken": "secret-token",
            "relay": true,
        })
    );
    assert_eq!(
        serde_json::from_value::<SignalMessage>(start_json).unwrap(),
        start_native
    );

    let start_direct = SignalMessage::StartNative {
        name: String::new(),
        session_id: "direct-only".into(),
        relay_addr: None,
        relay_token: None,
        relay: false,
    };
    let start_direct_json = serde_json::to_value(&start_direct).unwrap();
    assert_eq!(
        start_direct_json,
        json!({
            "type": "startNative",
            "sessionId": "direct-only",
            "relay": false,
        })
    );
    assert_eq!(
        serde_json::from_value::<SignalMessage>(start_direct_json).unwrap(),
        start_direct
    );

    let offer = SignalMessage::NativeOffer {
        public_key: "pk-viewer".into(),
        version: 1,
        candidates: vec!["192.0.2.1:50000".into()],
    };
    let offer_json = serde_json::to_value(&offer).unwrap();
    assert_eq!(
        offer_json,
        json!({
            "type": "nativeOffer",
            "publicKey": "pk-viewer",
            "version": 1,
            "candidates": ["192.0.2.1:50000"],
        })
    );
    assert_eq!(
        serde_json::from_value::<SignalMessage>(offer_json).unwrap(),
        offer
    );

    let answer = SignalMessage::NativeAnswer {
        public_key: "pk-host".into(),
        version: 1,
        candidates: vec![],
    };
    let answer_json = serde_json::to_value(&answer).unwrap();
    assert_eq!(
        answer_json,
        json!({
            "type": "nativeAnswer",
            "publicKey": "pk-host",
            "version": 1,
        })
    );
    assert_eq!(
        serde_json::from_value::<SignalMessage>(answer_json).unwrap(),
        answer
    );

    let candidate = SignalMessage::NativeCandidate {
        addr: "198.51.100.7:54321".into(),
    };
    let candidate_json = serde_json::to_value(&candidate).unwrap();
    assert_eq!(
        candidate_json,
        json!({
            "type": "nativeCandidate",
            "addr": "198.51.100.7:54321",
        })
    );
    assert_eq!(
        serde_json::from_value::<SignalMessage>(candidate_json).unwrap(),
        candidate
    );
}

#[test]
fn relay_frames_keep_their_wire_layout_and_reject_anything_else() {
    let session_id = [0x11; 16];
    let id = [0x11u8; 16];
    let cases: [(RelayFrame, Vec<u8>); 5] = [
        (
            RelayFrame::Register {
                session_id,
                role: RelayRole::Viewer,
                token: [0x22; 32],
            },
            [&[0xD2, 0x01, 0, 49][..], &id, &[1], &[0x22; 32]].concat(),
        ),
        (
            RelayFrame::RegAck {
                session_id,
                accepted: true,
            },
            [&[0xD2, 0x02, 0, 17][..], &id, &[0]].concat(),
        ),
        (
            RelayFrame::RegAck {
                session_id,
                accepted: false,
            },
            [&[0xD2, 0x02, 0, 17][..], &id, &[1]].concat(),
        ),
        (
            RelayFrame::Forward {
                session_id,
                role: RelayRole::Host,
                datagram: b"sealed",
            },
            [&[0xD2, 0x03, 0, 23][..], &id, &[0], b"sealed"].concat(),
        ),
        (
            RelayFrame::Keepalive {
                session_id,
                role: RelayRole::Host,
            },
            [&[0xD2, 0x04, 0, 17][..], &id, &[0]].concat(),
        ),
    ];
    for (frame, wire) in &cases {
        assert_eq!(&frame.encode(), wire);
        assert_eq!(RelayFrame::decode(wire), Some(*frame));
        let head = wire[..4].try_into().unwrap();
        assert_eq!(RelayFrame::body_len(head), Some(wire.len() - 4));
        assert_eq!(RelayFrame::decode(&wire[..wire.len() - 1]), None);
        assert_eq!(RelayFrame::decode(&[&wire[..], &[0]].concat()), None);
    }

    let frame = |opcode, byte, payload: &[u8]| {
        let len = (17 + payload.len()) as u16;
        let [hi, lo] = len.to_be_bytes();
        [&[0xD2, opcode, hi, lo][..], &id, &[byte], payload].concat()
    };
    assert!(RelayFrame::decode(&frame(3, 0, &[7; 1303])).is_some());
    for bad in [
        frame(3, 0, &[7; 1304]),
        frame(3, 0, &[]),
        frame(3, 2, &[7]),
        frame(1, 0, &[7; 31]),
        frame(4, 0, &[7]),
        frame(5, 0, &[]),
        vec![0xC1, 4, 0, 0],
        vec![0xD2],
        vec![],
    ] {
        assert_eq!(RelayFrame::decode(&bad), None, "{bad:?}");
    }
}
