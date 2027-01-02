use raydesk_client::{
    api::{Machine, Refused, Server, computer_name, default_inbox_dir},
    settings::{Fit, Mouse, PictureSettings, Recent, SavedAccount, Settings},
};
use raydesk_server::{Config, router};
use raydesk_shared::Role;
use serde_json::json;
use std::path::Path;

async fn server() -> Server {
    configured(Config::local(Path::new(":memory:"))).await
}

async fn configured(config: Config) -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = router(config).unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Server::new(&url).unwrap()
}

#[test]
fn a_server_address_is_plain_http_or_https_without_a_path_or_account() {
    for address in [
        "http://192.0.2.7:9120",
        "http://desk.example",
        "https://desk.example",
    ] {
        assert!(Server::new(address).is_ok(), "{address}");
    }
    for address in [
        "ftp://desk.example",
        "http://desk.example/path",
        "https://alice@example.com",
    ] {
        assert!(Server::new(address).is_err(), "{address}");
    }
}

#[test]
fn a_computer_that_goes_to_another_server_takes_nothing_along() {
    let used = || Settings {
        server: "https://desk.example".into(),
        key: "server-key".into(),
        login: Some("raydesk=secret".into()),
        account: Some(SavedAccount {
            name: "alice".into(),
            password: "test-passphrase-long".into(),
        }),
        share: true,
        recent: vec![Recent {
            id: 384_272_776,
            name: "Studio".into(),
            password: "02946855".into(),
            of_account: false,
        }],
        ..Settings::default()
    };
    let mut same = used();
    same.choose_server("https://DESK.example:443/".into());
    assert_eq!(same.server, "https://DESK.example:443/");
    assert_eq!((same.login, same.share), (used().login, true));
    for address in ["http://desk.example", "https://desk.example:8443", "other"] {
        let mut moved = used();
        moved.choose_server(address.into());
        let fresh = Settings {
            server: address.into(),
            ..Settings::default()
        };
        assert_eq!(moved, fresh);
    }
}

#[tokio::test]
async fn native_account_enrolls_a_machine_and_keeps_its_local_secret_private() {
    let s = server().await;
    let user = s
        .register("alice", "test-passphrase-long", "")
        .await
        .unwrap();
    let invite = user.issue_pairing(1).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("machine.json");
    s.pair("Studio", &invite.code, &path).await.unwrap();
    let d = Machine::load(&path).unwrap();
    assert_eq!(d.enrollment.organization, "alice's computers");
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
    let user = s.login("alice", "test-passphrase-long", "").await.unwrap();
    assert_eq!(
        user.profile().await.unwrap().orgs[0].devices[0].name,
        "Studio"
    );
    d.unpair(&path).await.unwrap();
    assert!(!path.exists());
    assert!(user.profile().await.unwrap().orgs[0].devices.is_empty());
}

#[tokio::test]
async fn typed_user_client_manages_organizations_members_devices_and_passwords() {
    assert_eq!(
        default_inbox_dir().file_name().and_then(|n| n.to_str()),
        Some("Raydesk")
    );
    let s = server().await;
    let owner = s
        .register("alice", "test-passphrase-long", "")
        .await
        .unwrap();
    let member = s
        .register("bruce", "test-passphrase-long", "")
        .await
        .unwrap();

    let created = owner.create_org("测试实验室").await.unwrap();
    let invite = owner.issue_invite(created.id).await.unwrap();
    assert!(invite.expires > 0);
    let joined = member.join_org(&invite.code).await.unwrap();
    assert_eq!(joined.id, created.id);

    let member_profile = member.profile().await.unwrap();
    let joined_org = member_profile
        .orgs
        .iter()
        .find(|o| o.id == created.id)
        .unwrap();
    assert_eq!(joined_org.role, Role::Member);

    let pairing = owner.issue_pairing(created.id).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let machine = s
        .pair(
            "Render Node",
            &pairing.code,
            &dir.path().join("machine.json"),
        )
        .await
        .unwrap();
    owner
        .rename_device(machine.enrollment.id, "Studio Render")
        .await
        .unwrap();

    let owner_profile = owner.profile().await.unwrap();
    let managed_org = owner_profile
        .orgs
        .iter()
        .find(|o| o.id == created.id)
        .unwrap();
    assert_eq!(managed_org.role, Role::Owner);
    assert_eq!(managed_org.devices[0].name, "Studio Render");

    owner.forget_device(machine.enrollment.id).await.unwrap();
    assert!(
        owner
            .profile()
            .await
            .unwrap()
            .orgs
            .into_iter()
            .find(|o| o.id == created.id)
            .unwrap()
            .devices
            .is_empty()
    );

    owner
        .remove_member(created.id, member_profile.id)
        .await
        .unwrap();
    assert!(
        !member
            .profile()
            .await
            .unwrap()
            .orgs
            .iter()
            .any(|o| o.id == created.id)
    );

    owner
        .change_password("test-passphrase-long", "updated-passphrase-123")
        .await
        .unwrap();
    assert!(owner.current_profile().await.unwrap().is_none());

    let relogged = s
        .login("alice", "updated-passphrase-123", "")
        .await
        .unwrap();
    assert_eq!(relogged.profile().await.unwrap().name, "alice");
}

