use crate::common::Server;
use raydesk_server::{Config, ManualClock, router};
use reqwest::{StatusCode, header};
use serde_json::{Value, json};
use std::path::Path;
use tokio::net::TcpListener;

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
async fn answers_and_a_first_organization_come_in_the_language_that_the_request_asks_for() {
    let s = Server::start(Path::new(":memory:")).await;
    let chinese = ("请重新登录", "zh", "alice 的电脑");
    let english = ("Sign in again", "en", "alice's computers");
    for (n, (wanted, (refusal, locale, organization))) in [
        (Some("en-US,en;q=0.9,zh;q=0.8"), english),
        (Some("ZH-Hans-CN,en;q=0.8"), chinese),
        (Some("fr-FR, zh;q=0.8, en;q=0.7"), chinese),
        (Some("fr-FR"), english),
        (None, chinese),
    ]
    .into_iter()
    .enumerate()
    {
        let ask = |request: reqwest::RequestBuilder| match wanted {
            Some(wanted) => request.header(header::ACCEPT_LANGUAGE, wanted),
            None => request,
        };
        let get = |path| ask(s.client.get(format!("{}{path}", s.url))).send();

        let refused = get("/api/me").await.unwrap();
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(refused.headers()[header::CONTENT_TYPE], "application/json");
        assert_eq!(
            refused.json::<Value>().await.unwrap(),
            json!({"error": refusal}),
            "{wanted:?}"
        );

        let texts: Value = get("/locale.json").await.unwrap().json().await.unwrap();
        assert_eq!(texts["locale"], locale);
        assert_eq!(texts["messages"]["error.account.signed_out"], refusal);
        assert_eq!(
            texts["languages"],
            json!([
                {"locale": "en", "name": "English", "switch": "Switch to English"},
                {"locale": "zh", "name": "中文", "switch": "切换到中文"},
            ])
        );

        let name = format!("alice{n}");
        let input = json!({"name": name, "password": "test-passphrase-long"});
        let registered = ask(s
            .client
            .post(format!("{}/api/register", s.url))
            .json(&input));
        let registered = registered.send().await.unwrap();
        let cookie = registered.headers()[header::SET_COOKIE].to_str().unwrap();
        let cookie = cookie.split(';').next().unwrap().to_owned();
        assert_eq!(
            s.me(&cookie).await["orgs"][0]["name"],
            organization.replace("alice", &name)
        );
    }
}

