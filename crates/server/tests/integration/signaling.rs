use crate::common::{Server, receive, send};
use raydesk_server::{Config, ManualClock, router};
use reqwest::{StatusCode, header};
use serde_json::{Value, json};
use std::path::Path;

#[tokio::test]
async fn signaling_requires_membership_host_consent_and_an_active_login() {
    let s = Server::start(Path::new(":memory:")).await;
    let alice = s.register("alice").await;
    let bob = s.register("bob").await;
    let device = s.pair(&alice, 1).await;
    assert_eq!(
        s.socket("/api/host", "Bearer invalid").await.unwrap_err(),
        401
    );
    let mut host = s
        .socket(
            "/api/host",
            &format!("Bearer {}", device["token"].as_str().unwrap()),
        )
        .await
        .unwrap();
    assert_eq!(receive(&mut host).await["type"], "ready");
    assert_eq!(s.me(&alice).await["orgs"][0]["devices"][0]["online"], true);
    assert_eq!(s.socket("/api/control/1", &bob).await.unwrap_err(), 403);
    let mut viewer = s.socket("/api/control/1", &alice).await.unwrap();
    assert_eq!(
        receive(&mut host).await,
        json!({"type":"request","user":"alice"})
    );
    send(&mut host, json!({"type":"accept"})).await;
    assert_eq!(receive(&mut viewer).await["type"], "start");
    assert_eq!(receive(&mut host).await["type"], "start");
    let offer = json!({"type":"offer","sdp":"v=0"});
    send(&mut viewer, offer.clone()).await;
    assert_eq!(receive(&mut host).await, offer);
    s.post("/api/logout", &alice, json!({})).await;
    assert_eq!(receive(&mut viewer).await, Value::Null);
    assert_eq!(receive(&mut host).await, Value::Null);
}

#[tokio::test]
async fn signaling_rejects_premature_offers_and_enforces_message_cap() {
    let s = Server::start(Path::new(":memory:")).await;
    let alice = s.register("alice").await;
    let d = s.pair(&alice, 1).await;
    let key = format!("Bearer {}", d["token"].as_str().unwrap());

    let mut host = s.socket("/api/host", &key).await.unwrap();
    assert_eq!(receive(&mut host).await["type"], "ready");
    let mut viewer = s.socket("/api/control/1", &alice).await.unwrap();
    assert_eq!(receive(&mut host).await["type"], "request");
    send(&mut viewer, json!({"type": "offer", "sdp": "v=0"})).await;
    assert_eq!(receive(&mut viewer).await, Value::Null);
    assert_eq!(receive(&mut host).await, Value::Null);

    let mut host = s.socket("/api/host", &key).await.unwrap();
    assert_eq!(receive(&mut host).await["type"], "ready");
    let mut viewer = s.socket("/api/control/1", &alice).await.unwrap();
    assert_eq!(receive(&mut host).await["type"], "request");
    send(&mut host, json!({"type": "accept"})).await;
    assert_eq!(receive(&mut viewer).await["type"], "start");
    assert_eq!(receive(&mut host).await["type"], "start");

    let candidate = json!({"type": "candidate", "candidate": {"candidate": "c1"}});
    for _ in 0..256 {
        send(&mut viewer, candidate.clone()).await;
        assert_eq!(receive(&mut host).await, candidate);
    }
    send(&mut viewer, candidate).await;
    assert_eq!(receive(&mut viewer).await, Value::Null);
    assert_eq!(receive(&mut host).await, Value::Null);
}

#[tokio::test]
async fn reconnect_waits_for_the_host_to_return_but_never_queues_behind_an_active_viewer() {
    let s = Server::start(Path::new(":memory:")).await;
    let alice = s.register("alice").await;
    let device = s.pair(&alice, 1).await;
    let key = format!("Bearer {}", device["token"].as_str().unwrap());
    let mut host = s.socket("/api/host", &key).await.unwrap();
    receive(&mut host).await;
    let mut first = s.socket("/api/control/1", &alice).await.unwrap();
    assert_eq!(receive(&mut host).await["type"], "request");
    assert_eq!(s.socket("/api/control/1", &alice).await.unwrap_err(), 409);
    first.close(None).await.unwrap();
    assert_eq!(receive(&mut host).await, Value::Null);

    let (second, mut host) = tokio::join!(s.socket("/api/control/1", &alice), async {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        s.socket("/api/host", &key).await.unwrap()
    });
    let _second = second.unwrap();
    assert_eq!(receive(&mut host).await["type"], "ready");
    assert_eq!(
        receive(&mut host).await,
        json!({"type":"request","user":"alice"})
    );
}

