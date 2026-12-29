use raydesk_server::{Config, ManualClock, router};
use reqwest::{Client, Response, StatusCode, header};
use serde_json::{Value, json};
use std::path::Path;
use tokio::net::TcpListener;

struct Server {
    url: String,
    client: Client,
}

impl Server {
    async fn start(path: &Path) -> Self {
        Self::configured(Config::local(path)).await
    }

    async fn configured(config: Config) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let app = router(config).unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            url,
            client: Client::new(),
        }
    }

    async fn post(&self, path: &str, cookie: &str, body: Value) -> Response {
        self.client
            .post(format!("{}{path}", self.url))
            .header(header::COOKIE, cookie)
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    async fn get(&self, path: &str, cookie: &str) -> Response {
        self.client
            .get(format!("{}{path}", self.url))
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap()
    }

    async fn register(&self, name: &str) -> String {
        let response = self
            .post(
                "/api/register",
                "",
                json!({"name":name,"password":"test-passphrase-long"}),
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let value = response.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(value.contains("HttpOnly") && value.contains("SameSite=Strict"));
        value.split(';').next().unwrap().to_owned()
    }

    async fn me(&self, cookie: &str) -> Value {
        self.get("/api/me", cookie)
            .await
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn registration_creates_a_private_organization_and_requires_a_session() {
    let server = Server::start(Path::new(":memory:")).await;
    assert_eq!(
        server.get("/api/me", "").await.status(),
        StatusCode::UNAUTHORIZED
    );
    let cookie = server.register("alice").await;
    let profile = server.me(&cookie).await;
    assert_eq!(profile["name"], "alice");
    assert_eq!(profile["orgs"][0]["role"], "owner");
    assert_eq!(profile["orgs"][0]["devices"], json!([]));
}

#[tokio::test]
async fn saved_account_survives_restart_and_logout_invalidates_only_that_session() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("accounts.db");
    let server = Server::start(&db).await;
    let first = server.register("alice").await;
    let server = Server::start(&db).await;
    let invalid = server
        .post("/api/login", "", json!({"name":"alice","password":"wrong"}))
        .await;
    assert_eq!(invalid.status(), StatusCode::UNAUTHORIZED);
    let login = server
        .post(
            "/api/login",
            "",
            json!({"name":"alice","password":"test-passphrase-long"}),
        )
        .await;
    assert_eq!(login.status(), StatusCode::OK);
    let second = login.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    assert_ne!(first, second);
    assert_eq!(server.me(second).await, server.me(&first).await);
    assert!(
        server
            .post("/api/logout", second, json!({}))
            .await
            .status()
            .is_success()
    );
    assert_eq!(
        server.get("/api/me", second).await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(server.me(&first).await["name"], "alice");
}

#[tokio::test]
async fn changing_password_preserves_the_profile_and_signs_out_all_own_sessions() {
    let s = Server::start(Path::new(":memory:")).await;
    let account = s.register("alice").await;
    let other = s.register("bruce").await;
    let before = s.me(&account).await;
    let old = "test-passphrase-long";
    let new = "  another passphrase with spaces ";
    let login = |password| {
        s.post(
            "/api/login",
            "",
            json!({"name":"alice","password":password}),
        )
    };
    let second = login(old).await;
    let second = second.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let change = |current, next| json!({"currentPassword":current,"newPassword":next});
    for (cookie, current, next, status) in [
        ("", old, new, StatusCode::UNAUTHORIZED),
        (
            account.as_str(),
            "wrong password",
            new,
            StatusCode::FORBIDDEN,
        ),
        (&account, old, "short", StatusCode::BAD_REQUEST),
        (&account, old, old, StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(
            s.post("/api/password", cookie, change(current, next))
                .await
                .status(),
            status
        );
    }
    assert_eq!(s.me(second).await, before);
    let changed = s.post("/api/password", &account, change(old, new)).await;
    assert_eq!(changed.status(), StatusCode::NO_CONTENT);
    assert!(
        changed.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
    for cookie in [account.as_str(), second] {
        assert_eq!(
            s.get("/api/me", cookie).await.status(),
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(s.me(&other).await["name"], "bruce");
    assert_eq!(login(old).await.status(), StatusCode::UNAUTHORIZED);
    let fresh = login(new).await;
    assert_eq!(fresh.status(), StatusCode::OK);
    assert_eq!(
        s.me(fresh.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap())
            .await,
        before
    );
}

#[tokio::test]
async fn only_the_owner_can_invite_and_remove_members_and_codes_are_single_use() {
    let s = Server::start(Path::new(":memory:")).await;
    let owner = s.register("alice").await;
    let member = s.register("bruce").await;
    let new_org = s
        .post("/api/orgs", &owner, json!({"name":"测试实验室"}))
        .await;
    assert_eq!(new_org.status(), StatusCode::OK);
    let org = new_org.json::<Value>().await.unwrap()["id"]
        .as_i64()
        .unwrap();
    let path = format!("/api/orgs/{org}/invites");
    assert_eq!(
        s.post(&path, &member, json!({})).await.status(),
        StatusCode::FORBIDDEN
    );
    let invite = s
        .post(&path, &owner, json!({}))
        .await
        .json::<Value>()
        .await
        .unwrap();
    let join = json!({"code":invite["code"]});
    assert!(
        s.post("/api/join", &member, join.clone())
            .await
            .status()
            .is_success()
    );
    let joined = s.me(&member).await;
    assert_eq!(joined["orgs"][1]["role"], "member");
    assert_eq!(joined["orgs"][1]["name"], "测试实验室");
    assert_eq!(
        s.post(&path, &member, json!({})).await.status(),
        StatusCode::FORBIDDEN
    );
    let remove = format!("{}/api/orgs/{org}/members/{}", s.url, joined["id"]);
    let revoke = s
        .client
        .delete(&remove)
        .header(header::COOKIE, &owner)
        .send()
        .await
        .unwrap();
    assert!(revoke.status().is_success());
    assert_eq!(s.me(&member).await["orgs"].as_array().unwrap().len(), 1);
    assert_eq!(
        s.post("/api/join", &member, join).await.status(),
        StatusCode::BAD_REQUEST
    );
}

impl Server {
    async fn pair(&self, cookie: &str, org: i64) -> Value {
        let response = self
            .post(&format!("/api/orgs/{org}/pairings"), cookie, json!({}))
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let pairing = response.json::<Value>().await.unwrap();
        let body = json!({"code":pairing["code"],"name":"Workstation"});
        let enrollment = self
            .post("/api/pair", "", body.clone())
            .await
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(
            self.post("/api/pair", "", body).await.status(),
            StatusCode::BAD_REQUEST
        );
        enrollment
    }
}

#[tokio::test]
async fn paired_device_is_remembered_without_disclosing_its_token() {
    let s = Server::start(Path::new(":memory:")).await;
    let alice = s.register("alice").await;
    let bob = s.register("bob").await;
    let device = s.pair(&alice, 1).await;
    let secret = device["token"].as_str().unwrap();
    assert!(secret.len() >= 32);
    let profile = s.me(&alice).await;
    assert_eq!(
        profile["orgs"][0]["devices"][0],
        json!({"id":device["id"],"name":"Workstation","online":false,"busy":false})
    );
    assert_eq!(profile["orgs"][0]["members"][0]["name"], "alice");
    assert!(!profile.to_string().contains(secret));
    assert_eq!(s.me(&bob).await["orgs"][0]["devices"], json!([]));
    let path = format!("/api/devices/{}", device["id"]);
    assert_eq!(
        s.post(&path, &bob, json!({"name":"Changed"}))
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert!(
        s.post(&path, &alice, json!({"name":"Studio"}))
            .await
            .status()
            .is_success()
    );
    assert_eq!(
        s.me(&alice).await["orgs"][0]["devices"][0]["name"],
        "Studio"
    );
    let delete = s
        .client
        .delete(format!("{}{path}", s.url))
        .header(header::COOKIE, &alice)
        .send()
        .await
        .unwrap();
    assert!(delete.status().is_success());
    assert_eq!(s.me(&alice).await["orgs"][0]["devices"], json!([]));
}

#[tokio::test]
async fn cross_origin_requests_cannot_use_a_local_session() {
    let s = Server::start(Path::new(":memory:")).await;
    let cookie = s.register("alice").await;
    let url = format!("{}/api/orgs/1/pairings", s.url);
    let res = s
        .client
        .post(&url)
        .header(header::COOKIE, &cookie)
        .header(header::ORIGIN, "https://other.example")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = s
        .client
        .post(&url)
        .header(header::COOKIE, &cookie)
        .header(header::HOST, "other.example")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = s
        .client
        .get(format!("{}/api/me", s.url))
        .header(header::COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
}

use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};
type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

impl Server {
    async fn socket(&self, path: &str, auth: &str) -> Result<Socket, u16> {
        let mut req = format!("{}{path}", self.url.replace("http://", "ws://"))
            .into_client_request()
            .unwrap();
        let key = if path == "/api/host" {
            header::AUTHORIZATION
        } else {
            header::COOKIE
        };
        req.headers_mut().insert(key, auth.parse().unwrap());
        match connect_async(req).await {
            Ok((ws, _)) => Ok(ws),
            Err(tokio_tungstenite::tungstenite::Error::Http(res)) => Err(res.status().as_u16()),
            Err(e) => panic!("{e}"),
        }
    }
}

async fn receive(ws: &mut Socket) -> Value {
    tokio::time::timeout(std::time::Duration::from_secs(4), async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Text(s))) => return serde_json::from_str(&s).unwrap(),
                Some(Ok(Message::Ping(_))) => ws.flush().await.unwrap(),
                _ => return Value::Null,
            }
        }
    })
    .await
    .expect("signaling timed out")
}

async fn send(ws: &mut Socket, msg: Value) {
    ws.send(Message::text(msg.to_string())).await.unwrap();
}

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
async fn relay_only_sessions_get_distinct_short_lived_credentials_after_approval() {
    let mut config = Config::local(Path::new(":memory:"));
    config.ice_urls = vec![
        "stun:turn.example:3478".into(),
        "turn:turn.example:3478?transport=udp".into(),
    ];
    config.turn_secret = Some("local-test-turn-shared-secret-123456".into());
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
    let turn = &h["iceServers"][1];
    assert!(turn["username"].as_str().unwrap().contains(':'));
    assert_ne!(turn["credential"], c["iceServers"][1]["credential"]);
    assert!(!h.to_string().contains("local-test-turn-shared-secret"));
    assert!(h["iceServers"][0].get("username").is_none());
}

#[tokio::test]
async fn registration_can_require_an_invitation_and_login_attempts_are_bounded() {
    let mut config = Config::local(Path::new(":memory:"));
    config.signup_key = Some("test-registration".into());
    let s = Server::configured(config).await;
    let mut input = json!({"name":"alice","password":"test-passphrase-long"});
    assert_eq!(
        s.post("/api/register", "", input.clone()).await.status(),
        StatusCode::FORBIDDEN
    );
    input["signupKey"] = json!("test-registration");
    assert_eq!(
        s.post("/api/register", "", input).await.status(),
        StatusCode::OK
    );
    for _ in 0..8 {
        assert_eq!(
            s.post(
                "/api/login",
                "",
                json!({"name":"missing","password":"wrong"})
            )
            .await
            .status(),
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        s.post(
            "/api/login",
            "",
            json!({"name":"Missing","password":"wrong"})
        )
        .await
        .status(),
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn server_program_serves_the_control_api_on_loopback() {
    let free = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap();
    let mut process = tokio::process::Command::new(env!("CARGO_BIN_EXE_raydesk-server"))
        .env("RAYDESK_LISTEN", free.to_string())
        .env("RAYDESK_DB", ":memory:")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut status = None;
    for _ in 0..50 {
        if let Ok(r) = reqwest::get(format!("http://{free}/api/me")).await {
            status = Some(r.status());
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    process.kill().await.unwrap();
    assert_eq!(status, Some(StatusCode::UNAUTHORIZED));
}

#[tokio::test]
async fn browser_can_bootstrap_without_spurious_login_errors() {
    let server = Server::start(Path::new(":memory:")).await;
    assert_eq!(
        server.get("/api/session", "").await.status(),
        StatusCode::NO_CONTENT
    );
    let cookie = server.register("alice").await;
    let data: Value = server
        .get("/api/session", &cookie)
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(data, server.me(&cookie).await);
    server.post("/api/logout", &cookie, json!({})).await;
    assert_eq!(
        server.get("/api/session", &cookie).await.status(),
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn a_machine_can_revoke_only_its_own_pairing_without_a_controller_login() {
    let s = Server::start(Path::new(":memory:")).await;
    let owner = s.register("alice").await;
    let machine = s.pair(&owner, 1).await;
    let other = s.pair(&owner, 1).await;
    let path = format!("{}/api/host", s.url);
    let missing = s
        .client
        .delete(&path)
        .header(header::COOKIE, &owner)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);
    for _ in 0..2 {
        let revoke = s
            .client
            .delete(&path)
            .bearer_auth(machine["token"].as_str().unwrap())
            .send()
            .await
            .unwrap();
        assert_eq!(revoke.status(), StatusCode::NO_CONTENT);
    }
    let devices = s.me(&owner).await;
    let remaining = devices["orgs"][0]["devices"].as_array().unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0]["id"], other["id"]);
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
async fn pairing_and_invite_codes_expire_after_ten_minutes() {
    let clock = ManualClock::new(1_700_000_000);
    let s =
        Server::configured(Config::local(Path::new(":memory:")).with_clock(clock.clone())).await;
    let owner = s.register("alice").await;
    let member = s.register("bob").await;
    let org = s
        .post("/api/orgs", &owner, json!({"name": "测试组"}))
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
    let pairing = s
        .post(&format!("/api/orgs/{org}/pairings"), &owner, json!({}))
        .await
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(invite["expires"], 1_700_000_600);
    assert_eq!(pairing["expires"], 1_700_000_600);

    clock.advance(599);
    assert_eq!(
        s.post("/api/join", &member, json!({"code": invite["code"]}))
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        s.post(
            "/api/pair",
            "",
            json!({"code": pairing["code"], "name": "StillValid"}),
        )
        .await
        .status(),
        StatusCode::OK
    );

    let expired_invite = s
        .post(&format!("/api/orgs/{org}/invites"), &owner, json!({}))
        .await
        .json::<Value>()
        .await
        .unwrap();
    let expired_pairing = s
        .post(&format!("/api/orgs/{org}/pairings"), &owner, json!({}))
        .await
        .json::<Value>()
        .await
        .unwrap();
    let carol = s.register("carol").await;

    clock.advance(600);
    assert_eq!(
        s.post("/api/join", &carol, json!({"code": expired_invite["code"]}),)
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        s.post(
            "/api/pair",
            "",
            json!({"code": expired_pairing["code"], "name": "TooLate"}),
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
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
async fn login_rate_limit_recovers_after_sixty_seconds() {
    let clock = ManualClock::new(1_700_000_000);
    let s =
        Server::configured(Config::local(Path::new(":memory:")).with_clock(clock.clone())).await;
    s.register("alice").await;
    clock.advance(60);

    for _ in 0..8 {
        assert_eq!(
            s.post(
                "/api/login",
                "",
                json!({"name": "alice", "password": "wrong-passphrase-1"}),
            )
            .await
            .status(),
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        s.post(
            "/api/login",
            "",
            json!({"name": "alice", "password": "test-passphrase-long"}),
        )
        .await
        .status(),
        StatusCode::TOO_MANY_REQUESTS
    );

    clock.advance(59);
    assert_eq!(
        s.post(
            "/api/login",
            "",
            json!({"name": "alice", "password": "test-passphrase-long"}),
        )
        .await
        .status(),
        StatusCode::TOO_MANY_REQUESTS
    );

    clock.advance(1);
    assert_eq!(
        s.post(
            "/api/login",
            "",
            json!({"name": "alice", "password": "test-passphrase-long"}),
        )
        .await
        .status(),
        StatusCode::OK
    );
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
