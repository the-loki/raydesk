use raydesk_client::api::{Machine, Server};
use raydesk_server::{Config, router};
use serde_json::json;
use std::path::Path;

async fn server() -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = router(Config::local(Path::new(":memory:"))).unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Server::new(&url).unwrap()
}

#[tokio::test]
async fn native_account_enrolls_a_machine_and_keeps_its_local_secret_private() {
    assert!(Server::new("http://remote.example").is_err());
    assert!(Server::new("https://alice@example.com").is_err());
    let s = server().await;
    let user = s
        .auth("alice", "test-passphrase-long", Some(""))
        .await
        .unwrap();
    let invite = user.post("/api/orgs/1/pairings", json!({})).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("machine.json");
    s.pair("Studio", invite["code"].as_str().unwrap(), &path)
        .await
        .unwrap();
    let d = Machine::load(&path).unwrap();
    assert_eq!(d.enrollment.id, 1);
    assert_eq!(d.enrollment.organization, "alice 的设备");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o077,
            0
        );
    }
    user.logout().await.unwrap();
    assert!(user.profile().await.is_err());
    let user = s.auth("alice", "test-passphrase-long", None).await.unwrap();
    assert_eq!(
        user.profile().await.unwrap().orgs[0].devices[0].name,
        "Studio"
    );
}

use futures_util::StreamExt;
use raydesk_client::host::{HostEvent, HostOptions, serve_once};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

#[tokio::test]
async fn attended_host_identifies_the_caller_and_can_decline_before_opening_a_display() {
    let s = server().await;
    let user = s
        .auth("alice", "test-passphrase-long", Some(""))
        .await
        .unwrap();
    let invite = user.post("/api/orgs/1/pairings", json!({})).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let machine = s
        .pair(
            "Studio",
            invite["code"].as_str().unwrap(),
            &dir.path().join("machine.json"),
        )
        .await
        .unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let url = machine.server.clone();
    let host = tokio::spawn(async move { serve_once(&machine, HostOptions::default(), tx).await });
    assert!(matches!(rx.recv().await, Some(HostEvent::Ready)));
    let resp = reqwest::Client::new()
        .post(format!("{url}/api/login"))
        .json(&json!({"name":"alice","password":"test-passphrase-long"}))
        .send()
        .await
        .unwrap();
    let cookie = resp.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let mut req = format!("{}/api/control/1", url.replace("http", "ws"))
        .into_client_request()
        .unwrap();
    req.headers_mut().insert("cookie", cookie.parse().unwrap());
    let (mut viewer, _) = connect_async(req).await.unwrap();
    let Some(HostEvent::Request { user, reply }) = rx.recv().await else {
        panic!("missing consent request")
    };
    assert_eq!(user, "alice");
    reply.send(false).unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(4), host)
            .await
            .unwrap()
            .unwrap()
            .is_ok()
    );
    assert!(matches!(
        viewer.next().await,
        None | Some(Ok(Message::Close(_)))
    ));
}
