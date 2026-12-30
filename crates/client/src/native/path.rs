use super::{crypto::Role, relay::encode_relay_keepalive, wire::Frame};
use bytes::Bytes;
use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};

const MAX_CANDIDATES: usize = 32;
const DIRECT_TIE_BREAK: Duration = Duration::from_millis(60);
const DIRECT_FAST_PROBE: Duration = Duration::from_millis(40);
const DIRECT_FAST_WINDOW: Duration = Duration::from_millis(500);
const DIRECT_SLOW_PROBE: Duration = Duration::from_millis(500);
const DIRECT_UPGRADE_WINDOW: Duration = Duration::from_secs(10);
const DIRECT_CANDIDATE_BOOST: Duration = Duration::from_secs(3);
const RELAY_CONNECT_PROBE: Duration = Duration::from_millis(60);
const RELAY_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(20);
const ACTIVE_PING_INTERVAL: Duration = Duration::from_millis(500);
const DIRECT_DEMOTE_SILENCE: Duration = Duration::from_millis(1500);
const DEMOTE_PROBE_INTERVAL: Duration = Duration::from_millis(200);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const ACTIVE_SILENCE_TIMEOUT: Duration = Duration::from_secs(10);
pub(crate) const UDP_RELAY_FALLBACK_TIMEOUT: Duration = Duration::from_millis(350);

pub(crate) const PATH_TAG_DIRECT: u8 = 0;
pub(crate) const PATH_TAG_RELAY_UDP: u8 = 1;
pub(crate) const PATH_TAG_RELAY_TCP: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RelayMode {
    None,
    Udp,
    Tcp,
}

impl RelayMode {
    pub fn is_ready(self) -> bool {
        !matches!(self, Self::None)
    }

    pub fn via_tcp(self) -> bool {
        matches!(self, Self::Tcp)
    }

