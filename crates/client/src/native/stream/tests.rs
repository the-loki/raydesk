use super::*;
use crate::transfer::{
    CHUNK, Clipboard, Transfer, TransferEvent,
    wire::{Wire, WireChannel},
};
use bytes::Bytes;
use futures_util::FutureExt;
use rand::{Rng, SeedableRng, rngs::StdRng};
use std::{collections::VecDeque, time::Duration};

type Loss = Box<dyn FnMut(Duration, &Frame) -> bool>;

/// Two engines joined by a link with a fixed one-way delay on a virtual clock. Each side is
/// driven like a session loop: poll, then sleep until the next deadline, arrival or read.
struct Link {
    start: Instant,
    now: Instant,
    delay: Duration,
    lose: Loss,
    ends: [(NativeStream, StreamEngine); 2],
    flying: [VecDeque<(Instant, Frame)>; 2],
    /// Bytes the sending application keeps unacknowledged; at zero only `send` queues data.
    keep_unacked: usize,
    /// Pause between two reads of the receiving application.
    read_pause: Duration,
    next_read: Instant,
    received: Vec<WirePacket>,
    /// Payload bytes put on the link, repeats included.
    sent_bytes: usize,
}

impl Link {
    fn new(rtt_ms: u64, lose: impl FnMut(Duration, &Frame) -> bool + 'static) -> Self {
        let start = Instant::now();
        Self {
            start,
            now: start,
            delay: Duration::from_millis(rtt_ms) / 2,
            lose: Box::new(lose),
            ends: [pair(start), pair(start)],
            flying: Default::default(),
            keep_unacked: 0,
            read_pause: Duration::ZERO,
            next_read: start,
            received: Vec::new(),
            sent_bytes: 0,
        }
    }

    fn send(&mut self, len: usize) {
        let sent = self.ends[0].0.send_binary(Bytes::from(vec![7; len]));
        sent.now_or_never().unwrap().unwrap();
    }

    fn feed(&mut self) -> bool {
        let mut fed = false;
        while self.ends[0].0.buffered_amount().now_or_never().unwrap() + CHUNK <= self.keep_unacked
        {
            self.send(CHUNK);
            fed = true;
        }
        fed
    }

    fn read(&mut self) -> bool {
        let mut read = false;
        while self.now >= self.next_read
            && let Some(Some(packet)) = self.ends[1].0.recv().now_or_never()
        {
            self.received.push(packet);
            self.next_read = self.now + self.read_pause;
            read = true;
        }
        if read {
            self.ends[1].1.serve_app().now_or_never().unwrap();
        }
        read
    }

    /// Polls one side until it has nothing left to send now and returns its next deadline.
    fn poll(&mut self, side: usize) -> Option<Instant> {
        loop {
            let frames = self.ends[side].1.poll_send(self.now, 8);
            let idle = frames.is_empty();
            for frame in frames {
                if let Frame::StreamData(data) = &frame {
                    self.sent_bytes += data.payload.len();
                }
                if !(self.lose)(self.now - self.start, &frame) {
                    let frame = Frame::decode(frame.encode().unwrap()).unwrap();
                    self.flying[side].push_back((self.now + self.delay, frame));
                }
            }
            match self.ends[side].1.next_deadline(self.now) {
                Some(at) if at <= self.now => {
                    assert!(
                        !idle,
                        "woke at {:?} with nothing to send",
                        self.now - self.start
                    );
                }
                at => return at,
            }
        }
    }

    fn run(&mut self, span: Duration) {
        let end = self.now + span;
        while self.now < end {
            let deadlines = [self.poll(0), self.poll(1)];
            if self.read() | self.feed() {
                continue;
            }
            let arrivals = self.flying.iter().filter_map(|f| Some(f.front()?.0));
            let read = Some(self.next_read).filter(|&at| at > self.now);
            self.now = arrivals
                .chain(deadlines.into_iter().flatten())
                .chain(read)
                .fold(end, Instant::min);
            for side in 0..2 {
                while self.flying[side].front().is_some_and(|f| f.0 <= self.now) {
                    let engine = &mut self.ends[1 - side].1;
                    match self.flying[side].pop_front().unwrap().1 {
                        Frame::StreamData(data) => engine.on_data(data, self.now),
                        Frame::StreamAck(ack) => engine.on_ack(ack, self.now),
                        other => panic!("unexpected {other:?}"),
                    }
                }
            }
        }
    }

    /// Mbit/s the receiving application sees over `span`.
    fn goodput(&mut self, span: Duration) -> f64 {
        let before = self.received.len();
        self.run(span);
        let bytes: usize = self.received[before..].iter().map(|p| p.data.len()).sum();
        bytes as f64 * 8e-6 / span.as_secs_f64()
    }
}

