use crate::{
    api::{Machine, Server, default_inbox_dir},
    codec::{Acceleration, Encoder, VideoFormat},
    input_wire::{self, InboundFrame, Message, Sequence},
    native::{self, EncodedFrame, HostNativeHooks},
    peer::{self, Peer, RemoteOffer},
    platform::{self, Capture, Input},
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
use webrtc::{
    rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication,
    rtcp::receiver_report::ReceiverReport,
    rtcp::transport_feedbacks::transport_layer_nack::TransportLayerNack,
    rtp::{self, extension::HeaderExtension, packetizer::Packetizer},
    rtp_transceiver::rtp_sender::RTCRtpSender,
    track::track_local::track_local_static_rtp::TrackLocalStaticRTP,
};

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
    match start {
        StartSession::Native(native_start) => {
            serve_native(machine, options, events, link, user, native_start).await
        }
        StartSession::WebRtc(webrtc_start) => {
            serve_webrtc(machine, options, events, link, user, webrtc_start).await
        }
    }
}

async fn serve_native(
    machine: &Machine,
    options: HostOptions,
    events: mpsc::UnboundedSender<HostEvent>,
    link: Signal,
    user: String,
    start: StartNative,
) -> Result<()> {
    let (stream_channel, stream_engine) = native::stream_pair();
    let wire = Wire::from_channel(stream_channel);
    let (ready_tx, ready_rx) = oneshot::channel();
    let (encoded_tx, encoded_rx) = mpsc::channel(1);
    let (input_tx, mut input_rx) = mpsc::channel::<Input>(256);

    let limit = options.mbps.clamp(1, 100) * 1_000_000;
    let initial_bitrate = crate::rate::Rate::new(limit).initial();
    let force_keyframe = Arc::new(AtomicBool::new(true));
    let target_bitrate = Arc::new(AtomicU32::new(initial_bitrate));

    let hooks = HostNativeHooks {
        ready_tx: Some(ready_tx),
        encoded_rx,
        input_tx,
        force_keyframe: force_keyframe.clone(),
        target_bitrate: target_bitrate.clone(),
        max_bitrate: limit,
    };

    let run = async {
        ready_rx.await?;
        let remember = options
            .unattended
            .then_some(machine.enrollment.token.as_str());
        let desktop = platform::start(remember, options.fps).await?;
        events
            .send(HostEvent::Active(user))
            .ok()
            .context("本地窗口已关闭")?;

        let mut controls = desktop.input;
        let stop = tokio_util::sync::CancellationToken::new();
        let _release = stop.clone().drop_guard();
        let (redraw, wake) = std::sync::mpsc::sync_channel(1);
        let mut inputs = tokio::task::spawn_blocking(move || {
            let runtime = tokio::runtime::Handle::current();
            while let Some(event) = runtime.block_on(async {
                tokio::select! {
                    biased;
                    _ = stop.cancelled() => None,
                    ev = input_rx.recv() => ev,
                }
            }) {
                if controls.apply(event)? {
                    let _ = redraw.try_send(Instant::now());
                }
            }
            Ok::<(), anyhow::Error>(())
        });

        let inbox = options.inbox.clone();
        let host_events = events.clone();
        let files = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
            wire.serve(inbox, desktop.clipboard, move |received| {
                let _ = host_events.send(HostEvent::FileReceived {
                    name: received.name,
                    bytes: received.bytes,
                    path: received.path,
                });
            })
            .await
        }));

        let capture = desktop.capture;
        let mut producer = tokio::task::spawn_blocking(move || {
            produce(
                capture,
                options,
                encoded_tx,
                force_keyframe,
                wake,
                target_bitrate,
                VideoFormat::H264,
            )
        });

        tokio::select! {
            result = &mut inputs => result?,
            result = &mut producer => result?,
            result = files => result?,
        }
    };

    tokio::select! {
        result = native::run_host(link, start, stream_engine, hooks) => result,
        result = run => result,
        _ = events.closed() => Ok(()),
    }
}

