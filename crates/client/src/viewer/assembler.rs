use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use webrtc::rtp::packet::Packet;

const REORDER_WINDOW: i16 = 512;
const REORDER_WAIT: Duration = Duration::from_millis(55);
const PLI_INTERVAL: Duration = Duration::from_millis(250);

impl AccessUnit {
    fn nal(&mut self, bytes: &[u8]) -> Result<()> {
        ensure!(!self.fragment && !bytes.is_empty(), "无效视频分片");
        self.idr |= bytes[0] & 31 == 5;
        self.data.extend_from_slice(&[0, 0, 0, 1]);
        self.data.extend_from_slice(bytes);
        Ok(())
    }

    fn push(&mut self, packet: &[u8], marker: bool) -> Result<()> {
        ensure!(
            !packet.is_empty() && self.data.len() + packet.len() <= 8 << 20,
            "无效视频包"
        );
        match packet[0] & 31 {
            1..=23 => self.nal(packet)?,
            24 => {
                let mut rest = &packet[1..];
                while !rest.is_empty() {
                    ensure!(rest.len() >= 2, "无效聚合包");
                    let len = u16::from_be_bytes([rest[0], rest[1]]) as usize;
                    self.nal(rest.get(2..2 + len).context("聚合包不完整")?)?;
                    rest = &rest[2 + len..];
                }
            }
            28 if packet.len() > 2 => {
                if packet[1] & 128 != 0 {
                    self.nal(&[(packet[0] & 0xe0) | (packet[1] & 31)])?;
                    self.fragment = true;
                }
                ensure!(self.fragment, "视频帧缺少起始包");
                self.data.extend_from_slice(&packet[2..]);
                self.fragment = packet[1] & 64 == 0;
            }
            _ => bail!("不支持的视频包"),
        }
        ensure!(
            !marker || (!self.fragment && !self.data.is_empty()),
            "视频帧不完整"
        );
        Ok(())
    }
}

#[derive(Default)]
struct AccessUnit {
    data: Vec<u8>,
    fragment: bool,
    idr: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct AssemblerStep {
    pub frames: Vec<Vec<u8>>,
    pub nack: Vec<u16>,
    pub send_pli: bool,
    pub deadline: Option<Instant>,
    pub wire_bytes: u64,
}

pub(super) struct VideoAssembler {
    next_reorder: Option<u16>,
    end_reorder: u16,
    pending: HashMap<u16, Packet>,
    deadline: Option<Instant>,
    history: crate::repair::History,
    unit: AccessUnit,
    next_unit_seq: Option<u16>,
    stamp: Option<u32>,
    wait_idr: bool,
    last_pli: Option<Instant>,
}

impl Default for VideoAssembler {
    fn default() -> Self {
        Self {
            next_reorder: None,
            end_reorder: 0,
            pending: HashMap::new(),
            deadline: None,
            history: crate::repair::History::default(),
            unit: AccessUnit::default(),
            next_unit_seq: None,
            stamp: None,
            wait_idr: true,
            last_pli: None,
        }
    }
}

impl VideoAssembler {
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

    fn deliver_ordered(&mut self, packet: Packet, now: Instant, step: &mut AssemblerStep) {
        step.wire_bytes += (12 + packet.payload.len()) as u64;
        let h = &packet.header;
        if self
            .next_unit_seq
            .is_some_and(|seq| seq != h.sequence_number)
            || self.stamp.is_some_and(|ts| ts != h.timestamp)
        {
            self.unit = AccessUnit::default();
            self.wait_idr = true;
        }
        self.next_unit_seq = Some(h.sequence_number.wrapping_add(1));
        self.stamp = (!h.marker).then_some(h.timestamp);
        if self.unit.push(&packet.payload, h.marker).is_err() {
            self.unit = AccessUnit::default();
            self.stamp = None;
            self.wait_idr = true;
            if self.maybe_pli(now) {
                step.send_pli = true;
            }
            return;
        }
        if h.marker {
            let finished = std::mem::take(&mut self.unit);
            if !self.wait_idr || finished.idr {
                self.wait_idr = false;
                step.frames.push(finished.data);
            }
            if self.wait_idr && self.maybe_pli(now) {
                step.send_pli = true;
            }
        }
    }

