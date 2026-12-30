//! The binary relay for desktop clients: tokens, registered endpoints and forwarding.

use super::{
    Delivery, Endpoint, HANDSHAKE_TTL_SECS, NATIVE_MAGIC, NATIVE_OP_FORWARD, NATIVE_OP_KEEPALIVE,
    NATIVE_OP_REG_ACK, NATIVE_OP_REGISTER, Outcome, RelayRole, SessionId, Transport, random_bytes,
};
use bytes::{BufMut, Bytes, BytesMut};
use std::{collections::HashMap, net::SocketAddr};
use tokio::sync::watch;

/// Registered peers of every desktop-client session.
#[derive(Default)]
pub(super) struct NativeTable {
    sessions: HashMap<SessionId, NativeSession>,
}

struct NativeSession {
    tokens: [[u8; 32]; 2],
    ticket_expires_at: i64,
    peers: [NativePeer; 2],
    revoked: watch::Sender<bool>,
}

/// One role's endpoint per transport. Packets for it take the transport it used last, or the
/// other one while that is not registered.
#[derive(Default)]
struct NativePeer {
    endpoints: [Option<Endpoint>; 2],
    active: Transport,
}

impl NativePeer {
    fn route(&self) -> Option<Endpoint> {
        let [udp, tcp] = &self.endpoints;
        match self.active {
            Transport::Udp => udp.as_ref().or(tcp.as_ref()),
            Transport::Tcp => tcp.as_ref().or(udp.as_ref()),
        }
        .cloned()
    }
}

impl NativeTable {
    /// Opens a session and returns its id with the host's and the viewer's token.
    pub(super) fn open(&mut self, now: i64) -> (SessionId, [u8; 32], [u8; 32]) {
        let session_id = random_bytes();
        let tokens = [random_bytes(), random_bytes()];
        let (revoked, _) = watch::channel(false);
        let session = NativeSession {
            tokens,
            ticket_expires_at: now + HANDSHAKE_TTL_SECS,
            peers: Default::default(),
            revoked,
        };
        self.sessions.insert(session_id, session);
        let [host_token, viewer_token] = tokens;
        (session_id, host_token, viewer_token)
    }

    pub(super) fn revoke(&mut self, session_id: SessionId) {
        if let Some(session) = self.sessions.remove(&session_id) {
            let _ = session.revoked.send(true);
        }
    }

    pub(super) fn disconnect(&mut self, peer: SocketAddr) {
        let sessions = self.sessions.values_mut();
        for role in sessions.flat_map(|session| &mut session.peers) {
            role.endpoints[Transport::Tcp as usize].take_if(|tcp| tcp.addr() == peer);
        }
    }

    pub(super) fn session_count(&self) -> usize {
        self.sessions.len()
    }

    pub(super) fn handle(&mut self, opcode: u8, body: &[u8], from: &Endpoint, now: i64) -> Outcome {
        let Some((session_id, &[role, ref rest @ ..])) = body.split_first_chunk::<16>() else {
            return Outcome::default();
        };
        let role = RelayRole::from_byte(role);
        match opcode {
            NATIVE_OP_REGISTER if rest.len() == 32 => {
                let revoked = role.and_then(|r| self.register(session_id, r, rest, from, now));
                Outcome {
                    reply: Some(encode_native_reg_ack(session_id, revoked.is_none())),
                    revoked,
                    ..Default::default()
                }
            }
            NATIVE_OP_FORWARD if !rest.is_empty() => Outcome {
                forward: role
                    .and_then(|role| self.other_peer(session_id, role, from))
                    .and_then(NativePeer::route)
                    .map(|to| Delivery {
                        to,
                        packet: encode_native_frame(NATIVE_OP_FORWARD, body),
                    }),
                ..Default::default()
            },
            NATIVE_OP_KEEPALIVE if rest.is_empty() => Outcome {
                reply: role
                    .and_then(|role| self.other_peer(session_id, role, from))
                    .map(|_| encode_native_frame(NATIVE_OP_KEEPALIVE, body)),
                ..Default::default()
            },
            _ => Outcome::default(),
        }
    }

    /// Binds `from` to a role. The first endpoint of each transport keeps it, and both must share
    /// one IP address.
    fn register(
        &mut self,
        session_id: &SessionId,
        role: RelayRole,
        token: &[u8],
        from: &Endpoint,
        now: i64,
    ) -> Option<watch::Receiver<bool>> {
        let session = self.sessions.get_mut(session_id)?;
        if !ct_eq(&session.tokens[role as usize], token) {
            return None;
        }
        let peer = &mut session.peers[role as usize];
        let transport = from.transport();
        match &peer.endpoints[transport as usize] {
            Some(bound) if bound.addr() == from.addr() => {}
            Some(_) => return None,
            None => {
                let mut others = peer.endpoints.iter().flatten();
                if now > session.ticket_expires_at
                    || others.any(|other| other.addr().ip() != from.addr().ip())
                {
                    return None;
                }
                peer.endpoints[transport as usize] = Some(from.clone());
            }
        }
        peer.active = transport;
        Some(session.revoked.subscribe())
    }

