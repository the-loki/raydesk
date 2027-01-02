use super::{
    crypto::Role,
    input::NativeInputReceiver,
    parity,
    stream::StreamEngine,
    transport::{TransportEvent, TransportIo},
    video::{VideoSender, protect},
    wire::{Frame, VideoFrag},
};
use crate::{
    gamepads::{GamepadLink, Rumble},
    input_wire::Message,
    signal::{Signal, StartNative},
    sound::Packet,
    steering::Steering,
    video_settings::VideoReport,
};
use anyhow::Result;
use bytes::Bytes;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot, watch};

/// Video leaves in bursts that fit the receive buffer of an ordinary UDP socket.
pub(crate) const BURST_PACKETS: usize = 32;
pub(crate) const BURST_GAP: Duration = Duration::from_millis(1);
/// What may leave at once on a link that was full a short time ago.
const SMALL_BURST: f64 = 6.;
const PACKET_BITS: f64 = 1200. * 8.;
const MAX_RETRANSMITS: usize = 128;
/// The loss is an average over about so many fragments.
const LOSS_WINDOW: f64 = 2000.;
/// Pictures carry parity when a larger part of the fragments gets lost.
const RARE_LOSS: f64 = 0.0002;
const COPY_DELAY: Duration = Duration::from_millis(50);
const STREAM_BATCH: usize = 8;

pub(crate) struct EncodedFrame {
    pub data: Bytes,
    pub duration: Duration,
}

pub(crate) struct HostNativeHooks {
    pub ready_tx: oneshot::Sender<()>,
    pub encoded_rx: mpsc::Receiver<EncodedFrame>,
    pub input_tx: mpsc::Sender<Message>,
    pub steering: Steering,
    pub gamepads: GamepadLink,
    pub sound_rx: mpsc::Receiver<Packet>,
}

/// Something of which the controller needs the newest state only. It goes out when it changes and
/// once more a little later, as nobody confirms it.
struct News<T> {
    state: watch::Receiver<T>,
    again: Option<Instant>,
}

impl<T: Clone> News<T> {
    fn new(state: watch::Receiver<T>) -> Self {
        Self { state, again: None }
    }

    fn take(&mut self, now: Instant) -> Option<T> {
        let changed = self.state.has_changed().unwrap_or(false);
        let due = changed || self.again.is_some_and(|due| now >= due);
        due.then(|| {
            self.again = changed.then_some(now + COPY_DELAY);
            self.state.borrow_and_update().clone()
        })
    }
}

/// The host's side of a session without sockets or a clock of its own.
pub(super) struct HostSession {
    stream: StreamEngine,
    input_tx: mpsc::Sender<Message>,
    steering: Steering,
    gamepads: GamepadLink,
    reports: News<VideoReport>,
    rumble: News<Rumble>,
    inputs: NativeInputReceiver,
    video: VideoSender,
    /// The part of the fragments that the controller misses.
    loss: f64,
    /// Asking again for lost packets would take so long that one sees it.
    pub(super) far: bool,
    urgent: Vec<Frame>,
    retransmits: VecDeque<VideoFrag>,
    fresh: VecDeque<Frame>,
    burst_start: Instant,
    /// The video packets that may leave now.
    budget: f64,
}

