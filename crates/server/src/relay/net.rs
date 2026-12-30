//! The shared UDP and TCP port: binding, reading whole packets, delivering them and closing
//! connections in time.

use super::{Endpoint, Relay};
use anyhow::Result;
use bytes::Bytes;
use raydesk_shared::relay::{HEAD_LEN, RelayFrame};
use socket2::{Domain, Protocol, Socket, Type};
use std::{io, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, UdpSocket},
    sync::{
        Semaphore,
        mpsc::{self, error::TrySendError},
        watch,
    },
    time::{Instant, interval, sleep_until, timeout, timeout_at},
};

const MAX_TCP_CONNS: usize = 256;
const TCP_OUTBOUND_CAP: usize = 256;
/// From accept until Allocate or Register succeeds, whatever the client sends in between.
const TCP_AUTH_TIMEOUT: Duration = Duration::from_secs(10);
/// For the rest of a packet once an authenticated client has started it.
const TCP_BODY_TIMEOUT: Duration = Duration::from_secs(10);
/// Lets connections close when accepting fails because no file descriptor is free.
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);
const MAX_TCP_MSG_LEN: usize = 16_384;
const UDP_SOCKET_BUFFER: usize = 4 * 1024 * 1024;
const SWEEP_INTERVAL: Duration = Duration::from_secs(15);

fn bind_tcp_socket(addr: SocketAddr) -> io::Result<std::net::TcpListener> {
    let sock = Socket::new(Domain::for_address(addr), Type::STREAM, Some(Protocol::TCP))?;
    sock.set_reuse_address(true)?;
    sock.set_nonblocking(true)?;
    sock.bind(&addr.into())?;
    sock.listen(128)?;
    Ok(sock.into())
}

