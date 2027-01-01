use super::{
    crypto::Role,
    input::NativeInputSender,
    stream::StreamEngine,
    transport::{TransportEvent, TransportIo},
    video::{AssemblerStep, NativeVideoAssembler},
    wire::Frame,
};
use crate::{
    platform::Input,
    signal::{Signal, StartNative},
    video_settings::{VideoReport, VideoSettings},
};
use anyhow::Result;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch};

const VIDEO_ACK_INTERVAL: Duration = Duration::from_millis(125);
const STREAM_BATCH: usize = 8;
const SETTINGS_RETRY: Duration = Duration::from_millis(250);

pub(crate) struct ViewerSessionIo {
    pub input_rx: mpsc::Receiver<Input>,
    pub decode_loss_rx: mpsc::Receiver<()>,
    pub settings: watch::Receiver<VideoSettings>,
    pub on_ready: Box<dyn FnMut(bool) + Send>,
    pub sinks: ViewerSinks,
}

/// Where a session delivers what it receives.
pub(crate) struct ViewerSinks {
    pub frame_tx: mpsc::Sender<(Vec<u8>, Instant)>,
    pub wire_bytes: Arc<AtomicU64>,
    /// The microseconds that the packets of all frames took to arrive.
    pub spread_us: Arc<AtomicU64>,
    pub on_rtt: Box<dyn FnMut(f32) + Send>,
    pub on_report: Box<dyn FnMut(VideoReport) + Send>,
}

/// The viewer's side of a session without sockets or a clock of its own.
pub(super) struct ViewerSession {
    stream: StreamEngine,
    sinks: ViewerSinks,
    assembler: NativeVideoAssembler,
    inputs: NativeInputSender,
    urgent: Vec<Frame>,
    rtt: Option<Duration>,
    next_video_ack: Instant,
    wanted: VideoSettings,
    /// The settings that the host follows. Older hosts never tell.
    in_force: Option<u32>,
    next_ask: Instant,
}

impl ViewerSession {
    pub(super) fn new(now: Instant, stream: StreamEngine, sinks: ViewerSinks) -> Self {
        Self {
            stream,
            sinks,
            assembler: NativeVideoAssembler::default(),
            inputs: NativeInputSender::default(),
            urgent: Vec::new(),
            rtt: None,
            next_video_ack: now + VIDEO_ACK_INTERVAL,
            wanted: VideoSettings::default(),
            in_force: None,
            next_ask: now,
        }
    }

    pub(super) fn set_video(&mut self, wanted: VideoSettings, now: Instant) {
        self.wanted = wanted;
        self.next_ask = now;
    }

    /// Whether the host has settings, but not yet the ones that are wanted.
    fn asks(&self) -> bool {
        self.in_force
            .is_some_and(|revision| revision < self.wanted.revision)
    }

    /// Take a round trip of a ping or an acknowledged input. Each one counts for a single
    /// feedback report, and the lowest of several ignores a datagram delayed by chance.
    pub(super) fn on_rtt(&mut self, rtt: Duration) {
        (self.sinks.on_rtt)(rtt.as_secs_f32() * 1000.0);
        self.rtt = Some(self.rtt.map_or(rtt, |lowest| lowest.min(rtt)));
    }

    pub(super) fn on_frame(&mut self, frame: Frame, now: Instant, now_us: u64) {
        match frame {
            Frame::VideoFrag(frag) => {
                let step = self.assembler.push_frag(frag, now);
                self.show(step, now);
            }
            Frame::VideoFec(fec) => {
                let step = self.assembler.push_fec(fec, now);
                self.show(step, now);
            }
            Frame::InputAck {
                ack_order,
                echo_ts_us,
            } => {
                if let Some(rtt) = self.inputs.on_ack(ack_order, echo_ts_us, now_us) {
                    self.on_rtt(rtt);
                }
            }
            Frame::VideoReport(report) => {
                if let Some(report) = report.checked() {
                    self.in_force = Some(report.revision);
                    (self.sinks.on_report)(report);
                }
            }
            Frame::StreamData(data) => self.stream.on_data(data, now),
            Frame::StreamAck(ack) => self.stream.on_ack(ack, now),
            _ => {}
        }
    }

