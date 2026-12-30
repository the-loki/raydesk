use crate::{
    api::{Machine, Server, default_inbox_dir},
    codec::{Acceleration, Encoder, VideoFormat},
    input_wire::{self, InboundFrame, Message, Sequence},
    native::{self, BURST_GAP, BURST_PACKETS, EncodedFrame, HostControls, HostNativeHooks},
    peer::{self, Peer, RemoteOffer},
    platform::{self, Capture, Controls},
    rate::{CapturePlan, CaptureScheduler, EncodeOutcome, Rate},
    signal::{Signal, StartNative, StartSession, StartWebRtc},
    transfer::wire::Wire,
};
use anyhow::{Context, Result, bail};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};
use webrtc::{
    data_channel::RTCDataChannel,
    rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication,
    rtcp::receiver_report::ReceiverReport,
    rtp::{self, extension::HeaderExtension, packetizer::Packetizer},
    rtp_transceiver::rtp_sender::RTCRtpSender,
    track::track_local::track_local_static_rtp::TrackLocalStaticRTP,
};

const REFRESH_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Clone)]
pub struct HostOptions {
    pub unattended: bool,
    pub fps: u32,
    pub mbps: u32,
    pub cpu: bool,
    pub inbox: PathBuf,
}

impl Default for HostOptions {
    fn default() -> Self {
        Self {
            unattended: false,
            fps: 60,
            mbps: 15,
            cpu: false,
            inbox: default_inbox_dir(),
        }
    }
}

impl HostOptions {
    fn max_bitrate(&self) -> u32 {
        self.mbps.clamp(1, 100) * 1_000_000
    }
}

#[derive(Debug)]
pub enum HostEvent {
    Ready,
    Request {
        user: String,
        reply: oneshot::Sender<bool>,
    },
    Active(String),
    FileReceived {
        name: String,
        bytes: u64,
        path: PathBuf,
    },
}

pub async fn serve_once(
    machine: &Machine,
    options: HostOptions,
    events: mpsc::UnboundedSender<HostEvent>,
) -> Result<()> {
    let server = Server::new(&machine.server)?;
    let mut link = Signal::connect_host(&server, &machine.enrollment.token).await?;
    link.wait_host_ready().await?;
    // By the time we re-register, both the capture worker and the previous
    // media connection have had a chance to release their large buffers.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    tokio::task::spawn_blocking(raydesk_shared::release_idle_memory).await?;
    events
        .send(HostEvent::Ready)
        .ok()
        .context("本地窗口已关闭")?;
    let user = link.wait_host_request().await?;
    let start = if options.unattended {
        link.accept_unattended().await?
    } else {
        let (reply, rx) = oneshot::channel();
        events
            .send(HostEvent::Request {
                user: user.clone(),
                reply,
            })
            .ok()
            .context("本地窗口已关闭")?;
        let Some(start) = link.resolve_host_consent(rx).await? else {
            return Ok(());
        };
        start
    };
    let host = Host {
        machine,
        options,
        events,
        user,
    };
    match start {
        StartSession::Native(start) => host.serve_native(link, start).await,
        StartSession::WebRtc(start) => host.serve_webrtc(link, start).await,
    }
}

/// An accepted session on this machine.
struct Host<'a> {
    machine: &'a Machine,
    options: HostOptions,
    events: mpsc::UnboundedSender<HostEvent>,
    user: String,
}

