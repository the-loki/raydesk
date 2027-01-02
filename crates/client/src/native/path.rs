use super::wire::Frame;
use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};

const MAX_CANDIDATES: usize = 32;
const DIRECT_TIE_BREAK: Duration = Duration::from_millis(60);
const DIRECT_FAST_PROBE: Duration = Duration::from_millis(40);
const DIRECT_FAST_WINDOW: Duration = Duration::from_millis(500);
const DIRECT_SLOW_PROBE: Duration = Duration::from_millis(500);
const DIRECT_UPGRADE_WINDOW: Duration = Duration::from_secs(30);
const DIRECT_CANDIDATE_BOOST: Duration = Duration::from_secs(3);
const RELAY_CONNECT_PROBE: Duration = Duration::from_millis(60);
const RELAY_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(20);
const ACTIVE_PING_INTERVAL: Duration = Duration::from_millis(500);
const DIRECT_DEMOTE_SILENCE: Duration = Duration::from_millis(1500);
const DEMOTE_PROBE_INTERVAL: Duration = Duration::from_millis(200);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const ACTIVE_SILENCE_TIMEOUT: Duration = Duration::from_secs(10);
/// Round trips longer than this are long ways.
const FAR_US: u32 = 20_000;

const PATH_TAG_DIRECT: u8 = 0;
const PATH_TAG_RELAY_UDP: u8 = 1;
const PATH_TAG_RELAY_TCP: u8 = 2;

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

    fn path_tag(self) -> u8 {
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
    SendDirect {
        to: SocketAddr,
        frame: Frame,
    },
    SendRelay {
        frame: Frame,
    },
    SendRelayKeepalive,
    Ready {
        relay: bool,
    },
    /// Carries the key of the text that explains it.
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
    pending_relay_ready: Option<(Instant, u32)>,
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

    /// Whether a lost packet that is asked for again comes later than the next picture. TCP does
    /// not lose any.
    pub fn is_far(&self) -> bool {
        let relayed = matches!(self.active, ActivePath::Relay { .. });
        let lossless = relayed && self.relay_mode == RelayMode::Tcp;
        !lossless && self.rtt_us().is_some_and(|rtt| rtt > FAR_US)
    }

    pub fn set_relay_mode(&mut self, mode: RelayMode, now: Instant) {
        let was_ready = self.relay_mode.is_ready();
        self.relay_mode = mode;
        if mode.is_ready() && !was_ready {
            self.next_relay_probe = now;
            self.next_relay_keepalive = now + RELAY_KEEPALIVE_INTERVAL;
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

    /// Whether frames to the peer travel this way: directly to an address, or by relay.
    pub fn uses(&self, direct: Option<SocketAddr>) -> bool {
        match self.active {
            ActivePath::Direct { peer, .. } => direct == Some(peer),
            ActivePath::Relay { .. } => direct.is_none(),
            ActivePath::Connecting => false,
        }
    }

    pub fn on_direct_recv(&mut self, peer: SocketAddr, now: Instant) {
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
    }

    pub fn on_relay_recv(&mut self, now: Instant) {
        if let ActivePath::Relay { last_recv, .. } = &mut self.active {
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

    pub fn on_relay_pong(&mut self, rtt_us: u32, now: Instant) -> Option<PathAction> {
        match &mut self.active {
            ActivePath::Connecting => {
                if self.relay_only {
                    self.active = ActivePath::Relay {
                        last_recv: now,
                        rtt_us,
                    };
                    self.next_relay_probe = now + ACTIVE_PING_INTERVAL;
                    Some(PathAction::Ready { relay: true })
                } else {
                    if self.pending_relay_ready.is_none() {
                        self.pending_relay_ready = Some((now + DIRECT_TIE_BREAK, rtt_us));
                    }
                    None
                }
            }
            ActivePath::Relay {
                last_recv,
                rtt_us: cur_rtt,
            } => {
                *last_recv = now;
                *cur_rtt = rtt_us;
                None
            }
            ActivePath::Direct { .. } if self.demote_probing => {
                self.demote_probing = false;
                self.direct_pong_streak = None;
                self.active = ActivePath::Relay {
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
                if let Some((tie, _)) = self.pending_relay_ready {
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
                if let Some((tie, rtt_us)) = self.pending_relay_ready
                    && now >= tie
                {
                    self.pending_relay_ready = None;
                    self.active = ActivePath::Relay {
                        last_recv: now,
                        rtt_us,
                    };
                    self.next_relay_probe = now + ACTIVE_PING_INTERVAL;
                    actions.push(PathAction::Ready { relay: true });
                    return actions;
                }
                if now.saturating_duration_since(self.started) >= CONNECT_TIMEOUT {
                    actions.push(PathAction::Failed("error.session.media_timeout"));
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
                    self.probe_candidates(now_us, &mut actions);
                }
                if self.relay_mode.is_ready() && now >= self.next_relay_probe {
                    self.next_relay_probe = now + RELAY_CONNECT_PROBE;
                    let frame = self.ping(self.relay_mode.path_tag(), now_us);
                    actions.push(PathAction::SendRelay { frame });
                }
            }
            ActivePath::Relay { last_recv, .. } => {
                if now.saturating_duration_since(last_recv) >= ACTIVE_SILENCE_TIMEOUT {
                    actions.push(PathAction::Failed("error.session.media_lost"));
                    return actions;
                }
                if now >= self.next_relay_probe && self.relay_mode.is_ready() {
                    self.next_relay_probe = now + ACTIVE_PING_INTERVAL;
                    let frame = self.ping(self.relay_mode.path_tag(), now_us);
                    actions.push(PathAction::SendRelay { frame });
                }
                if !self.relay_only
                    && !self.direct_candidates.is_empty()
                    && self.next_direct_probe <= self.upgrade_until
                    && now >= self.next_direct_probe
                {
                    self.next_direct_probe = now + DIRECT_SLOW_PROBE;
                    self.probe_candidates(now_us, &mut actions);
                }
            }
            ActivePath::Direct {
                peer, last_recv, ..
            } => {
                if now.saturating_duration_since(last_recv) >= ACTIVE_SILENCE_TIMEOUT {
                    actions.push(PathAction::Failed("error.session.media_lost"));
                    return actions;
                }
                if now >= self.next_direct_probe {
                    self.next_direct_probe = now + ACTIVE_PING_INTERVAL;
                    let frame = self.ping(PATH_TAG_DIRECT, now_us);
                    actions.push(PathAction::SendDirect { to: peer, frame });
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
                            let frame = self.ping(self.relay_mode.path_tag(), now_us);
                            actions.push(PathAction::SendRelay { frame });
                        }
                    }
                }
            }
        }
        actions
    }

    fn ping(&mut self, path_tag: u8, sent_ts_us: u64) -> Frame {
        let probe_id = self.next_probe_id;
        self.next_probe_id = self.next_probe_id.wrapping_add(1).max(1);
        Frame::Ping {
            probe_id,
            sent_ts_us,
            path_tag,
        }
    }

    fn probe_candidates(&mut self, now_us: u64, actions: &mut Vec<PathAction>) {
        for i in 0..self.direct_candidates.len() {
            let to = self.direct_candidates[i];
            let frame = self.ping(PATH_TAG_DIRECT, now_us);
            actions.push(PathAction::SendDirect { to, frame });
        }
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
        path.on_direct_recv("192.0.2.10:50000".parse().unwrap(), at(5));
        assert!(
            path.on_direct_pong("192.0.2.10:50000".parse().unwrap(), 500, at(5))
                .is_none()
        );

        // First relay pong enters Ready immediately without 60ms tie-breaker.
        let ready = path.on_relay_pong(2_000, at(10)).unwrap();
        assert!(matches!(ready, PathAction::Ready { relay: true }));
        assert!(matches!(path.active(), ActivePath::Relay { .. }));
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
        assert!(path.on_relay_pong(12_000, at(5)).is_none());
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
        path.on_direct_recv(peer, at(1_650));

        // 3) Sustained >= 1500ms silence on Direct probes relay and demotes cleanly on relay pong.
        let demote_actions = path.poll(at(3_200), 3_200_000);
        assert!(
            demote_actions
                .iter()
                .any(|a| matches!(a, PathAction::SendRelay { .. }))
        );
        let demoted = path.on_relay_pong(25_000, at(3_230)).unwrap();
        assert!(matches!(demoted, PathAction::Ready { relay: true }));
        assert!(matches!(path.active(), ActivePath::Relay { .. }));
    }

    #[test]
    fn direct_pong_wins_tie_breaker_immediately_without_relay_flash() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let peer: SocketAddr = "127.0.0.1:45678".parse().unwrap();
        let mut path = PathState::new(start, false);
        path.set_relay_mode(RelayMode::Udp, at(0));
        path.add_candidate(peer, at(0));

        assert!(path.on_relay_pong(4_000, at(5)).is_none());
        let ready = path.on_direct_pong(peer, 300, at(12)).unwrap();
        assert!(matches!(ready, PathAction::Ready { relay: false }));
        assert!(matches!(path.active(), ActivePath::Direct { .. }));
    }

    #[test]
    fn a_way_is_far_when_asking_again_takes_longer_than_a_picture() {
        let now = Instant::now();
        let mut path = PathState::new(now, true);
        assert!(!path.is_far());
        path.set_relay_mode(RelayMode::Udp, now);
        path.on_relay_pong(20_000, now);
        assert!(!path.is_far());
        path.on_relay_pong(30_000, now);
        assert!(path.is_far());
        path.set_relay_mode(RelayMode::Tcp, now);
        assert!(!path.is_far());
    }

    #[test]
    fn direct_probing_that_ends_during_a_stall_leaves_no_deadline_behind() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut path = PathState::new(start, false);
        path.set_relay_mode(RelayMode::Udp, at(0));
        path.add_candidate("198.51.100.4:40000".parse().unwrap(), at(0));
        assert!(path.on_relay_pong(12_000, at(0)).is_none());
        for ms in (400..29_900).step_by(50) {
            path.on_relay_recv(at(ms));
            path.poll(at(ms), ms * 1000);
        }
        path.on_relay_recv(at(32_000));
        path.poll(at(32_000), 32_000_000);
        assert!(path.next_deadline() > at(32_000));
    }

    #[test]
    fn a_session_over_the_relay_looks_for_a_direct_path_for_thirty_seconds() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut path = PathState::new(start, false);
        path.set_relay_mode(RelayMode::Udp, at(0));
        path.add_candidate("198.51.100.4:40000".parse().unwrap(), at(0));
        assert!(path.on_relay_pong(12_000, at(0)).is_none());
        let mut probes = Vec::new();
        for ms in (0..40_000).step_by(50) {
            path.on_relay_recv(at(ms));
            let actions = path.poll(at(ms), ms * 1000);
            let direct = |action: &PathAction| matches!(action, PathAction::SendDirect { .. });
            probes.extend(actions.iter().any(direct).then_some(ms));
        }
        let pause = probes.windows(2).map(|pair| pair[1] - pair[0]).max();
        assert_eq!(pause, Some(500));
        let last = probes.last().unwrap();
        assert!((29_500..=30_000).contains(last), "stopped after {last} ms");
    }
}