#[test]
fn a_slow_reader_gets_everything_without_busy_waiting_or_repeated_data() {
    for read_pause_ms in [1, 7, 130] {
        let mut link = Link::new(20, lossless);
        link.read_pause = Duration::from_millis(read_pause_ms);
        for _ in 0..20 {
            link.send(CHUNK);
            link.send(5000);
        }
        link.run(Duration::from_secs(8));
        assert_eq!(link.received.len(), 40);
        assert_eq!(
            link.sent_bytes,
            20 * (CHUNK + 5000),
            "{read_pause_ms} ms between reads"
        );
    }
}

#[test]
fn a_lost_window_update_does_not_stall_the_stream() {
    let mut link = Link::new(20, |at, frame| {
        // Everything the receiver says once its application starts reading again.
        (900..1100).contains(&at.as_millis()) && matches!(frame, Frame::StreamAck(_))
    });
    link.next_read = link.start + Duration::from_secs(1);
    for _ in 0..12 {
        link.send(CHUNK);
    }
    link.run(Duration::from_secs(2));
    assert_eq!(link.received.len(), 12);
}

fn lossless(_: Duration, _: &Frame) -> bool {
    false
}

fn random_loss(rate: f64) -> impl FnMut(Duration, &Frame) -> bool {
    let mut rng = StdRng::seed_from_u64(7);
    move |_, _| rng.gen_bool(rate)
}

/// Mbit/s when 64 KiB are delivered once per round trip.
fn window_rate(rtt_ms: u64) -> f64 {
    65.536 * 8. / rtt_ms as f64
}

#[test]
fn goodput_without_loss_is_bounded_by_the_window_at_any_round_trip() {
    for rtt_ms in [5, 20, 70, 150] {
        let mut link = Link::new(rtt_ms, lossless);
        link.keep_unacked = link.ends[0].0.send_limit();
        let goodput = link.goodput(Duration::from_secs(5));
        let limit = window_rate(rtt_ms);
        assert!(
            goodput > limit * 0.8,
            "{rtt_ms} ms: {goodput:.1} of {limit:.1} Mbit/s"
        );
    }
}

#[test]
fn goodput_adapts_when_the_path_becomes_slower_than_the_retransmission_timer() {
    let mut link = Link::new(5, lossless);
    link.keep_unacked = link.ends[0].0.send_limit();
    link.run(Duration::from_secs(2));
    link.delay = Duration::from_millis(250);
    link.run(Duration::from_secs(5));
    let sent = link.sent_bytes;
    let goodput = link.goodput(Duration::from_secs(10));
    let limit = window_rate(500);
    assert!(goodput > limit * 0.8, "{goodput:.2} of {limit:.2} Mbit/s");
    let sent = (link.sent_bytes - sent) as f64 * 8e-7;
    assert!(
        sent < goodput * 1.1,
        "sent {sent:.2} for {goodput:.2} Mbit/s"
    );
}

#[test]
fn half_a_percent_of_loss_keeps_about_half_of_the_window_rate() {
    for rtt_ms in [5, 20, 70, 150] {
        let mut link = Link::new(rtt_ms, random_loss(0.005));
        link.keep_unacked = link.ends[0].0.send_limit();
        let goodput = link.goodput(Duration::from_secs(20));
        let limit = window_rate(rtt_ms);
        let delivered: usize = link.received.iter().map(|p| p.data.len()).sum();
        let sent = link.sent_bytes as f64 / delivered as f64;
        assert!(sent < 1.05, "{rtt_ms} ms: sent {sent:.3} bytes per byte");
        assert!(
            goodput > limit * 0.45,
            "{rtt_ms} ms: {goodput:.1} of {limit:.1} Mbit/s"
        );
    }
}

#[test]
fn goodput_recovers_within_two_seconds_of_a_loss_burst() {
    for rtt_ms in [5, 20, 70, 150] {
        let mut random = random_loss(0.3);
        let mut link = Link::new(rtt_ms, move |at, frame| {
            (2000..3000).contains(&at.as_millis()) && random(at, frame)
        });
        link.keep_unacked = link.ends[0].0.send_limit();
        link.run(Duration::from_secs(5));
        let goodput = link.goodput(Duration::from_secs(2));
        let limit = window_rate(rtt_ms);
        assert!(
            goodput > limit * 0.8,
            "{rtt_ms} ms: {goodput:.1} of {limit:.1} Mbit/s"
        );
    }
}

fn deliver_frames(
    src: &mut StreamEngine,
    dst: &mut StreamEngine,
    now: Instant,
    drop_every: Option<usize>,
    counter: &mut usize,
) -> usize {
    let frames = src.poll_send(now, 16);
    let count = frames.len();
    for frame in frames {
        *counter += 1;
        if let Some(n) = drop_every
            && (*counter).is_multiple_of(n)
            && matches!(frame, Frame::StreamData(_))
        {
            continue;
        }
        match frame {
            Frame::StreamData(d) => dst.on_data(d, now),
            Frame::StreamAck(a) => dst.on_ack(a, now),
            _ => {}
        }
    }
    count
}