    /// The peer opposite `role`, provided that `from` is registered as `role`. Notes the transport
    /// it now uses.
    fn other_peer(
        &mut self,
        session_id: &SessionId,
        role: RelayRole,
        from: &Endpoint,
    ) -> Option<&NativePeer> {
        let session = self.sessions.get_mut(session_id)?;
        let sender = &mut session.peers[role as usize];
        let bound = sender.endpoints[from.transport() as usize].as_ref()?;
        if bound.addr() != from.addr() {
            return None;
        }
        sender.active = from.transport();
        Some(&session.peers[role.opposite() as usize])
    }
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub(super) fn encode_native_frame(opcode: u8, body: &[u8]) -> Bytes {
    let mut buf = BytesMut::with_capacity(4 + body.len());
    buf.put_u8(NATIVE_MAGIC);
    buf.put_u8(opcode);
    buf.put_u16(body.len() as u16);
    buf.put_slice(body);
    buf.freeze()
}

fn encode_native_reg_ack(session_id: &SessionId, refused: bool) -> Bytes {
    let mut body = [0u8; 17];
    body[..16].copy_from_slice(session_id);
    body[16] = u8::from(refused);
    encode_native_frame(NATIVE_OP_REG_ACK, &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};
    use tokio::sync::mpsc;

    const HOST: Endpoint =
        Endpoint::Udp(SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)), 1));

    fn endpoint(addr: &str) -> Endpoint {
        Endpoint::Udp(addr.parse().unwrap())
    }

    fn tcp_endpoint(addr: &str) -> Endpoint {
        Endpoint::Tcp(addr.parse().unwrap(), mpsc::channel(1).0)
    }

    fn body(session_id: SessionId, role: RelayRole, rest: &[u8]) -> Vec<u8> {
        [&session_id, [role as u8].as_slice(), rest].concat()
    }

    fn registers(table: &mut NativeTable, register: &[u8], from: &Endpoint, now: i64) -> bool {
        let outcome = table.handle(NATIVE_OP_REGISTER, register, from, now);
        assert_eq!(outcome.reply.unwrap()[20] == 0, outcome.revoked.is_some());
        outcome.revoked.is_some()
    }

    #[test]
    fn packets_take_the_transport_a_peer_used_last_and_fall_back_when_it_closes() {
        let mut table = NativeTable::default();
        let (id, host_token, viewer_token) = table.open(0);
        let udp = endpoint("198.51.100.1:2");
        let tcp = tcp_endpoint("198.51.100.1:3");
        let viewer = body(id, RelayRole::Viewer, &viewer_token);
        assert!(registers(
            &mut table,
            &body(id, RelayRole::Host, &host_token),
            &HOST,
            0
        ));
        assert!(registers(&mut table, &viewer, &udp, 0));
        assert!(registers(&mut table, &viewer, &tcp, 0));

        let reached = |table: &mut NativeTable| {
            let packet = body(id, RelayRole::Host, b"data");
            let forward = table.handle(NATIVE_OP_FORWARD, &packet, &HOST, 0).forward;
            forward.unwrap().to.transport()
        };
        assert_eq!(reached(&mut table), Transport::Tcp);
        let keepalive = body(id, RelayRole::Viewer, &[]);
        assert!(
            table
                .handle(NATIVE_OP_KEEPALIVE, &keepalive, &udp, 0)
                .reply
                .is_some()
        );
        assert_eq!(reached(&mut table), Transport::Udp);
        assert!(
            table
                .handle(NATIVE_OP_KEEPALIVE, &keepalive, &tcp, 0)
                .reply
                .is_some()
        );
        assert_eq!(reached(&mut table), Transport::Tcp);
        table.disconnect(tcp.addr());
        assert_eq!(reached(&mut table), Transport::Udp);
    }

    #[test]
    fn a_role_keeps_its_first_endpoint_and_accepts_new_ones_only_from_the_same_ip_in_time() {
        let mut table = NativeTable::default();
        let (id, host_token, _) = table.open(0);
        let register = body(id, RelayRole::Host, &host_token);
        assert!(registers(&mut table, &register, &HOST, 30));
        assert!(!registers(
            &mut table,
            &register,
            &endpoint("192.0.2.1:9"),
            30
        ));
        assert!(!registers(
            &mut table,
            &register,
            &tcp_endpoint("198.51.100.1:1"),
            30
        ));
        assert!(!registers(
            &mut table,
            &register,
            &tcp_endpoint("192.0.2.1:1"),
            31
        ));
        assert!(registers(&mut table, &register, &HOST, 31));
        assert!(registers(
            &mut table,
            &register,
            &tcp_endpoint("192.0.2.1:1"),
            30
        ));
    }
}
