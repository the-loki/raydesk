use super::wire::{
    MAX_FEC_GROUP, MAX_NACK_SEQS, MAX_VIDEO_PAYLOAD, VIDEO_FLAG_IDR, VIDEO_FLAG_LAST, VideoFec,
    VideoFrag,
};
use bytes::Bytes;
use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};

const HISTORY_WINDOW: usize = 512;
const REORDER_WINDOW: i16 = 512;
/// How long a gap is waited for at least. On long ways, a repair takes longer.
const REORDER_WAIT: Duration = Duration::from_millis(55);
/// What the other side and the timers add to the way of a repair.
const REPAIR_SLACK: Duration = Duration::from_millis(5);
const PLI_INTERVAL: Duration = Duration::from_millis(250);
const MAX_FRAME_BYTES: usize = 8 << 20;
const FEC_QUEUE_LIMIT: usize = 16;

fn xor_into(dst: &mut [u8], src: &[u8]) {
    for (a, &b) in dst.iter_mut().zip(src) {
        *a ^= b;
    }
}

/// Whether the picture starts anew. Its first slice tells, before any pixels.
pub(crate) fn is_annex_b_idr(data: &[u8]) -> bool {
    let mut units = data.windows(4).filter(|w| w[..3] == [0, 0, 1]);
    let slice = units.find(|w| matches!(w[3] & 0x1f, 1..=5));
    slice.is_some_and(|w| w[3] & 0x1f == 5)
}

pub(crate) struct VideoSender {
    next_frame_id: u32,
    next_seq: u16,
    /// Consecutive fragments: the newest frame and up to `HISTORY_WINDOW` before it.
    history: VecDeque<VideoFrag>,
}

impl Default for VideoSender {
    fn default() -> Self {
        Self::new(1)
    }
}

impl VideoSender {
    pub fn new(start_seq: u16) -> Self {
        Self {
            next_frame_id: 1,
            next_seq: start_seq,
            history: VecDeque::new(),
        }
    }

    pub fn packetize(
        &mut self,
        data: Bytes,
        capture_ts_us: u64,
        fec_enabled: bool,
    ) -> (Vec<VideoFrag>, Vec<VideoFec>) {
        if data.is_empty() || data.len() > MAX_FRAME_BYTES {
            return (Vec::new(), Vec::new());
        }
        let frag_count = data.len().div_ceil(MAX_VIDEO_PAYLOAD);
        if frag_count > usize::from(u16::MAX) {
            return (Vec::new(), Vec::new());
        }
        let frame_id = self.next_frame_id;
        self.next_frame_id = self.next_frame_id.wrapping_add(1).max(1);
        let idr = is_annex_b_idr(&data);
        let mut frags = Vec::with_capacity(frag_count);
        for idx in 0..frag_count {
            let start = idx * MAX_VIDEO_PAYLOAD;
            let end = (start + MAX_VIDEO_PAYLOAD).min(data.len());
            let seq = self.next_seq;
            self.next_seq = self.next_seq.wrapping_add(1);
            let mut flags = if idr { VIDEO_FLAG_IDR } else { 0 };
            if idx + 1 == frag_count {
                flags |= VIDEO_FLAG_LAST;
            }
            let frag = VideoFrag {
                frame_id,
                seq,
                frag_idx: idx as u16,
                frag_count: frag_count as u16,
                flags,
                capture_ts_us,
                payload: data.slice(start..end),
            };
            frags.push(frag);
        }
        let stale = self.history.len().saturating_sub(HISTORY_WINDOW);
        self.history.drain(..stale);
        self.history.extend(frags.iter().cloned());

        let mut fecs = Vec::new();
        if fec_enabled {
            for group in frags.chunks(usize::from(MAX_FEC_GROUP)) {
                let mut len_xor = 0u16;
                let mut frag_idx_xor = 0u16;
                let mut max_len = 0usize;
                for f in group {
                    len_xor ^= f.payload.len() as u16;
                    frag_idx_xor ^= f.frag_idx;
                    max_len = max_len.max(f.payload.len());
                }
                let mut parity = vec![0u8; max_len];
                for f in group {
                    xor_into(&mut parity, &f.payload);
                }
                let last_flags = group.last().unwrap().flags;
                let flags = (if idr { VIDEO_FLAG_IDR } else { 0 }) | (last_flags & VIDEO_FLAG_LAST);
                fecs.push(VideoFec {
                    frame_id,
                    first_seq: group[0].seq,
                    group_count: group.len() as u8,
                    flags,
                    len_xor,
                    frag_idx_xor,
                    frag_count: frag_count as u16,
                    capture_ts_us,
                    parity: Bytes::from(parity),
                });
            }
        }
        (frags, fecs)
    }