#[tokio::test]
async fn a_server_key_keeps_strangers_from_registering_signing_in_and_using_up_tries() {
    let mut config = Config::local(Path::new(":memory:"));
    config.server_key = Some("test-server-key".into());
    let s = Server::configured(config).await;
    let input = json!({"name":"alice","password":"test-passphrase-long"});
    let mut keyed = input.clone();
    keyed["serverKey"] = json!("test-server-key");
    let mut wrong = input.clone();
    wrong["serverKey"] = json!("test-server-kez");
    for refused in [&input, &wrong] {
        assert_eq!(
            s.post("/api/register", "", refused.clone()).await.status(),
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        s.post("/api/register", "", keyed.clone()).await.status(),
        StatusCode::OK
    );
    for refused in [&input, &wrong].into_iter().cycle().take(12) {
        assert_eq!(
            s.post("/api/login", "", refused.clone()).await.status(),
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        s.post("/api/login", "", keyed).await.status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn login_attempts_are_bounded_and_a_needless_server_key_is_ignored() {
    let s = Server::configured(Config::local(Path::new(":memory:"))).await;
    let input = json!({"name":"alice","password":"test-passphrase-long","serverKey":"left over"});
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
async fn the_right_current_password_ends_the_count_of_wrong_ones() {
    let clock = ManualClock::new(1_700_000_000);
    let s = Server::configured(Config::local(Path::new(":memory:")).with_clock(clock)).await;
    let account = s.register("alice").await;
    let old = "test-passphrase-long";
    let new = "another-passphrase-long";
    let change = async |current: &str| {
        let input = json!({"currentPassword":current,"newPassword":new});
        s.post("/api/password", &account, input).await.status()
    };
    // Together with the registration these are seven tries of eight.
    for _ in 0..6 {
        assert_eq!(change("wrong password").await, StatusCode::FORBIDDEN);
    }
    assert_eq!(change(old).await, StatusCode::NO_CONTENT);
    let login = json!({"name":"alice","password":new});
    assert_eq!(
        s.post("/api/login", "", login).await.status(),
        StatusCode::OK
    );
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

#[tokio::test]
async fn without_a_public_address_any_ip_address_is_served_and_foreign_names_are_not() {
    let s = Server::start(Path::new(":memory:")).await;
    let visit = async |host: &str, origin: &str| {
        s.client
            .get(&s.url)
            .header(header::HOST, host)
            .header(header::ORIGIN, origin)
            .send()
            .await
            .unwrap()
            .status()
    };
    for host in ["192.0.2.7:9120", "[2001:db8::7]:9120", "localhost:9120"] {
        assert_eq!(visit(host, &format!("http://{host}")).await, StatusCode::OK);
        assert_eq!(
            visit(host, "http://other.example").await,
            StatusCode::FORBIDDEN
        );
    }
    for host in ["other.example:9120", "192.0.2.7.other.example"] {
        assert_eq!(
            visit(host, &format!("http://{host}")).await,
            StatusCode::FORBIDDEN
        );
    }
}

#[tokio::test]
async fn a_public_address_may_be_plain_http_and_only_https_marks_cookies_secure() {
    for (scheme, other, secure) in [("http", "https", false), ("https", "http", true)] {
        let mut config = Config::local(Path::new(":memory:"));
        config.origin = Some(format!("{scheme}://desk.example:9120"));
        let s = Server::configured(config).await;
        let register = async |host: &str, origin: String| {
            s.client
                .post(format!("{}/api/register", s.url))
                .header(header::HOST, host)
                .header(header::ORIGIN, origin)
                .json(&json!({"name": "alice", "password": "test-passphrase-long"}))
                .send()
                .await
                .unwrap()
        };
        for (host, origin) in [
            ("desk.example:9120", format!("{other}://desk.example:9120")),
            ("192.0.2.7:9120", format!("{scheme}://192.0.2.7:9120")),
        ] {
            let refused = register(host, origin).await;
            assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        }
        let accepted = register("desk.example:9120", format!("{scheme}://desk.example:9120")).await;
        assert_eq!(accepted.status(), StatusCode::OK);
        let cookie = accepted.headers()[header::SET_COOKIE].to_str().unwrap();
        assert_eq!(cookie.contains("; Secure"), secure, "{scheme}");
    }
    for wrong in ["ftp://desk.example", "http://desk.example/", "desk.example"] {
        let mut config = Config::local(Path::new(":memory:"));
        config.origin = Some(wrong.into());
        assert!(router(config).is_err(), "{wrong}");
    }
}

#[tokio::test]
async fn server_program_serves_the_control_api_on_loopback_and_to_other_computers() {
    for listen in ["127.0.0.1", "0.0.0.0"] {
        let port = TcpListener::bind((listen, 0))
            .await
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut process = tokio::process::Command::new(env!("CARGO_BIN_EXE_raydesk-server"))
            .env("RAYDESK_LISTEN", format!("{listen}:{port}"))
            .env("RAYDESK_DB", ":memory:")
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut status = None;
        for _ in 0..50 {
            if let Ok(r) = reqwest::get(format!("http://127.0.0.1:{port}/api/me")).await {
                status = Some(r.status());
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        process.kill().await.unwrap();
        assert_eq!(status, Some(StatusCode::UNAUTHORIZED), "{listen}");
    }
}

#[tokio::test]
async fn an_unknown_name_takes_as_long_to_refuse_as_a_wrong_password() {
    let server = Server::start(Path::new(":memory:")).await;
    server.register("alice").await;
    let mut fastest = [std::time::Duration::MAX; 2];
    for _ in 0..3 {
        for (name, fastest) in ["alice", "nobody"].into_iter().zip(&mut fastest) {
            let start = std::time::Instant::now();
            let refused = server
                .post("/api/login", "", json!({"name":name,"password":"wrong"}))
                .await;
            assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
            *fastest = start.elapsed().min(*fastest);
        }
    }
    let [wrong_password, unknown_name] = fastest;
    assert!(
        unknown_name > wrong_password / 3,
        "{unknown_name:?} against {wrong_password:?}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_new_database_belongs_to_its_owner_alone() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("accounts.db");
    let server = Server::start(&db).await;
    server.register("alice").await;
    for file in std::fs::read_dir(dir.path()).unwrap() {
        let file = file.unwrap();
        let mode = file.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{:?}", file.file_name());
    }
}
