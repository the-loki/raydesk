use crate::api::{Server, User};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::{SinkExt, StreamExt};
use raydesk_shared::signal::{IceServer, SignalMessage};
use std::time::Duration;
use tokio::{sync::mpsc, time::timeout};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};
use tokio_util::task::AbortOnDropHandle;

const SECRET_WAIT: Duration = Duration::from_secs(10);

pub(crate) struct StartWebRtc {
    pub ice_servers: Vec<IceServer>,
    pub relay: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StartNative {
    pub session_id: [u8; 16],
    pub relay_addr: Option<String>,
    pub relay_token: Option<[u8; 32]>,
    pub relay: bool,
    pub signaling_is_loopback: bool,
}

pub(crate) enum StartSession {
    WebRtc(StartWebRtc),
    Native(StartNative),
}

fn origin_is_loopback(origin: &str) -> bool {
    url::Url::parse(origin).ok().is_some_and(|u| {
        matches!(
            u.host_str(),
            Some("127.0.0.1" | "localhost" | "[::1]" | "::1")
        )
    })
}

#[derive(Clone)]
pub(crate) struct SignalSender(mpsc::Sender<SignalMessage>);

impl SignalSender {
    pub async fn send(&self, message: SignalMessage) -> Result<()> {
        self.0
            .send(message)
            .await
            .map_err(|_| anyhow::anyhow!(t!("error.session.signaling_lost")))
    }
}

pub(crate) struct Signal {
    incoming: mpsc::Receiver<SignalMessage>,
    outgoing: SignalSender,
    _pump: Option<AbortOnDropHandle<()>>,
    loopback: bool,
}

fn decode_fixed<const N: usize>(encoded: &str) -> Result<[u8; N]> {
    let raw = URL_SAFE_NO_PAD
        .decode(encoded)
        .context(t!("error.session.credential_encoding"))?;
    raw.try_into()
        .map_err(|_| anyhow::anyhow!(t!("error.session.credential_length")))
}

impl Signal {
    async fn connect(
        server: &Server,
        path: &str,
        header: &'static str,
        value: &str,
    ) -> Result<Self> {
        let loopback = origin_is_loopback(&server.origin);
        let address = format!("{}{path}", server.origin.replacen("http", "ws", 1));
        let mut req = address.into_client_request()?;
        let mut credential = value.parse::<reqwest::header::HeaderValue>()?;
        credential.set_sensitive(true);
        req.headers_mut().insert(header, credential);
        let (mut ws, _) = timeout(Duration::from_secs(12), connect_async(req)).await??;
        let (tx, incoming) = mpsc::channel(64);
        let (outgoing, mut rx) = mpsc::channel::<SignalMessage>(64);
        let pump = tokio::spawn(async move {
            loop {
                let reply = tokio::select! {
                    msg = timeout(Duration::from_secs(16), ws.next()) => match msg {
                        Ok(Some(Ok(Message::Text(text)))) if text.len() <= 65536 => {
                            let Ok(parsed) = serde_json::from_str::<SignalMessage>(&text) else {
                                break;
                            };
                            if tx.try_send(parsed).is_err() {
                                break;
                            }
                            continue;
                        }
                        Ok(Some(Ok(Message::Ping(data)))) => Message::Pong(data),
                        Ok(Some(Ok(Message::Pong(_)))) => continue,
                        _ => break,
                    },
                    Some(message) = rx.recv() => {
                        let Ok(text) = serde_json::to_string(&message) else {
                            break;
                        };
                        Message::text(text)
                    }
                };
                if !matches!(
                    timeout(Duration::from_secs(3), ws.send(reply)).await,
                    Ok(Ok(()))
                ) {
                    break;
                }
            }
        });
        Ok(Self {
            incoming,
            outgoing: SignalSender(outgoing),
            _pump: Some(AbortOnDropHandle::new(pump)),
            loopback,
        })
    }

    #[cfg(test)]
    pub fn memory_pair() -> (Self, Self) {
        let (left_tx, right_rx) = mpsc::channel(128);
        let (right_tx, left_rx) = mpsc::channel(128);
        [(left_tx, left_rx), (right_tx, right_rx)]
            .map(|(outgoing, incoming)| Self {
                incoming,
                outgoing: SignalSender(outgoing),
                _pump: None,
                loopback: true,
            })
            .into()
    }

    pub async fn connect_host(server: &Server, enrollment_token: &str) -> Result<Self> {
        let bearer = format!("Bearer {enrollment_token}");
        Self::connect(server, "/api/host", "authorization", &bearer).await
    }

    /// Machines of other accounts ask for a secret.
    pub async fn connect_viewer(user: &User, device: i64, secret: Option<String>) -> Result<Self> {
        let path = format!("/api/control/{device}?transport=native");
        let signal = Self::connect(&user.server, &path, "cookie", &user.cookie).await?;
        if let Some(secret) = secret {
            signal.send(SignalMessage::Unlock { secret }).await?;
        }
        Ok(signal)
    }

    pub fn sender(&self) -> SignalSender {
        self.outgoing.clone()
    }

    pub async fn send(&self, message: SignalMessage) -> Result<()> {
        self.outgoing.send(message).await
    }

    pub async fn recv(&mut self) -> Option<SignalMessage> {
        self.incoming.recv().await
    }

    pub async fn wait_host_ready(&mut self) -> Result<()> {
        let msg = self
            .recv()
            .await
            .context(t!("error.session.signaling_lost"))?;
        ensure!(
            matches!(msg, SignalMessage::Ready),
            t!("error.session.state")
        );
        Ok(())
    }