    pub fn retransmit(&self, seqs: &[u16]) -> Vec<VideoFrag> {
        let Some(oldest) = self.history.front() else {
            return Vec::new();
        };
        seqs.iter()
            .filter_map(|seq| {
                self.history
                    .get(usize::from(seq.wrapping_sub(oldest.seq)))
                    .cloned()
            })
            .collect()
    }
}

#[derive(Default)]
struct FrameAssembly {
    frame_id: u32,
    frag_count: u16,
    next_idx: u16,
    idr: bool,
    since: Option<Instant>,
    data: Vec<u8>,
}

impl FrameAssembly {
    fn active(&self) -> bool {
        self.frag_count > 0
    }

    fn reset(&mut self) {
        self.frame_id = 0;
        self.frag_count = 0;
        self.next_idx = 0;
        self.idr = false;
        self.data.clear();
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct AssemblerStep {
    pub frames: Vec<Vec<u8>>,
    /// From the first packet of the latest frame until it was complete.
    pub spread: Duration,
    pub nack: Vec<u16>,
    pub send_pli: bool,
    pub wire_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct VideoAckStats {
    pub highest_seq: u32,
    pub total_lost: u32,
    pub recv_rate_kbps: u32,
}

pub(crate) struct NativeVideoAssembler {
    next_reorder: Option<u16>,
    end_reorder: u16,
    pending: HashMap<u16, VideoFrag>,
    /// When to give up the first gap.
    deadline: Option<Instant>,
    /// When to ask again for what is missing.
    next_nack: Option<Instant>,
    rtt: Duration,
    fec_history: Vec<Option<VideoFrag>>,
    pending_fec: VecDeque<VideoFec>,
    assembly: FrameAssembly,
    next_unit_seq: Option<u16>,
    wait_idr: bool,
    last_good_frame_id: u32,
    last_pli: Option<Instant>,
    first_ext_seq: Option<u32>,
    highest_ext_seq: u32,
    unique_received: u32,
    ack_bytes: u64,
    ack_window_start: Option<Instant>,
}

impl Default for NativeVideoAssembler {
    fn default() -> Self {
        Self {
            next_reorder: None,
            end_reorder: 0,
            pending: HashMap::new(),
            deadline: None,
            next_nack: None,
            rtt: Duration::from_millis(20),
            fec_history: vec![None; HISTORY_WINDOW],
            pending_fec: VecDeque::new(),
            assembly: FrameAssembly::default(),
            next_unit_seq: None,
            wait_idr: true,
            last_good_frame_id: 0,
            last_pli: None,
            first_ext_seq: None,
            highest_ext_seq: 0,
            unique_received: 0,
            ack_bytes: 0,
            ack_window_start: None,
        }
    }
}

impl NativeVideoAssembler {
    pub fn deadline(&self) -> Option<Instant> {
        self.deadline.into_iter().chain(self.next_nack).min()
    }

    pub fn on_rtt(&mut self, rtt: Duration) {
        self.rtt = rtt;
    }

    /// When a repair that is asked for now should have come.
    fn repaired(&self, now: Instant) -> Instant {
        now + self.rtt * 5 / 4 + REPAIR_SLACK
    }

    pub fn last_good_frame_id(&self) -> u32 {
        self.last_good_frame_id
    }

    pub fn request_keyframe(&mut self, now: Instant) -> bool {
        self.wait_idr = true;
        self.maybe_pli(now)
    }

    pub fn take_ack_stats(&mut self, now: Instant) -> Option<VideoAckStats> {
        let first = self.first_ext_seq?;
        let expected = self.highest_ext_seq.wrapping_sub(first).wrapping_add(1);
        let lost = expected.saturating_sub(self.unique_received);
        let elapsed = self
            .ack_window_start
            .map(|t| now.saturating_duration_since(t).as_secs_f64())
            .unwrap_or(0.0);
        let bytes = std::mem::take(&mut self.ack_bytes);
        self.ack_window_start = Some(now);
        let recv_rate_kbps = if elapsed >= 0.01 {
            (bytes as f64 * 8.0 / (elapsed * 1000.0)).round() as u32
        } else {
            0
        };
        Some(VideoAckStats {
            highest_seq: self.highest_ext_seq,
            total_lost: lost & 0x00ff_ffff,
            recv_rate_kbps,
        })
    }

    fn maybe_pli(&mut self, now: Instant) -> bool {
        if self
            .last_pli
            .is_none_or(|last| now.saturating_duration_since(last) >= PLI_INTERVAL)
        {
            self.last_pli = Some(now);
            true
        } else {
            false
        }
    }

    fn record_rx_telemetry(&mut self, frag: &VideoFrag, now: Instant) -> bool {
        let slot = usize::from(frag.seq) % HISTORY_WINDOW;
        let already_seen = self.fec_history[slot]
            .as_ref()
            .is_some_and(|f| f.seq == frag.seq && f.frame_id == frag.frame_id);
        if already_seen {
            return false;
        }
        self.fec_history[slot] = Some(frag.clone());
        self.unique_received = self.unique_received.wrapping_add(1);
        self.ack_bytes += (20 + frag.payload.len()) as u64;
        self.ack_window_start.get_or_insert(now);

        match self.first_ext_seq {
            None => {
                let s = u32::from(frag.seq);
                self.first_ext_seq = Some(s);
                self.highest_ext_seq = s;
            }
            Some(_) => {
                let delta = frag.seq.wrapping_sub(self.highest_ext_seq as u16) as i16;
                if delta > 0 {
                    self.highest_ext_seq = self.highest_ext_seq.wrapping_add(delta as u32);
                }
            }
        }
        true
    }

    fn deliver_ordered(&mut self, frag: VideoFrag, now: Instant, step: &mut AssemblerStep) {
        step.wire_bytes += (20 + frag.payload.len()) as u64;
        let seq_gap = self
            .next_unit_seq
            .is_some_and(|expected| expected != frag.seq);
        self.next_unit_seq = Some(frag.seq.wrapping_add(1));

        if seq_gap {
            if self.assembly.active() {
                self.assembly.reset();
            }
            self.wait_idr = true;
        }

        if frag.frag_idx == 0 {
            if self.assembly.active() {
                self.assembly.reset();
                self.wait_idr = true;
            }
            self.assembly.frame_id = frag.frame_id;
            self.assembly.frag_count = frag.frag_count;
            self.assembly.next_idx = 0;
            self.assembly.since = Some(now);
            self.assembly.idr = (frag.flags & VIDEO_FLAG_IDR) != 0;
            self.assembly.data.clear();
        } else if !self.assembly.active()
            || self.assembly.frame_id != frag.frame_id
            || self.assembly.frag_count != frag.frag_count
            || self.assembly.next_idx != frag.frag_idx
        {
            self.assembly.reset();
            self.wait_idr = true;
            if self.maybe_pli(now) {
                step.send_pli = true;
            }
            return;
        }

        if self.assembly.data.len() + frag.payload.len() > MAX_FRAME_BYTES {
            self.assembly.reset();
            self.wait_idr = true;
            if self.maybe_pli(now) {
                step.send_pli = true;
            }
            return;
        }

        self.assembly.data.extend_from_slice(&frag.payload);
        self.assembly.next_idx += 1;

        let finished_idx = self.assembly.next_idx == self.assembly.frag_count;
        let marker = (frag.flags & VIDEO_FLAG_LAST) != 0;
        if finished_idx != marker {
            self.assembly.reset();
            self.wait_idr = true;
            if self.maybe_pli(now) {
                step.send_pli = true;
            }
            return;
        }

        if finished_idx {
            let idr = self.assembly.idr;
            let frame_id = self.assembly.frame_id;
            let completed = std::mem::take(&mut self.assembly.data);
            self.assembly.reset();
            if !self.wait_idr || idr {
                self.wait_idr = false;
                self.last_good_frame_id = frame_id;
                step.frames.push(completed);
                step.spread = self.assembly.since.map_or(Duration::ZERO, |t| now - t);
            } else if self.maybe_pli(now) {
                step.send_pli = true;
            }
        }
    }

    fn advance_and_drain(&mut self, first: VideoFrag, now: Instant, step: &mut AssemblerStep) {
        let mut current = Some(first);
        while let Some(frag) = current {
            let next = frag.seq.wrapping_add(1);
            self.next_reorder = Some(next);
            self.deliver_ordered(frag, now, step);
            current = self.pending.remove(&next);
        }
        if self.pending.is_empty() {
            if let Some(next) = self.next_reorder {
                self.end_reorder = next;
            }
            self.deadline = None;
            self.next_nack = None;
        } else {
            self.deadline = Some(self.repaired(now).max(now + REORDER_WAIT));
        }
    }

    fn try_recover_fec(&self, fec: &VideoFec) -> Option<VideoFrag> {
        let count = usize::from(fec.group_count);
        if !(1..=usize::from(MAX_FEC_GROUP)).contains(&count) {
            return None;
        }
        let mut len_xor = fec.len_xor;
        let mut idx_xor = fec.frag_idx_xor;
        let mut missing: Option<(u16, usize)> = None;
        let mut parts: [Option<&Bytes>; MAX_FEC_GROUP as usize] = [None; MAX_FEC_GROUP as usize];

        for (i, slot) in parts.iter_mut().take(count).enumerate() {
            let seq = fec.first_seq.wrapping_add(i as u16);
            match &self.fec_history[usize::from(seq) % HISTORY_WINDOW] {
                Some(f) if f.seq == seq && f.frame_id == fec.frame_id => {
                    if f.payload.len() > fec.parity.len() {
                        return None;
                    }
                    len_xor ^= f.payload.len() as u16;
                    idx_xor ^= f.frag_idx;
                    *slot = Some(&f.payload);
                }
                _ if missing.is_some() => return None,
                _ => missing = Some((seq, i)),
            }
        }
        let (seq, missing_i) = missing?;
        let length = usize::from(len_xor);
        if length == 0 || length > fec.parity.len() || idx_xor >= fec.frag_count {
            return None;
        }
        let mut recovered = fec.parity[..length].to_vec();
        for part in parts.iter().flatten() {
            xor_into(&mut recovered, part);
        }
        let is_last = missing_i + 1 == count && (fec.flags & VIDEO_FLAG_LAST) != 0;
        let flags = (fec.flags & VIDEO_FLAG_IDR) | if is_last { VIDEO_FLAG_LAST } else { 0 };
        Some(VideoFrag {
            frame_id: fec.frame_id,
            seq,
            frag_idx: idx_xor,
            frag_count: fec.frag_count,
            flags,
            capture_ts_us: fec.capture_ts_us,
            payload: Bytes::from(recovered),
        })
    }

    fn drain_pending_fec(&mut self, now: Instant, step: &mut AssemblerStep) {
        let mut remaining = VecDeque::new();
        while let Some(fec) = self.pending_fec.pop_front() {
            if let Some(recovered) = self.try_recover_fec(&fec) {
                self.insert_frag(recovered, now, step);
            } else {
                // Keep recent unconsumed FEC blocks in case a reordered data packet arrives next.
                let dist = fec
                    .first_seq
                    .wrapping_sub(self.next_reorder.unwrap_or(fec.first_seq))
                    as i16;
                if dist >= -(MAX_FEC_GROUP as i16) && remaining.len() < FEC_QUEUE_LIMIT {
                    remaining.push_back(fec);
                }
            }
        }
        self.pending_fec = remaining;
    }

    fn insert_frag(&mut self, frag: VideoFrag, now: Instant, step: &mut AssemblerStep) {
        if !self.record_rx_telemetry(&frag, now) {
            return;
        }
        let seq = frag.seq;
        let distance = seq.wrapping_sub(self.next_reorder.unwrap_or(seq)) as i16;
        if distance < 0 {
            return;
        }
        if distance == 0 {
            self.advance_and_drain(frag, now, step);
            return;
        }
        if distance > REORDER_WINDOW {
            self.pending.clear();
            self.advance_and_drain(frag, now, step);
            if self.wait_idr && !self.assembly.idr && self.maybe_pli(now) {
                step.send_pli = true;
            }
            return;
        }

        self.pending.insert(seq, frag);
        let repaired = self.repaired(now);
        self.deadline
            .get_or_insert(repaired.max(now + REORDER_WAIT));
        self.next_nack.get_or_insert(repaired);
        let gap = seq.wrapping_sub(self.end_reorder) as i16;
        if gap >= 0 {
            if gap as usize > MAX_NACK_SEQS {
                self.deadline = Some(now);
            } else {
                step.nack
                    .extend((0..gap as u16).map(|i| self.end_reorder.wrapping_add(i)));
            }
            self.end_reorder = seq.wrapping_add(1);
        }
    }

    /// The first fragments that have not come yet.
    fn missing(&self) -> Vec<u16> {
        let first = self.next_reorder.unwrap_or(self.end_reorder);
        let all = (0..self.end_reorder.wrapping_sub(first)).map(|i| first.wrapping_add(i));
        let missing = all.filter(|seq| !self.pending.contains_key(seq));
        missing.take(MAX_NACK_SEQS).collect()
    }

    pub fn push_frag(&mut self, frag: VideoFrag, now: Instant) -> AssemblerStep {
        let mut step = AssemblerStep::default();
        self.insert_frag(frag, now, &mut step);
        if !self.pending_fec.is_empty() {
            self.drain_pending_fec(now, &mut step);
        }
        step
    }

    pub fn push_fec(&mut self, fec: VideoFec, now: Instant) -> AssemblerStep {
        let mut step = AssemblerStep::default();
        if let Some(recovered) = self.try_recover_fec(&fec) {
            self.insert_frag(recovered, now, &mut step);
            if !self.pending_fec.is_empty() {
                self.drain_pending_fec(now, &mut step);
            }
        } else {
            if self.pending_fec.len() >= FEC_QUEUE_LIMIT {
                self.pending_fec.pop_front();
            }
            self.pending_fec.push_back(fec);
        }
        step
    }

    pub fn on_timeout(&mut self, now: Instant) -> AssemblerStep {
        let mut step = AssemblerStep::default();
        let Some(deadline) = self.deadline else {
            return step;
        };
        if now < deadline {
            if self.next_nack.is_some_and(|due| now >= due) {
                self.next_nack = Some(self.repaired(now));
                step.nack = self.missing();
            }
            return step;
        }
        while !self.pending.is_empty() {
            let next = self.next_reorder.unwrap();
            let seq = *self
                .pending
                .keys()
                .min_by_key(|s| s.wrapping_sub(next))
                .unwrap();
            let frag = self.pending.remove(&seq).unwrap();
            self.advance_and_drain(frag, now, &mut step);
        }
        if self.wait_idr && !self.assembly.idr && self.maybe_pli(now) {
            step.send_pli = true;
        }
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idr_frame(payload_len: usize) -> Bytes {
        let mut out = vec![
            0, 0, 0, 1, 0x67, 0x42, 0x00, 0, 0, 1, 0x68, 0xce, 0, 0, 0, 1, 0x65,
        ];
        out.extend((0..payload_len).map(|i| (i % 251) as u8));
        Bytes::from(out)
    }

    fn p_frame(payload_len: usize) -> Bytes {
        let mut out = vec![0, 0, 0, 1, 0x41];
        out.extend((0..payload_len).map(|i| ((i * 7 + 3) % 251) as u8));
        Bytes::from(out)
    }

    #[test]
    fn annex_b_idr_detection_and_fragmentation_handle_wraparound_and_idr_gating() {
        assert!(is_annex_b_idr(&idr_frame(32)));
        assert!(!is_annex_b_idr(&p_frame(32)));

        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut sender = VideoSender::new(65534);
        let mut asm = NativeVideoAssembler::default();

        // P-frame before initial IDR is gated and requests throttled PLI.
        let (p_frags, _) = sender.packetize(p_frame(50), 1000, false);
        assert_eq!(p_frags.len(), 1);
        let s1 = asm.push_frag(p_frags[0].clone(), at(0));
        assert!(s1.frames.is_empty() && s1.send_pli);

        let (p_frags2, _) = sender.packetize(p_frame(50), 2000, false);
        let s2 = asm.push_frag(p_frags2[0].clone(), at(100));
        assert!(s2.frames.is_empty() && !s2.send_pli);

        // Multi-fragment IDR crossing u16 wraparound (seq 0, 1, 2, 3) passes through intact.
        let big_idr = idr_frame(MAX_VIDEO_PAYLOAD * 3 + 123);
        let (idr_frags, _) = sender.packetize(big_idr.clone(), 3000, false);
        assert_eq!(idr_frags.len(), 4);
        let mut decoded = Vec::new();
        for f in idr_frags {
            let step = asm.push_frag(f, at(260));
            decoded.extend(step.frames);
        }
        assert_eq!(decoded, vec![big_idr.to_vec()]);
        assert_eq!(asm.last_good_frame_id(), 3);

        // Next P-frame decodes immediately now that IDR lock is acquired.
        let next_p = p_frame(MAX_VIDEO_PAYLOAD + 77);
        let (pf, _) = sender.packetize(next_p.clone(), 4000, false);
        assert!(asm.push_frag(pf[0].clone(), at(276)).frames.is_empty());
        let done = asm.push_frag(pf[1].clone(), at(279));
        assert_eq!(done.frames, vec![next_p.to_vec()]);
        assert_eq!(done.spread, Duration::from_millis(3));
    }

    #[test]
    fn adaptive_xor_fec_recovers_tail_mid_and_reordered_single_loss_without_pli() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut sender = VideoSender::new(100);
        let mut asm = NativeVideoAssembler::default();

        // 16-frag IDR frame with tail fragment dropped; FEC heals with zero NACK/PLI.
        let idr = idr_frame(MAX_VIDEO_PAYLOAD * 15 + 300);
        let (frags, fecs) = sender.packetize(idr.clone(), 1000, true);
        assert_eq!(frags.len(), 16);
        assert_eq!(fecs.len(), 1);
        for f in &frags[..15] {
            let step = asm.push_frag(f.clone(), at(0));
            assert!(step.frames.is_empty() && step.nack.is_empty() && !step.send_pli);
        }
        let healed = asm.push_fec(fecs[0].clone(), at(1));
        assert_eq!(healed.frames, vec![idr.to_vec()]);
        assert!(healed.nack.is_empty() && !healed.send_pli);

        // 16-frag P-frame with mid fragment dropped AND FEC arriving BEFORE final fragment.
        let pf = p_frame(MAX_VIDEO_PAYLOAD * 15 + 200);
        let (p_frags, p_fecs) = sender.packetize(pf.clone(), 2000, true);
        let mut nacks = Vec::new();
        for (i, f) in p_frags.iter().enumerate() {
            if i == 5 || i == 15 {
                continue;
            }
            nacks.extend(asm.push_frag(f.clone(), at(10)).nack);
        }
        assert_eq!(nacks, vec![p_frags[5].seq]);
        // FEC arrives while both #5 and #15 are missing: queued until #15 arrives!
        let early_fec = asm.push_fec(p_fecs[0].clone(), at(11));
        assert!(early_fec.frames.is_empty());
        // #15 arrives -> triggers queued FEC to recover #5 and immediately emit full frame!
        let completed = asm.push_frag(p_frags[15].clone(), at(12));
        assert_eq!(completed.frames, vec![pf.to_vec()]);
        assert!(!completed.send_pli && asm.deadline().is_none());

        // Ack telemetry discounts recovered packet: 0 cumulative lost across 32 fragments!
        let stats = asm.take_ack_stats(at(125)).unwrap();
        assert_eq!(stats.total_lost, 0);
        assert!(stats.recv_rate_kbps > 0);
    }

    #[test]
    fn nack_retransmit_recovers_before_deadline_and_timeout_triggers_pli() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut sender = VideoSender::new(500);
        let mut asm = NativeVideoAssembler::default();

        let idr = idr_frame(MAX_VIDEO_PAYLOAD * 2 + 50);
        let (frags, _) = sender.packetize(idr.clone(), 1000, false);
        assert_eq!(frags.len(), 3);

        // Drop middle fragment (seq 501), deliver 500 and 502.
        assert!(asm.push_frag(frags[0].clone(), at(0)).nack.is_empty());
        let gap = asm.push_frag(frags[2].clone(), at(2));
        assert_eq!(gap.nack, vec![501]);
        // Without an answer it would ask again after this time.
        assert_eq!(asm.deadline(), Some(at(32)));

        // Sender retransmits from history ring and completes frame cleanly.
        let retx = sender.retransmit(&gap.nack);
        assert_eq!(retx.len(), 1);
        let healed = asm.push_frag(retx[0].clone(), at(10));
        assert_eq!(healed.frames, vec![idr.to_vec()]);
        assert!(asm.deadline().is_none());

        // Unrecovered loss times out at +55ms, re-enters wait_idr, and requests PLI.
        let p = p_frame(MAX_VIDEO_PAYLOAD + 10);
        let (pf, _) = sender.packetize(p, 2000, false);
        let missing = asm.push_frag(pf[1].clone(), at(100));
        assert_eq!(missing.nack, vec![pf[0].seq]);
        assert!(!asm.on_timeout(at(154)).send_pli);
        let timed_out = asm.on_timeout(at(155));
        assert!(timed_out.send_pli && timed_out.frames.is_empty() && asm.deadline().is_none());

        let stats = asm.take_ack_stats(at(250)).unwrap();
        assert_eq!(stats.total_lost, 1);
    }

    /// A viewer that has shown one picture, and the fragments of some more.
    fn watching(
        rtt_ms: u64,
        pictures: usize,
        now: Instant,
    ) -> (NativeVideoAssembler, Vec<VideoFrag>) {
        let mut sender = VideoSender::new(500);
        let mut asm = NativeVideoAssembler::default();
        asm.on_rtt(Duration::from_millis(rtt_ms));
        let (first, _) = sender.packetize(idr_frame(50), 0, false);
        assert_eq!(asm.push_frag(first[0].clone(), now).frames.len(), 1);
        let pictures = (0..pictures).map(|_| sender.packetize(p_frame(50), 0, false).0);
        (asm, pictures.flatten().collect())
    }

    #[test]
    fn a_repair_is_awaited_for_as_long_as_the_way_takes() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let (mut asm, frags) = watching(100, 2, start);
        assert_eq!(asm.push_frag(frags[1].clone(), at(0)).nack, [frags[0].seq]);
        assert_eq!(asm.on_timeout(at(104)), AssemblerStep::default());
        let healed = asm.push_frag(frags[0].clone(), at(105));
        assert_eq!(healed.frames.len(), 2);
        assert!(asm.deadline().is_none());
    }

    #[test]
    fn a_repair_that_got_lost_is_asked_for_again() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let (mut asm, frags) = watching(8, 4, start);
        assert_eq!(asm.push_frag(frags[1].clone(), at(0)).nack, [frags[0].seq]);
        assert_eq!(asm.push_frag(frags[3].clone(), at(5)).nack, [frags[2].seq]);
        assert_eq!(asm.deadline(), Some(at(15)));
        assert_eq!(asm.on_timeout(at(14)), AssemblerStep::default());
        let again = asm.on_timeout(at(15));
        assert_eq!(again.nack, [frags[0].seq, frags[2].seq]);
        assert!(!again.send_pli && again.frames.is_empty());
        assert_eq!(asm.deadline(), Some(at(30)));
        assert_eq!(asm.push_frag(frags[0].clone(), at(24)).frames.len(), 2);
        assert_eq!(asm.push_frag(frags[2].clone(), at(24)).frames.len(), 2);
    }

