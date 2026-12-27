//! Short-lived input copies on authenticated receiver reports for native peers.
//! All copies use the same order and motion sequence as the data channels.
use super::{COPY_LIMIT, Message};
use async_trait::async_trait;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;
use webrtc::{
    interceptor::{
        Attributes, Error, Interceptor, InterceptorBuilder, RTCPReader, RTCPWriter, RTPReader,
        RTPWriter, stream_info::StreamInfo,
    },
    rtcp::{packet::Packet, raw_packet::RawPacket, receiver_report::ReceiverReport},
};

pub(crate) const REPORT_INTERVAL: Duration = Duration::from_millis(125);
const MAX_SIZE: usize = 1024;
const MAX_EVENTS: usize = 12;
const NAME: &[u8] = b"RDSK";
const APP: [u8; 2] = [0x81, 204];

#[derive(Default, Clone)]
pub(crate) struct Pending(Arc<Mutex<BTreeMap<u64, (Instant, String)>>>);

impl Pending {
    pub fn retry(&self, order: u64, text: &str, expires: Instant) {
        let mut pending = self.0.lock().unwrap();
        if pending.len() < COPY_LIMIT && text.len() <= 512 {
            pending
                .entry(order)
                .or_insert_with(|| (expires, text.to_owned()));
        }
    }
    pub fn cancel(&self, order: u64) {
        self.0.lock().unwrap().remove(&order);
    }

    fn packet(&self, ssrc: u32, now: Instant) -> Option<RawPacket> {
        let mut pending = self.0.lock().unwrap();
        pending.retain(|_, (until, _)| *until > now);
        if pending.is_empty() {
            return None;
        }
        let mut buf = Vec::with_capacity(MAX_SIZE);
        buf.extend(APP);
        buf.extend([0, 0]);
        buf.extend(ssrc.to_be_bytes());
        buf.extend(NAME);
        // Records are compact JSON. A newline cannot appear unescaped in a string.
        for (_, text) in pending.values().take(MAX_EVENTS) {
            if buf.len() + text.len() + 1 > MAX_SIZE {
                break;
            }
            if buf.len() > 12 {
                buf.push(b'\n');
            }
            buf.extend(text.as_bytes());
        }
        buf.resize(buf.len().next_multiple_of(4), b' ');
        let words = (buf.len() / 4 - 1) as u16;
        buf[2..4].copy_from_slice(&words.to_be_bytes());
        Some(RawPacket(buf.into()))
    }
}

pub(crate) fn recover(packet: &RawPacket, ssrc: u32) -> Option<Vec<Message>> {
    let b = &packet.0;
    if !(16..=MAX_SIZE).contains(&b.len())
        || b[..2] != APP
        || (u16::from_be_bytes([b[2], b[3]]) as usize + 1) * 4 != b.len()
        || b[4..8] != ssrc.to_be_bytes()
        || &b[8..12] != NAME
    {
        return None;
    }
    let mut messages = Vec::new();
    for data in b[12..].split(|&c| c == b'\n') {
        if messages.len() == MAX_EVENTS {
            return None;
        }
        messages.push(Message::parse(true, data.trim_ascii_end())?);
    }
    Some(messages)
}

type Rtcp = Box<dyn Packet + Send + Sync>;
struct Writer {
    next: Arc<dyn RTCPWriter + Send + Sync>,
    pending: Pending,
}

#[async_trait]
impl RTCPWriter for Writer {
    async fn write(&self, packets: &[Rtcp], attrs: &Attributes) -> Result<usize, Error> {
        if let [packet] = packets
            && let Some(rr) = packet.as_any().downcast_ref::<ReceiverReport>()
            && let Some(app) = self.pending.packet(rr.ssrc, Instant::now())
        {
            return self
                .next
                .write(&[packet.cloned(), Box::new(app)], attrs)
                .await;
        }
        self.next.write(packets, attrs).await
    }
}

impl InterceptorBuilder for Pending {
    fn build(&self, _: &str) -> Result<Arc<dyn Interceptor + Send + Sync>, Error> {
        Ok(Arc::new(self.clone()))
    }
}