#[tokio::test]
async fn credit_window_sack_fast_retransmit_and_loss_recovery_preserve_messages() {
    let start = Instant::now();
    let mut now = start;
    let (mut left_ch, mut left_eng) = pair(now);
    let (mut right_ch, mut right_eng) = pair(now);

    // Send 6 x 16 KiB chunks (96 KiB > 64 KiB receive window) under 1-in-7 packet loss.
    let payload = Bytes::from(
        (0..crate::transfer::CHUNK)
            .map(|i| (i % 251) as u8)
            .collect::<Vec<_>>(),
    );
    for i in 0..6u8 {
        let mut p = payload.to_vec();
        p[0] = i;
        left_ch.send_binary(Bytes::from(p)).await.unwrap();
    }
    left_ch.send_text(r#"{"type":"end"}"#.into()).await.unwrap();

    let mut counter = 0usize;
    let mut received = Vec::new();
    for step in 0..400 {
        now = start + Duration::from_millis(step * 5);
        deliver_frames(&mut left_eng, &mut right_eng, now, Some(7), &mut counter);
        deliver_frames(&mut right_eng, &mut left_eng, now, None, &mut counter);
        while let Some(Some(pkt)) = right_ch.recv().now_or_never() {
            right_eng.serve_app().now_or_never().unwrap();
            received.push(pkt);
        }
        if received.len() == 7 {
            break;
        }
    }

    assert_eq!(received.len(), 7);
    for (i, pkt) in received[..6].iter().enumerate() {
        assert!(!pkt.is_string);
        assert_eq!(pkt.data.len(), crate::transfer::CHUNK);
        assert_eq!(pkt.data[0], i as u8);
        assert_eq!(&pkt.data[1..], &payload[1..]);
    }
    assert!(received[6].is_string);
    assert_eq!(&received[6].data[..], br#"{"type":"end"}"#);
    assert_eq!(left_ch.buffered_amount().await, 0);
}

#[tokio::test]
async fn native_stream_plugs_into_wire_for_bidirectional_2mib_transfer() {
    let dir = tempfile::tempdir().unwrap();
    let host_inbox = dir.path().join("host");
    let viewer_inbox = dir.path().join("viewer");
    let body: Vec<u8> = (0..(2 * 1024 * 1024 + 333))
        .map(|i| ((i * 31 + 7) % 251) as u8)
        .collect();
    let src_file = dir.path().join("payload.bin");
    std::fs::write(&src_file, &body).unwrap();

    let now = Instant::now();
    let (host_ch, mut host_eng) = pair(now);
    let (viewer_ch, mut viewer_eng) = pair(now);

    let pump = tokio::spawn(async move {
        let mut c = 0usize;
        loop {
            let t = Instant::now();
            let a = deliver_frames(&mut viewer_eng, &mut host_eng, t, Some(23), &mut c);
            let b = deliver_frames(&mut host_eng, &mut viewer_eng, t, Some(29), &mut c);
            for engine in [&mut viewer_eng, &mut host_eng] {
                while engine.serve_app().now_or_never().is_some() {}
            }
            if a == 0 && b == 0 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            } else {
                tokio::task::yield_now().await;
            }
        }
    });

    let h_inbox = host_inbox.clone();
    let serve = tokio::spawn(async move {
        Wire::from_channel(host_ch)
            .serve(h_inbox, Clipboard::memory(), |_| {})
            .await
    });

    let (cmd_tx, cmd_rx) = mpsc::channel(4);
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
    let v_inbox = viewer_inbox.clone();
    let client = tokio::spawn(async move {
        Wire::from_channel(viewer_ch)
            .client(v_inbox, cmd_rx, move |ev| ev_tx.send(ev).is_ok())
            .await
    });

    cmd_tx.send(Transfer::Upload(src_file)).await.unwrap();
    loop {
        match tokio::time::timeout(Duration::from_secs(10), ev_rx.recv())
            .await
            .unwrap()
            .unwrap()
        {
            TransferEvent::Complete(_) => break,
            TransferEvent::Progress { .. } => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(std::fs::read(host_inbox.join("payload.bin")).unwrap(), body);

    cmd_tx
        .send(Transfer::Download("payload.bin".into()))
        .await
        .unwrap();
    loop {
        match tokio::time::timeout(Duration::from_secs(10), ev_rx.recv())
            .await
            .unwrap()
            .unwrap()
        {
            TransferEvent::Complete(_) => break,
            TransferEvent::Progress { .. } => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(
        std::fs::read(viewer_inbox.join("payload.bin")).unwrap(),
        body
    );

    drop(cmd_tx);
    let _ = client.await;
    pump.abort();
    serve.abort();
}
