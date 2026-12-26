use anyhow::Result;
use bytes::Bytes;
use std::{collections::HashMap, time::Duration};
use tokio::sync::mpsc;
use tokio::time::{Instant, timeout_at};
use webrtc::{
    peer_connection::RTCPeerConnection,
    rtcp::transport_feedbacks::transport_layer_nack::{
        TransportLayerNack, nack_pairs_from_sequence_numbers,
    },
    rtp::packet::Packet,
    track::track_remote::TrackRemote,
};

/// Hold later packets only when a sequence number is missing. The video decoder
/// observes the original gap if retransmission misses this deadline.
#[derive(Default)]
pub(super) struct Reorder {
    next: Option<u16>,
    end: u16,
    pending: HashMap<u16, Packet>,
    deadline: Option<Instant>,
    history: crate::repair::History,
}

impl Reorder {
    fn advance(&mut self, packet: Packet) -> Packet {
        let next = packet.header.sequence_number.wrapping_add(1);
        self.next = Some(next);
        if self.pending.is_empty() {
            self.end = next;
            self.deadline = None;
        }
        packet
    }

    async fn packet(
        &self,
        track: &TrackRemote,
        blocks: &mut mpsc::Receiver<Bytes>,
    ) -> Result<Packet> {
        loop {
            tokio::select! {
                packet = track.read_rtp() => return Ok(packet?.0),
                Some(data) = blocks.recv() => {
                    if let Some(packet) = self.history.recover(&data) {
                        return Ok(packet);
                    }
                }
            }
        }
    }

    pub async fn read(
        &mut self,
        track: &TrackRemote,
        pc: &RTCPeerConnection,
        blocks: &mut mpsc::Receiver<Bytes>,
    ) -> Result<Packet> {
        loop {
            let packet = if let Some(deadline) = self.deadline {
                let next = self.next.unwrap();
                if let Some(packet) = self.pending.remove(&next) {
                    return Ok(self.advance(packet));
                }
                match timeout_at(deadline, self.packet(track, blocks)).await {
                    Ok(packet) => packet?,
                    Err(_) => {
                        let seq = *self
                            .pending
                            .keys()
                            .min_by_key(|s| s.wrapping_sub(next))
                            .unwrap();
                        let packet = self.pending.remove(&seq).unwrap();
                        return Ok(self.advance(packet));
                    }
                }
            } else {
                self.packet(track, blocks).await?
            };

            let seq = packet.header.sequence_number;
            let distance = seq.wrapping_sub(self.next.unwrap_or(seq)) as i16;
            if distance < 0 {
                continue;
            }
            self.history.remember(&packet);
            if distance == 0 {
                return Ok(self.advance(packet));
            }
            if distance > 512 {
                self.pending.clear();
                return Ok(self.advance(packet));
            }

            self.pending.insert(seq, packet);
            self.deadline
                .get_or_insert_with(|| Instant::now() + Duration::from_millis(55));
            let gap = seq.wrapping_sub(self.end) as i16;
            if gap >= 0 {
                if (1..=32).contains(&gap) {
                    let missing: Vec<_> =
                        (0..gap as u16).map(|i| self.end.wrapping_add(i)).collect();
                    pc.write_rtcp(&[Box::new(TransportLayerNack {
                        sender_ssrc: 0,
                        media_ssrc: track.ssrc(),
                        nacks: nack_pairs_from_sequence_numbers(&missing),
                    })])
                    .await?;
                }
                self.end = seq.wrapping_add(1);
            }
        }
    }
}
