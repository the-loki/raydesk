use crate::{
    api::{Machine, Server},
    codec::{Acceleration, Captured, Encoder, VideoFormat},
    input_wire::{Message, Sequence, feedback},
    peer::{self, Peer},
    platform::{self, Capture},
    repair,
    signal::Signal,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::json;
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
    data_channel::RTCDataChannel,
    media::Sample,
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
            inbox: dirs::download_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_default()
                .join("Raydesk"),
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
    let token = format!("Bearer {}", machine.enrollment.token);
    let mut link = Signal::connect(&server, "/api/host", "authorization", &token).await?;
    link.expect("ready").await?;
    // By the time we re-register, both the capture worker and the previous
    // media connection have had a chance to release their large buffers.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    tokio::task::spawn_blocking(raydesk_shared::release_idle_memory).await?;
    events
        .send(HostEvent::Ready)
        .ok()
        .context("本地窗口已关闭")?;
    let request = link.expect("request").await?;
    let user = request["user"]
        .as_str()
        .context("缺少主控账号")?
        .to_string();
    if !options.unattended {
        let (reply, rx) = oneshot::channel();
        events
            .send(HostEvent::Request {
                user: user.clone(),
                reply,
            })
            .ok()
            .context("本地窗口已关闭")?;
        let allow = tokio::select! {
            result=rx=>result.unwrap_or(false),
            _=link.incoming.recv()=>false,
        };
        if !allow {
            return Ok(());
        }
    }
    link.outgoing.send(json!({"type":"accept"})).await?;
    let start = link.expect("start").await?;
    let offer = tokio::time::timeout(
        Duration::from_secs(30),
        peer::Remote::receive(&mut link, "offer"),
    )
    .await??;
    let format = offer.video()?;
    let mut peer = Peer::new(start, &link, format, None).await?;
    let track = Arc::new(TrackLocalStaticRTP::new(
        peer::video_codec(format),
        "screen".into(),
        "raydesk".into(),
    ));
    let sender = peer.pc.add_track(track.clone()).await?;
    let (tx, mut input) = mpsc::channel::<Message>(256);
    let recovered = tx.clone();
    let (file_tx, mut file_rx) = mpsc::channel(1);
    let (repair_tx, repair_rx) = mpsc::channel(1);
    let (refresh_tx, refresh_rx) = mpsc::channel(1);
    peer.pc.on_data_channel(Box::new(move |dc| {
        let repair_tx = repair_tx.clone();
        let refresh_tx = refresh_tx.clone();
        let tx = tx.clone();
        let file_tx = file_tx.clone();
        Box::pin(async move {
            if dc.label() == repair::CHANNEL {
                let _ = repair_tx.try_send(dc);
                return;
            }
            if dc.label() == "files" {
                let _ = file_tx.try_send(crate::transfer::wire::Wire::open(dc).await);
                return;
            }
            let pointer = dc.label() == "pointer";
            if !pointer && dc.label() != "control" {
                return;
            }
            let reply = Arc::downgrade(&dc);
            dc.on_message(Box::new(move |msg| {
                if pointer && msg.is_string && msg.data.as_ref() == br#"{"type":"refresh"}"# {
                    let _ = refresh_tx.try_send(());
                    return Box::pin(async {});
                }
                let tx = tx.clone();
                let reply = reply.clone();
                Box::pin(async move {
                    if let Some(event) = Message::parse(pointer, &msg.data) {
                        if pointer {
                            let ack = match &event {
                                Message::Early(copy) => Some(copy.order),
                                _ => None,
                            };
                            if tx.try_send(event).is_ok()
                                && let Some(id) = ack
                                && let Some(reply) = reply.upgrade()
                                && reply.buffered_amount().await <= 8192
                            {
                                let _ = reply.send_text(id.to_string()).await;
                            }
                        } else {
                            let _ = tx.send(event).await;
                        }
                    }
                })
            }));
        })
    }));
    let caps = tokio::time::timeout(
        Duration::from_secs(30),
        peer.negotiate(&mut link, Some(offer)),
    )
    .await??;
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
            let mut order = Sequence::default();
            while let Some(message) = runtime.block_on(async {
                tokio::select! {
                    biased;
                    _=stop.cancelled()=>None,
                    event=input.recv()=>event,
                }
            }) {
                order.deliver(message, |event| {
                    if controls.apply(event)? {
                        let _ = redraw.try_send(Instant::now());
                    }
                    Ok(())
                })?;
            }
            Ok::<(), anyhow::Error>(())
        });
        let inbox = options.inbox.clone();
        let host_events = events.clone();
        let files = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
            let wire = file_rx.recv().await.context("文件通道已关闭")?;
            wire.serve(inbox, desktop.clipboard, host_events).await
        }));
        let stream = stream(
            desktop.capture,
            options,
            track,
            sender,
            wake,
            Feedback {
                repair: repair_rx,
                refresh: refresh_rx,
                input: caps.input_feedback.then_some(recovered),
            },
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

struct Feedback {
    refresh: mpsc::Receiver<()>,
    repair: mpsc::Receiver<Arc<RTCDataChannel>>,
    input: Option<mpsc::Sender<Message>>,
}

async fn stream(
    capture: Box<dyn Capture>,
    options: HostOptions,
    track: Arc<TrackLocalStaticRTP>,
    sender: Arc<RTCRtpSender>,
    wake: std::sync::mpsc::Receiver<Instant>,
    mut feedback: Feedback,
    format: VideoFormat,
) -> Result<()> {
    let mut repair_until = Instant::now();
    let mut allow_refresh = Instant::now();
    let mut repair_channel = None;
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
            Some(())=feedback.refresh.recv()=>{
                let now = Instant::now();
                if now >= allow_refresh {
                    keyframe.store(true, Ordering::Relaxed);
                    allow_refresh = now + Duration::from_millis(250);
                }
            }
            incoming=sender.read_rtcp()=>{
                let (packets,_)=incoming?;
                if let Some(tx)=&feedback.input
                    && let [rr,app]=packets.as_slice()
                    && let Some(rr)=rr.as_any().downcast_ref::<ReceiverReport>()
                    && let Some(app)=app.as_any().downcast_ref::<webrtc::rtcp::raw_packet::RawPacket>()
                    && let Some(events)=feedback::recover(app,rr.ssrc)
                {
                    for event in events {
                        let _=tx.try_send(event);
                    }
                }
                for p in &packets {
                    if let Some(rr)=p.as_any().downcast_ref::<ReceiverReport>()
                        && let Some(report)=rr.reports.first() {
                        target.store(rate.feedback(report),Ordering::Relaxed);
                    }
                }
                if packets.iter().any(|p|p.as_any().is::<TransportLayerNack>()) {
                    repair_until = Instant::now() + Duration::from_secs(5);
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
                if repair_channel.is_none() {
                    repair_channel = feedback.repair.try_recv().ok();
                }
                let repair = repair_channel.as_ref().filter(|_| Instant::now() < repair_until);
                // Large bursts can overflow a native viewer or TURN server's UDP buffer.
                // Only check the active ICE path for multi-batch browser frames.
                const BATCH: usize = 2 * repair::BLOCK;
                let picture = packets.packetize(&sample.data, 0)?;
                let pace = picture.len() > BATCH && (repair_channel.is_some()
                    || peer::uses_relay(sender.transport().ice_transport()).await.unwrap_or(true));
                let mut next_burst = Instant::now();
                for burst in picture.chunks(BATCH) {
                    if pace && Instant::now() < next_burst {
                        tokio::time::sleep_until(next_burst.into()).await;
                    }
                    next_burst = Instant::now() + Duration::from_millis(1);
                    for group in burst.chunks(repair::BLOCK) {
                        for packet in group {
                            track.write_rtp_with_extensions(packet,&[HeaderExtension::PlayoutDelay(Default::default())]).await?;
                        }
                        if let Some(dc) = repair && dc.buffered_amount().await < 16*1024 {
                            let _ = dc.send(&repair::encode(group)).await;
                        }
                    }
                }
            }
        }
    }
}

