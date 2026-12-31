use crate::common::{Server, cookie};
use raydesk_server::{Config, ManualClock};
use reqwest::{StatusCode, header};
use serde_json::{Value, json};
use std::path::Path;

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
        json!({"id":device["id"],"name":"Workstation","online":false,"busy":false,"own":true})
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
async fn a_machine_belongs_to_the_account_that_enrolled_it() {
    let s = Server::start(Path::new(":memory:")).await;
    let alice = s.register("alice").await;
    let bob = s.register("bob").await;
    s.join(&alice, 1, &bob).await;
    let enroll = async |cookie: &str, name: &str| {
        let code = s
            .post("/api/orgs/1/pairings", &alice, json!({}))
            .await
            .json::<Value>()
            .await
            .unwrap()["code"]
            .clone();
        s.post("/api/pair", cookie, json!({"code":code,"name":name}))
            .await
    };
    let own = async |cookie: &str| -> Vec<bool> {
        let profile = s.me(cookie).await;
        let orgs = profile["orgs"].as_array().unwrap();
        let shared = orgs.iter().find(|org| org["id"] == 1).unwrap();
        let devices = shared["devices"].as_array().unwrap();
        devices
            .iter()
            .map(|d| d["own"].as_bool().unwrap())
            .collect()
    };

    // Without a login the code speaks for the owner who issued it.
    let first = enroll("", "A").await.json::<Value>().await.unwrap();
    assert_eq!(first["account"], "alice");
    let second = enroll(&bob, "B").await.json::<Value>().await.unwrap();
    assert_eq!(second["account"], "bob");
    assert_eq!(own(&alice).await, [true, false]);
    assert_eq!(own(&bob).await, [false, true]);

    // A login that ended must not hand the machine to someone else.
    s.post("/api/logout", &bob, json!({})).await;
    assert_eq!(enroll(&bob, "C").await.status(), StatusCode::UNAUTHORIZED);
}

/// The table of machines as the first releases created it, and as 0.1.3 extended it.
const OLD_DEVICES: &str = "DROP TABLE devices;
    CREATE TABLE devices (
        id INTEGER PRIMARY KEY AUTOINCREMENT, org INTEGER NOT NULL REFERENCES orgs,
        name TEXT NOT NULL, token BLOB UNIQUE NOT NULL
    );
    CREATE INDEX device_organization ON devices(org);
    INSERT INTO devices(org,name,token) VALUES (1,'Shared',x'01'), (2,'Alone',x'02');";
const DEVICE_ACCOUNTS: &str = "ALTER TABLE devices ADD COLUMN account INTEGER REFERENCES accounts;
    UPDATE devices SET account=2 WHERE id=1;";

#[tokio::test]
async fn an_older_database_gets_numbers_and_gives_direct_access_only_to_a_known_account() {
    for (extension, own) in [("", [false, true]), (DEVICE_ACCOUNTS, [true, false])] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.db");
        {
            let s = Server::start(&path).await;
            let alice = s.register("alice").await;
            let bob = s.register("bob").await;
            s.join(&alice, 1, &bob).await;
        }
        let old = rusqlite::Connection::open(&path).unwrap();
        old.execute_batch(OLD_DEVICES).unwrap();
        old.execute_batch(extension).unwrap();
        drop(old);

        let mut numbers = Vec::new();
        for _ in 0..2 {
            let s = Server::start(&path).await;
            let login = json!({"name":"bob","password":"test-passphrase-long"});
            let bob = cookie(&s.post("/api/login", "", login).await);
            let profile = s.me(&bob).await;
            let devices = [0, 1].map(|org| profile["orgs"][org]["devices"][0].clone());
            assert_eq!(
                devices.clone().map(|d| d["name"].clone()),
                ["Shared", "Alone"]
            );
            assert_eq!(devices.clone().map(|d| d["own"].clone()), own);
            numbers.push(devices.map(|d| d["id"].as_i64().unwrap()));
        }
        assert_eq!(numbers[0], numbers[1]);
        assert!(
            numbers[0]
                .iter()
                .all(|id| (100_000_000..1_000_000_000).contains(id))
        );
    }
}
