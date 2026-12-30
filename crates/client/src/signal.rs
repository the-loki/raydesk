use crate::api::{Server, User};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::{SinkExt, StreamExt};
use raydesk_shared::signal::{IceServer, SignalMessage};
use std::time::Duration;
use tokio::{
    sync::{mpsc, oneshot},
    time::timeout,
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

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

pub(crate) struct TransportChannels {
    pub incoming: mpsc::Receiver<SignalMessage>,
    pub outgoing: mpsc::Sender<SignalMessage>,
    pub pump: Option<tokio::task::JoinHandle<()>>,
    pub loopback: bool,
}

pub(crate) trait SignalTransport {
    fn into_channels(self) -> TransportChannels;
}

pub(crate) struct WebSocketTransport(TransportChannels);

fn origin_is_loopback(origin: &str) -> bool {
    url::Url::parse(origin).ok().is_some_and(|u| {
        matches!(
            u.host_str(),
            Some("127.0.0.1" | "localhost" | "[::1]" | "::1")
        )
    })
}

impl WebSocketTransport {
    pub async fn connect(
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
        Ok(Self(TransportChannels {
            incoming,
            outgoing,
            pump: Some(pump),
            loopback,
        }))
    }
}

impl SignalTransport for WebSocketTransport {
    fn into_channels(self) -> TransportChannels {
        self.0
    }
}

#[cfg(test)]
pub(crate) struct MemoryTransport(TransportChannels);

#[cfg(test)]
impl MemoryTransport {
    pub fn pair() -> (Self, Self) {
        let (a_tx, b_rx) = mpsc::channel(128);
        let (b_tx, a_rx) = mpsc::channel(128);
        (
            Self(TransportChannels {
                incoming: a_rx,
                outgoing: a_tx,
                pump: None,
                loopback: true,
            }),
            Self(TransportChannels {
                incoming: b_rx,
                outgoing: b_tx,
                pump: None,
                loopback: true,
            }),
        )
    }
}

#[cfg(test)]
impl SignalTransport for MemoryTransport {
    fn into_channels(self) -> TransportChannels {
        self.0
    }
}

#[derive(Clone)]
pub(crate) struct SignalSender(mpsc::Sender<SignalMessage>);

impl SignalSender {
    pub async fn send(&self, message: SignalMessage) -> Result<()> {
        self.0
            .send(message)
            .await
            .map_err(|_| anyhow::anyhow!("信令已断开"))
    }
}

pub(crate) struct Signal {
    incoming: mpsc::Receiver<SignalMessage>,
    outgoing: SignalSender,
    pump: Option<tokio::task::JoinHandle<()>>,
    loopback: bool,
}

impl Drop for Signal {
    fn drop(&mut self) {
        if let Some(pump) = &self.pump {
            pump.abort();
        }
    }
}

fn decode_fixed<const N: usize>(encoded: &str) -> Result<[u8; N]> {
    let raw = URL_SAFE_NO_PAD
        .decode(encoded)
        .context("无效的会话凭证编码")?;
    raw.try_into()
        .map_err(|_| anyhow::anyhow!("会话凭证长度无效"))
}

impl Signal {
    pub fn from_transport(transport: impl SignalTransport) -> Self {
        let channels = transport.into_channels();
        Self {
            incoming: channels.incoming,
            outgoing: SignalSender(channels.outgoing),
            pump: channels.pump,
            loopback: channels.loopback,
        }
    }

    #[cfg(test)]
    pub fn memory_pair() -> (Self, Self) {
        let (left, right) = MemoryTransport::pair();
        (Self::from_transport(left), Self::from_transport(right))
    }

    pub async fn connect_host(server: &Server, enrollment_token: &str) -> Result<Self> {
        let bearer = format!("Bearer {enrollment_token}");
        Ok(Self::from_transport(
            WebSocketTransport::connect(server, "/api/host", "authorization", &bearer).await?,
        ))
    }

    pub async fn connect_viewer(user: &User, device: i64) -> Result<Self> {
        Ok(Self::from_transport(
            WebSocketTransport::connect(
                &user.server,
                &format!("/api/control/{device}?transport=native"),
                "cookie",
                &user.cookie,
            )
            .await?,
        ))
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
        let msg = self.recv().await.context("信令已断开")?;
        ensure!(matches!(msg, SignalMessage::Ready), "会话状态不匹配");
        Ok(())
    }

    pub async fn wait_host_request(&mut self) -> Result<String> {
        match self.recv().await.context("信令已断开")? {
            SignalMessage::Request { user } => Ok(user),
            _ => bail!("会话状态不匹配"),
        }
    }

    pub async fn resolve_host_consent(
        &mut self,
        decision: oneshot::Receiver<bool>,
    ) -> Result<Option<StartSession>> {
        let allow = tokio::select! {
            result = decision => result.unwrap_or(false),
            _ = self.recv() => false,
        };
        if !allow {
            return Ok(None);
        }
        Ok(Some(self.accept_unattended().await?))
    }

    pub async fn accept_unattended(&mut self) -> Result<StartSession> {
        self.send(SignalMessage::Accept).await?;
        self.expect_start().await
    }

    pub async fn wait_viewer_start(&mut self) -> Result<StartNative> {
        match self.expect_start().await? {
            StartSession::Native(native) => Ok(native),
            StartSession::WebRtc(_) => bail!("会话状态不匹配"),
        }
    }

    async fn expect_start(&mut self) -> Result<StartSession> {
        match self.recv().await.context("信令已断开")? {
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
                        "缺少中继连接凭证"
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
            _ => bail!("会话状态不匹配"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn host_and_viewer_authorization_handshake_handles_approval_decline_and_native_start() {
        // 1) Attended decline returns None without sending Accept.
        let (mut host, mut broker) = Signal::memory_pair();
        broker.send(SignalMessage::Ready).await.unwrap();
        host.wait_host_ready().await.unwrap();

        broker
            .send(SignalMessage::Request {
                user: "alice".into(),
            })
            .await
            .unwrap();
        assert_eq!(host.wait_host_request().await.unwrap(), "alice");

        let (reply, rx) = oneshot::channel();
        reply.send(false).unwrap();
        assert!(host.resolve_host_consent(rx).await.unwrap().is_none());
        drop(host);
        assert!(broker.recv().await.is_none());

        // 2) Caller disconnecting while consent prompt is open aborts cleanly without hanging.
        let (mut host, broker) = Signal::memory_pair();
        let (_reply, rx) = oneshot::channel::<bool>();
        drop(broker);
        assert!(host.resolve_host_consent(rx).await.unwrap().is_none());

        // 3) Unattended host handles both Browser WebRTC Start and Native StartNative.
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
        let StartSession::WebRtc(start) = host.accept_unattended().await.unwrap() else {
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