use futures_util::{SinkExt, StreamExt};
use raydesk_client::{
    access::{Access, RandomPassword},
    host::{Ended, HostEvent, HostOptions, serve_once},
};
use serde_json::Value;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};
use tokio_util::task::AbortOnDropHandle;

/// What a caller hears first from a machine of alice that waits with this access.
async fn call(access: &Access, caller: &str, secret: Option<&str>) -> Value {
    let s = server().await;
    let alice = s
        .register("alice", "test-passphrase-long", "")
        .await
        .unwrap();
    let bob = s.register("bob", "test-passphrase-long", "").await.unwrap();
    bob.join_org(&alice.issue_invite(1).await.unwrap().code)
        .await
        .unwrap();
    let invite = alice.issue_pairing(1).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let machine = alice
        .pair("Studio", &invite.code, &dir.path().join("machine.json"))
        .await
        .unwrap();
    assert_eq!(machine.enrollment.account, "alice");
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let url = machine.server.clone();
    let id = machine.enrollment.id;
    let options = HostOptions {
        access: access.clone(),
        ..Default::default()
    };
    let _host = AbortOnDropHandle::new(tokio::spawn(async move {
        serve_once(&machine, options, tx).await
    }));
    assert!(matches!(rx.recv().await, Some(HostEvent::Ready(None))));
    let resp = reqwest::Client::new()
        .post(format!("{url}/api/login"))
        .json(&json!({"name":caller,"password":"test-passphrase-long"}))
        .send()
        .await
        .unwrap();
    let cookie = resp.headers()["set-cookie"].to_str().unwrap();
    let cookie = cookie.split(';').next().unwrap();
    let mut req = format!("{}/api/control/{id}", url.replace("http", "ws"))
        .into_client_request()
        .unwrap();
    req.headers_mut().insert("cookie", cookie.parse().unwrap());
    let (mut viewer, _) = connect_async(req).await.unwrap();
    if let Some(secret) = secret {
        let unlock = json!({"type":"unlock","secret":secret});
        viewer
            .send(Message::text(unlock.to_string()))
            .await
            .unwrap();
    }
    tokio::time::timeout(std::time::Duration::from_secs(8), async {
        loop {
            match viewer.next().await {
                Some(Ok(Message::Text(text))) => {
                    return serde_json::from_str::<Value>(&text).unwrap()["type"].clone();
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                _ => return Value::Null,
            }
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn a_machine_opens_to_its_own_account_and_to_others_only_with_the_password() {
    let access = Access::new(&Settings::default());
    access.set_single_use(true);
    let random = access.random();
    assert_eq!(call(&access, "alice", None).await, "start");
    assert_eq!(
        access.random(),
        random,
        "the own account used up the password"
    );
    assert_eq!(call(&access, "bob", Some("wrong")).await, "refused");
    assert_eq!(call(&access, "bob", Some(&random)).await, "start");
    assert_eq!(call(&access, "bob", Some(&random)).await, "refused");
}

/// Two programs that nobody signed in to: one shares its machine, the other calls its number.
#[tokio::test]
async fn a_machine_without_an_account_answers_to_its_number_and_password() {
    use raydesk_client::viewer::{Event, connect};
    let mut config = Config::local(Path::new(":memory:"));
    config.server_key = Some("test-server-key".into());
    let s = configured(config).await;
    let guest = s.guest("test-server-key").await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("machine.json");
    let name = computer_name();
    let machine = guest.register_machine(&name, &path).await.unwrap();
    assert!(guest.register_machine(&name, &path).await.is_err());
    let id = machine.enrollment.id;
    let access = Access::new(&Settings::default());
    let share = async |machine: Machine| {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let options = HostOptions {
            access: access.clone(),
            ..Default::default()
        };
        let host = AbortOnDropHandle::new(tokio::spawn(async move {
            serve_once(&machine, options, tx).await
        }));
        let Some(HostEvent::Ready(news)) = rx.recv().await else {
            panic!("the machine is not online");
        };
        (host, rx, news)
    };
    let outcome = async |secret: &str| {
        let inbox = dir.path().to_owned();
        let (_view, mut events) = connect(guest.clone(), id, Some(secret.into()), inbox);
        events.recv().await.unwrap()
    };

    let offline = outcome(&access.random()).await;
    assert!(matches!(offline, Event::Closed(reason) if reason == t("error.device.offline")));
    let (host, _events, news) = share(machine.clone()).await;
    assert!(news.is_none());
    assert!(matches!(outcome("wrong").await, Event::Refused));
    drop(host);
    let (host, _events, _) = share(machine.clone()).await;
    let accepted = outcome(&access.random()).await;
    assert!(matches!(accepted, Event::Accepted(called) if called == name));
    drop(host);

    // An account can take the machine in, which keeps its number.
    let password = "test-passphrase-long";
    let alice = s
        .register("alice", password, "test-server-key")
        .await
        .unwrap();
    let alice = s.resume(alice.login());
    let code = alice.issue_pairing(1).await.unwrap().code;
    let joined = alice.pair("Studio", &code, &path).await.unwrap();
    assert_eq!(
        (joined.enrollment.id, joined.enrollment.account.as_str()),
        (id, "alice")
    );
    assert_eq!(Machine::load(&path).unwrap(), joined);
    let direct = async |machine: &Machine| {
        let (_host, _events, news) = share(machine.clone()).await;
        assert!(news.is_none());
        let (_view, mut events) = connect(alice.clone(), id, None, dir.path().to_owned());
        events.recv().await.unwrap()
    };
    assert!(matches!(direct(&joined).await, Event::Accepted(_)));
    // Someone who has taken the secret of a machine could take it in elsewhere.
    assert!(matches!(direct(&machine).await, Event::Refused));

    alice.forget_device(id).await.unwrap();
    let goes_online = async |machine: &Machine| {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        serve_once(machine, HostOptions::default(), tx).await
    };
    // Without an organization it can go on under a new number.
    assert!(matches!(goes_online(&machine).await, Ok(Ended::Forgotten)));
    let gone = goes_online(&joined).await.unwrap_err();
    assert!(
        Refused::is(&gone, reqwest::StatusCode::UNAUTHORIZED),
        "{gone:#}"
    );
}

fn t(key: &str) -> String {
    let texts = std::fs::read_to_string("../../locales/en.json").unwrap();
    let texts: Value = serde_json::from_str(&texts).unwrap();
    let text = key.split('.').fold(&texts, |texts, part| &texts[part]);
    text.as_str().unwrap().to_owned()
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a private 800x600 X server"]
async fn native_viewer_receives_live_frames_controls_host_and_transfers_files() {
    use raydesk_client::{
        platform::Input,
        viewer::{self, Event, Transfer, TransferEvent},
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
            .register("alice", "test-passphrase-long", "")
            .await
            .unwrap();
        let invite = user.issue_pairing(1).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let machine = user
            .pair("Studio", &invite.code, &dir.path().join("machine.json"))
            .await
            .unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let id = machine.enrollment.id;
        let options = HostOptions {
            cpu: true,
            inbox: dir.path().join("host"),
            ..Default::default()
        };
        let host = tokio::spawn(async move { serve_once(&machine, options, tx).await });
        assert!(matches!(rx.recv().await, Some(HostEvent::Ready(None))));
        let (view, mut events) = viewer::connect(user.clone(), id, None, dir.path().join("viewer"));
        let mut connected = false;
        let mut frame_count = 0;
        let mut first_picture = None;
        let mut step = 0;
        let body = (0..131_091).map(|i| (i % 251) as u8).collect::<Vec<_>>();
        let local = dir.path().join("sample.txt");
        fs::write(&local, &body).unwrap();
        loop {
            match events.recv().await.unwrap() {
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
                Event::Transfer(TransferEvent::Complete(_)) if step == 1 => {
                    assert_eq!(fs::read(dir.path().join("host/sample.txt")).unwrap(), body);
                    view.files.send(Transfer::List).await.unwrap();
                    step = 2;
                }
                Event::Transfer(TransferEvent::Items(list)) if step == 2 => {
                    assert_eq!(list.len(), 1);
                    assert_eq!(list[0].size, body.len() as u64);
                    view.files
                        .send(Transfer::Download(list[0].name.clone()))
                        .await
                        .unwrap();
                    step = 3;
                }
                Event::Transfer(TransferEvent::Complete(_)) if step == 3 => {
                    assert_eq!(
                        fs::read(dir.path().join("viewer/sample.txt")).unwrap(),
                        body
                    );
                    let pos = x.query_pointer(root).unwrap().reply().unwrap();
                    assert_eq!((pos.root_x, pos.root_y), (799, 0));
                    break;
                }
                Event::Accepted(name) => assert_eq!(name, "Studio"),
                Event::Report(report) => {
                    assert_eq!(
                        (report.screen, report.codec.as_str()),
                        ((800, 600), "H.264")
                    );
                }
                Event::Transfer(TransferEvent::Progress { .. }) | Event::Stats { .. } => {}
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
        assert!(matches!(host.await.unwrap(), Ok(Ended::Served)));
        while let Some(event) = events.recv().await {
            if matches!(event, Event::Closed(_)) {
                return;
            }
        }
        panic!("missing disconnect event")
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn a_refused_server_key_is_told_apart_from_a_wrong_password() {
    let mut config = Config::local(Path::new(":memory:"));
    config.server_key = Some("test-server-key".into());
    let s = configured(config).await;
    let password = "test-passphrase-long";
    s.register("alice", password, " test-server-key\n")
        .await
        .unwrap();
    s.login("alice", password, "test-server-key").await.unwrap();
    const FORBIDDEN: reqwest::StatusCode = reqwest::StatusCode::FORBIDDEN;
    let refused = s.guest("guess").await.err().unwrap();
    assert!(Refused::is(&refused, FORBIDDEN), "{refused:#}");
    let refused = s.login("alice", password, "").await.err().unwrap();
    assert!(Refused::is(&refused, FORBIDDEN), "{refused:#}");
    let wrong = s
        .login("alice", "another-passphrase", "test-server-key")
        .await
        .err()
        .unwrap();
    assert!(!Refused::is(&wrong, FORBIDDEN), "{wrong:#}");
}

#[test]
fn computers_of_an_account_are_forgotten_with_it_or_when_it_loses_them() {
    let recent = |id, of_account| Recent {
        id,
        name: format!("Desk {id}"),
        password: "12345678".into(),
        of_account,
    };
    let ids = |settings: &Settings| -> Vec<_> { settings.recent.iter().map(|c| c.id).collect() };
    let mut settings = Settings {
        login: Some("raydesk=token".into()),
        recent: vec![recent(1, false), recent(2, true), recent(3, true)],
        ..Settings::default()
    };
    assert!(!settings.keep_reachable(&[2, 3]));
    assert!(settings.keep_reachable(&[3, 4]));
    assert_eq!(ids(&settings), [1, 3]);
    settings.leave_account();
    assert_eq!((ids(&settings), settings.login), (vec![1], None));
}

#[test]
fn settings_survive_a_restart_in_a_private_file_and_reject_impossible_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("raydesk").join("settings.json");
    assert_eq!(Settings::load(&path).unwrap(), Settings::default());
    assert!(!Settings::default().share && !Settings::default().password_on);
    let recent = |id| Recent {
        id,
        name: format!("Desk {id}"),
        password: "12345678".into(),
        of_account: id == 3,
    };
    let saved = Settings {
        server: "https://desk.example".into(),
        key: "test-server-key".into(),
        language: Some("en".into()),
        share: true,
        random: Some(RandomPassword {
            digits: "12345678".into(),
            since: std::time::SystemTime::now(),
        }),
        single_use: true,
        password: Some("hash".into()),
        password_on: true,
        login: Some("raydesk=token".into()),
        account: Some(SavedAccount {
            name: "alice".into(),
            password: "test-passphrase-long".into(),
        }),
        keep_password: false,
        recent: (0..8).map(recent).collect(),
        fps: 120,
        mbps: 30,
        picture: PictureSettings {
            fit: Fit::Original,
            fps: Some(30),
            mbps: None,
            lines: Some(720),
            mouse: Mouse::Captured,
            muted: true,
        },
        fullscreen: true,
    };
    saved.save(&path).unwrap();
    saved.save(&path).unwrap();
    assert_eq!(Settings::load(&path).unwrap(), saved);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o077,
            0
        );
    }

    let mut used = saved;
    used.remember_recent(recent(5));
    used.remember_recent(recent(9));
    let order: Vec<_> = used.recent.iter().map(|computer| computer.id).collect();
    assert_eq!(order, [9, 5, 0, 1, 2, 3, 4, 6]);

    std::fs::write(&path, r#"{"share":true,"fps":100000,"mbps":0,"later":1}"#).unwrap();
    let edited = Settings::load(&path).unwrap();
    assert!(edited.share && edited.random.is_none());
    assert!(edited.keep_password && edited.account.is_none());
    assert_eq!((edited.fps, edited.mbps), (120, 1));
    std::fs::write(&path, "{").unwrap();
    assert!(Settings::load(&path).is_err());
}
