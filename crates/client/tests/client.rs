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
    d.unpair(&path).await.unwrap();
    assert!(!path.exists());
    assert!(user.profile().await.unwrap().orgs[0].devices.is_empty());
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
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while let Some(msg) = viewer.next().await {
            match msg.unwrap() {
                Message::Close(_) => break,
                Message::Ping(_) | Message::Pong(_) => continue,
                other => panic!("unexpected signaling after decline: {other:?}"),
            }
        }
    })
    .await
    .unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a private 800x600 X server"]
async fn native_viewer_receives_live_frames_controls_host_and_transfers_files() {
    use raydesk_client::{
        platform::Input,
        viewer::{self, Event, Transfer},
    };
    use std::{fs, time::Duration};
    use x11rb::{connection::Connection, protocol::xproto::*};

    tokio::time::timeout(Duration::from_secs(20), async {
        let (x, i) = x11rb::connect(None).unwrap();
        let root = x.setup().roots[i].root;
        x.change_window_attributes(
            root,
            &ChangeWindowAttributesAux::new().background_pixel(0x1155dd),
        )
        .unwrap();
        x.clear_area(false, root, 0, 0, 0, 0)
            .unwrap()
            .check()
            .unwrap();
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
        let options = HostOptions {
            cpu: true,
            inbox: dir.path().join("host"),
            ..Default::default()
        };
        let host = tokio::spawn(async move { serve_once(&machine, options, tx).await });
        assert!(matches!(rx.recv().await, Some(HostEvent::Ready)));
        let mut view = viewer::connect(user.clone(), 1, dir.path().join("viewer"));
        let Some(HostEvent::Request { reply, .. }) = rx.recv().await else {
            panic!("consent")
        };
        reply.send(true).unwrap();
        let mut connected = false;
        let mut frame_count = 0;
        let mut first_picture = None;
        let mut step = 0;
        let body = (0..131_091).map(|i| (i % 251) as u8).collect::<Vec<_>>();
        let local = dir.path().join("sample.txt");
        fs::write(&local, &body).unwrap();
        loop {
            match view.events.recv().await.unwrap() {
                Event::Ready { relay } => {
                    assert!(!relay);
                    connected = true;
                }
                Event::Frame => {
                    let image = view.take_frame().unwrap();
                    assert_eq!((image.width, image.height), (800, 600));
                    assert!(image.bgra[0] > 200 && image.bgra[2] < 40);
                    frame_count += 1;
                    let first = first_picture.get_or_insert_with(std::time::Instant::now);
                    assert!(
                        frame_count <= 4 || first.elapsed() > Duration::from_millis(500),
                        "continuous retransmission of an idle screen"
                    );
                }
                Event::Complete(_) if step == 1 => {
                    assert_eq!(fs::read(dir.path().join("host/sample.txt")).unwrap(), body);
                    view.files.send(Transfer::List).await.unwrap();
                    step = 2;
                }
                Event::Items(list) if step == 2 => {
                    assert_eq!(list.len(), 1);
                    assert_eq!(list[0].size, body.len() as u64);
                    view.files
                        .send(Transfer::Download(list[0].name.clone()))
                        .await
                        .unwrap();
                    step = 3;
                }
                Event::Complete(_) if step == 3 => {
                    assert_eq!(
                        fs::read(dir.path().join("viewer/sample.txt")).unwrap(),
                        body
                    );
                    let pos = x.query_pointer(root).unwrap().reply().unwrap();
                    assert_eq!((pos.root_x, pos.root_y), (799, 0));
                    break;
                }
                Event::Progress { .. } | Event::Stats { .. } => {}
                event => panic!("unexpected {event:?}"),
            }
            if connected
                && first_picture.is_some_and(|t| t.elapsed() >= Duration::from_millis(500))
                && step == 0
            {
                view.input
                    .send(Input::Move {
                        x: 65535,
                        y: 0,
                        seq: 1,
                    })
                    .await
                    .unwrap();
                view.files
                    .send(Transfer::Upload(local.clone()))
                    .await
                    .unwrap();
                step = 1;
            }
        }
        user.logout().await.unwrap();
        host.await.unwrap().unwrap();
        while let Some(event) = view.events.recv().await {
            if matches!(event, Event::Closed(_)) {
                return;
            }
        }
        panic!("missing disconnect event")
    })
    .await
    .unwrap()
}