impl Host<'_> {
    /// Open the desktop once the transport is ready, then apply input, exchange files and
    /// deliver video until any part ends. Nothing here depends on the kind of transport.
    async fn share<V: Future<Output = Result<()>>>(
        &self,
        transport: impl Future<Output = Result<()>>,
        ready: oneshot::Receiver<()>,
        input: mpsc::Receiver<Message>,
        wire: impl Future<Output = Result<Wire>> + Send + 'static,
        video: impl FnOnce(Box<dyn Capture>, std::sync::mpsc::Receiver<Instant>) -> V,
    ) -> Result<()> {
        let run = async {
            ready.await?;
            let remember = self
                .options
                .unattended
                .then_some(self.machine.enrollment.token.as_str());
            let desktop = platform::start(remember, self.options.fps).await?;
            self.events
                .send(HostEvent::Active(self.user.clone()))
                .ok()
                .context("本地窗口已关闭")?;

            let stop = CancellationToken::new();
            let _release = stop.clone().drop_guard();
            let (redraw, wake) = std::sync::mpsc::sync_channel(1);
            let controls = desktop.input;
            let mut inputs =
                tokio::task::spawn_blocking(move || apply_input(controls, input, stop, redraw));

            let inbox = self.options.inbox.clone();
            let events = self.events.clone();
            let files = AbortOnDropHandle::new(tokio::spawn(async move {
                wire.await?
                    .serve(inbox, desktop.clipboard, move |received| {
                        let _ = events.send(HostEvent::FileReceived {
                            name: received.name,
                            bytes: received.bytes,
                            path: received.path,
                        });
                    })
                    .await
            }));

            tokio::select! {
                result = &mut inputs => result?,
                result = video(desktop.capture, wake) => result,
                result = files => result?,
            }
        };
        tokio::select! {
            result = transport => result,
            result = run => result,
            _ = self.events.closed() => Ok(()),
        }
    }

    async fn serve_native(self, link: Signal, start: StartNative) -> Result<()> {
        let (channel, stream) = native::stream_pair();
        let (ready_tx, ready) = oneshot::channel();
        let (encoded_tx, encoded_rx) = mpsc::channel(1);
        let (input_tx, input) = mpsc::channel(256);
        let max_bitrate = self.options.max_bitrate();
        let force_keyframe = Arc::new(AtomicBool::new(true));
        let target_bitrate = Arc::new(AtomicU32::new(Rate::initial(max_bitrate)));
        let hooks = HostNativeHooks {
            ready_tx,
            encoded_rx,
            controls: HostControls {
                input_tx,
                force_keyframe: force_keyframe.clone(),
                target_bitrate: target_bitrate.clone(),
                max_bitrate,
            },
        };
        let options = self.options.clone();
        self.share(
            native::run_host(link, start, stream, hooks),
            ready,
            input,
            std::future::ready(Ok(Wire::from_channel(channel))),
            |capture, wake| async move {
                tokio::task::spawn_blocking(move || {
                    produce(
                        capture,
                        options,
                        encoded_tx,
                        force_keyframe,
                        wake,
                        target_bitrate,
                        VideoFormat::H264,
                    )
                })
                .await?
            },
        )
        .await
    }

    async fn serve_webrtc(self, mut link: Signal, start: StartWebRtc) -> Result<()> {
        let offer = tokio::time::timeout(Duration::from_secs(30), RemoteOffer::receive(&mut link))
            .await??;
        let format = offer.video()?;
        let mut peer = Peer::new(start, &link, format).await?;
        let track = Arc::new(TrackLocalStaticRTP::new(
            peer::video_codec(format),
            "screen".into(),
            "raydesk".into(),
        ));
        let sender = peer.pc.add_track(track.clone()).await?;
        let (input_tx, input) = mpsc::channel(256);
        let (file_tx, mut file_rx) = mpsc::channel(1);
        let (refresh_tx, refresh_rx) = mpsc::channel(1);
        peer.pc.on_data_channel(Box::new(move |dc| {
            let input_tx = input_tx.clone();
            let file_tx = file_tx.clone();
            let refresh_tx = refresh_tx.clone();
            Box::pin(async move {
                match dc.label() {
                    "files" => {
                        let _ = file_tx.try_send(Wire::open(dc).await);
                    }
                    "pointer" => receive_input(dc, true, input_tx, refresh_tx),
                    "control" => receive_input(dc, false, input_tx, refresh_tx),
                    _ => {}
                }
            })
        }));
        tokio::time::timeout(Duration::from_secs(30), peer.answer(&mut link, offer)).await??;
        let (connected, ready) = oneshot::channel();
        let options = self.options.clone();
        self.share(
            peer.monitor(&mut link, connected),
            ready,
            input,
            async move { file_rx.recv().await.context("文件通道已关闭") },
            |capture, wake| {
                stream_webrtc(capture, options, track, sender, wake, refresh_rx, format)
            },
        )
        .await
    }
}

fn apply_input(
    mut controls: Controls,
    mut input: mpsc::Receiver<Message>,
    stop: CancellationToken,
    redraw: std::sync::mpsc::SyncSender<Instant>,
) -> Result<()> {
    let runtime = tokio::runtime::Handle::current();
    let mut sequence = Sequence::default();
    while let Some(message) = runtime.block_on(async {
        tokio::select! {
            biased;
            _ = stop.cancelled() => None,
            message = input.recv() => message,
        }
    }) {
        sequence.accept(message);
        while let Some(event) = sequence.pop() {
            if controls.apply(event)? {
                let _ = redraw.try_send(Instant::now());
            }
        }
    }
    Ok(())
}