    /// The name of the caller, and whether their account enrolled this machine.
    pub async fn wait_host_request(&mut self) -> Result<(String, bool)> {
        match self
            .recv()
            .await
            .context(t!("error.session.signaling_lost"))?
        {
            SignalMessage::Request { user, own } => Ok((user, own)),
            _ => bail!(t!("error.session.state")),
        }
    }

    /// What a caller from another account offers. Callers that offer nothing do not hold the
    /// machine for long.
    pub async fn wait_secret(&mut self) -> Option<String> {
        match timeout(SECRET_WAIT, self.recv()).await {
            Ok(Some(SignalMessage::Unlock { secret })) => Some(secret),
            _ => None,
        }
    }

    pub async fn accept(&mut self) -> Result<StartSession> {
        self.send(SignalMessage::Accept).await?;
        let start = self.recv().await;
        self.read_start(start)
    }

    /// Tells the caller and stays until the server has passed it on.
    pub async fn refuse(&mut self) -> Result<()> {
        self.send(SignalMessage::Refused).await?;
        let _ = timeout(Duration::from_secs(3), async {
            while self.recv().await.is_some() {}
        })
        .await;
        Ok(())
    }

    pub async fn wait_viewer_start(&mut self) -> Result<StartNative> {
        let start = self.recv().await;
        ensure!(
            start != Some(SignalMessage::Refused),
            t!("error.access.refused")
        );
        match self
            .read_start(start)
            .context(t!("error.session.not_accepted"))?
        {
            StartSession::Native(native) => Ok(native),
            StartSession::WebRtc(_) => bail!(t!("error.session.state")),
        }
    }

    fn read_start(&self, message: Option<SignalMessage>) -> Result<StartSession> {
        match message.context(t!("error.session.signaling_lost"))? {
            SignalMessage::Start { ice_servers, relay } => {
                Ok(StartSession::WebRtc(StartWebRtc { ice_servers, relay }))
            }
            SignalMessage::StartNative {
                session_id,
                relay_addr,
                relay_token,
                relay,
            } => {
                let session_id = decode_fixed::<16>(&session_id)?;
                let relay_token = match relay_token {
                    Some(tok) => Some(decode_fixed::<32>(&tok)?),
                    None => None,
                };
                if relay {
                    ensure!(
                        relay_addr.is_some() && relay_token.is_some(),
                        t!("error.relay.no_credential")
                    );
                }
                Ok(StartSession::Native(StartNative {
                    session_id,
                    relay_addr,
                    relay_token,
                    relay,
                    signaling_is_loopback: self.loopback,
                }))
            }
            _ => bail!(t!("error.session.state")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn host_and_viewer_handshake_handles_secrets_refusal_and_both_kinds_of_start() {
        // 1) The host learns who calls and what they offer.
        let (mut host, broker) = Signal::memory_pair();
        broker.send(SignalMessage::Ready).await.unwrap();
        host.wait_host_ready().await.unwrap();
        broker
            .send(SignalMessage::Request {
                user: "bob".into(),
                own: false,
            })
            .await
            .unwrap();
        assert_eq!(
            host.wait_host_request().await.unwrap(),
            ("bob".into(), false)
        );
        broker
            .send(SignalMessage::Unlock {
                secret: "12345678".into(),
            })
            .await
            .unwrap();
        assert_eq!(host.wait_secret().await.as_deref(), Some("12345678"));

        // 2) A caller who leaves without a secret does not keep the host waiting, and a refused one
        // learns why.
        drop(broker);
        assert!(host.wait_secret().await.is_none());
        let (mut host, mut viewer) = Signal::memory_pair();
        let refusal = tokio::spawn(async move { host.refuse().await });
        let reason = viewer.wait_viewer_start().await.unwrap_err();
        assert_eq!(reason.to_string(), t!("error.access.refused"));
        drop(viewer);
        refusal.await.unwrap().unwrap();

        // 3) An accepted session starts for a browser and for a native viewer.
        let (mut host, mut broker) = Signal::memory_pair();
        let broker_task = tokio::spawn(async move {
            assert_eq!(broker.recv().await, Some(SignalMessage::Accept));
            broker
                .send(SignalMessage::Start {
                    ice_servers: vec![IceServer {
                        urls: vec!["stun:127.0.0.1:3478".into()],
                        username: None,
                        credential: None,
                    }],
                    relay: true,
                })
                .await
                .unwrap();
        });
        let StartSession::WebRtc(start) = host.accept().await.unwrap() else {
            panic!("expected WebRtc start");
        };
        assert!(start.relay);
        assert_eq!(start.ice_servers.len(), 1);
        broker_task.await.unwrap();

        let (mut viewer, broker) = Signal::memory_pair();
        let sid = [7u8; 16];
        let tok = [9u8; 32];
        broker
            .send(SignalMessage::StartNative {
                session_id: URL_SAFE_NO_PAD.encode(sid),
                relay_addr: Some("127.0.0.1:3478".into()),
                relay_token: Some(URL_SAFE_NO_PAD.encode(tok)),
                relay: true,
            })
            .await
            .unwrap();
        let native = viewer.wait_viewer_start().await.unwrap();
        assert_eq!(native.session_id, sid);
        assert_eq!(native.relay_token, Some(tok));
        assert!(native.relay);
        assert!(native.signaling_is_loopback);

        // 4) Out-of-sequence or malformed session token fails validation.
        let (mut viewer, broker) = Signal::memory_pair();
        broker.send(SignalMessage::Ready).await.unwrap();
        assert!(viewer.wait_viewer_start().await.is_err());

        let (mut viewer, broker) = Signal::memory_pair();
        broker
            .send(SignalMessage::StartNative {
                session_id: "too-short".into(),
                relay_addr: None,
                relay_token: None,
                relay: false,
            })
            .await
            .unwrap();
        assert!(viewer.wait_viewer_start().await.is_err());
    }
}
