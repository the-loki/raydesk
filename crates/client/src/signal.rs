use crate::api::Server;
use anyhow::{Context, Result, ensure};
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::time::Duration;
use tokio::{sync::mpsc, time::timeout};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

pub(crate) struct Signal {
    pub incoming: mpsc::Receiver<Value>,
    pub outgoing: mpsc::Sender<Value>,
    pump: tokio::task::JoinHandle<()>,
}

impl Drop for Signal {
    fn drop(&mut self) {
        self.pump.abort()
    }
}

impl Signal {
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
        let (outgoing, mut rx) = mpsc::channel::<Value>(64);
        let pump = tokio::spawn(async move {
            loop {
                let reply = tokio::select! {
                    msg=timeout(Duration::from_secs(16),ws.next())=>match msg {
                        Ok(Some(Ok(Message::Text(text)))) if text.len()<=65536 =>{
                            let Ok(value)=serde_json::from_str(&text) else{break};
                            if tx.try_send(value).is_err(){break}
                            continue
                        }
                        Ok(Some(Ok(Message::Ping(data))))=>Message::Pong(data),
                        Ok(Some(Ok(Message::Pong(_))))=>continue,
                        _=>break,
                    },
                    Some(value)=rx.recv()=>Message::text(value.to_string()),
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
            outgoing,
            pump,
        })
    }

    pub async fn expect(&mut self, kind: &str) -> Result<Value> {
        let msg = self.incoming.recv().await.context("信令已断开")?;
        ensure!(msg["type"] == kind, "会话状态不匹配");
        Ok(msg)
    }
}