fn receive_input(
    dc: Arc<RTCDataChannel>,
    pointer: bool,
    input: mpsc::Sender<Message>,
    refresh: mpsc::Sender<()>,
) {
    let reply = Arc::downgrade(&dc);
    dc.on_message(Box::new(move |msg| {
        let (message, ack) = match input_wire::decode_frame(pointer, msg.is_string, &msg.data) {
            Some(InboundFrame::Event { message, ack }) => (message, ack),
            Some(InboundFrame::RefreshVideo) => {
                let _ = refresh.try_send(());
                return Box::pin(async {});
            }
            None => return Box::pin(async {}),
        };
        let input = input.clone();
        let reply = reply.clone();
        Box::pin(async move {
            if !pointer {
                let _ = input.send(message).await;
            } else if input.try_send(message).is_ok()
                && let Some(ack) = ack
                && let Some(reply) = reply.upgrade()
                && reply.buffered_amount().await <= input_wire::POINTER_BUFFER_LIMIT
            {
                let _ = reply.send_text(ack).await;
            }
        })
    }));
}

async fn stream_webrtc(
    capture: Box<dyn Capture>,
    options: HostOptions,
    track: Arc<TrackLocalStaticRTP>,
    sender: Arc<RTCRtpSender>,
    wake: std::sync::mpsc::Receiver<Instant>,
    mut refresh: mpsc::Receiver<()>,
    format: VideoFormat,
) -> Result<()> {
    let mut next_refresh = Instant::now();
    let codec = peer::video_codec(format);
    let mut packets = rtp::packetizer::new_packetizer(
        1200,
        0,
        0,
        codec.payloader_for_codec()?,
        Box::new(rtp::sequence::new_random_sequencer()),
        codec.clock_rate,
    );
    let keyframe = Arc::new(AtomicBool::new(true));
    let force = keyframe.clone();
    let (tx, mut rx) = mpsc::channel(1);
    let max_bitrate = options.max_bitrate();
    let mut rate = Rate::new(Instant::now(), max_bitrate);
    let target = Arc::new(AtomicU32::new(Rate::initial(max_bitrate)));
    let bitrate = target.clone();
    let mut worker = tokio::task::spawn_blocking(move || {
        produce(capture, options, tx, force, wake, bitrate, format)
    });
    loop {
        tokio::select! {
            result=&mut worker=>return result?,
            Some(())=refresh.recv()=>{
                let now = Instant::now();
                if now >= next_refresh {
                    next_refresh = now + REFRESH_INTERVAL;
                    keyframe.store(true, Ordering::Relaxed);
                }
            }
            incoming=sender.read_rtcp()=>{
                let (packets,_)=incoming?;
                for p in &packets {
                    if let Some(rr)=p.as_any().downcast_ref::<ReceiverReport>()
                        && let Some(report)=rr.reports.first() {
                        target.store(rate.feedback(Instant::now(), report),Ordering::Relaxed);
                    }
                }
                if packets.iter().any(|p|p.as_any().is::<PictureLossIndication>()) {
                    keyframe.store(true,Ordering::Relaxed);
                }
            },
            Some(sample)=rx.recv()=>{
                if track.all_binding_paused().await {
                    keyframe.store(true,Ordering::Relaxed);
                    continue;
                }
                // Timestamp this picture at capture time, including gaps between repaints.
                packets.skip_samples((sample.duration.as_secs_f64()*f64::from(codec.clock_rate)).round() as u32);
                let picture = packets.packetize(&sample.data, 0)?;
                // A large picture must not overrun the receive buffer of a relay.
                let paced = picture.len() > BURST_PACKETS
                    && peer::uses_relay(sender.transport().ice_transport())
                        .await
                        .unwrap_or(true);
                let mut next_burst = Instant::now();
                for burst in picture.chunks(BURST_PACKETS) {
                    if paced && next_burst > Instant::now() {
                        tokio::time::sleep_until(next_burst.into()).await;
                    }
                    next_burst = Instant::now() + BURST_GAP;
                    for packet in burst {
                        track
                            .write_rtp_with_extensions(
                                packet,
                                &[HeaderExtension::PlayoutDelay(Default::default())],
                            )
                            .await?;
                    }
                }
            }
        }
    }
}