impl HostSession {
    pub(super) fn new(
        now: Instant,
        stream: StreamEngine,
        input_tx: mpsc::Sender<Message>,
        steering: Steering,
        gamepads: GamepadLink,
    ) -> Self {
        Self {
            stream,
            input_tx,
            reports: News::new(steering.reports()),
            rumble: News::new(gamepads.rumble.clone()),
            gamepads,
            steering,
            inputs: NativeInputReceiver::default(),
            video: VideoSender::default(),
            loss: 0.,
            far: false,
            urgent: Vec::new(),
            retransmits: VecDeque::new(),
            fresh: VecDeque::new(),
            burst_start: now,
            budget: BURST_PACKETS as f64,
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
                self.loss = (self.loss + seqs.len() as f64 / LOSS_WINDOW).min(0.5);
                let room = MAX_RETRANSMITS.saturating_sub(self.retransmits.len());
                self.retransmits
                    .extend(self.video.retransmit(&seqs).into_iter().take(room));
            }
            Frame::VideoPli { .. } => self.steering.ask_keyframe(),
            Frame::VideoAck {
                highest_seq,
                total_lost,
                rtt_us,
                ..
            } => {
                let rtt_ms = (rtt_us > 0).then_some(rtt_us / 1000);
                self.steering.feedback(now, highest_seq, total_lost, rtt_ms);
            }
            Frame::VideoSettings(wanted) => self.steering.ask(wanted),
            Frame::Gamepads(state) => self.gamepads.take(state),
            Frame::StreamData(data) => self.stream.on_data(data, now),
            Frame::StreamAck(ack) => self.stream.on_ack(ack, now),
            _ => {}
        }
    }

    /// A piece of sound is small and worth nothing later, so it goes before the picture.
    pub(super) fn on_sound(&mut self, packet: Packet) {
        self.urgent.push(Frame::Sound(packet));
    }

    /// Whether the previous picture is on its way and the next one may be queued.
    fn wants_video(&self) -> bool {
        self.fresh.is_empty()
    }

    pub(super) fn on_encoded(&mut self, data: Bytes, now_us: u64) {
        let loss = self.loss.max(if self.far { RARE_LOSS } else { 0. });
        let frags = self.video.packetize(data, now_us);
        self.loss *= 1. - (frags.len() as f64 / LOSS_WINDOW).min(1.);
        // Parity follows the group it protects.
        for group in frags.chunks(parity::GROUP) {
            self.fresh
                .extend(group.iter().cloned().map(Frame::VideoFrag));
            if loss >= RARE_LOSS {
                self.fresh
                    .extend(protect(group, loss).map(Frame::VideoParity));
            }
        }
    }

    /// Move events to the input queue while it has room. The rest stay in order.
    fn hand_over_input(&mut self, now: Instant) {
        while let Ok(slot) = self.input_tx.try_reserve()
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
        out.extend(self.rumble.take(now).map(Frame::Rumble));
        out.extend(self.reports.take(now).map(Frame::VideoReport));
        if let Some(bits) = self.steering.pace(now) {
            let more = (now - self.burst_start).as_secs_f64() * f64::from(bits) / PACKET_BITS;
            self.budget = (self.budget + more).min(SMALL_BURST);
            self.burst_start = now;
        } else if now >= self.burst_start + BURST_GAP {
            self.budget = BURST_PACKETS as f64;
            self.burst_start = now;
        }
        while self.budget >= 1.
            && let Some(frame) = self.next_video()
        {
            out.push(frame);
            self.budget -= 1.;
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
        let inputs = self.inputs.next_deadline();
        [output, self.reports.again, self.rumble.again, inputs]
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
    let mut session = HostSession::new(
        Instant::now(),
        stream,
        hooks.input_tx,
        hooks.steering,
        hooks.gamepads,
    );
    let mut reports = session.reports.state.clone();
    let mut rumble = session.rumble.state.clone();
    let mut ready_tx = Some(hooks.ready_tx);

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

        let input_queue_full = session.input_tx.capacity() == 0;
        let event = tokio::select! {
            biased;
            incoming = transport.recv() => transport.process(incoming, Instant::now()).await?,
            encoded = hooks.encoded_rx.recv(), if ready && session.wants_video() => match encoded {
                Some(frame) => {
                    let now = Instant::now();
                    session.far = transport.is_far();
                    session.on_encoded(frame.data, transport.now_us(now));
                    TransportEvent::Idle
                }
                None => TransportEvent::Closed,
            },
            Some(packet) = hooks.sound_rx.recv(), if ready => {
                session.on_sound(packet);
                TransportEvent::Idle
            }
            Ok(()) = reports.changed(), if ready => TransportEvent::Idle,
            Ok(()) = rumble.changed(), if ready => TransportEvent::Idle,
            // Input that found the queue full moves on as soon as there is room.
            true = has_room(&session.input_tx), if input_queue_full => TransportEvent::Idle,
            () = session.stream.serve_app(), if ready => TransportEvent::Idle,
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
            TransportEvent::Closed => return Ok(()),
        }
    }
}