// A sparse comparison decides whether to spend extra frames on fine detail.
// Never suppress an update based on this estimate.
fn large_change(frame: &Captured, previous: &Captured) -> bool {
    const STEP: usize = 4 * 997;
    let samples = frame.bgra.chunks(STEP).zip(previous.bgra.chunks(STEP));
    let count = samples.len();
    samples.filter(|(a, b)| a[..3] != b[..3]).count() * 64 > count
}

fn produce(
    mut capture: Box<dyn Capture>,
    options: HostOptions,
    tx: mpsc::Sender<Sample>,
    force: Arc<AtomicBool>,
    wake: std::sync::mpsc::Receiver<Instant>,
    target: Arc<AtomicU32>,
    format: VideoFormat,
) -> Result<()> {
    ensure!(
        (1..=120).contains(&options.fps) && (1..=100).contains(&options.mbps),
        "无效的视频参数"
    );
    let period = Duration::from_secs_f64(1. / f64::from(options.fps));
    let mut next = Instant::now();
    let mut video_budget = crate::rate::VideoBudget::new(next, period);
    let mut scale = crate::rate::PictureScale::default();
    let mut last = next - period;
    let mut encoder: Option<Encoder> = None;
    let mut bitrate = target.load(Ordering::Relaxed);
    let initial_rate = bitrate;
    let probe_until = next + Duration::from_secs(2);
    let mut last_change = next;
    let mut previous = None;
    let mut refine = 0u32;
    let mut start = Instant::now();
    let mut samples = 0;
    let (mut read, mut updates) = (0u32, 0u32);
    let mut encoded = 0u64;
    let (mut grab, mut codec) = (Duration::ZERO, Duration::ZERO);
    let runtime = tokio::runtime::Handle::current();
    while !tx.is_closed() {
        let wait = next.saturating_duration_since(Instant::now());
        // Give applications time to repaint after input. Borrow at most half a frame
        // and keep the next deadline on the original clock to avoid an FPS burst.
        if let Ok(input) = wake.recv_timeout(wait) {
            let before = next.min(
                (input + Duration::from_micros(850))
                    .max(next - period / 2)
                    .max(last + period / 2),
            );
            std::thread::sleep(before.saturating_duration_since(Instant::now()));
        }
        // A slow grab can consume a whole interval. Resume as soon as the sender
        // takes the previous picture so we don't skip another interval.
        let Ok(slot) = runtime.block_on(tx.reserve()) else {
            break;
        };
        let now = Instant::now();
        next = (next + period).max(now);
        // A display refreshing near our frame rate may repaint just after the timer.
        // Wait up to one interval before repeating the previous picture.
        let refining = refine > 0 && now - last_change >= Duration::from_millis(500);
        let frame = capture.frame_timeout(if refining { Duration::ZERO } else { period })?;
        read += u32::from(frame.is_some());
        let frame = frame.filter(|f| Some(f) != previous.as_ref());
        let repaint = frame
            .as_ref()
            .zip(previous.as_ref())
            .is_some_and(|(new, old)| large_change(new, old));
        let grabbed = Instant::now();
        let desired = target.load(Ordering::Relaxed);
        let restore = scale.restore(now - last_change, desired);
        let moving = now - last_change < (period * 2).max(Duration::from_millis(125));
        if frame.is_some() {
            updates += 1;
            last_change = now;
        }
        // Do not discard a sharp idle image to probe a higher bitrate.
        if frame.is_some() && desired != bitrate && (moving || desired < bitrate) {
            bitrate = desired;
            if let Some(enc) = encoder.as_mut()
                && !enc.bitrate(bitrate)
            {
                encoder = None;
            }
            force.store(true, Ordering::Relaxed);
        }
        // Keep comparing full captures. The last full frame lets a stationary
        // desktop recover text detail without waiting for another repaint.
        let source = frame
            .as_ref()
            .or(if restore { previous.as_ref() } else { None });
        let reduced = source
            .filter(|f| scale.reduced() && f.width.min(f.height) >= 540)
            .map(Captured::half);
        let picture = reduced.as_ref().or(source);
        if let Some(frame) = picture
            && encoder
                .as_ref()
                .is_none_or(|e| e.size() != (frame.width, frame.height))
        {
            let acc = if options.cpu {
                Acceleration::Software
            } else {
                Acceleration::Auto
            };
            let enc = Encoder::reopen(
                &mut encoder,
                (frame.width, frame.height),
                options.fps,
                bitrate,
                acc,
                format,
            )?;
            eprintln!(
                "{} {} {}x{} {}fps",
                format.name(),
                enc.backend,
                frame.width,
                frame.height,
                options.fps
            );
            force.store(true, Ordering::Relaxed);
        }
        let Some(enc) = encoder.as_mut() else {
            if start.elapsed() > Duration::from_secs(10) {
                bail!("桌面未返回画面")
            }
            continue;
        };
        // Each session has one receiver. Let it request a recovery point
        // instead of periodically blurring a clean, moving desktop.
        let keyframe = force.swap(false, Ordering::Relaxed);
        // A single empty interval is common while waiting for a compositor.
        // Save the extra detail frames for a screen that has actually stopped.
        let refine_due = refine > 0 && now - last_change >= period + period / 2;
        let data = match picture {
            Some(frame) => enc.encode(frame, keyframe)?,
            None if keyframe || refine_due || now - last >= Duration::from_secs(1) => {
                enc.refresh(keyframe)?
            }
            None => continue,
        };
        let changed = frame.is_some();
        let probing =
            now < probe_until && bitrate == initial_rate && initial_rate < options.mbps * 1_000_000;
        if let Some(f) = &frame
            && !keyframe
            && !probing
        {
            let pixels = if repaint { f.width * f.height } else { 0 };
            scale.observe(data.len(), bitrate, options.fps, pixels);
        }
        if changed {
            previous = frame;
        }
        if data.is_empty() {
            // OpenH264 can skip a picture to meet the bitrate. Retry the newest
            // screen on the next tick and keep the gap in the next RTP timestamp.
            if keyframe {
                force.store(true, Ordering::Relaxed);
            }
            refine = refine.max(2);
            continue;
        }
        // A single low-delay keyframe cannot carry a full desktop of small text.
        // Reuse the last input briefly, then return to the one-second heartbeat.
        let budget = (bitrate / (8 * options.fps)) as usize;
        refine = if keyframe && data.len() < budget / 2 {
            1
        } else if (keyframe || repaint) && bitrate < 2_000_000 {
            options.fps * 4
        } else if keyframe || repaint {
            options.fps * 3 / 2
        } else if changed {
            refine.saturating_sub(1).max(2)
        } else {
            refine.saturating_sub(1)
        };
        encoded += data.len() as u64;
        next = next.max(video_budget.after_frame(now, data.len(), bitrate));
        slot.send(Sample {
            data,
            duration: now - last,
            ..Default::default()
        });
        last = now;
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