fn produce(
    mut capture: Box<dyn Capture>,
    options: HostOptions,
    tx: mpsc::Sender<EncodedFrame>,
    force: Arc<AtomicBool>,
    wake: std::sync::mpsc::Receiver<Instant>,
    target: Arc<AtomicU32>,
    format: VideoFormat,
) -> Result<()> {
    let mut start = Instant::now();
    let mut scheduler = CaptureScheduler::new(
        start,
        options.fps,
        options.mbps,
        target.load(Ordering::Relaxed),
    )?;
    let mut encoder: Option<Encoder> = None;
    let mut samples = 0;
    let (mut read, mut updates) = (0u32, 0u32);
    let mut encoded = 0u64;
    let (mut grab, mut codec) = (Duration::ZERO, Duration::ZERO);
    let runtime = tokio::runtime::Handle::current();
    while !tx.is_closed() {
        let wait = scheduler.wait_duration(Instant::now());
        if let Ok(input) = wake.recv_timeout(wait) {
            let before = scheduler.borrow_for_input(input);
            std::thread::sleep(before.saturating_duration_since(Instant::now()));
        }
        let Ok(slot) = runtime.block_on(tx.reserve()) else {
            break;
        };
        let now = Instant::now();
        let timeout = scheduler.begin_capture(now);
        let raw = capture.frame_timeout(timeout)?;
        read += u32::from(raw.is_some());
        let grabbed = Instant::now();
        if raw.is_none() && !scheduler.has_picture() {
            if start.elapsed() > Duration::from_secs(10) {
                bail!("桌面未返回画面")
            }
            continue;
        }
        let desired = target.load(Ordering::Relaxed);
        let forced = force.swap(false, Ordering::Relaxed);
        let (data, keyframe, ticket) = match scheduler.plan(now, raw, desired, forced) {
            CapturePlan::WaitInitialPicture | CapturePlan::Idle => {
                continue;
            }
            CapturePlan::Refresh { keyframe, ticket } => {
                let Some(enc) = encoder.as_mut() else {
                    continue;
                };
                (enc.refresh(keyframe)?, keyframe, ticket)
            }
            CapturePlan::Encode {
                picture,
                bitrate,
                bitrate_changed,
                mut keyframe,
                ticket,
            } => {
                updates += u32::from(ticket.changed);
                if bitrate_changed
                    && let Some(enc) = encoder.as_mut()
                    && !enc.bitrate(bitrate)
                {
                    encoder = None;
                }
                if encoder
                    .as_ref()
                    .is_none_or(|e| e.size() != (picture.width, picture.height))
                {
                    let acc = if options.cpu {
                        Acceleration::Software
                    } else {
                        Acceleration::Auto
                    };
                    let enc = Encoder::reopen(
                        &mut encoder,
                        (picture.width, picture.height),
                        options.fps,
                        bitrate,
                        acc,
                        format,
                    )?;
                    eprintln!(
                        "{} {} {}x{} {}fps",
                        format.name(),
                        enc.backend,
                        picture.width,
                        picture.height,
                        options.fps
                    );
                    keyframe = true;
                }
                let enc = encoder.as_mut().unwrap();
                (enc.encode(&picture, keyframe)?, keyframe, ticket)
            }
        };
        match scheduler.complete_encode(now, ticket, keyframe, data.len()) {
            EncodeOutcome::Skipped { retry_keyframe } => {
                if retry_keyframe {
                    force.store(true, Ordering::Relaxed);
                }
                continue;
            }
            EncodeOutcome::Ready { duration } => {
                encoded += data.len() as u64;
                slot.send(EncodedFrame { data, duration });
            }
        }
        samples += 1;
        grab += grabbed - now;
        codec += grabbed.elapsed();
        if start.elapsed() >= Duration::from_secs(5) {
            let elapsed = start.elapsed().as_secs_f64();
            let overwritten = capture.take_overwritten();
            eprintln!(
                "fps={:.1} capture={:.2}ms encode={:.2}ms video={:.2}Mbit/s received={:.1} changed={:.1} overwritten={:.1}",
                samples as f64 / elapsed,
                (grab / samples).as_secs_f64() * 1000.,
                (codec / samples).as_secs_f64() * 1000.,
                encoded as f64 * 8e-6 / elapsed,
                (read + overwritten) as f64 / elapsed,
                updates as f64 / elapsed,
                overwritten as f64 / elapsed,
            );
            start = Instant::now();
            encoded = 0;
            (read, updates) = (0, 0);
            (samples, grab, codec) = (0, Duration::ZERO, Duration::ZERO);
        }
    }
    Ok(())
}
