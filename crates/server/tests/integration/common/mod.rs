//! A running server with an HTTP client and signaling sockets, plus wire helpers for its relay.

pub mod native;
pub mod stun;

use futures_util::{SinkExt, StreamExt};
use raydesk_server::{Config, router};
use reqwest::{Client, Response, StatusCode, header};
use serde_json::{Value, json};
use std::path::Path;
use tokio::net::TcpListener;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

pub struct Server {
    pub url: String,
    pub client: Client,
}

impl Server {
    pub async fn start(path: &Path) -> Self {
        Self::configured(Config::local(path)).await
    }

    pub async fn configured(config: Config) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let app = router(config).unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            url,
            client: Client::new(),
        }
    }

    pub async fn post(&self, path: &str, cookie: &str, body: Value) -> Response {
        self.client
            .post(format!("{}{path}", self.url))
            .header(header::COOKIE, cookie)
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    pub async fn get(&self, path: &str, cookie: &str) -> Response {
        self.client
            .get(format!("{}{path}", self.url))
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap()
    }

    pub async fn register(&self, name: &str) -> String {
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

    pub async fn me(&self, cookie: &str) -> Value {
        self.get("/api/me", cookie)
            .await
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap()
    }
}

impl Server {
    pub async fn join(&self, owner: &str, org: i64, member: &str) {
        let invite = self
            .post(&format!("/api/orgs/{org}/invites"), owner, json!({}))
            .await
            .json::<Value>()
            .await
            .unwrap();
        let joined = self
            .post("/api/join", member, json!({"code":invite["code"]}))
            .await;
        assert_eq!(joined.status(), StatusCode::OK);
    }

    pub async fn pair(&self, cookie: &str, org: i64) -> Value {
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

pub fn control(device: &Value) -> String {
    format!("/api/control/{}", device["id"])
}

pub fn cookie(response: &Response) -> String {
    let value = response.headers()[header::SET_COOKIE].to_str().unwrap();
    value.split(';').next().unwrap().to_owned()
}

impl Server {
    pub async fn socket(&self, path: &str, auth: &str) -> Result<Socket, u16> {
        let mut req = format!("{}{path}", self.url.replace("http://", "ws://"))
            .into_client_request()
            .unwrap();
        let key = if path.starts_with("/api/host") {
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

pub type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

pub async fn receive(ws: &mut Socket) -> Value {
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

pub async fn send(ws: &mut Socket, msg: Value) {
    ws.send(Message::text(msg.to_string())).await.unwrap();
}