    #[test]
    fn a_later_gap_does_not_inherit_the_waiting_time_of_an_earlier_one() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let (mut asm, frags) = watching(40, 4, start);
        asm.push_frag(frags[1].clone(), at(0));
        asm.push_frag(frags[3].clone(), at(50));
        assert_eq!(asm.push_frag(frags[0].clone(), at(53)).frames.len(), 2);
        assert!(!asm.on_timeout(at(100)).send_pli);
        assert_eq!(asm.push_frag(frags[2].clone(), at(101)).frames.len(), 2);
    }

    #[test]
    fn a_gap_that_is_too_large_to_repair_asks_for_a_keyframe_at_once() {
        let now = Instant::now();
        let (mut asm, frags) = watching(8, 40, now);
        assert!(asm.push_frag(frags[39].clone(), now).nack.is_empty());
        assert_eq!(asm.deadline(), Some(now));
        let lost = asm.on_timeout(now);
        assert!(lost.send_pli && lost.frames.is_empty());
    }

    #[test]
    fn a_frame_larger_than_the_history_window_recovers_a_fragment_lost_anywhere() {
        let now = Instant::now();
        let mut sender = VideoSender::new(65_000);
        let mut asm = NativeVideoAssembler::default();
        let previous = idr_frame(MAX_VIDEO_PAYLOAD * 3);
        let (mut frags, _) = sender.packetize(previous.clone(), 1000, false);
        let large = idr_frame(2 << 20);
        frags.extend(sender.packetize(large.clone(), 2000, false).0);
        assert!(frags.len() > 1800);

        let mut frames = Vec::new();
        for (i, frag) in frags.iter().enumerate() {
            if [1, 4, 700, 1700].contains(&i) {
                continue;
            }
            let step = asm.push_frag(frag.clone(), now);
            frames.extend(step.frames);
            for repair in sender.retransmit(&step.nack) {
                frames.extend(asm.push_frag(repair, now).frames);
            }
        }
        assert!(frames == [previous.to_vec(), large.to_vec()]);

        // Later small frames release the large one.
        for _ in 0..600 {
            sender.packetize(p_frame(50), 3000, false);
        }
        assert!(
            sender
                .retransmit(&[frags[4].seq, frags[700].seq])
                .is_empty()
        );
    }
}