fn bind_udp_socket(addr: SocketAddr) -> io::Result<std::net::UdpSocket> {
    let sock = Socket::new(Domain::for_address(addr), Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_nonblocking(true)?;
    // Best-effort buffer sizing; container rmem_max/wmem_max may clamp lower.
    let _ = sock.set_recv_buffer_size(UDP_SOCKET_BUFFER);
    let _ = sock.set_send_buffer_size(UDP_SOCKET_BUFFER);
    sock.bind(&addr.into())?;
    Ok(sock.into())
}

pub(super) fn bind_dual(addr: SocketAddr) -> Result<(std::net::TcpListener, std::net::UdpSocket)> {
    if addr.port() != 0 {
        let tcp = bind_tcp_socket(addr)?;
        let udp = bind_udp_socket(addr)?;
        return Ok((tcp, udp));
    }
    let mut last_err = None;
    for _ in 0..16 {
        let tcp = bind_tcp_socket(addr)?;
        let bound = tcp.local_addr()?;
        match bind_udp_socket(bound) {
            Ok(udp) => return Ok((tcp, udp)),
            Err(err) if err.kind() == io::ErrorKind::AddrInUse => {
                last_err = Some(err);
                continue;
            }
            Err(err) => return Err(err.into()),
        }
    }
    Err(last_err
        .map(anyhow::Error::from)
        .unwrap_or_else(|| anyhow::anyhow!("failed to bind shared UDP+TCP relay port")))
}

/// Serves both sockets until the returned sender says true or is dropped.
pub(super) fn spawn_loops(
    relay: &Arc<Relay>,
    tcp: std::net::TcpListener,
    udp: std::net::UdpSocket,
) -> io::Result<watch::Sender<bool>> {
    let tcp = TcpListener::from_std(tcp)?;
    let udp = Arc::new(UdpSocket::from_std(udp)?);
    let (shutdown_tx, shutdown) = watch::channel(false);
    tokio::spawn(udp_loop(relay.clone(), udp.clone(), shutdown.clone()));
    tokio::spawn(tcp_accept_loop(relay.clone(), tcp, udp, shutdown.clone()));
    tokio::spawn(sweep_loop(relay.clone(), shutdown));
    Ok(shutdown_tx)
}

/// Sends a packet, or drops it when the receiver is too slow. False once a TCP receiver is gone.
async fn deliver(udp: &UdpSocket, to: &Endpoint, packet: Bytes) -> bool {
    match to {
        Endpoint::Udp(addr) => {
            let _ = udp.send_to(&packet, addr).await;
            true
        }
        Endpoint::Tcp(_, queue) => !matches!(queue.try_send(packet), Err(TrySendError::Closed(_))),
    }
}

async fn udp_loop(relay: Arc<Relay>, udp: Arc<UdpSocket>, mut shutdown: watch::Receiver<bool>) {
    let mut buf = [0u8; 4096];
    loop {
        let recv = tokio::select! {
            _ = wait_true(&mut shutdown) => return,
            res = udp.recv_from(&mut buf) => res,
        };
        let Ok((n, peer)) = recv else {
            continue;
        };
        let from = Endpoint::Udp(peer);
        let outcome = relay.handle(&buf[..n], &from);
        if let Some(reply) = outcome.reply {
            deliver(&udp, &from, reply).await;
        }
        if let Some(forward) = outcome.forward {
            deliver(&udp, &forward.to, forward.packet).await;
        }
    }
}

async fn tcp_accept_loop(
    relay: Arc<Relay>,
    listener: TcpListener,
    udp: Arc<UdpSocket>,
    mut shutdown: watch::Receiver<bool>,
) {
    let slots = Arc::new(Semaphore::new(MAX_TCP_CONNS));
    loop {
        let (stream, peer) = tokio::select! {
            _ = wait_true(&mut shutdown) => return,
            accepted = next_connection(|| listener.accept()) => accepted,
        };
        let Ok(slot) = slots.clone().try_acquire_owned() else {
            continue;
        };
        let authenticate_by = Instant::now() + TCP_AUTH_TIMEOUT;
        let _ = stream.set_nodelay(true);
        let (reader, writer) = stream.into_split();
        let (relay, udp, shutdown) = (relay.clone(), udp.clone(), shutdown.clone());
        tokio::spawn(async move {
            let _slot = slot;
            serve_tcp(relay, udp, reader, writer, peer, authenticate_by, shutdown).await;
        });
    }
}

async fn next_connection<T, F>(accept: impl Fn() -> F) -> T
where
    F: Future<Output = io::Result<T>>,
{
    loop {
        if let Ok(connection) = accept().await {
            return connection;
        }
        tokio::time::sleep(ACCEPT_RETRY_DELAY).await;
    }
}

async fn serve_tcp(
    relay: Arc<Relay>,
    udp: Arc<UdpSocket>,
    reader: impl AsyncRead + Unpin,
    mut writer: impl AsyncWrite + Unpin + Send + 'static,
    peer: SocketAddr,
    authenticate_by: Instant,
    mut shutdown: watch::Receiver<bool>,
) {
    let (out_tx, mut out_rx) = mpsc::channel::<Bytes>(TCP_OUTBOUND_CAP);
    let mut write_shutdown = shutdown.clone();
    let mut writer_task = tokio::spawn(async move {
        loop {
            let item = tokio::select! {
                _ = wait_true(&mut write_shutdown) => break,
                msg = out_rx.recv() => msg,
            };
            let Some(bytes) = item else { break };
            if writer.write_all(&bytes).await.is_err() {
                break;
            }
        }
    });

    let from = Endpoint::Tcp(peer, out_tx);
    let flush = read_tcp(&relay, &udp, reader, &from, authenticate_by, &mut shutdown).await;
    relay.disconnect(peer);
    drop(from);
    if flush {
        let _ = timeout(Duration::from_secs(1), &mut writer_task).await;
    }
    writer_task.abort();
}

/// Reads packets until the connection has to close. Returns whether to send the queued replies
/// before that.
async fn read_tcp(
    relay: &Relay,
    udp: &UdpSocket,
    mut reader: impl AsyncRead + Unpin,
    from: &Endpoint,
    authenticate_by: Instant,
    shutdown: &mut watch::Receiver<bool>,
) -> bool {
    let mut revoked: Option<watch::Receiver<bool>> = None;
    let mut speaks_native = None;
    let mut packet = Vec::with_capacity(2048);
    loop {
        packet.resize(4, 0);
        let head = tokio::select! {
            biased;
            _ = wait_true(shutdown) => return false,
            _ = wait_revoked(&mut revoked) => return false,
            _ = sleep_until(authenticate_by), if revoked.is_none() => return false,
            res = reader.read_exact(&mut packet) => res,
        };
        if head.is_err() {
            return true;
        }
        let native = RelayFrame::starts_with(packet[0]);
        if *speaks_native.get_or_insert(native) != native {
            return false;
        }
        let Some(body_len) = tcp_body_len(
            [packet[0], packet[1], packet[2], packet[3]],
            revoked.is_some(),
        ) else {
            return false;
        };
        packet.resize(4 + body_len, 0);
        let deadline = match revoked {
            Some(_) => Instant::now() + TCP_BODY_TIMEOUT,
            None => authenticate_by,
        };
        let body = tokio::select! {
            biased;
            _ = wait_true(shutdown) => return false,
            _ = wait_revoked(&mut revoked) => return false,
            res = timeout_at(deadline, reader.read_exact(&mut packet[4..])) => res,
        };
        if !matches!(body, Ok(Ok(_))) {
            return false;
        }

        let outcome = relay.handle(&packet, from);
        revoked = outcome.revoked.or(revoked);
        if let Some(reply) = outcome.reply
            && !deliver(udp, from, reply).await
        {
            return false;
        }
        if let Some(forward) = outcome.forward {
            deliver(udp, &forward.to, forward.packet).await;
        }
        if native && revoked.is_none() {
            return true;
        }
    }
}

/// The bytes that follow a packet's first four, or None for a packet this connection may not send.
fn tcp_body_len(head: [u8; HEAD_LEN], authenticated: bool) -> Option<usize> {
    let len = usize::from(u16::from_be_bytes([head[2], head[3]]));
    match head[0] {
        0x00..=0x03 if len <= MAX_TCP_MSG_LEN && len.is_multiple_of(4) => Some(16 + len),
        0x40..=0x7F if len <= MAX_TCP_MSG_LEN && authenticated => Some(len.next_multiple_of(4)),
        _ => RelayFrame::body_len(head),
    }
}

async fn sweep_loop(relay: Arc<Relay>, mut shutdown: watch::Receiver<bool>) {
    let mut ticks = interval(SWEEP_INTERVAL);
    ticks.tick().await;
    loop {
        tokio::select! {
            _ = wait_true(&mut shutdown) => return,
            _ = ticks.tick() => relay.sweep(),
        }
    }
}

async fn wait_true(rx: &mut watch::Receiver<bool>) {
    while !*rx.borrow() {
        if rx.changed().await.is_err() {
            return;
        }
    }
}

async fn wait_revoked(revoked: &mut Option<watch::Receiver<bool>>) {
    match revoked {
        Some(rx) => wait_true(rx).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relay::{
        RelayRole, SessionId, TurnCredential,
        stun::*,
        turn::tests::{NOW, relay, signed},
    };
    use tokio::io::{DuplexStream, ReadHalf, WriteHalf, duplex, split};

    const SOON: Duration = Duration::from_millis(300);
    const LATER: Duration = Duration::from_secs(60);
    const CLIENT: &str = "192.0.2.1:40000";
    /// Message types of successful replies.
    const ALLOCATED: u16 = 0x0103;
    const REFRESHED: u16 = 0x0104;

    struct Client {
        reader: ReadHalf<DuplexStream>,
        writer: WriteHalf<DuplexStream>,
        served: tokio::task::JoinHandle<()>,
        _shutdown: watch::Sender<bool>,
    }

    impl Client {
        /// A client whose unread replies fill a 64-byte transport buffer.
        async fn connect(relay: &Arc<Relay>, authenticate_within: Duration) -> Self {
            let (client, server) = duplex(64);
            let (server_reader, server_writer) = split(server);
            let (shutdown, running) = watch::channel(false);
            let udp = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
            let served = tokio::spawn(serve_tcp(
                Arc::clone(relay),
                udp,
                server_reader,
                server_writer,
                CLIENT.parse().unwrap(),
                Instant::now() + authenticate_within,
                running,
            ));
            let (reader, writer) = split(client);
            Self {
                reader,
                writer,
                served,
                _shutdown: shutdown,
            }
        }

        async fn send(&mut self, packet: &[u8]) {
            self.writer.write_all(packet).await.unwrap();
        }

        async fn receive(&mut self) -> Vec<u8> {
            let mut packet = vec![0u8; 4];
            let body = async {
                self.reader.read_exact(&mut packet).await.unwrap();
                let len = usize::from(u16::from_be_bytes([packet[2], packet[3]]));
                packet.resize(
                    if RelayFrame::starts_with(packet[0]) {
                        4
                    } else {
                        20
                    } + len,
                    0,
                );
                self.reader.read_exact(&mut packet[4..]).await.unwrap();
            };
            timeout(Duration::from_secs(5), body)
                .await
                .expect("the relay must answer");
            packet
        }

        /// Reads replies until the one that answers `tx_id`.
        async fn receive_reply_to(&mut self, tx_id: [u8; 12]) -> u16 {
            loop {
                let reply = self.receive().await;
                if reply[8..20] == tx_id {
                    return u16::from_be_bytes([reply[0], reply[1]]);
                }
            }
        }
    }

    fn turn_request(relay: &Relay, cred: &TurnCredential, msg_type: u16, tx: u8) -> Bytes {
        let client = Endpoint::Udp(CLIENT.parse().unwrap());
        let transport: &[u8] = &[17, 0, 0, 0];
        let attrs = [(ATTR_REQUESTED_TRANSPORT, transport)];
        signed(relay, &client, cred, msg_type, tx, &attrs)
    }

    fn native_register(session_id: SessionId, token: [u8; 32]) -> Vec<u8> {
        let role = RelayRole::Host;
        RelayFrame::Register {
            session_id,
            role,
            token,
        }
        .encode()
    }

    fn native_keepalive(session_id: SessionId) -> Vec<u8> {
        let role = RelayRole::Host;
        RelayFrame::Keepalive { session_id, role }.encode()
    }

    fn is_accepted(packet: &[u8]) -> bool {
        matches!(
            RelayFrame::decode(packet),
            Some(RelayFrame::RegAck { accepted: true, .. })
        )
    }

    #[tokio::test]
    async fn an_anonymous_tcp_client_is_closed_at_the_deadline_even_if_it_keeps_sending() {
        let (relay, _) = relay();
        let mut client = Client::connect(&relay, SOON).await;
        let binding = StunBuilder::new(BINDING_REQUEST, [1; 12]).finish(None);
        let chatter = async {
            while client.writer.write_all(&binding).await.is_ok() {
                let _ = client.reader.read(&mut [0u8; 256]).await;
                tokio::time::sleep(SOON / 6).await;
            }
        };
        timeout(SOON * 4, chatter)
            .await
            .expect("traffic must not extend the time allowed for authentication");
    }

    #[tokio::test]
    async fn an_authenticated_tcp_client_outlives_the_authentication_deadline() {
        let (relay, _) = relay();
        let (_, cred, _) = relay.turn.lock().unwrap().open(NOW);
        let (session_id, token, _) = relay.native.lock().unwrap().open(NOW);
        let mut turn = Client::connect(&relay, SOON).await;
        let mut native = Client::connect(&relay, SOON).await;
        turn.send(&turn_request(&relay, &cred, ALLOCATE_REQUEST, 1))
            .await;
        assert_eq!(turn.receive_reply_to([1; 12]).await, ALLOCATED);
        native.send(&native_register(session_id, token)).await;
        assert!(is_accepted(&native.receive().await));

        tokio::time::sleep(SOON * 2).await;
        turn.send(&turn_request(&relay, &cred, REFRESH_REQUEST, 2))
            .await;
        assert_eq!(turn.receive_reply_to([2; 12]).await, REFRESHED);
        let keepalive = native_keepalive(session_id);
        native.send(&keepalive).await;
        assert_eq!(native.receive().await, keepalive);
    }

    #[tokio::test]
    async fn a_client_that_never_reads_cannot_hold_its_socket_after_the_connection_ends() {
        let (relay, _) = relay();
        let mut client = Client::connect(&relay, LATER).await;
        let binding = StunBuilder::new(BINDING_REQUEST, [1; 12]).finish(None);
        for _ in 0..50 {
            client.send(&binding).await;
        }
        client.writer.shutdown().await.unwrap();
        client.served.await.unwrap();
        let mut unread = Vec::new();
        client.reader.read_to_end(&mut unread).await.unwrap();
        assert!(unread.len() <= 64, "{} bytes arrived late", unread.len());
    }

    #[tokio::test]
    async fn a_turn_client_with_a_full_outbound_queue_loses_replies_but_keeps_its_allocation() {
        let (relay, _) = relay();
        let (_, cred, _) = relay.turn.lock().unwrap().open(NOW);
        let mut client = Client::connect(&relay, LATER).await;
        client
            .send(&turn_request(&relay, &cred, ALLOCATE_REQUEST, 1))
            .await;
        assert_eq!(client.receive_reply_to([1; 12]).await, ALLOCATED);

        let refresh = turn_request(&relay, &cred, REFRESH_REQUEST, 2);
        for _ in 0..TCP_OUTBOUND_CAP * 2 {
            client.send(&refresh).await;
        }
        for _ in 0..TCP_OUTBOUND_CAP {
            assert_eq!(client.receive_reply_to([2; 12]).await, REFRESHED);
        }
        client
            .send(&turn_request(&relay, &cred, REFRESH_REQUEST, 3))
            .await;
        assert_eq!(client.receive_reply_to([3; 12]).await, REFRESHED);
    }

    #[tokio::test]
    async fn a_native_client_with_a_full_outbound_queue_loses_replies_but_stays_registered() {
        let (relay, _) = relay();
        let (session_id, token, _) = relay.native.lock().unwrap().open(NOW);
        let mut client = Client::connect(&relay, LATER).await;
        let register = native_register(session_id, token);
        client.send(&register).await;
        assert!(is_accepted(&client.receive().await));

        let keepalive = native_keepalive(session_id);
        for _ in 0..TCP_OUTBOUND_CAP * 2 {
            client.send(&keepalive).await;
        }
        for _ in 0..TCP_OUTBOUND_CAP {
            assert_eq!(client.receive().await, keepalive);
        }
        client.send(&register).await;
        while !is_accepted(&client.receive().await) {}
    }

    #[tokio::test]
    async fn failing_accepts_are_retried_without_spinning() {
        let attempts = std::cell::Cell::new(0);
        let started = Instant::now();
        let accepted = next_connection(|| async {
            attempts.set(attempts.get() + 1);
            if attempts.get() < 4 {
                return Err(io::Error::other("too many open files"));
            }
            Ok(attempts.get())
        });
        assert_eq!(accepted.await, 4);
        assert!(started.elapsed() >= Duration::from_millis(100));
    }
}
