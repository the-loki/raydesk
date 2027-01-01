use super::{
    crypto::Role,
    input::NativeInputReceiver,
    stream::StreamEngine,
    transport::{TransportEvent, TransportIo},
    video::VideoSender,
    wire::{Frame, MAX_FEC_GROUP, VideoFrag},
};
use crate::{
    input_wire::Message,
    rate::Rate,
    signal::{Signal, StartNative},
    video_settings::{SettingsLink, VideoSettings},
};
use anyhow::Result;
use bytes::Bytes;
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};

/// Video leaves in bursts that fit the receive buffer of an ordinary UDP socket.
pub(crate) const BURST_PACKETS: usize = 32;
pub(crate) const BURST_GAP: Duration = Duration::from_millis(1);
const MAX_RETRANSMITS: usize = 128;
/// How long after a repair request each frame carries its own parity.
const REPAIR_WINDOW: Duration = Duration::from_secs(5);
const STREAM_BATCH: usize = 8;

pub(crate) struct EncodedFrame {
    pub data: Bytes,
    pub duration: Duration,
}

pub(crate) struct HostNativeHooks {
    pub ready_tx: oneshot::Sender<()>,
    pub encoded_rx: mpsc::Receiver<EncodedFrame>,
    pub controls: HostControls,
}

/// What the viewer controls on the host.
pub(crate) struct HostControls {
    pub input_tx: mpsc::Sender<Message>,
    pub force_keyframe: Arc<AtomicBool>,
    pub target_bitrate: Arc<AtomicU32>,
    pub max_bitrate: u32,
    pub video: SettingsLink,
}

/// The host's side of a session without sockets or a clock of its own.
pub(super) struct HostSession {
    stream: StreamEngine,
    controls: HostControls,
    inputs: NativeInputReceiver,
    rate: Rate,
    video: VideoSender,
    repair_until: Option<Instant>,
    urgent: Vec<Frame>,
    retransmits: VecDeque<VideoFrag>,
    fresh: VecDeque<Frame>,
    burst_start: Instant,
    burst_sent: usize,
}

impl HostSession {
    pub(super) fn new(now: Instant, stream: StreamEngine, controls: HostControls) -> Self {
        Self {
            stream,
            inputs: NativeInputReceiver::default(),
            rate: Rate::new(now, controls.max_bitrate),
            controls,
            video: VideoSender::default(),
            repair_until: None,
            urgent: Vec::new(),
            retransmits: VecDeque::new(),
            fresh: VecDeque::new(),
            burst_start: now,
            burst_sent: 0,
        }
    }

    pub(super) fn on_frame(&mut self, frame: Frame, now: Instant) {
        match frame {
            Frame::Input(input) => {
                if let Some((ack_order, echo_ts_us)) = self.inputs.on_frame(input) {
                    self.urgent.push(Frame::InputAck {
                        ack_order,
                        echo_ts_us,
                    });
                }
            }
            Frame::VideoNack(seqs) => {
                self.repair_until = Some(now + REPAIR_WINDOW);
                let room = MAX_RETRANSMITS.saturating_sub(self.retransmits.len());
                self.retransmits
                    .extend(self.video.retransmit(&seqs).into_iter().take(room));
            }
            Frame::VideoPli { .. } => {
                self.controls.force_keyframe.store(true, Ordering::Relaxed);
            }
            Frame::VideoAck {
                highest_seq,
                total_lost,
                rtt_us,
                ..
            } => {
                let rtt_ms = (rtt_us > 0).then_some(rtt_us / 1000);
                let target = self
                    .rate
                    .feedback_stats(now, highest_seq, total_lost, rtt_ms);
                self.controls
                    .target_bitrate
                    .store(target, Ordering::Relaxed);
            }
            Frame::VideoSettings(wanted) => self.on_settings(wanted),
            Frame::StreamData(data) => self.stream.on_data(data, now),
            Frame::StreamAck(ack) => self.stream.on_ack(ack, now),
            _ => {}
        }
    }

    fn on_settings(&mut self, wanted: VideoSettings) {
        if self.controls.video.ask(wanted) {
            let limit = wanted
                .mbps
                .map_or(self.controls.max_bitrate, |mbps| mbps * 1_000_000);
            self.controls
                .target_bitrate
                .store(self.rate.set_limit(limit), Ordering::Relaxed);
        }
    }

    /// Whether the previous picture is on its way and the next one may be queued.
    fn wants_video(&self) -> bool {
        self.fresh.is_empty()
    }

