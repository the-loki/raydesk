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

// Read fresh video statistics on a short clock, but keep the usual network
// interval unless input is due. Only genuine reports reach the writer.
pub(crate) const SAMPLE_INTERVAL: Duration = Duration::from_millis(10);
const REPORT_INTERVAL: Duration = Duration::from_millis(125);
const MAX_SIZE: usize = 1024;
const MAX_EVENTS: usize = 12;
const NAME: &[u8] = b"RDSK";
const APP: [u8; 2] = [0x81, 204];

struct Action {
    next: Instant,
    expires: Instant,
    text: String,
}

#[derive(Default)]
struct Queue {
    actions: BTreeMap<u64, Action>,
    last_report: Option<Instant>,
}

enum Report {
    Skip,
    Regular,
    WithInput(RawPacket),
}

#[derive(Default, Clone)]
pub(crate) struct Pending(Arc<Mutex<Queue>>);

impl Pending {
    pub fn retry(&self, order: u64, text: &str, first: Instant, expires: Instant) {
        let mut queue = self.0.lock().unwrap();
        if queue.actions.len() < COPY_LIMIT && text.len() <= 512 {
            queue.actions.entry(order).or_insert_with(|| Action {
                next: first,
                expires,
                text: text.to_owned(),
            });
        }
    }

    pub fn cancel(&self, order: u64) {
        self.0.lock().unwrap().actions.remove(&order);
    }

    fn report(&self, ssrc: u32, now: Instant) -> Report {
        let mut queue = self.0.lock().unwrap();
        let result = if let Some(packet) = queue.packet(ssrc, now) {
            Report::WithInput(packet)
        } else if queue
            .last_report
            .is_some_and(|last| now.duration_since(last) < REPORT_INTERVAL)
        {
            return Report::Skip;
        } else {
            Report::Regular
        };
        queue.last_report = Some(now);
        result
    }
}

impl Queue {
    fn packet(&mut self, ssrc: u32, now: Instant) -> Option<RawPacket> {
        self.actions.retain(|_, action| action.expires > now);
        // Keep a short loss-recovery interval for a small set of inputs. A burst
        // needs time for every batch to be sent before retrying the first.
        let retry = if self.actions.len() <= MAX_EVENTS {
            40
        } else {
            90
        };
        let mut ready = self
            .actions
            .values_mut()
            .filter(|action| action.next <= now)
            .peekable();
        ready.peek()?;
        let mut buf = Vec::with_capacity(MAX_SIZE);
        buf.extend(APP);
        buf.extend([0, 0]);
        buf.extend(ssrc.to_be_bytes());
        buf.extend(NAME);
        // A sent batch yields to the rest of the queue until its next retry.
        for action in ready.take(MAX_EVENTS) {
            if buf.len() + action.text.len() + 1 > MAX_SIZE {
                break;
            }
            if buf.len() > 12 {
                buf.push(b'\n');
            }
            buf.extend(action.text.as_bytes());
            action.next = now + Duration::from_millis(retry);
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
        {
            match self.pending.report(rr.ssrc, Instant::now()) {
                Report::Skip => return Ok(0),
                Report::Regular => {}
                Report::WithInput(app) => {
                    return self
                        .next
                        .write(&[packet.cloned(), Box::new(app)], attrs)
                        .await;
                }
            }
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

    impl Pending {
        fn packet(&self, ssrc: u32, now: Instant) -> Option<RawPacket> {
            match self.report(ssrc, now) {
                Report::WithInput(packet) => Some(packet),
                _ => None,
            }
        }
    }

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
        pending.retry(2, &action(2), now, now + Duration::from_millis(900));
        pending.retry(1, &action(1), now, now + Duration::from_millis(900));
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
    fn a_lost_feedback_packet_for_a_single_action_gets_a_prompt_second_chance() {
        let pending = Pending::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        pending.retry(1, &action(1), at(20), at(900));
        let first = pending.packet(42, at(20)).unwrap();
        assert!(pending.packet(42, at(50)).is_none());
        let next = pending.packet(42, at(60)).unwrap();
        assert_eq!(next.0, first.0);
        pending.cancel(1);
        assert!(pending.packet(42, at(100)).is_none());
    }

    #[test]
    fn cancelled_copies_do_not_wake_the_idle_report_clock() {
        let pending = Pending::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert!(matches!(pending.report(42, start), Report::Regular));
        pending.retry(1, &action(1), at(20), at(900));
        assert!(matches!(pending.report(42, at(10)), Report::Skip));
        pending.cancel(1);
        assert!(matches!(pending.report(42, at(20)), Report::Skip));
        assert!(matches!(pending.report(42, at(124)), Report::Skip));
        assert!(matches!(pending.report(42, at(125)), Report::Regular));
        pending.retry(2, &action(2), at(145), at(1025));
        assert!(matches!(pending.report(42, at(145)), Report::WithInput(_)));
        assert!(matches!(pending.report(42, at(155)), Report::Skip));
        assert!(matches!(pending.report(42, at(235)), Report::WithInput(_)));
        assert!(matches!(pending.report(42, at(1025)), Report::Regular));
    }

    #[test]
    fn a_burst_gets_one_turn_per_action_before_any_repeat() {
        let pending = Pending::default();
        let start = Instant::now();
        for id in 1..=64 {
            pending.retry(id, &action(id), start, start + Duration::from_millis(900));
        }

        let mut seen = vec![];
        for tick in 0..9 {
            if let Some(app) = pending.packet(42, start + Duration::from_millis(tick * 10)) {
                for item in recover(&app, 42).unwrap() {
                    let Message::Early(copy) = item else { panic!() };
                    seen.push(copy.order);
                }
            }
        }
        assert_eq!(seen, (1..=64).collect::<Vec<_>>());
        for id in 2..=64 {
            pending.cancel(id);
        }
        // Retries on the pointer stream must not reset the feedback clock.
        pending.retry(1, &action(1), start, start + Duration::from_millis(900));
        assert!(
            pending
                .packet(42, start + Duration::from_millis(89))
                .is_none()
        );
        assert!(
            pending
                .packet(42, start + Duration::from_millis(100))
                .is_some()
        );
    }

    #[test]
    fn recovery_is_bounded_expires_and_rejects_non_matching_or_incomplete_packets() {
        let pending = Pending::default();
        let now = Instant::now();
        for order in 1..=64 {
            pending.retry(order, &action(order), now, now + Duration::from_millis(900));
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