    pub fn path_tag(self) -> u8 {
        match self {
            Self::Tcp => PATH_TAG_RELAY_TCP,
            Self::Udp | Self::None => PATH_TAG_RELAY_UDP,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ActivePath {
    Connecting,
    Relay {
        via_tcp: bool,
        last_recv: Instant,
        rtt_us: u32,
    },
    Direct {
        peer: SocketAddr,
        last_recv: Instant,
        rtt_us: u32,
    },
}

#[derive(Debug)]
pub(crate) enum PathAction {
    SendDirect { to: SocketAddr, frame: Frame },
    SendRelay { frame: Frame },
    SendRelayKeepalive,
    Ready { relay: bool },
    Failed(&'static str),
}

pub(crate) struct PathState {
    relay_only: bool,
    started: Instant,
    active: ActivePath,
    relay_mode: RelayMode,
    direct_candidates: Vec<SocketAddr>,
    next_probe_id: u32,
    next_direct_probe: Instant,
    next_relay_probe: Instant,
    next_relay_keepalive: Instant,
    upgrade_until: Instant,
    pending_relay_ready: Option<(Instant, bool, u32)>,
    direct_pong_streak: Option<(SocketAddr, u8)>,
    demote_probing: bool,
    next_demote_probe: Instant,
}

impl PathState {
    pub fn new(now: Instant, relay_only: bool) -> Self {
        Self {
            relay_only,
            started: now,
            active: ActivePath::Connecting,
            relay_mode: RelayMode::None,
            direct_candidates: Vec::new(),
            next_probe_id: 1,
            next_direct_probe: now,
            next_relay_probe: now,
            next_relay_keepalive: now + RELAY_KEEPALIVE_INTERVAL,
            upgrade_until: now + DIRECT_UPGRADE_WINDOW,
            pending_relay_ready: None,
            direct_pong_streak: None,
            demote_probing: false,
            next_demote_probe: now,
        }
    }

    pub fn active(&self) -> ActivePath {
        self.active
    }

    pub fn relay_mode(&self) -> RelayMode {
        self.relay_mode
    }

    pub fn is_ready(&self) -> bool {
        !matches!(self.active, ActivePath::Connecting)
    }

    pub fn rtt_us(&self) -> Option<u32> {
        match self.active {
            ActivePath::Direct { rtt_us, .. } | ActivePath::Relay { rtt_us, .. } => Some(rtt_us),
            ActivePath::Connecting => None,
        }
    }

    pub fn set_relay_mode(&mut self, mode: RelayMode, now: Instant) {
        let was_ready = self.relay_mode.is_ready();
        self.relay_mode = mode;
        if mode.is_ready() && !was_ready {
            self.next_relay_probe = now;
            self.next_relay_keepalive = now + RELAY_KEEPALIVE_INTERVAL;
        }
        if let ActivePath::Relay { via_tcp, .. } = &mut self.active {
            *via_tcp = mode.via_tcp();
        }
    }

    pub fn add_candidate(&mut self, addr: SocketAddr, now: Instant) {
        if self.relay_only || addr.port() == 0 || addr.ip().is_unspecified() {
            return;
        }
        if !self.direct_candidates.contains(&addr) && self.direct_candidates.len() < MAX_CANDIDATES
        {
            self.direct_candidates.push(addr);
            self.next_direct_probe = now;
            self.upgrade_until = self.upgrade_until.max(now + DIRECT_CANDIDATE_BOOST);
        }
    }

    pub fn on_direct_recv(&mut self, peer: SocketAddr, now: Instant) -> bool {
        if self.relay_only {
            return false;
        }
        self.add_candidate(peer, now);
        if let ActivePath::Direct {
            peer: cur,
            last_recv,
            ..
        } = &mut self.active
            && *cur == peer
        {
            *last_recv = now;
            self.demote_probing = false;
        }
        true
    }

    pub fn on_relay_recv(&mut self, via_tcp: bool, now: Instant) {
        if let ActivePath::Relay {
            via_tcp: active_tcp,
            last_recv,
            ..
        } = &mut self.active
        {
            *active_tcp = via_tcp;
            *last_recv = now;
        }
    }

    pub fn on_direct_pong(
        &mut self,
        peer: SocketAddr,
        rtt_us: u32,
        now: Instant,
    ) -> Option<PathAction> {
        if self.relay_only {
            return None;
        }
        self.add_candidate(peer, now);
        match &mut self.active {
            ActivePath::Connecting => {
                self.pending_relay_ready = None;
                self.active = ActivePath::Direct {
                    peer,
                    last_recv: now,
                    rtt_us,
                };
                self.next_direct_probe = now + ACTIVE_PING_INTERVAL;
                Some(PathAction::Ready { relay: false })
            }
            ActivePath::Direct {
                peer: cur,
                last_recv,
                rtt_us: cur_rtt,
            } => {
                if *cur == peer {
                    *last_recv = now;
                    *cur_rtt = rtt_us;
                    self.demote_probing = false;
                }
                None
            }
            ActivePath::Relay { .. } => {
                let streak = match self.direct_pong_streak {
                    Some((prev, n)) if prev == peer => n.saturating_add(1),
                    _ => 1,
                };
                self.direct_pong_streak = Some((peer, streak));
                if streak >= 2 {
                    self.direct_pong_streak = None;
                    self.active = ActivePath::Direct {
                        peer,
                        last_recv: now,
                        rtt_us,
                    };
                    self.next_direct_probe = now + ACTIVE_PING_INTERVAL;
                    self.next_relay_keepalive = now + RELAY_KEEPALIVE_INTERVAL;
                    Some(PathAction::Ready { relay: false })
                } else {
                    None
                }
            }
        }
    }

    pub fn on_relay_pong(
        &mut self,
        via_tcp: bool,
        rtt_us: u32,
        now: Instant,
    ) -> Option<PathAction> {
        match &mut self.active {
            ActivePath::Connecting => {
                if self.relay_only {
                    self.active = ActivePath::Relay {
                        via_tcp,
                        last_recv: now,
                        rtt_us,
                    };
                    self.next_relay_probe = now + ACTIVE_PING_INTERVAL;
                    Some(PathAction::Ready { relay: true })
                } else {
                    if self.pending_relay_ready.is_none() {
                        self.pending_relay_ready = Some((now + DIRECT_TIE_BREAK, via_tcp, rtt_us));
                    }
                    None
                }
            }
            ActivePath::Relay {
                via_tcp: active_tcp,
                last_recv,
                rtt_us: cur_rtt,
            } => {
                *active_tcp = via_tcp;
                *last_recv = now;
                *cur_rtt = rtt_us;
                None
            }
            ActivePath::Direct { .. } if self.demote_probing => {
                self.demote_probing = false;
                self.direct_pong_streak = None;
                self.active = ActivePath::Relay {
                    via_tcp,
                    last_recv: now,
                    rtt_us,
                };
                self.next_relay_probe = now + ACTIVE_PING_INTERVAL;
                self.upgrade_until = now + DIRECT_UPGRADE_WINDOW;
                Some(PathAction::Ready { relay: true })
            }
            ActivePath::Direct { .. } => None,
        }
    }

    pub fn next_deadline(&self) -> Instant {
        match self.active {
            ActivePath::Connecting => {
                let mut d = self.started + CONNECT_TIMEOUT;
                if !self.relay_only && !self.direct_candidates.is_empty() {
                    d = d.min(self.next_direct_probe);
                }
                if self.relay_mode.is_ready() {
                    d = d.min(self.next_relay_probe);
                }
                if let Some((tie, _, _)) = self.pending_relay_ready {
                    d = d.min(tie);
                }
                d
            }
            ActivePath::Relay { last_recv, .. } => {
                let mut d = (last_recv + ACTIVE_SILENCE_TIMEOUT).min(self.next_relay_probe);
                if !self.relay_only
                    && !self.direct_candidates.is_empty()
                    && self.next_direct_probe <= self.upgrade_until
                {
                    d = d.min(self.next_direct_probe);
                }
                d
            }
            ActivePath::Direct { last_recv, .. } => {
                let mut d = (last_recv + ACTIVE_SILENCE_TIMEOUT).min(self.next_direct_probe);
                if self.relay_mode.is_ready() {
                    d = d.min(self.next_relay_keepalive);
                    if self.demote_probing {
                        d = d.min(self.next_demote_probe);
                    } else {
                        d = d.min(last_recv + DIRECT_DEMOTE_SILENCE);
                    }
                }
                d
            }
        }
    }

    pub fn poll(&mut self, now: Instant, now_us: u64) -> Vec<PathAction> {
        let mut actions = Vec::new();
        match self.active {
            ActivePath::Connecting => {
                if let Some((tie, via_tcp, rtt_us)) = self.pending_relay_ready
                    && now >= tie
                {
                    self.pending_relay_ready = None;
                    self.active = ActivePath::Relay {
                        via_tcp,
                        last_recv: now,
                        rtt_us,
                    };
                    self.next_relay_probe = now + ACTIVE_PING_INTERVAL;
                    actions.push(PathAction::Ready { relay: true });
                    return actions;
                }
                if now.saturating_duration_since(self.started) >= CONNECT_TIMEOUT {
                    actions.push(PathAction::Failed("媒体连接超时，请检查中继配置"));
                    return actions;
                }
                if !self.relay_only
                    && !self.direct_candidates.is_empty()
                    && now >= self.next_direct_probe
                {
                    let gap = if now.saturating_duration_since(self.started) < DIRECT_FAST_WINDOW {
                        DIRECT_FAST_PROBE
                    } else {
                        DIRECT_SLOW_PROBE
                    };
                    self.next_direct_probe = now + gap;
                    for &cand in &self.direct_candidates {
                        let id = self.next_probe_id;
                        self.next_probe_id = self.next_probe_id.wrapping_add(1).max(1);
                        actions.push(PathAction::SendDirect {
                            to: cand,
                            frame: Frame::Ping {
                                probe_id: id,
                                sent_ts_us: now_us,
                                path_tag: PATH_TAG_DIRECT,
                            },
                        });
                    }
                }
                if self.relay_mode.is_ready() && now >= self.next_relay_probe {
                    self.next_relay_probe = now + RELAY_CONNECT_PROBE;
                    let id = self.next_probe_id;
                    self.next_probe_id = self.next_probe_id.wrapping_add(1).max(1);
                    actions.push(PathAction::SendRelay {
                        frame: Frame::Ping {
                            probe_id: id,
                            sent_ts_us: now_us,
                            path_tag: self.relay_mode.path_tag(),
                        },
                    });
                }
            }
            ActivePath::Relay { last_recv, .. } => {
                if now.saturating_duration_since(last_recv) >= ACTIVE_SILENCE_TIMEOUT {
                    actions.push(PathAction::Failed("媒体连接已断开"));
                    return actions;
                }
                if now >= self.next_relay_probe && self.relay_mode.is_ready() {
                    self.next_relay_probe = now + ACTIVE_PING_INTERVAL;
                    let id = self.next_probe_id;
                    self.next_probe_id = self.next_probe_id.wrapping_add(1).max(1);
                    actions.push(PathAction::SendRelay {
                        frame: Frame::Ping {
                            probe_id: id,
                            sent_ts_us: now_us,
                            path_tag: self.relay_mode.path_tag(),
                        },
                    });
                }
                if !self.relay_only
                    && !self.direct_candidates.is_empty()
                    && now <= self.upgrade_until
                    && now >= self.next_direct_probe
                {
                    self.next_direct_probe = now + DIRECT_SLOW_PROBE;
                    for &cand in &self.direct_candidates {
                        let id = self.next_probe_id;
                        self.next_probe_id = self.next_probe_id.wrapping_add(1).max(1);
                        actions.push(PathAction::SendDirect {
                            to: cand,
                            frame: Frame::Ping {
                                probe_id: id,
                                sent_ts_us: now_us,
                                path_tag: PATH_TAG_DIRECT,
                            },
                        });
                    }
                }
            }
            ActivePath::Direct {
                peer, last_recv, ..
            } => {
                if now.saturating_duration_since(last_recv) >= ACTIVE_SILENCE_TIMEOUT {
                    actions.push(PathAction::Failed("媒体连接已断开"));
                    return actions;
                }
                if now >= self.next_direct_probe {
                    self.next_direct_probe = now + ACTIVE_PING_INTERVAL;
                    let id = self.next_probe_id;
                    self.next_probe_id = self.next_probe_id.wrapping_add(1).max(1);
                    actions.push(PathAction::SendDirect {
                        to: peer,
                        frame: Frame::Ping {
                            probe_id: id,
                            sent_ts_us: now_us,
                            path_tag: PATH_TAG_DIRECT,
                        },
                    });
                }
                if self.relay_mode.is_ready() {
                    if now >= self.next_relay_keepalive {
                        self.next_relay_keepalive = now + RELAY_KEEPALIVE_INTERVAL;
                        actions.push(PathAction::SendRelayKeepalive);
                    }
                    if now.saturating_duration_since(last_recv) >= DIRECT_DEMOTE_SILENCE {
                        if !self.demote_probing {
                            self.demote_probing = true;
                            self.next_demote_probe = now;
                        }
                        if now >= self.next_demote_probe {
                            self.next_demote_probe = now + DEMOTE_PROBE_INTERVAL;
                            let id = self.next_probe_id;
                            self.next_probe_id = self.next_probe_id.wrapping_add(1).max(1);
                            actions.push(PathAction::SendRelay {
                                frame: Frame::Ping {
                                    probe_id: id,
                                    sent_ts_us: now_us,
                                    path_tag: self.relay_mode.path_tag(),
                                },
                            });
                        }
                    }
                }
            }
        }
        actions
    }

    pub fn relay_keepalive_bytes(session_id: &[u8; 16], role: Role) -> Bytes {
        encode_relay_keepalive(session_id, role)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_only_mode_blocks_all_direct_probes_and_goes_ready_immediately() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut path = PathState::new(start, true);
        path.set_relay_mode(RelayMode::Udp, at(0));
        path.add_candidate("192.0.2.10:50000".parse().unwrap(), at(0));

        let actions = path.poll(at(0), 0);
        assert!(
            actions
                .iter()
                .all(|a| !matches!(a, PathAction::SendDirect { .. }))
        );
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, PathAction::SendRelay { .. }))
        );

        // Direct packets/pongs are ignored in relay-only mode.
        assert!(!path.on_direct_recv("192.0.2.10:50000".parse().unwrap(), at(5)));
        assert!(
            path.on_direct_pong("192.0.2.10:50000".parse().unwrap(), 500, at(5))
                .is_none()
        );

        // First relay pong enters Ready immediately without 60ms tie-breaker.
        let ready = path.on_relay_pong(false, 2_000, at(10)).unwrap();
        assert!(matches!(ready, PathAction::Ready { relay: true }));
        assert!(matches!(
            path.active(),
            ActivePath::Relay { via_tcp: false, .. }
        ));
    }

    #[test]
    fn tie_breaker_seamless_direct_upgrade_outage_resilience_and_1500ms_demotion() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let peer: SocketAddr = "198.51.100.4:40000".parse().unwrap();

        // 1) Relay pong arrives first at t=5ms: waits 60ms tie-breaker; if no direct pong arrives
        // by t=65ms, goes live on Relay; then 2 direct pongs seamlessly promote to Direct!
        let mut path = PathState::new(start, false);
        path.set_relay_mode(RelayMode::Udp, at(0));
        path.add_candidate(peer, at(0));
        assert!(path.on_relay_pong(false, 12_000, at(5)).is_none());
        assert!(!path.is_ready());
        assert!(
            path.poll(at(64), 64_000)
                .iter()
                .all(|a| !matches!(a, PathAction::Ready { .. }))
        );
        let ready = path.poll(at(65), 65_000);
        assert!(
            ready
                .iter()
                .any(|a| matches!(a, PathAction::Ready { relay: true }))
        );

        // Single direct pong does not flap yet; second verified direct pong promotes cleanly.
        assert!(path.on_direct_pong(peer, 1_500, at(500)).is_none());
        let promoted = path.on_direct_pong(peer, 1_400, at(1_000)).unwrap();
        assert!(matches!(promoted, PathAction::Ready { relay: false }));
        assert!(matches!(path.active(), ActivePath::Direct { peer: p, .. } if p == peer));

        // 2) 500ms outage on Direct does NOT trigger demotion (< 1500ms); traffic resumes cleanly.
        let during_outage = path.poll(at(1_600), 1_600_000);
        assert!(
            during_outage
                .iter()
                .all(|a| !matches!(a, PathAction::SendRelay { .. }))
        );
        assert!(path.on_direct_recv(peer, at(1_650)));

        // 3) Sustained >= 1500ms silence on Direct probes relay and demotes cleanly on relay pong.
        let demote_actions = path.poll(at(3_200), 3_200_000);
        assert!(
            demote_actions
                .iter()
                .any(|a| matches!(a, PathAction::SendRelay { .. }))
        );
        let demoted = path.on_relay_pong(true, 25_000, at(3_230)).unwrap();
        assert!(matches!(demoted, PathAction::Ready { relay: true }));
        assert!(matches!(
            path.active(),
            ActivePath::Relay { via_tcp: true, .. }
        ));
    }

    #[test]
    fn direct_pong_wins_tie_breaker_immediately_without_relay_flash() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let peer: SocketAddr = "127.0.0.1:45678".parse().unwrap();
        let mut path = PathState::new(start, false);
        path.set_relay_mode(RelayMode::Udp, at(0));
        path.add_candidate(peer, at(0));

        assert!(path.on_relay_pong(false, 4_000, at(5)).is_none());
        let ready = path.on_direct_pong(peer, 300, at(12)).unwrap();
        assert!(matches!(ready, PathAction::Ready { relay: false }));
        assert!(matches!(path.active(), ActivePath::Direct { .. }));
    }
}