    pub(super) fn on_encoded(&mut self, data: Bytes, now: Instant, now_us: u64) {
        let repairing = self.repair_until.is_some_and(|until| now < until);
        let (frags, fecs) = self.video.packetize(data, now_us, repairing);
        let mut fecs = fecs.into_iter();
        // Parity follows the group it protects.
        for group in frags.chunks(usize::from(MAX_FEC_GROUP)) {
            self.fresh
                .extend(group.iter().cloned().map(Frame::VideoFrag));
            self.fresh.extend(fecs.next().map(Frame::VideoFec));
        }
    }

    /// Move events to the input queue while it has room. The rest stay in order.
    fn hand_over_input(&mut self, now: Instant) {
        while let Ok(slot) = self.controls.input_tx.try_reserve()
            && let Some(event) = self.inputs.pop(now)
        {
            slot.send(Message::Ordered(event));
        }
    }

    fn next_video(&mut self) -> Option<Frame> {
        self.retransmits
            .pop_front()
            .map(Frame::VideoFrag)
            .or_else(|| self.fresh.pop_front())
    }

    fn video_waits(&self) -> bool {
        !self.retransmits.is_empty() || !self.fresh.is_empty()
    }

    /// Frames to send now: acknowledgements at once, then video in bursts with repairs
    /// first, and files only when neither is left waiting.
    pub(super) fn poll(&mut self, now: Instant) -> Vec<Frame> {
        self.hand_over_input(now);
        let mut out = std::mem::take(&mut self.urgent);
        let report = &mut self.controls.video.report;
        if report.has_changed().unwrap_or(false) {
            out.push(Frame::VideoReport(report.borrow_and_update().clone()));
        }
        if now >= self.burst_start + BURST_GAP {
            self.burst_start = now;
            self.burst_sent = 0;
        }
        while self.burst_sent < BURST_PACKETS
            && let Some(frame) = self.next_video()
        {
            out.push(frame);
            self.burst_sent += 1;
        }
        if !self.video_waits() {
            out.extend(self.stream.poll_send(now, STREAM_BATCH));
        }
        out
    }

    pub(super) fn deadline(&self, now: Instant) -> Option<Instant> {
        let output = if self.video_waits() {
            Some(self.burst_start + BURST_GAP)
        } else {
            self.stream.next_deadline(now)
        };
        [output, self.inputs.next_deadline()]
            .into_iter()
            .flatten()
            .min()
    }
}

async fn has_room(queue: &mpsc::Sender<Message>) -> bool {
    queue.reserve().await.is_ok()
}

pub(crate) async fn run_host(
    signal: Signal,
    start: StartNative,
    stream: StreamEngine,
    mut hooks: HostNativeHooks,
) -> Result<()> {
    let mut transport = TransportIo::establish(Role::Host, signal, start).await?;
    let mut session = HostSession::new(Instant::now(), stream, hooks.controls);
    let stream_drained = session.stream.window_notifier();
    let mut report = session.controls.video.report.clone();
    let mut ready_tx = Some(hooks.ready_tx);
    let mut stream_open = true;

    loop {
        let now = Instant::now();
        let ready = transport.is_ready();
        let mut wake = transport.deadline();
        if ready {
            for frame in session.poll(now) {
                transport.send(&frame).await?;
            }
            if let Some(due) = session.deadline(now) {
                wake = wake.min(due);
            }
        }

        let input_queue_full = session.controls.input_tx.capacity() == 0;
        let event = tokio::select! {
            biased;
            incoming = transport.recv() => transport.process(incoming, Instant::now()).await?,
            encoded = hooks.encoded_rx.recv(), if ready && session.wants_video() => match encoded {
                Some(frame) => {
                    let now = Instant::now();
                    session.on_encoded(frame.data, now, transport.now_us(now));
                    TransportEvent::Idle
                }
                None => TransportEvent::Closed,
            },
            Ok(()) = report.changed(), if ready => TransportEvent::Idle,
            // Input that found the queue full moves on as soon as there is room.
            true = has_room(&session.controls.input_tx), if input_queue_full => TransportEvent::Idle,
            packet = session.stream.app_outbound_mut().recv(), if ready && stream_open => {
                match packet {
                    Some(packet) => session.stream.accept_app_packet(packet),
                    None => stream_open = false,
                }
                TransportEvent::Idle
            }
            _ = stream_drained.notified(), if ready => {
                session.stream.on_app_drained();
                TransportEvent::Idle
            }
            _ = tokio::time::sleep_until(wake.into()) => transport.poll(Instant::now()).await?,
        };
        match event {
            TransportEvent::Idle | TransportEvent::Rtt(_) => {}
            TransportEvent::Ready { .. } => {
                if let Some(ready) = ready_tx.take() {
                    let _ = ready.send(());
                }
            }
            TransportEvent::Frame(frame) => session.on_frame(frame, Instant::now()),
            TransportEvent::Closed => {
                session.stream.close();
                return Ok(());
            }
        }
    }
}
