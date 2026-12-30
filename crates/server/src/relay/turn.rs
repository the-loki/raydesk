//! TURN for browser sessions: credentials, allocations, permissions and channels.

use super::{
    Delivery, Endpoint, HANDSHAKE_TTL_SECS, Outcome, RelayRole, SessionId, Transport,
    TurnCredential, random_bytes, stun::*,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bytes::Bytes;
use hmac::{Hmac, Mac};
use md5::{Digest as _, Md5};
use sha2::Sha256;
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4},
};
use tokio::sync::watch;

const REALM: &str = "raydesk";
const NONCE_TTL_SECS: u64 = 300;
const MAX_ALLOC_LIFETIME_SECS: u32 = 600;
const PERMISSION_TTL_SECS: i64 = 300;
const CHANNEL_TTL_SECS: i64 = 600;
const VPORT_START: u16 = 49152;
const VPORT_END: u16 = 65535;
const MAX_TOTAL_ALLOCATIONS: usize = 256;

/// Why a request fails, as the error its reply carries.
enum Reject {
    /// Unsigned, with the realm and a fresh nonce for signing the next attempt.
    Challenge(u16, &'static str),
    UnknownAttributes,
    Error(u16, &'static str),
}

const UNAUTHORIZED: Reject = Reject::Challenge(401, "Unauthorized");
const STALE_NONCE: Reject = Reject::Challenge(438, "Stale Nonce");
const BAD_REQUEST: Reject = Reject::Error(400, "Bad Request");
const FORBIDDEN: Reject = Reject::Error(403, "Forbidden");
const MISMATCH: Reject = Reject::Error(437, "Allocation Mismatch");
const QUOTA_REACHED: Reject = Reject::Error(486, "Allocation Quota Reached");
const NO_CAPACITY: Reject = Reject::Error(508, "Insufficient Capacity");

/// TURN credentials and allocations of every browser session. Data only ever moves between the
/// two roles of one session, so a relayed address is a name inside this table, not a socket.
pub(super) struct TurnTable {
    relayed_ip: Ipv4Addr,
    nonce_key: [u8; 32],
    next_vport: u16,
    sessions: HashMap<SessionId, TurnSession>,
    users: HashMap<String, TurnUser>,
    allocations: HashMap<AllocationKey, Allocation>,
    clients: HashMap<(Transport, SocketAddr), AllocationKey>,
}

struct TurnSession {
    ticket_expires_at: i64,
    revoked: watch::Sender<bool>,
}

#[derive(Clone, Copy)]
struct TurnUser {
    session: SessionId,
    role: RelayRole,
    ha1: [u8; 16],
}

/// Each role of a session holds at most one allocation per transport.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct AllocationKey {
    session: SessionId,
    role: RelayRole,
    transport: Transport,
}

struct Allocation {
    client: Endpoint,
    tx_id: [u8; 12],
    relayed_addr: SocketAddrV4,
    lifetime: u32,
    expires_at: i64,
    permissions: HashMap<Ipv4Addr, i64>,
    channels: Vec<Channel>,
}

struct Channel {
    number: u16,
    peer: SocketAddrV4,
    expires_at: i64,
}

impl Allocation {
    fn permits(&self, ip: Ipv4Addr, now: i64) -> bool {
        self.permissions.get(&ip).is_some_and(|exp| now <= *exp)
    }

    fn live_channels(&self, now: i64) -> impl Iterator<Item = &Channel> {
        self.channels.iter().filter(move |c| now <= c.expires_at)
    }

    fn prune_expired(&mut self, now: i64) {
        self.permissions.retain(|_, exp| now <= *exp);
        self.channels.retain(|c| now <= c.expires_at);
    }
}

impl TurnTable {
    pub(super) fn new(relayed_ip: Ipv4Addr) -> Self {
        Self {
            relayed_ip,
            nonce_key: random_bytes(),
            next_vport: VPORT_START,
            sessions: HashMap::new(),
            users: HashMap::new(),
            allocations: HashMap::new(),
            clients: HashMap::new(),
        }
    }