    fn show(&mut self, step: AssemblerStep, now: Instant) {
        self.sinks
            .wire_bytes
            .fetch_add(step.wire_bytes, Ordering::Relaxed);
        self.sinks
            .spread_us
            .fetch_add(step.spread.as_micros() as u64, Ordering::Relaxed);
        if !step.nack.is_empty() {
            self.urgent.push(Frame::VideoNack(step.nack));
        }
        let mut need_pli = step.send_pli;
        for unit in step.frames {
            if self.sinks.frame_tx.try_send((unit, now)).is_err() {
                need_pli |= self.assembler.request_keyframe(now);
            }
        }
        if need_pli {
            self.ask_for_keyframe();
        }
    }

    fn on_decode_loss(&mut self, now: Instant) {
        if self.assembler.request_keyframe(now) {
            self.ask_for_keyframe();
        }
    }

    fn ask_for_keyframe(&mut self) {
        self.urgent.push(Frame::VideoPli {
            last_good_frame_id: self.assembler.last_good_frame_id(),
        });
    }

    /// Frames to send now: input and repair requests, then video feedback, then files.
    pub(super) fn poll(&mut self, now: Instant, now_us: u64) -> Vec<Frame> {
        let late = self.assembler.on_timeout(now);
        self.show(late, now);
        let mut out = std::mem::take(&mut self.urgent);
        out.extend(self.inputs.poll(now, now_us).into_iter().map(Frame::Input));
        if self.asks() && now >= self.next_ask {
            self.next_ask = now + SETTINGS_RETRY;
            out.push(Frame::VideoSettings(self.wanted));
        }
        if now >= self.next_video_ack {
            self.next_video_ack = now + VIDEO_ACK_INTERVAL;
            if let Some(stats) = self.assembler.take_ack_stats(now) {
                out.push(Frame::VideoAck {
                    highest_seq: stats.highest_seq,
                    total_lost: stats.total_lost,
                    rtt_us: self
                        .rtt
                        .take()
                        .map_or(0, |rtt| rtt.as_micros().max(1) as u32),
                    recv_rate_kbps: stats.recv_rate_kbps,
                });
            }
        }
        out.extend(self.stream.poll_send(now, STREAM_BATCH));
        out
    }

    pub(super) fn deadline(&self, now: Instant) -> Instant {
        [
            self.assembler.deadline(),
            self.inputs.next_deadline(),
            self.stream.next_deadline(now),
            self.asks().then_some(self.next_ask),
        ]
        .into_iter()
        .flatten()
        .fold(self.next_video_ack, Instant::min)
    }
}

pub(crate) async fn run_viewer(
    signal: Signal,
    start: StartNative,
    stream: StreamEngine,
    mut io: ViewerSessionIo,
) -> Result<()> {
    let mut transport = TransportIo::establish(Role::Viewer, signal, start).await?;
    let mut session = ViewerSession::new(Instant::now(), stream, io.sinks);
    let stream_drained = session.stream.window_notifier();
    let mut loss_open = true;
    let mut stream_open = true;

    loop {
        let now = Instant::now();
        let ready = transport.is_ready();
        let mut wake = transport.deadline();
        if ready {
            for frame in session.poll(now, transport.now_us(now)) {
                transport.send(&frame).await?;
            }
            wake = wake.min(session.deadline(now));
        }

        let event = tokio::select! {
            biased;
            incoming = transport.recv() => transport.process(incoming, Instant::now()).await?,
            input = io.input_rx.recv(), if ready => match input {
                Some(input) => {
                    session.inputs.push(input, Instant::now());
                    TransportEvent::Idle
                }
                None => TransportEvent::Closed,
            },
            lost = io.decode_loss_rx.recv(), if ready && loss_open => {
                match lost {
                    Some(()) => session.on_decode_loss(Instant::now()),
                    None => loss_open = false,
                }
                TransportEvent::Idle
            }
            Ok(()) = io.settings.changed(), if ready => {
                session.set_video(*io.settings.borrow_and_update(), Instant::now());
                TransportEvent::Idle
            }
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
            TransportEvent::Idle => {}
            TransportEvent::Ready { relay, rtt } => {
                (io.on_ready)(relay);
                session.on_rtt(rtt);
            }
            TransportEvent::Rtt(rtt) => session.on_rtt(rtt),
            TransportEvent::Frame(frame) => {
                let now = Instant::now();
                session.on_frame(frame, now, transport.now_us(now));
            }
            TransportEvent::Closed => {
                session.stream.close();
                return Ok(());
            }
        }
    }
}