#[async_trait]
impl Interceptor for Pending {
    async fn bind_rtcp_writer(
        &self,
        next: Arc<dyn RTCPWriter + Send + Sync>,
    ) -> Arc<dyn RTCPWriter + Send + Sync> {
        Arc::new(Writer {
            next,
            pending: self.clone(),
        })
    }
    async fn bind_rtcp_reader(
        &self,
        reader: Arc<dyn RTCPReader + Send + Sync>,
    ) -> Arc<dyn RTCPReader + Send + Sync> {
        reader
    }
    async fn bind_local_stream(
        &self,
        _: &StreamInfo,
        writer: Arc<dyn RTPWriter + Send + Sync>,
    ) -> Arc<dyn RTPWriter + Send + Sync> {
        writer
    }
    async fn unbind_local_stream(&self, _: &StreamInfo) {}
    async fn bind_remote_stream(
        &self,
        _: &StreamInfo,
        reader: Arc<dyn RTPReader + Send + Sync>,
    ) -> Arc<dyn RTPReader + Send + Sync> {
        reader
    }
    async fn unbind_remote_stream(&self, _: &StreamInfo) {}
    async fn close(&self) -> Result<(), Error> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        input_wire::{Copy, Sequence},
        platform::Input,
    };
    use webrtc::rtcp::{packet, reception_report::ReceptionReport};

    fn action(order: u64) -> String {
        serde_json::to_string(&Copy {
            order,
            input: Input::Key {
                code: "KeyX".into(),
                down: order == 1,
            },
        })
        .unwrap()
    }

    #[test]
    fn a_stalled_press_and_release_arrive_in_order_once_even_before_sctp_recovers() {
        let pending = Pending::default();
        let now = Instant::now();
        let report = ReceiverReport {
            ssrc: 42,
            reports: vec![ReceptionReport {
                ssrc: 13,
                ..Default::default()
            }],
            ..Default::default()
        };
        pending.retry(2, &action(2), now + Duration::from_millis(900));
        pending.retry(1, &action(1), now + Duration::from_millis(900));
        let app = pending.packet(42, now).unwrap();
        let mut wire = packet::marshal(&[Box::new(report.clone()), Box::new(app)]).unwrap();
        let received = packet::unmarshal(&mut wire).unwrap();
        assert_eq!(
            received[0].as_any().downcast_ref::<ReceiverReport>(),
            Some(&report)
        );
        let app = received[1].as_any().downcast_ref::<RawPacket>().unwrap();
        let mut sequence = Sequence::default();
        let mut seen = vec![];
        let mut record = |input| {
            if let Input::Key { down, .. } = input {
                seen.push(down);
            }
            Ok(())
        };
        for _ in 0..2 {
            for message in recover(app, 42).unwrap() {
                sequence.deliver(message, &mut record).unwrap();
            }
        }
        for down in [true, false] {
            sequence
                .deliver(
                    Message::Ordered(Input::Key {
                        code: "KeyX".into(),
                        down,
                    }),
                    &mut record,
                )
                .unwrap();
        }
        assert_eq!(seen, [true, false]);
        pending.cancel(1);
        pending.cancel(2);
        assert!(pending.packet(42, now).is_none());
    }

    #[test]
    fn recovery_is_bounded_expires_and_rejects_non_matching_or_incomplete_packets() {
        let pending = Pending::default();
        let now = Instant::now();
        for order in 1..=64 {
            pending.retry(order, &action(order), now + Duration::from_millis(900));
        }
        let app = pending.packet(42, now).unwrap();
        assert!(app.0.len() <= 1024);
        let messages = recover(&app, 42).unwrap();
        assert!(messages.len() <= 12);
        assert!(matches!(
            messages.first(),
            Some(Message::Early(Copy { order: 1, .. }))
        ));
        assert!(recover(&app, 43).is_none());
        for i in 0..app.0.len() {
            assert!(recover(&RawPacket(app.0.slice(..i)), 42).is_none());
        }
        let mut other = app.0.to_vec();
        other[8] ^= 1;
        assert!(recover(&RawPacket(other.into()), 42).is_none());
        assert!(
            pending
                .packet(42, now + std::time::Duration::from_millis(901))
                .is_none()
        );
    }
}