    /// Opens a session and returns its id with the host's and the viewer's credentials.
    pub(super) fn open(&mut self, now: i64) -> (SessionId, TurnCredential, TurnCredential) {
        let session = random_bytes();
        let ticket_expires_at = now + HANDSHAKE_TTL_SECS;
        let (revoked, _) = watch::channel(false);
        self.sessions.insert(
            session,
            TurnSession {
                ticket_expires_at,
                revoked,
            },
        );
        let mut credential = |role| {
            let username = URL_SAFE_NO_PAD.encode(random_bytes::<16>());
            let password = URL_SAFE_NO_PAD.encode(random_bytes::<24>());
            let ha1 = Md5::digest(format!("{username}:{REALM}:{password}")).into();
            let user = TurnUser { session, role, ha1 };
            self.users.insert(username.clone(), user);
            TurnCredential { username, password }
        };
        let host = credential(RelayRole::Host);
        let viewer = credential(RelayRole::Viewer);
        (session, host, viewer)
    }

    pub(super) fn revoke(&mut self, id: SessionId) {
        if let Some(session) = self.sessions.remove(&id) {
            self.users.retain(|_, user| user.session != id);
            self.remove_where(|key, _| key.session == id);
            let _ = session.revoked.send(true);
        }
    }

    pub(super) fn disconnect(&mut self, peer: SocketAddr) {
        if let Some(&key) = self.clients.get(&(Transport::Tcp, peer)) {
            self.remove(key);
        }
    }

    pub(super) fn session_count(&self) -> usize {
        self.sessions.len()
    }

    pub(super) fn allocation_count(&self) -> usize {
        self.allocations.len()
    }

    pub(super) fn sweep(&mut self, now: i64) {
        self.remove_where(|_, allocation| now > allocation.expires_at);
        for allocation in self.allocations.values_mut() {
            allocation.prune_expired(now);
        }
    }

    fn remove(&mut self, key: AllocationKey) {
        if let Some(allocation) = self.allocations.remove(&key) {
            self.clients
                .remove(&(key.transport, allocation.client.addr()));
        }
    }

    fn remove_where(&mut self, doomed: impl Fn(&AllocationKey, &Allocation) -> bool) {
        let doomed = self.allocations.iter().filter(|(k, a)| doomed(k, a));
        for key in doomed.map(|(key, _)| *key).collect::<Vec<_>>() {
            self.remove(key);
        }
    }

    /// Runs one request or Send indication. Every reply is signed and encoded here.
    pub(super) fn handle(&mut self, req: &ParsedStun<'_>, from: &Endpoint, now: i64) -> Outcome {
        let run = match req.msg_type {
            SEND_INDICATION => {
                return Outcome {
                    forward: self.send_indication(req, from, now),
                    ..Default::default()
                };
            }
            ALLOCATE_REQUEST => Self::allocate,
            REFRESH_REQUEST => Self::refresh,
            CREATE_PERM_REQUEST => Self::create_permission,
            CHANNEL_BIND_REQUEST => Self::bind_channel,
            _ => return Outcome::default(),
        };
        if let Some(key) = self.bound(from)
            && self
                .allocations
                .get(&key)
                .is_some_and(|allocation| now > allocation.expires_at)
        {
            self.remove(key);
        }
        let ip = from.addr().ip();
        let mut ha1 = None;
        let result = self.authenticate(req, ip, now).and_then(|user| {
            ha1 = Some(user.ha1);
            let reply = run(self, req, &user, from, now)?;
            let session = self.sessions.get(&user.session);
            Ok((reply, session.map(|session| session.revoked.subscribe())))
        });
        match result {
            Ok((reply, revoked)) => Outcome {
                reply: Some(reply.finish(ha1.as_ref())),
                revoked,
                ..Default::default()
            },
            Err(reject) => Outcome {
                reply: Some(self.rejection(req, reject, ha1.as_ref(), ip, now)),
                ..Default::default()
            },
        }
    }

    fn rejection(
        &self,
        req: &ParsedStun<'_>,
        reject: Reject,
        ha1: Option<&[u8; 16]>,
        ip: IpAddr,
        now: i64,
    ) -> Bytes {
        match reject {
            Reject::Challenge(code, reason) => {
                let mut b = req.error(code, reason);
                b.attr(ATTR_REALM, REALM.as_bytes());
                b.attr(ATTR_NONCE, self.make_nonce(ip, now).as_bytes());
                b.finish(None)
            }
            Reject::UnknownAttributes => {
                let mut b = req.error(420, "Unknown Attribute");
                let unknown = req.unknown_required.iter().flat_map(|k| k.to_be_bytes());
                b.attr(ATTR_UNKNOWN_ATTRIBUTES, &unknown.collect::<Vec<_>>());
                b.finish(ha1)
            }
            Reject::Error(code, reason) => req.error(code, reason).finish(ha1),
        }
    }