#[tokio::test]
async fn device_reports_busy_only_while_occupied_by_a_control_session() {
    let legacy: raydesk_shared::Device =
        serde_json::from_str(r#"{"id":7,"name":"Desk","online":true}"#).unwrap();
    assert!(legacy.online && !legacy.busy);

    let s = Server::start(Path::new(":memory:")).await;
    let alice = s.register("alice").await;
    let device = s.pair(&alice, 1).await;
    let key = format!("Bearer {}", device["token"].as_str().unwrap());
    let state = || async {
        let entry = &s.me(&alice).await["orgs"][0]["devices"][0];
        (entry["online"].as_bool(), entry["busy"].as_bool())
    };

    assert_eq!(state().await, (Some(false), Some(false)));

    let mut host = s.socket("/api/host", &key).await.unwrap();
    assert_eq!(receive(&mut host).await["type"], "ready");
    assert_eq!(state().await, (Some(true), Some(false)));

    let mut viewer = s.socket("/api/control/1", &alice).await.unwrap();
    assert_eq!(
        receive(&mut host).await,
        json!({"type":"request","user":"alice"})
    );
    assert_eq!(state().await, (Some(true), Some(true)));

    send(&mut host, json!({"type":"accept"})).await;
    assert_eq!(receive(&mut viewer).await["type"], "start");
    assert_eq!(receive(&mut host).await["type"], "start");
    assert_eq!(state().await, (Some(true), Some(true)));

    viewer.close(None).await.unwrap();
    assert_eq!(receive(&mut host).await, Value::Null);
    drop(host);
    for _ in 0..20 {
        if state().await == (Some(false), Some(false)) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(state().await, (Some(false), Some(false)));

    let mut host = s.socket("/api/host", &key).await.unwrap();
    assert_eq!(receive(&mut host).await["type"], "ready");
    assert_eq!(state().await, (Some(true), Some(false)));
}

#[tokio::test]
async fn expired_account_session_immediately_terminates_an_active_control_session() {
    let clock = ManualClock::new(1_700_000_000);
    let s =
        Server::configured(Config::local(Path::new(":memory:")).with_clock(clock.clone())).await;
    let alice = s.register("alice").await;
    let device = s.pair(&alice, 1).await;
    let mut host = s
        .socket(
            "/api/host",
            &format!("Bearer {}", device["token"].as_str().unwrap()),
        )
        .await
        .unwrap();
    assert_eq!(receive(&mut host).await["type"], "ready");

    let mut viewer = s.socket("/api/control/1", &alice).await.unwrap();
    assert_eq!(receive(&mut host).await["type"], "request");
    send(&mut host, json!({"type": "accept"})).await;
    assert_eq!(receive(&mut viewer).await["type"], "start");
    assert_eq!(receive(&mut host).await["type"], "start");

    clock.advance(86_399);
    assert_eq!(s.get("/api/me", &alice).await.status(), StatusCode::OK);

    clock.advance(1);
    assert_eq!(
        s.get("/api/me", &alice).await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(receive(&mut viewer).await, Value::Null);
    assert_eq!(receive(&mut host).await, Value::Null);
}

#[tokio::test]
async fn forgetting_or_unpairing_a_device_immediately_evicts_idle_and_active_host_connections() {
    let s = Server::start(Path::new(":memory:")).await;
    let alice = s.register("alice").await;

    let d1 = s.pair(&alice, 1).await;
    let id1 = d1["id"].as_i64().unwrap();
    let mut host1 = s
        .socket(
            "/api/host",
            &format!("Bearer {}", d1["token"].as_str().unwrap()),
        )
        .await
        .unwrap();
    assert_eq!(receive(&mut host1).await["type"], "ready");

    let del1 = s
        .client
        .delete(format!("{}/api/devices/{id1}", s.url))
        .header(header::COOKIE, &alice)
        .send()
        .await
        .unwrap();
    assert_eq!(del1.status(), StatusCode::NO_CONTENT);
    let closed_fast =
        tokio::time::timeout(std::time::Duration::from_millis(300), receive(&mut host1))
            .await
            .expect("idle host socket should be evicted immediately without waiting for poll tick");
    assert_eq!(closed_fast, Value::Null);

    let d2 = s.pair(&alice, 1).await;
    let id2 = d2["id"].as_i64().unwrap();
    let mut host2 = s
        .socket(
            "/api/host",
            &format!("Bearer {}", d2["token"].as_str().unwrap()),
        )
        .await
        .unwrap();
    assert_eq!(receive(&mut host2).await["type"], "ready");
    let mut viewer2 = s
        .socket(&format!("/api/control/{id2}"), &alice)
        .await
        .unwrap();
    assert_eq!(receive(&mut host2).await["type"], "request");
    send(&mut host2, json!({"type": "accept"})).await;
    assert_eq!(receive(&mut viewer2).await["type"], "start");
    assert_eq!(receive(&mut host2).await["type"], "start");

    let del2 = s
        .client
        .delete(format!("{}/api/devices/{id2}", s.url))
        .header(header::COOKIE, &alice)
        .send()
        .await
        .unwrap();
    assert_eq!(del2.status(), StatusCode::NO_CONTENT);
    let (h2, v2) = tokio::time::timeout(std::time::Duration::from_millis(300), async {
        tokio::join!(receive(&mut host2), receive(&mut viewer2))
    })
    .await
    .expect("active control session should be evicted immediately on forget");
    assert_eq!((h2, v2), (Value::Null, Value::Null));

    let d3 = s.pair(&alice, 1).await;
    let token3 = d3["token"].as_str().unwrap();
    let mut host3 = s
        .socket("/api/host", &format!("Bearer {token3}"))
        .await
        .unwrap();
    assert_eq!(receive(&mut host3).await["type"], "ready");
    let unpair = s
        .client
        .delete(format!("{}/api/host", s.url))
        .bearer_auth(token3)
        .send()
        .await
        .unwrap();
    assert_eq!(unpair.status(), StatusCode::NO_CONTENT);
    let closed_unpair =
        tokio::time::timeout(std::time::Duration::from_millis(300), receive(&mut host3))
            .await
            .expect("unpaired host socket should be evicted immediately");
    assert_eq!(closed_unpair, Value::Null);
}

#[tokio::test]
async fn relay_only_sessions_get_distinct_short_lived_credentials_after_approval() {
    let mut bad_relay_only = Config::local(Path::new(":memory:"));
    bad_relay_only.relay_only = true;
    assert!(router(bad_relay_only).is_err());

    let mut bad_public = Config::local(Path::new(":memory:"));
    bad_public.relay_listen = Some("127.0.0.1:0".parse().unwrap());
    bad_public.public_ip = Some("https://bad:3478".into());
    assert!(router(bad_public).is_err());

    let mut missing_public = Config::local(Path::new(":memory:"));
    missing_public.origin = Some("https://desk.example".into());
    missing_public.relay_listen = Some("0.0.0.0:0".parse().unwrap());
    assert!(router(missing_public).is_err());

    let mut config = Config::local(Path::new(":memory:"));
    config.relay_listen = Some("127.0.0.1:0".parse().unwrap());
    config.relay_only = true;
    let s = Server::configured(config).await;
    let cookie = s.register("alice").await;
    let d = s.pair(&cookie, 1).await;
    let mut host = s
        .socket(
            "/api/host",
            &format!("Bearer {}", d["token"].as_str().unwrap()),
        )
        .await
        .unwrap();
    receive(&mut host).await;
    let mut control = s.socket("/api/control/1", &cookie).await.unwrap();
    receive(&mut host).await;
    send(&mut host, json!({"type":"accept"})).await;
    let h = receive(&mut host).await;
    let c = receive(&mut control).await;
    assert_eq!(h["relay"], true);
    assert_eq!(c["relay"], true);
    assert_eq!(h["iceServers"].as_array().unwrap().len(), 1);
    let h_turn = &h["iceServers"][0];
    let c_turn = &c["iceServers"][0];
    let urls = h_turn["urls"].as_array().unwrap();
    assert!(urls[0].as_str().unwrap().starts_with("turn:127.0.0.1:"));
    assert!(urls[0].as_str().unwrap().ends_with("?transport=udp"));
    assert!(urls[1].as_str().unwrap().ends_with("?transport=tcp"));
    assert_ne!(h_turn["username"], c_turn["username"]);
    assert_ne!(h_turn["credential"], c_turn["credential"]);

    // Verify minted WebRTC TURN credentials work live over TCP and immediately disconnect on logout.
    let relay_addr: std::net::SocketAddr = urls[0]
        .as_str()
        .unwrap()
        .strip_prefix("turn:")
        .unwrap()
        .strip_suffix("?transport=udp")
        .unwrap()
        .parse()
        .unwrap();
    {
        use hmac::{Hmac, Mac};
        use md5::{Digest as _, Md5};
        use sha1::Sha1;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let mut tcp = tokio::net::TcpStream::connect(relay_addr).await.unwrap();
        let req1 = {
            let mut b = vec![
                0x00, 0x03, 0x00, 0x08, 0x21, 0x12, 0xA4, 0x42, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
            ];
            b.extend_from_slice(&[0x00, 0x19, 0x00, 0x04, 17, 0, 0, 0]);
            b
        };
        tcp.write_all(&req1).await.unwrap();
        let mut h = [0u8; 4];
        tcp.read_exact(&mut h).await.unwrap();
        let len = u16::from_be_bytes([h[2], h[3]]) as usize;
        let mut resp1 = vec![0u8; 20 + len];
        resp1[..4].copy_from_slice(&h);
        tcp.read_exact(&mut resp1[4..]).await.unwrap();
        assert_eq!(u16::from_be_bytes([resp1[0], resp1[1]]), 0x0113);

        // Extract REALM and NONCE from 401 response.
        let mut off = 20;
        let mut realm = Vec::new();
        let mut nonce = Vec::new();
        while off + 4 <= resp1.len() {
            let k = u16::from_be_bytes([resp1[off], resp1[off + 1]]);
            let l = u16::from_be_bytes([resp1[off + 2], resp1[off + 3]]) as usize;
            if k == 0x0014 {
                realm = resp1[off + 4..off + 4 + l].to_vec();
            } else if k == 0x0015 {
                nonce = resp1[off + 4..off + 4 + l].to_vec();
            }
            off += 4 + ((l + 3) & !3);
        }
        let user = c_turn["username"].as_str().unwrap();
        let pass = c_turn["credential"].as_str().unwrap();
        let mut req2 = vec![
            0x00, 0x03, 0x00, 0x00, 0x21, 0x12, 0xA4, 0x42, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
        ];
        let push_attr = |buf: &mut Vec<u8>, kind: u16, val: &[u8]| {
            buf.extend_from_slice(&kind.to_be_bytes());
            buf.extend_from_slice(&(val.len() as u16).to_be_bytes());
            buf.extend_from_slice(val);
            let pad = (4 - (val.len() & 3)) & 3;
            buf.extend(std::iter::repeat_n(0u8, pad));
        };
        push_attr(&mut req2, 0x0019, &[17, 0, 0, 0]);
        push_attr(&mut req2, 0x0006, user.as_bytes());
        push_attr(&mut req2, 0x0014, &realm);
        push_attr(&mut req2, 0x0015, &nonce);
        let adj = ((req2.len() - 20) + 24) as u16;
        req2[2..4].copy_from_slice(&adj.to_be_bytes());
        let ha1: [u8; 16] = Md5::digest(format!(
            "{user}:{}:{pass}",
            std::str::from_utf8(&realm).unwrap()
        ))
        .into();
        let mut mac = Hmac::<Sha1>::new_from_slice(&ha1).unwrap();
        mac.update(&req2);
        push_attr(&mut req2, 0x0008, &mac.finalize().into_bytes());
        tcp.write_all(&req2).await.unwrap();
        tcp.read_exact(&mut h).await.unwrap();
        let len = u16::from_be_bytes([h[2], h[3]]) as usize;
        let mut resp2 = vec![0u8; 20 + len];
        resp2[..4].copy_from_slice(&h);
        tcp.read_exact(&mut resp2[4..]).await.unwrap();
        assert_eq!(u16::from_be_bytes([resp2[0], resp2[1]]), 0x0103);

        // Logging out immediately drops the control session AND closes the live TCP TURN socket!
        assert!(
            s.post("/api/logout", &cookie, json!({}))
                .await
                .status()
                .is_success()
        );
        let mut eof = [0u8; 1];
        let n = tokio::time::timeout(std::time::Duration::from_millis(300), tcp.read(&mut eof))
            .await
            .expect("logout must immediately close active TCP TURN connection")
            .unwrap();
        assert_eq!(n, 0);
    }

    // Non-relay-only mode advertises STUN (no credentials) + TURN (distinct credentials).
    let mut mixed = Config::local(Path::new(":memory:"));
    mixed.relay_listen = Some("127.0.0.1:0".parse().unwrap());
    let s2 = Server::configured(mixed).await;
    let c2 = s2.register("alice").await;
    let d2 = s2.pair(&c2, 1).await;
    let mut host2 = s2
        .socket(
            "/api/host",
            &format!("Bearer {}", d2["token"].as_str().unwrap()),
        )
        .await
        .unwrap();
    receive(&mut host2).await;
    let mut viewer2 = s2.socket("/api/control/1", &c2).await.unwrap();
    receive(&mut host2).await;
    send(&mut host2, json!({"type":"accept"})).await;
    let h2 = receive(&mut host2).await;
    let v2 = receive(&mut viewer2).await;
    assert_eq!(h2["relay"], false);
    assert_eq!(h2["iceServers"].as_array().unwrap().len(), 2);
    assert!(
        h2["iceServers"][0]["urls"][0]
            .as_str()
            .unwrap()
            .starts_with("stun:127.0.0.1:")
    );
    assert!(h2["iceServers"][0].get("username").is_none());
    assert_ne!(
        h2["iceServers"][1]["username"],
        v2["iceServers"][1]["username"]
    );
}

#[tokio::test]
async fn native_transport_mints_embedded_relay_tickets_and_revokes_immediately_on_member_removal() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use raydesk_server::relay::{
        NATIVE_MAGIC, NATIVE_OP_FORWARD, NATIVE_OP_REG_ACK, NATIVE_OP_REGISTER, RelayRole,
    };
    use std::time::Duration;
    use tokio::net::UdpSocket;

    let mut config = Config::local(Path::new(":memory:"));
    config.relay_listen = Some("127.0.0.1:0".parse().unwrap());
    let s = Server::configured(config).await;

    let owner = s.register("alice").await;
    let member = s.register("bob").await;
    let org = s
        .post("/api/orgs", &owner, json!({"name": "研发部"}))
        .await
        .json::<Value>()
        .await
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let invite = s
        .post(&format!("/api/orgs/{org}/invites"), &owner, json!({}))
        .await
        .json::<Value>()
        .await
        .unwrap();
    assert!(
        s.post("/api/join", &member, json!({"code": invite["code"]}))
            .await
            .status()
            .is_success()
    );
    let member_id = s.me(&member).await["id"].as_i64().unwrap();
    let device = s.pair(&owner, org).await;
    let dev_id = device["id"].as_i64().unwrap();
    let key = format!("Bearer {}", device["token"].as_str().unwrap());

    // Unsupported transport query is rejected with 400.
    assert_eq!(
        s.socket(&format!("/api/control/{dev_id}?transport=bogus"), &member)
            .await
            .unwrap_err(),
        400
    );

    let mut host = s.socket("/api/host", &key).await.unwrap();
    assert_eq!(receive(&mut host).await["type"], "ready");
    let mut viewer = s
        .socket(&format!("/api/control/{dev_id}?transport=native"), &member)
        .await
        .unwrap();
    assert_eq!(
        receive(&mut host).await,
        json!({"type": "request", "user": "bob"})
    );
    send(&mut host, json!({"type": "accept"})).await;

    let h_start = receive(&mut host).await;
    let v_start = receive(&mut viewer).await;
    assert_eq!(h_start["type"], "startNative");
    assert_eq!(v_start["type"], "startNative");
    assert_eq!(h_start["sessionId"], v_start["sessionId"]);
    assert_eq!(h_start["relayAddr"], v_start["relayAddr"]);
    assert_ne!(h_start["relayToken"], v_start["relayToken"]);

    // Native offer/answer/candidate forward cleanly across signaling.
    let offer = json!({"type": "nativeOffer", "publicKey": "v-pk", "version": 1, "candidates": ["127.0.0.1:40000"]});
    send(&mut viewer, offer.clone()).await;
    assert_eq!(receive(&mut host).await, offer);
    let answer = json!({"type": "nativeAnswer", "publicKey": "h-pk", "version": 1});
    send(&mut host, answer.clone()).await;
    assert_eq!(receive(&mut viewer).await, answer);
    let cand = json!({"type": "nativeCandidate", "addr": "127.0.0.1:40001"});
    send(&mut host, cand.clone()).await;
    assert_eq!(receive(&mut viewer).await, cand);

    // Minted native relay credentials work live on the embedded UDP relay.
    let relay_addr: std::net::SocketAddr = h_start["relayAddr"].as_str().unwrap().parse().unwrap();
    let sid: [u8; 16] = URL_SAFE_NO_PAD
        .decode(h_start["sessionId"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let h_tok: [u8; 32] = URL_SAFE_NO_PAD
        .decode(h_start["relayToken"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let v_tok: [u8; 32] = URL_SAFE_NO_PAD
        .decode(v_start["relayToken"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();

    let h_udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let v_udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let reg = |role: RelayRole, tok: &[u8; 32]| {
        let mut p = vec![NATIVE_MAGIC, NATIVE_OP_REGISTER, 0, 49];
        p.extend_from_slice(&sid);
        p.push(role as u8);
        p.extend_from_slice(tok);
        p
    };
    let mut buf = [0u8; 256];
    h_udp
        .send_to(&reg(RelayRole::Host, &h_tok), relay_addr)
        .await
        .unwrap();
    let (n, _) = tokio::time::timeout(Duration::from_secs(2), h_udp.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((n, buf[1], buf[20]), (21, NATIVE_OP_REG_ACK, 0));
    v_udp
        .send_to(&reg(RelayRole::Viewer, &v_tok), relay_addr)
        .await
        .unwrap();
    let (n, _) = tokio::time::timeout(Duration::from_secs(2), v_udp.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((n, buf[1], buf[20]), (21, NATIVE_OP_REG_ACK, 0));

    let mut fwd = vec![NATIVE_MAGIC, NATIVE_OP_FORWARD, 0, 21];
    fwd.extend_from_slice(&sid);
    fwd.push(RelayRole::Host as u8);
    fwd.extend_from_slice(b"ping");
    h_udp.send_to(&fwd, relay_addr).await.unwrap();
    let (n, _) = tokio::time::timeout(Duration::from_secs(2), v_udp.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&buf[21..n], b"ping");

    // Removing the member immediately terminates signaling AND revokes the embedded relay ticket!
    let remove = s
        .client
        .delete(format!("{}/api/orgs/{org}/members/{member_id}", s.url))
        .header(header::COOKIE, &owner)
        .send()
        .await
        .unwrap();
    assert_eq!(remove.status(), StatusCode::NO_CONTENT);
    let (h_closed, v_closed) = tokio::time::timeout(Duration::from_millis(300), async {
        tokio::join!(receive(&mut host), receive(&mut viewer))
    })
    .await
    .expect("removing member must immediately close active session");
    assert_eq!((h_closed, v_closed), (Value::Null, Value::Null));

    // Re-registering or forwarding on the revoked native ticket must fail immediately.
    h_udp
        .send_to(&reg(RelayRole::Host, &h_tok), relay_addr)
        .await
        .unwrap();
    let (n, _) = tokio::time::timeout(Duration::from_secs(2), h_udp.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((n, buf[1], buf[20]), (21, NATIVE_OP_REG_ACK, 1));
    h_udp.send_to(&fwd, relay_addr).await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(120), v_udp.recv_from(&mut buf))
            .await
            .is_err(),
        "revoked native relay session must not forward packets"
    );
}
