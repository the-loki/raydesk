//! Machines and callers without an account.

use crate::common::{Server, control, cookie, receive, send};
use raydesk_server::{Config, ManualClock};
use reqwest::StatusCode;
use serde_json::{Value, json};
use std::path::Path;

async fn machine(s: &Server, pass: &str, name: &str) -> Value {
    let response = s.post("/api/host", pass, json!({"name":name})).await;
    assert_eq!(response.status(), StatusCode::OK);
    response.json().await.unwrap()
}

async fn online(s: &Server, device: &Value) -> crate::common::Socket {
    let key = format!("Bearer {}", device["token"].as_str().unwrap());
    let mut host = s.socket("/api/host?guests=true", &key).await.unwrap();
    let ready = receive(&mut host).await;
    assert_eq!(
        (&ready["type"], &ready["id"]),
        (&json!("ready"), &device["id"])
    );
    host
}

#[tokio::test]
async fn a_machine_without_an_account_is_reached_by_its_number_and_a_secret() {
    let mut config = Config::local(Path::new(":memory:"));
    config.server_key = Some("hub-key".into());
    let s = Server::configured(config).await;
    let name = json!({"name":"Laptop"});
    assert_eq!(
        s.post("/api/host", "", name).await.status(),
        StatusCode::FORBIDDEN
    );
    for wrong in [json!({}), json!({"serverKey":"guess"})] {
        assert_eq!(
            s.post("/api/guest", "", wrong).await.status(),
            StatusCode::FORBIDDEN
        );
    }
    let pass = s
        .post("/api/guest", "", json!({"serverKey":"hub-key"}))
        .await;
    assert_eq!(pass.status(), StatusCode::NO_CONTENT);
    let pass = cookie(&pass);
    assert!(!pass.contains("hub-key"));

    let device = machine(&s, &pass, "Laptop").await;
    assert!((100_000_000..1_000_000_000).contains(&device["id"].as_i64().unwrap()));
    assert_eq!(
        (&device["organization"], &device["account"]),
        (&json!(""), &json!(""))
    );
    let path = control(&device);
    assert_eq!(s.socket(&path, &pass).await.unwrap_err(), 404);
    let mut host = online(&s, &device).await;
    assert_eq!(s.socket(&path, "").await.unwrap_err(), 403);
    assert_eq!(s.socket("/api/control/7", &pass).await.unwrap_err(), 404);

    // Callers who have not sent a secret do not keep others away from the machine.
    let _silent = s.socket(&path, &pass).await.unwrap();
    let mut viewer = s.socket(&path, &pass).await.unwrap();
    let unlock = json!({"type":"unlock","secret":"12345678"});
    send(&mut viewer, unlock.clone()).await;
    assert_eq!(
        receive(&mut host).await,
        json!({"type":"request","user":"","own":false})
    );
    assert_eq!(receive(&mut host).await, unlock);
    send(&mut host, json!({"type":"accept"})).await;
    assert_eq!(receive(&mut viewer).await["type"], "start");
    assert_eq!(s.socket(&path, &pass).await.unwrap_err(), 409);
}