    fn authenticate(&self, req: &ParsedStun<'_>, ip: IpAddr, now: i64) -> Result<TurnUser, Reject> {
        if req.integrity.is_none() {
            return Err(UNAUTHORIZED);
        }
        let (Some(username), Some(realm), Some(nonce)) = (req.username, req.realm, req.nonce)
        else {
            return Err(BAD_REQUEST);
        };
        if realm != REALM {
            return Err(UNAUTHORIZED);
        }
        self.check_nonce(nonce, ip, now)?;
        match self.users.get(username) {
            Some(user) if req.is_signed_with(&user.ha1) => Ok(*user),
            _ => Err(UNAUTHORIZED),
        }
    }

    fn nonce_mac(&self, issued: u64, ip: IpAddr) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.nonce_key).unwrap();
        mac.update(&issued.to_be_bytes());
        match ip {
            IpAddr::V4(v4) => {
                mac.update(&[4]);
                mac.update(&v4.octets());
            }
            IpAddr::V6(v6) => {
                mac.update(&[6]);
                mac.update(&v6.octets());
            }
        }
        mac
    }

    fn make_nonce(&self, ip: IpAddr, now: i64) -> String {
        let issued = now.max(0) as u64;
        let mut raw = [0u8; 20];
        raw[..8].copy_from_slice(&issued.to_be_bytes());
        raw[8..].copy_from_slice(&self.nonce_mac(issued, ip).finalize().into_bytes()[..12]);
        URL_SAFE_NO_PAD.encode(raw)
    }

    fn check_nonce(&self, nonce: &str, ip: IpAddr, now: i64) -> Result<(), Reject> {
        let raw: [u8; 20] = URL_SAFE_NO_PAD
            .decode(nonce)
            .ok()
            .and_then(|raw| raw.try_into().ok())
            .ok_or(UNAUTHORIZED)?;
        let issued = u64::from_be_bytes(raw[..8].try_into().unwrap());
        self.nonce_mac(issued, ip)
            .verify_truncated_left(&raw[8..])
            .map_err(|_| UNAUTHORIZED)?;
        let now = now.max(0) as u64;
        if issued > now.saturating_add(60) || now.saturating_sub(issued) > NONCE_TTL_SECS {
            return Err(STALE_NONCE);
        }
        Ok(())
    }

    fn allocate(
        &mut self,
        req: &ParsedStun<'_>,
        user: &TurnUser,
        from: &Endpoint,
        now: i64,
    ) -> Result<StunBuilder, Reject> {
        if !req.unknown_required.is_empty() {
            return Err(Reject::UnknownAttributes);
        }
        let key = user.allocation_key(from);
        let success = |allocation: &Allocation| {
            let mut b = req.success();
            b.xor_addr(ATTR_XOR_RELAYED_ADDRESS, allocation.relayed_addr.into());
            b.attr(ATTR_LIFETIME, &allocation.lifetime.to_be_bytes());
            b.xor_addr(ATTR_XOR_MAPPED_ADDRESS, from.addr());
            b
        };
        if let Some(bound) = self.bound(from) {
            return match self.allocations.get(&bound) {
                // A retransmitted request gets the same answer again.
                Some(a) if bound == key && a.tx_id == req.tx_id => Ok(success(a)),
                _ => Err(MISMATCH),
            };
        }
        if req.unsupported_even_port {
            return Err(NO_CAPACITY);
        }
        match req.requested_transport {
            Some(17) => {}
            Some(_) => return Err(Reject::Error(442, "Unsupported Transport Protocol")),
            None => return Err(BAD_REQUEST),
        }
        if req.requested_addr_family.is_some_and(|fam| fam != 0x01) {
            return Err(Reject::Error(440, "Address Family not Supported"));
        }
        if self
            .sessions
            .get(&user.session)
            .is_none_or(|session| now > session.ticket_expires_at)
        {
            return Err(UNAUTHORIZED);
        }
        if self.allocations.contains_key(&key) || self.allocations.len() >= MAX_TOTAL_ALLOCATIONS {
            return Err(QUOTA_REACHED);
        }
        let vport = self.free_vport().ok_or(NO_CAPACITY)?;
        let lifetime = req
            .lifetime
            .filter(|&v| v > 0)
            .unwrap_or(MAX_ALLOC_LIFETIME_SECS)
            .min(MAX_ALLOC_LIFETIME_SECS);
        let allocation = Allocation {
            client: from.clone(),
            tx_id: req.tx_id,
            relayed_addr: SocketAddrV4::new(self.relayed_ip, vport),
            lifetime,
            expires_at: now + i64::from(lifetime),
            permissions: HashMap::new(),
            channels: Vec::new(),
        };
        let reply = success(&allocation);
        self.clients.insert((from.transport(), from.addr()), key);
        self.allocations.insert(key, allocation);
        Ok(reply)
    }

    fn free_vport(&mut self) -> Option<u16> {
        for _ in VPORT_START..=VPORT_END {
            let port = self.next_vport;
            self.next_vport = if port == VPORT_END {
                VPORT_START
            } else {
                port + 1
            };
            let taken = |a: &Allocation| a.relayed_addr.port() == port;
            if !self.allocations.values().any(taken) {
                return Some(port);
            }
        }
        None
    }

    /// The allocation made from this very endpoint.
    fn bound(&self, from: &Endpoint) -> Option<AllocationKey> {
        self.clients.get(&(from.transport(), from.addr())).copied()
    }

    /// The same, provided that this user made it.
    fn own_allocation(&self, user: &TurnUser, from: &Endpoint) -> Result<AllocationKey, Reject> {
        let key = user.allocation_key(from);
        (self.bound(from) == Some(key))
            .then_some(key)
            .ok_or(MISMATCH)
    }

    /// The only allocations `key` may exchange data with: live ones of the session's other role.
    fn peers(&self, key: AllocationKey, now: i64) -> impl Iterator<Item = &Allocation> {
        [Transport::Udp, Transport::Tcp]
            .into_iter()
            .filter_map(move |transport| {
                self.allocations.get(&AllocationKey {
                    role: key.role.opposite(),
                    transport,
                    ..key
                })
            })
            .filter(move |peer| now <= peer.expires_at)
    }

    fn refresh(
        &mut self,
        req: &ParsedStun<'_>,
        user: &TurnUser,
        from: &Endpoint,
        now: i64,
    ) -> Result<StunBuilder, Reject> {
        let key = self.own_allocation(user, from)?;
        let lifetime = req
            .lifetime
            .unwrap_or(MAX_ALLOC_LIFETIME_SECS)
            .min(MAX_ALLOC_LIFETIME_SECS);
        if lifetime == 0 {
            self.remove(key);
        } else if let Some(allocation) = self.allocations.get_mut(&key) {
            allocation.lifetime = lifetime;
            allocation.expires_at = now + i64::from(lifetime);
        }
        let mut b = req.success();
        b.attr(ATTR_LIFETIME, &lifetime.to_be_bytes());
        Ok(b)
    }

    fn create_permission(
        &mut self,
        req: &ParsedStun<'_>,
        user: &TurnUser,
        from: &Endpoint,
        now: i64,
    ) -> Result<StunBuilder, Reject> {
        let key = self.own_allocation(user, from)?;
        if req.peer_addrs.is_empty() {
            return Err(BAD_REQUEST);
        }
        // One forbidden peer refuses the whole request.
        let mut allowed = Vec::with_capacity(req.peer_addrs.len());
        for &requested in &req.peer_addrs {
            let SocketAddr::V4(requested) = requested else {
                return Err(FORBIDDEN);
            };
            let matches = |peer: &Allocation| {
                peer.relayed_addr.ip() == requested.ip()
                    && (requested.port() == 0 || peer.relayed_addr.port() == requested.port())
            };
            if !self.peers(key, now).any(matches) {
                return Err(FORBIDDEN);
            }
            allowed.push(*requested.ip());
        }
        let allocation = self.allocations.get_mut(&key).ok_or(MISMATCH)?;
        for ip in allowed {
            allocation.permissions.insert(ip, now + PERMISSION_TTL_SECS);
        }
        Ok(req.success())
    }

    fn bind_channel(
        &mut self,
        req: &ParsedStun<'_>,
        user: &TurnUser,
        from: &Endpoint,
        now: i64,
    ) -> Result<StunBuilder, Reject> {
        let key = self.own_allocation(user, from)?;
        let number = req
            .channel_number
            .filter(|c| (0x4000..=0x7FFF).contains(c))
            .ok_or(BAD_REQUEST)?;
        let &SocketAddr::V4(peer) = req.peer_addrs.first().ok_or(BAD_REQUEST)? else {
            return Err(FORBIDDEN);
        };
        if !self.peers(key, now).any(|p| p.relayed_addr == peer) {
            return Err(FORBIDDEN);
        }
        let allocation = self.allocations.get_mut(&key).ok_or(MISMATCH)?;
        allocation.prune_expired(now);
        // A channel keeps its peer, and a peer its channel, for as long as the binding lives.
        let taken = |c: &Channel| (c.number == number) != (c.peer == peer);
        if allocation.channels.iter().any(taken) {
            return Err(BAD_REQUEST);
        }
        allocation.channels.retain(|c| c.number != number);
        allocation.channels.push(Channel {
            number,
            peer,
            expires_at: now + CHANNEL_TTL_SECS,
        });
        allocation
            .permissions
            .insert(*peer.ip(), now + PERMISSION_TTL_SECS);
        Ok(req.success())
    }

    fn send_indication(&self, req: &ParsedStun<'_>, from: &Endpoint, now: i64) -> Option<Delivery> {
        let &SocketAddr::V4(target) = req.peer_addrs.first()? else {
            return None;
        };
        let (key, sender) = self.sender(from, now)?;
        if !sender.permits(*target.ip(), now) {
            return None;
        }
        self.forward(key, sender, target, req.data?, now)
    }

    pub(super) fn channel_data(
        &self,
        number: u16,
        payload: &[u8],
        from: &Endpoint,
        now: i64,
    ) -> Option<Delivery> {
        let (key, sender) = self.sender(from, now)?;
        let channel = sender.live_channels(now).find(|c| c.number == number)?;
        self.forward(key, sender, channel.peer, payload, now)
    }

    fn sender(&self, from: &Endpoint, now: i64) -> Option<(AllocationKey, &Allocation)> {
        let key = self.bound(from)?;
        let sender = self.allocations.get(&key)?;
        (now <= sender.expires_at).then_some((key, sender))
    }

    fn forward(
        &self,
        key: AllocationKey,
        sender: &Allocation,
        target: SocketAddrV4,
        payload: &[u8],
        now: i64,
    ) -> Option<Delivery> {
        let receiver = self
            .peers(key, now)
            .find(|peer| peer.relayed_addr == target)?;
        if !receiver.permits(*sender.relayed_addr.ip(), now) {
            return None;
        }
        let packet = match receiver
            .live_channels(now)
            .find(|c| c.peer == sender.relayed_addr)
        {
            Some(channel) => {
                let padded = receiver.client.transport() == Transport::Tcp;
                encode_channel_data(channel.number, payload, padded)
            }
            None => encode_data_indication(sender.relayed_addr, payload),
        };
        Some(Delivery {
            to: receiver.client.clone(),
            packet,
        })
    }
}