async fn serve_webrtc(
    machine: &Machine,
    options: HostOptions,
    events: mpsc::UnboundedSender<HostEvent>,
    mut link: Signal,
    user: String,
    start: StartWebRtc,
) -> Result<()> {
    let offer =
        tokio::time::timeout(Duration::from_secs(30), RemoteOffer::receive(&mut link)).await??;
    let format = offer.video()?;
    let mut peer = Peer::new(start, &link, format).await?;
    let track = Arc::new(TrackLocalStaticRTP::new(
        peer::video_codec(format),
        "screen".into(),
        "raydesk".into(),
    ));
    let sender = peer.pc.add_track(track.clone()).await?;
    let (tx, mut input) = mpsc::channel::<Message>(256);
    let (file_tx, mut file_rx) = mpsc::channel(1);
    let (refresh_tx, refresh_rx) = mpsc::channel(1);
    peer.pc.on_data_channel(Box::new(move |dc| {
        let refresh_tx = refresh_tx.clone();
        let tx = tx.clone();
        let file_tx = file_tx.clone();
        Box::pin(async move {
            if dc.label() == "files" {
                let _ = file_tx.try_send(Wire::open(dc).await);
                return;
            }
            let pointer = dc.label() == "pointer";
            if !pointer && dc.label() != "control" {
                return;
            }
            let reply = Arc::downgrade(&dc);
            dc.on_message(Box::new(move |msg| {
                let Some(decoded) = input_wire::decode_frame(pointer, msg.is_string, &msg.data)
                else {
                    return Box::pin(async {});
                };
                match decoded {
                    InboundFrame::RefreshVideo => {
                        let _ = refresh_tx.try_send(());
                        Box::pin(async {})
                    }
                    InboundFrame::Event { message, ack } => {
                        let tx = tx.clone();
                        let reply = reply.clone();
                        Box::pin(async move {
                            if pointer {
                                if tx.try_send(message).is_ok()
                                    && let Some(ack) = ack
                                    && let Some(reply) = reply.upgrade()
                                    && reply.buffered_amount().await
                                        <= input_wire::POINTER_BUFFER_LIMIT
                                {
                                    let _ = reply.send_text(ack).await;
                                }
                            } else {
                                let _ = tx.send(message).await;
                            }
                        })
                    }
                }
            }));
        })
    }));
    tokio::time::timeout(Duration::from_secs(30), peer.answer(&mut link, offer)).await??;
    let (connected, ready) = oneshot::channel();
    let run = async {
        ready.await?;
        let remember = options
            .unattended
            .then_some(machine.enrollment.token.as_str());
        let desktop = platform::start(remember, options.fps).await?;
        events
            .send(HostEvent::Active(user))
            .ok()
            .context("本地窗口已关闭")?;

        let mut controls = desktop.input;
        let stop = tokio_util::sync::CancellationToken::new();
        let _release = stop.clone().drop_guard();
        let (redraw, wake) = std::sync::mpsc::sync_channel(1);
        let mut inputs = tokio::task::spawn_blocking(move || {
            let runtime = tokio::runtime::Handle::current();
            let mut sequence = Sequence::default();
            while let Some(message) = runtime.block_on(async {
                tokio::select! {
                    biased;
                    _=stop.cancelled()=>None,
                    event=input.recv()=>event,
                }
            }) {
                sequence.accept(message);
                while let Some(event) = sequence.pop() {
                    if controls.apply(event)? {
                        let _ = redraw.try_send(Instant::now());
                    }
                }
            }
            Ok::<(), anyhow::Error>(())
        });
        let inbox = options.inbox.clone();
        let host_events = events.clone();
        let files = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
            let wire = file_rx.recv().await.context("文件通道已关闭")?;
            wire.serve(inbox, desktop.clipboard, move |received| {
                let _ = host_events.send(HostEvent::FileReceived {
                    name: received.name,
                    bytes: received.bytes,
                    path: received.path,
                });
            })
            .await
        }));
        let stream = stream_webrtc(
            desktop.capture,
            options,
            track,
            sender,
            wake,
            refresh_rx,
            format,
        );
        tokio::select! {
            result=&mut inputs=>result?,
            result=stream=>result,
            result=files=>result?,
        }
    };
    tokio::select! {
        result=peer.monitor(&mut link,connected)=>result,
        result=run=>result,
        _=events.closed()=>Ok(()),
    }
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
    let mut pacer = crate::rate::SendPacer::default();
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
    let limit = options.mbps.clamp(1, 100) * 1_000_000;
    let mut rate = crate::rate::Rate::new(limit);
    let target = Arc::new(AtomicU32::new(rate.initial()));
    let bitrate = target.clone();
    let mut worker = tokio::task::spawn_blocking(move || {
        produce(capture, options, tx, force, wake, bitrate, format)
    });
    loop {
        tokio::select! {
            result=&mut worker=>return result?,
            Some(())=refresh.recv()=>{
                if pacer.allow_browser_refresh(Instant::now()) {
                    keyframe.store(true, Ordering::Relaxed);
                }
            }
            incoming=sender.read_rtcp()=>{
                let (packets,_)=incoming?;
                for p in &packets {
                    if let Some(rr)=p.as_any().downcast_ref::<ReceiverReport>()
                        && let Some(report)=rr.reports.first() {
                        target.store(rate.feedback(report),Ordering::Relaxed);
                    }
                }
                if packets.iter().any(|p|p.as_any().is::<TransportLayerNack>()) {
                    pacer.on_nack(Instant::now());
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
                let uses_relay = if crate::rate::SendPacer::needs_relay_check(picture.len()) {
                    peer::uses_relay(sender.transport().ice_transport()).await
                } else {
                    None
                };
                let mut bursts = crate::rate::SendPacer::plan_bursts(
                    Instant::now(),
                    picture.len(),
                    false,
                    uses_relay,
                );
                for burst in picture.chunks(crate::rate::BURST_PACKETS) {
                    if let Some(until) = bursts.wait_until(Instant::now()) {
                        tokio::time::sleep_until(until.into()).await;
                    }
                    bursts.mark_batch_started(Instant::now());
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
    let mut scheduler = crate::rate::CaptureScheduler::new(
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
            crate::rate::CapturePlan::WaitInitialPicture | crate::rate::CapturePlan::Idle => {
                continue;
            }
            crate::rate::CapturePlan::Refresh { keyframe, ticket } => {
                let Some(enc) = encoder.as_mut() else {
                    continue;
                };
                (enc.refresh(keyframe)?, keyframe, ticket)
            }
            crate::rate::CapturePlan::Encode {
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
            crate::rate::EncodeOutcome::Skipped { retry_keyframe } => {
                if retry_keyframe {
                    force.store(true, Ordering::Relaxed);
                }
                continue;
            }
            crate::rate::EncodeOutcome::Ready { duration } => {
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
