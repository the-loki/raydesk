use crate::api::{Server, User};
use anyhow::{Context, Result, bail, ensure};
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

pub(crate) struct StartConfig {
    pub ice_servers: Vec<IceServer>,
    pub relay: bool,
}

pub(crate) struct TransportChannels {
    pub incoming: mpsc::Receiver<SignalMessage>,
    pub outgoing: mpsc::Sender<SignalMessage>,
    pub pump: Option<tokio::task::JoinHandle<()>>,
}

pub(crate) trait SignalTransport {
    fn into_channels(self) -> TransportChannels;
}

pub(crate) struct WebSocketTransport(TransportChannels);

impl WebSocketTransport {
    pub async fn connect(
        server: &Server,
        path: &str,
        header: &'static str,
        value: &str,
    ) -> Result<Self> {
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
            }),
            Self(TransportChannels {
                incoming: b_rx,
                outgoing: b_tx,
                pump: None,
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
}

impl Drop for Signal {
    fn drop(&mut self) {
        if let Some(pump) = &self.pump {
            pump.abort();
        }
    }
}

impl Signal {
    pub fn from_transport(transport: impl SignalTransport) -> Self {
        let channels = transport.into_channels();
        Self {
            incoming: channels.incoming,
            outgoing: SignalSender(channels.outgoing),
            pump: channels.pump,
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
                &format!("/api/control/{device}"),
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
    ) -> Result<Option<StartConfig>> {
        let allow = tokio::select! {
            result = decision => result.unwrap_or(false),
            _ = self.recv() => false,
        };
        if !allow {
            return Ok(None);
        }
        Ok(Some(self.accept_unattended().await?))
    }

    pub async fn accept_unattended(&mut self) -> Result<StartConfig> {
        self.send(SignalMessage::Accept).await?;
        self.expect_start().await
    }

    pub async fn wait_viewer_start(&mut self) -> Result<StartConfig> {
        self.expect_start().await
    }

    async fn expect_start(&mut self) -> Result<StartConfig> {
        match self.recv().await.context("信令已断开")? {
            SignalMessage::Start { ice_servers, relay } => Ok(StartConfig { ice_servers, relay }),
            _ => bail!("会话状态不匹配"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn host_and_viewer_authorization_handshake_handles_approval_decline_and_caller_abort() {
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

        // 3) Unattended host sends Accept and receives Start with typed ICE servers.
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
        let start = host.accept_unattended().await.unwrap();
        assert!(start.relay);
        assert_eq!(start.ice_servers.len(), 1);
        assert_eq!(start.ice_servers[0].urls, ["stun:127.0.0.1:3478"]);
        broker_task.await.unwrap();

        // 4) Out-of-sequence message fails state validation.
        let (mut viewer, broker) = Signal::memory_pair();
        broker.send(SignalMessage::Ready).await.unwrap();
        assert!(viewer.wait_viewer_start().await.is_err());
    }
}