    fn advance_and_drain(&mut self, first: Packet, now: Instant, step: &mut AssemblerStep) {
        let mut current = Some(first);
        while let Some(packet) = current {
            let next = packet.header.sequence_number.wrapping_add(1);
            self.next_reorder = Some(next);
            self.deliver_ordered(packet, now, step);
            current = self.pending.remove(&next);
        }
        if self.pending.is_empty() {
            if let Some(next) = self.next_reorder {
                self.end_reorder = next;
            }
            self.deadline = None;
        }
        step.deadline = self.deadline;
    }

    pub fn push_rtp(&mut self, packet: &Packet, now: Instant) -> AssemblerStep {
        let mut step = AssemblerStep {
            deadline: self.deadline,
            ..Default::default()
        };
        let seq = packet.header.sequence_number;
        let distance = seq.wrapping_sub(self.next_reorder.unwrap_or(seq)) as i16;
        if distance < 0 {
            return step;
        }
        self.history.remember(packet);
        if distance == 0 {
            self.advance_and_drain(packet.clone(), now, &mut step);
            return step;
        }
        if distance > REORDER_WINDOW {
            self.pending.clear();
            self.advance_and_drain(packet.clone(), now, &mut step);
            if self.wait_idr && !self.unit.idr && self.maybe_pli(now) {
                step.send_pli = true;
            }
            return step;
        }

        self.pending.insert(seq, packet.clone());
        let deadline = *self.deadline.get_or_insert_with(|| now + REORDER_WAIT);
        step.deadline = Some(deadline);
        let gap = seq.wrapping_sub(self.end_reorder) as i16;
        if gap >= 0 {
            if (1..=32).contains(&gap) {
                step.nack
                    .extend((0..gap as u16).map(|i| self.end_reorder.wrapping_add(i)));
            }
            self.end_reorder = seq.wrapping_add(1);
        }
        step
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    pub fn push_repair(&mut self, block: &[u8], now: Instant) -> AssemblerStep {
        let Some(packet) = self.history.recover(block) else {
            return AssemblerStep {
                deadline: self.deadline,
                ..Default::default()
            };
        };
        self.push_rtp(&packet, now)
    }

    pub fn on_timeout(&mut self, now: Instant) -> AssemblerStep {
        let mut step = AssemblerStep {
            deadline: self.deadline,
            ..Default::default()
        };
        let Some(deadline) = self.deadline else {
            return step;
        };
        if now < deadline {
            return step;
        }
        while !self.pending.is_empty() {
            let next = self.next_reorder.unwrap();
            let seq = *self
                .pending
                .keys()
                .min_by_key(|s| s.wrapping_sub(next))
                .unwrap();
            let packet = self.pending.remove(&seq).unwrap();
            self.advance_and_drain(packet, now, &mut step);
        }
        if self.wait_idr && !self.unit.idr && self.maybe_pli(now) {
            step.send_pli = true;
        }
        step.deadline = self.deadline;
        step
    }

    pub fn request_keyframe(&mut self, now: Instant) -> bool {
        self.wait_idr = true;
        self.maybe_pli(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;
    use webrtc::rtp::header::Header;

    fn rtp(seq: u16, ts: u32, marker: bool, payload: &[u8]) -> Packet {
        Packet {
            header: Header {
                sequence_number: seq,
                timestamp: ts,
                marker,
                ..Default::default()
            },
            payload: Bytes::copy_from_slice(payload),
        }
    }

    #[test]
    fn stap_a_and_fu_a_assemble_annex_b_units_and_gate_non_idr_with_throttled_pli() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut asm = VideoAssembler::default();

        // Non-IDR P-frame before first IDR is discarded and triggers immediate PLI, then throttles for 250ms.
        let p1 = asm.push_rtp(&rtp(10, 9000, true, &[0x41, 0x9a, 0x01]), at(0));
        assert!(p1.frames.is_empty());
        assert!(p1.send_pli);

        let p2 = asm.push_rtp(&rtp(11, 12000, true, &[0x41, 0x9a, 0x02]), at(120));
        assert!(p2.frames.is_empty());
        assert!(!p2.send_pli);

        let p3 = asm.push_rtp(&rtp(12, 15000, true, &[0x41, 0x9a, 0x03]), at(250));
        assert!(p3.frames.is_empty());
        assert!(p3.send_pli);

        // STAP-A (SPS + PPS) followed by FU-A IDR fragments assemble into one Annex-B access unit.
        let stap_a = [
            24, // STAP-A
            0, 3, 0x67, 0x42, 0x00, // SPS (3 bytes)
            0, 2, 0x68, 0xce, // PPS (2 bytes)
        ];
        let s1 = asm.push_rtp(&rtp(13, 18000, false, &stap_a), at(260));
        assert!(s1.frames.is_empty() && !s1.send_pli);

        // FU-A IDR (nal type 5, NRI 0x60 -> indicator 0x7c): start, middle, end.
        let s2 = asm.push_rtp(&rtp(14, 18000, false, &[0x7c, 0x85, 0xaa, 0xbb]), at(260));
        assert!(s2.frames.is_empty() && !s2.send_pli);
        let s3 = asm.push_rtp(&rtp(15, 18000, false, &[0x7c, 0x05, 0xcc]), at(260));
        assert!(s3.frames.is_empty() && !s3.send_pli);
        let s4 = asm.push_rtp(&rtp(16, 18000, true, &[0x7c, 0x45, 0xdd]), at(260));
        assert!(!s4.send_pli);
        assert_eq!(
            s4.frames,
            vec![vec![
                0, 0, 0, 1, 0x67, 0x42, 0x00, // SPS
                0, 0, 0, 1, 0x68, 0xce, // PPS
                0, 0, 0, 1, 0x65, 0xaa, 0xbb, 0xcc, 0xdd, // Reconstructed IDR NAL
            ]]
        );

        // Subsequent P-frame now passes through cleanly.
        let p4 = asm.push_rtp(&rtp(17, 21000, true, &[0x41, 0xee]), at(276));
        assert_eq!(p4.frames, vec![vec![0, 0, 0, 1, 0x41, 0xee]]);
        assert!(!p4.send_pli);

        // Malformed FU-A fragment without start bit drops the corrupt frame, re-enters wait_idr,
        // and respects the 250ms PLI cooldown from t=250ms until t=500ms.
        let bad = asm.push_rtp(&rtp(18, 24000, true, &[0x7c, 0x41, 0xff]), at(400));
        assert!(bad.frames.is_empty());
        assert!(!bad.send_pli);
        assert!(!asm.request_keyframe(at(499)));
        assert!(asm.request_keyframe(at(500)));
    }

    #[test]
    fn reorder_window_handles_u16_wraparound_timeout_pli_and_large_sequence_jumps() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut asm = VideoAssembler::default();

        // Start at 65534 with an initial single-packet IDR so stream is live.
        let idr = asm.push_rtp(&rtp(65534, 3000, true, &[0x65, 0x10]), at(0));
        assert_eq!(idr.frames.len(), 1);
        assert!(idr.nack.is_empty() && idr.deadline.is_none());

        // Across u16 wraparound (65534 -> 2): 65535 and 0 are missing when 1 and 2 arrive.
        let out1 = asm.push_rtp(&rtp(1, 6000, false, &[0x7c, 0x01, 0x22]), at(10));
        assert_eq!(out1.nack, vec![65535, 0]);
        assert_eq!(out1.deadline, Some(at(65)));
        assert!(out1.frames.is_empty() && !out1.send_pli);

        let out2 = asm.push_rtp(&rtp(2, 6000, true, &[0x7c, 0x41, 0x33]), at(12));
        assert!(out2.nack.is_empty());
        assert_eq!(out2.deadline, Some(at(65)));

        // Duplicate late packet 65534 is ignored.
        let dup = asm.push_rtp(&rtp(65534, 3000, true, &[0x65, 0x10]), at(15));
        assert!(dup.frames.is_empty() && dup.nack.is_empty() && dup.wire_bytes == 0);

        // Retransmitted 0 and 65535 arrive out of order before the 55ms deadline and complete the P-frame.
        let fill0 = asm.push_rtp(&rtp(0, 6000, false, &[0x7c, 0x01, 0x11]), at(20));
        assert!(fill0.frames.is_empty() && fill0.nack.is_empty());
        let fill_start = asm.push_rtp(&rtp(65535, 6000, false, &[0x7c, 0x81, 0x00]), at(25));
        assert!(fill_start.deadline.is_none() && !fill_start.send_pli);
        assert_eq!(
            fill_start.frames,
            vec![vec![0, 0, 0, 1, 0x61, 0x00, 0x11, 0x22, 0x33]]
        );

        // Missing packet 3 with packet 4 buffered: before 55ms nothing is dropped; at 55ms timeout
        // flushes the incomplete gap, enters wait_idr, and requests PLI.
        let gap = asm.push_rtp(&rtp(4, 9000, true, &[0x41, 0x55]), at(100));
        assert_eq!(gap.nack, vec![3]);
        assert_eq!(gap.deadline, Some(at(155)));

        let early_tick = asm.on_timeout(at(154));
        assert!(early_tick.frames.is_empty() && !early_tick.send_pli);
        assert_eq!(early_tick.deadline, Some(at(155)));

        let expired = asm.on_timeout(at(155));
        assert!(expired.frames.is_empty());
        assert!(expired.send_pli);
        assert!(expired.deadline.is_none());

        // Buffer a gap at 6, then jump > 512 packets ahead to 700 with a fresh IDR: pending queue
        // and deadline reset immediately and the new IDR decodes without waiting.
        let _ = asm.push_rtp(&rtp(7, 12000, true, &[0x41, 0x66]), at(200));
        let jumped = asm.push_rtp(&rtp(700, 90000, true, &[0x65, 0x99]), at(210));
        assert!(jumped.deadline.is_none() && jumped.nack.is_empty() && !jumped.send_pli);
        assert_eq!(jumped.frames, vec![vec![0, 0, 0, 1, 0x65, 0x99]]);
    }

    #[test]
    fn single_packet_fec_recovery_heals_tail_loss_without_nack_and_drains_mid_block_gaps() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut asm = VideoAssembler::default();

        // 1) 16-packet FU-A IDR block where final marker packet (seq 115) is dropped, and parity
        // arrives before seq 116: heals silently with zero NACKs and zero PLIs.
        let idr_group: Vec<Packet> = (0..crate::repair::BLOCK)
            .map(|i| {
                let flags = if i == 0 {
                    0x85
                } else if i + 1 == crate::repair::BLOCK {
                    0x45
                } else {
                    0x05
                };
                rtp(
                    100 + i as u16,
                    3000,
                    i + 1 == crate::repair::BLOCK,
                    &[0x7c, flags, i as u8],
                )
            })
            .collect();
        let idr_parity = crate::repair::encode(&idr_group);

        for pkt in &idr_group[..crate::repair::BLOCK - 1] {
            let step = asm.push_rtp(pkt, at(0));
            assert!(step.nack.is_empty() && step.frames.is_empty() && !step.send_pli);
        }
        let healed_tail = asm.push_repair(&idr_parity, at(1));
        assert!(healed_tail.nack.is_empty());
        assert!(!healed_tail.send_pli);
        assert!(healed_tail.deadline.is_none());
        let mut expected_idr = vec![0, 0, 0, 1, 0x65];
        expected_idr.extend(0..crate::repair::BLOCK as u8);
        assert_eq!(healed_tail.frames, vec![expected_idr]);

        // Duplicate parity block is ignored once all packets are present.
        let dup_parity = asm.push_repair(&idr_parity, at(1));
        assert!(dup_parity.frames.is_empty() && dup_parity.nack.is_empty());

        // 2) Next 16-packet P-frame loses middle packet (index 5, seq 121); parity heals and
        // immediately drains buffered packets 122..=131 without waiting for the 55ms deadline.
        let p_group: Vec<Packet> = (0..crate::repair::BLOCK)
            .map(|i| {
                let flags = if i == 0 {
                    0x81
                } else if i + 1 == crate::repair::BLOCK {
                    0x41
                } else {
                    0x01
                };
                rtp(
                    116 + i as u16,
                    6000,
                    i + 1 == crate::repair::BLOCK,
                    &[0x7c, flags, (0x80 + i) as u8],
                )
            })
            .collect();
        let p_parity = crate::repair::encode(&p_group);

        let mut total_nacks = Vec::new();
        for (i, pkt) in p_group.iter().enumerate() {
            if i != 5 {
                let step = asm.push_rtp(pkt, at(10));
                total_nacks.extend(step.nack);
            }
        }
        assert_eq!(total_nacks, vec![121]);

        let healed_mid = asm.push_repair(&p_parity, at(12));
        assert!(healed_mid.nack.is_empty() && !healed_mid.send_pli);
        assert!(healed_mid.deadline.is_none());
        let mut expected_p = vec![0, 0, 0, 1, 0x61];
        expected_p.extend((0..crate::repair::BLOCK).map(|i| (0x80 + i) as u8));
        assert_eq!(healed_mid.frames, vec![expected_p]);
    }
}