impl TurnUser {
    fn allocation_key(&self, from: &Endpoint) -> AllocationKey {
        AllocationKey {
            session: self.session,
            role: self.role,
            transport: from.transport(),
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{ManualClock, relay::Relay};
    use std::sync::Arc;
    use tokio::sync::mpsc;

    pub(in crate::relay) const NOW: i64 = 1_700_000_000;

    pub(in crate::relay) fn relay() -> (Arc<Relay>, ManualClock) {
        let clock = ManualClock::new(NOW);
        let relayed_ip = "203.0.113.1".parse().unwrap();
        let relay = Relay::new(Arc::new(clock.clone()), relayed_ip);
        (Arc::new(relay), clock)
    }

    fn attribute(packet: &[u8], wanted: u16) -> Option<Vec<u8>> {
        let mut rest = &packet[20..];
        while let [k1, k2, l1, l2, tail @ ..] = rest {
            let len = usize::from(u16::from_be_bytes([*l1, *l2]));
            if u16::from_be_bytes([*k1, *k2]) == wanted {
                return Some(tail[..len].to_vec());
            }
            rest = &tail[len.next_multiple_of(4)..];
        }
        None
    }

    /// A request signed with a nonce that the relay has just issued to the client.
    pub(in crate::relay) fn signed(
        relay: &Relay,
        client: &Endpoint,
        cred: &TurnCredential,
        msg_type: u16,
        tx: u8,
        attrs: &[(u16, &[u8])],
    ) -> Bytes {
        let unsigned = StunBuilder::new(REFRESH_REQUEST, [0; 12]).finish(None);
        let challenge = relay.handle(&unsigned, client).reply.unwrap();
        let mut b = StunBuilder::new(msg_type, [tx; 12]);
        for (kind, value) in attrs {
            b.attr(*kind, value);
        }
        b.attr(ATTR_USERNAME, cred.username.as_bytes());
        b.attr(ATTR_REALM, REALM.as_bytes());
        b.attr(ATTR_NONCE, &attribute(&challenge, ATTR_NONCE).unwrap());
        let ha1 = Md5::digest(format!("{}:raydesk:{}", cred.username, cred.password));
        b.finish(Some(&ha1.into()))
    }

    struct Peer<'a> {
        relay: &'a Relay,
        endpoint: Endpoint,
        cred: TurnCredential,
    }

    impl<'a> Peer<'a> {
        fn udp(relay: &'a Relay, cred: &TurnCredential, port: u16) -> Self {
            Self {
                relay,
                endpoint: Endpoint::Udp(SocketAddr::new("192.0.2.1".parse().unwrap(), port)),
                cred: cred.clone(),
            }
        }

        /// The error code of a refused request, or the reply to a successful one.
        fn request(&self, msg_type: u16, tx: u8, attrs: &[(u16, &[u8])]) -> Result<Bytes, u16> {
            let request = signed(self.relay, &self.endpoint, &self.cred, msg_type, tx, attrs);
            let reply = self.relay.handle(&request, &self.endpoint).reply.unwrap();
            match attribute(&reply, ATTR_ERROR_CODE) {
                Some(error) => Err(u16::from(error[2]) * 100 + u16::from(error[3])),
                None => Ok(reply),
            }
        }

        /// Returns the relayed address the way peers name it in their own requests.
        fn allocate(&self, tx: u8, lifetime: u32) -> Result<Vec<u8>, u16> {
            let attrs: [(u16, &[u8]); 2] = [
                (ATTR_REQUESTED_TRANSPORT, &[17, 0, 0, 0]),
                (ATTR_LIFETIME, &lifetime.to_be_bytes()),
            ];
            let reply = self.request(ALLOCATE_REQUEST, tx, &attrs)?;
            Ok(attribute(&reply, ATTR_XOR_RELAYED_ADDRESS).unwrap())
        }

        fn permit(&self, peer: &[u8]) -> Result<Bytes, u16> {
            self.request(CREATE_PERM_REQUEST, 100, &[(ATTR_XOR_PEER_ADDRESS, peer)])
        }

        fn bind(&self, number: u16, peer: &[u8]) -> Result<Bytes, u16> {
            let [hi, lo] = number.to_be_bytes();
            let channel = [hi, lo, 0, 0];
            let attrs: [(u16, &[u8]); 2] = [
                (ATTR_CHANNEL_NUMBER, &channel),
                (ATTR_XOR_PEER_ADDRESS, peer),
            ];
            self.request(CHANNEL_BIND_REQUEST, 101, &attrs)
        }

        fn send(&self, peer: &[u8], data: &[u8]) -> Option<Delivery> {
            let mut b = StunBuilder::new(SEND_INDICATION, [9; 12]);
            b.attr(ATTR_XOR_PEER_ADDRESS, peer);
            b.attr(ATTR_DATA, data);
            self.relay.handle(&b.finish(None), &self.endpoint).forward
        }
    }

    #[test]
    fn an_expired_allocation_stops_relaying_and_can_be_replaced() {
        let (relay, clock) = relay();
        let (_, host, viewer) = relay.turn.lock().unwrap().open(NOW);
        let host = Peer::udp(&relay, &host, 1);
        let viewer = Peer::udp(&relay, &viewer, 2);
        let host_addr = host.allocate(1, 10).unwrap();
        let viewer_addr = viewer.allocate(2, 600).unwrap();
        host.permit(&viewer_addr).unwrap();
        viewer.permit(&host_addr).unwrap();
        assert!(host.send(&viewer_addr, b"in time").is_some());
        assert!(viewer.send(&host_addr, b"in time").is_some());

        clock.advance(11);
        assert!(host.send(&viewer_addr, b"late").is_none());
        assert!(viewer.send(&host_addr, b"late").is_none());
        assert_eq!(viewer.permit(&host_addr).unwrap_err(), 403);
        assert_eq!(host.request(REFRESH_REQUEST, 3, &[]).unwrap_err(), 437);
        let replacement = host.allocate(4, 600).unwrap();
        assert_ne!(replacement, host_addr);
        viewer.permit(&replacement).unwrap();
    }

    #[test]
    fn allocations_are_refused_at_the_global_limit_until_a_session_ends() {
        let (relay, _) = relay();
        let mut sessions = Vec::new();
        for n in 0..128 {
            let (id, host, viewer) = relay.turn.lock().unwrap().open(NOW);
            Peer::udp(&relay, &host, 2 * n).allocate(1, 600).unwrap();
            Peer::udp(&relay, &viewer, 2 * n + 1)
                .allocate(1, 600)
                .unwrap();
            sessions.push(id);
        }
        let (_, host, _) = relay.turn.lock().unwrap().open(NOW);
        let host = Peer::udp(&relay, &host, 1000);
        assert_eq!(host.allocate(1, 600).unwrap_err(), 486);
        relay.revoke(sessions[0]);
        host.allocate(2, 600).unwrap();
    }

    #[test]
    fn permissions_lapse_after_five_minutes_and_channels_after_ten() {
        let (relay, clock) = relay();
        let (_, host, viewer) = relay.turn.lock().unwrap().open(NOW);
        let host = Peer::udp(&relay, &host, 1);
        let viewer = Peer::udp(&relay, &viewer, 2);
        let host_addr = host.allocate(1, 600).unwrap();
        let viewer_addr = viewer.allocate(2, 600).unwrap();
        host.bind(0x4001, &viewer_addr).unwrap();
        viewer.bind(0x4002, &host_addr).unwrap();
        let from_host = || {
            let forward = relay.handle(b"\x40\x01\x00\x02hi", &host.endpoint).forward;
            forward.map(|delivery| delivery.packet)
        };
        assert_eq!(from_host().unwrap(), b"\x40\x02\x00\x02hi".as_slice());

        clock.advance(301);
        assert_eq!(from_host(), None);
        viewer.permit(&host_addr).unwrap();
        assert_eq!(from_host().unwrap(), b"\x40\x02\x00\x02hi".as_slice());

        for peer in [&host, &viewer] {
            peer.request(REFRESH_REQUEST, 3, &[]).unwrap();
        }
        clock.advance(300);
        assert_eq!(from_host(), None);
        host.permit(&viewer_addr).unwrap();
        let data = host.send(&viewer_addr, b"unbound").unwrap().packet;
        assert_eq!(attribute(&data, ATTR_DATA).unwrap(), b"unbound");
    }

    #[test]
    fn a_channel_and_its_peer_stay_bound_to_each_other() {
        let (relay, _) = relay();
        let (_, host, viewer) = relay.turn.lock().unwrap().open(NOW);
        let host = Peer::udp(&relay, &host, 1);
        host.allocate(1, 600).unwrap();
        let first = Peer::udp(&relay, &viewer, 2).allocate(2, 600).unwrap();
        let second = Peer {
            endpoint: Endpoint::Tcp("192.0.2.1:3".parse().unwrap(), mpsc::channel(1).0),
            ..Peer::udp(&relay, &viewer, 3)
        };
        let second = second.allocate(3, 600).unwrap();

        host.bind(0x4001, &first).unwrap();
        assert_eq!(host.bind(0x4001, &second).unwrap_err(), 400);
        assert_eq!(host.bind(0x4002, &first).unwrap_err(), 400);
        host.bind(0x4001, &first).unwrap();
        host.bind(0x4002, &second).unwrap();
    }
}