#[tokio::test]
async fn a_machine_that_joins_an_account_keeps_its_number_and_opens_to_that_account() {
    let s = Server::start(Path::new(":memory:")).await;
    let device = machine(&s, "", "Laptop").await;
    let mut host = online(&s, &device).await;
    let alice = s.register("alice").await;
    let code = s.post("/api/orgs/1/pairings", &alice, json!({})).await;
    let code = code.json::<Value>().await.unwrap()["code"].clone();
    let join = async |token: &str| {
        s.client
            .post(format!("{}/api/pair", s.url))
            .header("cookie", &alice)
            .bearer_auth(token)
            .json(&json!({"name":"Studio","code":code}))
            .send()
            .await
            .unwrap()
    };
    assert_eq!(join("unknown").await.status(), StatusCode::UNAUTHORIZED);
    let token = device["token"].as_str().unwrap();
    let joined = join(token).await.json::<Value>().await.unwrap();
    assert_eq!(
        (&joined["id"], &joined["token"]),
        (&device["id"], &device["token"])
    );

    // The machine learns about its account when it returns.
    assert_eq!(receive(&mut host).await, Value::Null);
    let key = format!("Bearer {token}");
    let mut host = s.socket("/api/host", &key).await.unwrap();
    assert_eq!(
        receive(&mut host).await,
        json!({"type":"ready","id":device["id"],"organization":joined["organization"],"account":"alice"})
    );
    let listed = &s.me(&alice).await["orgs"][0]["devices"][0];
    assert_eq!(
        (&listed["name"], &listed["own"]),
        (&json!("Studio"), &json!(true))
    );
    let _viewer = s.socket(&control(&device), &alice).await.unwrap();
    assert_eq!(receive(&mut host).await["own"], true);

    // Its secret alone does not take the machine into another organization.
    let mallory = s.register("mallory").await;
    let code = s.post("/api/orgs/2/pairings", &mallory, json!({})).await;
    let code = code.json::<Value>().await.unwrap()["code"].clone();
    let stolen = s
        .client
        .post(format!("{}/api/pair", s.url))
        .bearer_auth(token)
        .json(&json!({"name":"Studio","code":code}));
    assert_eq!(stolen.send().await.unwrap().status(), StatusCode::CONFLICT);
    assert_eq!(s.me(&alice).await["orgs"][0]["devices"][0]["own"], true);
}

#[tokio::test]
async fn a_machine_of_an_earlier_version_is_there_for_members_only() {
    let s = Server::start(Path::new(":memory:")).await;
    let (alice, bob) = (s.register("alice").await, s.register("bob").await);
    let device = s.pair(&alice, 1).await;
    let key = format!("Bearer {}", device["token"].as_str().unwrap());
    let path = control(&device);
    let mut host = s.socket("/api/host", &key).await.unwrap();
    receive(&mut host).await;
    for stranger in ["", &bob] {
        assert_eq!(s.socket(&path, stranger).await.unwrap_err(), 404);
    }
    s.join(&alice, 1, &bob).await;
    let mut member = s.socket(&path, &bob).await.unwrap();
    send(&mut member, json!({"type":"unlock","secret":"12345678"})).await;
    assert_eq!(receive(&mut host).await["user"], "bob");
}

#[tokio::test]
async fn strangers_cannot_fill_the_server_with_machines() {
    let clock = ManualClock::new(1_700_000_000);
    let s =
        Server::configured(Config::local(Path::new(":memory:")).with_clock(clock.clone())).await;
    let first = machine(&s, "", "First").await;
    let used = machine(&s, "", "Used").await;
    for n in 2..60 {
        machine(&s, "", &format!("M{n}")).await;
    }
    let next = json!({"name":"Next"});
    let refused = s.post("/api/host", "", next).await;
    assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);

    // Machines that stayed away for a year make room.
    clock.advance(300 * 86400);
    drop(online(&s, &used).await);
    clock.advance(100 * 86400);
    machine(&s, "", "Late").await;
    online(&s, &used).await;
    let key = format!("Bearer {}", first["token"].as_str().unwrap());
    assert_eq!(s.socket("/api/host", &key).await.unwrap_err(), 401);
}

#[tokio::test]
async fn a_program_may_stay_signed_in_for_a_month_and_a_browser_for_a_day() {
    let clock = ManualClock::new(1_700_000_000);
    let s =
        Server::configured(Config::local(Path::new(":memory:")).with_clock(clock.clone())).await;
    let browser = s.register("alice").await;
    let login = json!({"name":"alice","password":"test-passphrase-long","remember":true});
    let program = cookie(&s.post("/api/login", "", login).await);
    clock.advance(86400);
    assert_eq!(
        s.get("/api/me", &browser).await.status(),
        StatusCode::UNAUTHORIZED
    );
    clock.advance(28 * 86400);
    assert_eq!(s.get("/api/me", &program).await.status(), StatusCode::OK);
    clock.advance(86400);
    assert_eq!(
        s.get("/api/me", &program).await.status(),
        StatusCode::UNAUTHORIZED
    );
}
