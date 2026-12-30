use super::{
    crypto::Role,
    input::NativeInputReceiver,
    path::{ActivePath, RelayMode},
    stream::StreamEngine,
    transport::{TransportEvent, TransportIo, recv_tcp_opt, wait_tcp_opt},
    video::VideoSender,
    wire::{self, Frame, VideoFrag},
};
use crate::{
    platform::Input,
    rate::{BURST_PACKETS, BurstClock, Rate, SendPacer},
    signal::{Signal, StartNative},
};
use anyhow::{Result, bail};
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

const RETX_BATCH_LIMIT: usize = 32;

pub(crate) struct EncodedFrame {
    pub data: Bytes,
    pub duration: Duration,
}

pub(crate) struct HostNativeHooks {
    pub ready_tx: Option<oneshot::Sender<()>>,
    pub encoded_rx: mpsc::Receiver<EncodedFrame>,
    pub input_tx: mpsc::Sender<Input>,
    pub force_keyframe: Arc<AtomicBool>,
    pub target_bitrate: Arc<AtomicU32>,
    pub max_bitrate: u32,
}

pub(crate) async fn run_host(
    signal: Signal,
    start: StartNative,
    mut stream_engine: StreamEngine,
    mut hooks: HostNativeHooks,
) -> Result<()> {
    let mut transport = TransportIo::establish(Role::Host, signal, start).await?;
    let mut video_sender = VideoSender::default();
    let mut input_rx = NativeInputReceiver::default();
    let mut rate = Rate::new(hooks.max_bitrate);
    let mut pacer = SendPacer::default();
    let win_notify = stream_engine.window_notifier();
    let mut udp_buf = [0u8; 2048];

    let mut p0_queue: VecDeque<Frame> = VecDeque::new();
    let mut retx_queue: VecDeque<VideoFrag> = VecDeque::new();
    let mut fresh_video: VecDeque<Frame> = VecDeque::new();
    let mut burst_clock: Option<BurstClock> = None;
    let mut burst_sent = 0usize;
    let mut app_stream_open = true;

    if let Some(_relay) = transport.poll_timers(Instant::now()).await?
        && let Some(tx) = hooks.ready_tx.take()
    {
        let _ = tx.send(());
    }

    loop {
        let now = Instant::now();
        while let Ok(slot) = hooks.input_tx.try_reserve()
            && let Some(event) = input_rx.pop(now)
        {
            slot.send(event);
        }

        if transport.is_ready() {
            // Priority 0: InputAck and control frames immediately, zero pacing.
            while let Some(frame) = p0_queue.pop_front() {
                transport.send_active(&frame).await?;
            }

            // Priority 1a: NACK retransmissions immediately before fresh video.
            let mut retx_count = 0usize;
            while retx_count < RETX_BATCH_LIMIT
                && let Some(frag) = retx_queue.pop_front()
            {
                transport.send_active(&Frame::VideoFrag(frag)).await?;
                retx_count += 1;
            }

            // Priority 1b: Fresh video fragments + XOR FEC paced in 32-packet bursts.
            if !fresh_video.is_empty() {
                let wait_until = burst_clock.as_ref().and_then(|c| c.wait_until(now));
                if wait_until.is_none() {
                    if let Some(clock) = &mut burst_clock
                        && burst_sent == 0
                    {
                        clock.mark_batch_started(now);
                    }
                    while burst_sent < BURST_PACKETS
                        && let Some(frame) = fresh_video.pop_front()
                    {
                        transport.send_active(&frame).await?;
                        burst_sent += 1;
                    }
                    if fresh_video.is_empty() {
                        burst_clock = None;
                        burst_sent = 0;
                    } else if burst_sent >= BURST_PACKETS {
                        burst_sent = 0;
                        if let Some(clock) = &mut burst_clock {
                            clock.mark_batch_started(Instant::now());
                        }
                    }
                }
            }

            // Priority 2: Reliable stream ONLY when P0 and P1 queues are clear.
            if p0_queue.is_empty() && retx_queue.is_empty() && fresh_video.is_empty() {
                let frames = stream_engine.poll_send(now, 8);
                for frame in frames {
                    transport.send_active(&frame).await?;
                }
            }
        }

        let mut next_wake = transport.next_deadline();
        if transport.is_ready() {
            if let Some(d) = input_rx.next_deadline() {
                next_wake = next_wake.min(d);
            }
            if !fresh_video.is_empty()
                && let Some(until) = burst_clock.as_ref().and_then(|c| c.wait_until(now))
            {
                next_wake = next_wake.min(until);
            }
            if fresh_video.is_empty()
                && retx_queue.is_empty()
                && let Some(d) = stream_engine.next_deadline(now)
            {
                next_wake = next_wake.min(d);
            }
        }

        tokio::select! {
            biased;

            // 1) Network receive (UDP + optional TCP relay).
            res = transport.udp.recv_from(&mut udp_buf) => {
                let (n, src) = res?;
                let at = Instant::now();
                match transport.handle_udp(&udp_buf[..n], src, at).await? {
                    TransportEvent::Ready { .. } => {
                        if let Some(tx) = hooks.ready_tx.take() {
                            let _ = tx.send(());
                        }
                    }
                    TransportEvent::Frame(frame) => {
                        handle_host_frame(
                            frame,
                            at,
                            &video_sender,
                            &mut input_rx,
                            &mut rate,
                            &mut pacer,
                            &mut stream_engine,
                            &mut p0_queue,
                            &mut retx_queue,
                            &hooks,
                        );
                    }
                    TransportEvent::None => {}
                }
            }

            tcp_msg = recv_tcp_opt(&mut transport.tcp_relay), if transport.tcp_relay.is_some() => {
                let at = Instant::now();
                match tcp_msg {
                    Some(raw) => {
                        match transport.handle_relay_bytes(&raw, true, at).await? {
                            TransportEvent::Ready { .. } => {
                                if let Some(tx) = hooks.ready_tx.take() {
                                    let _ = tx.send(());
                                }
                            }
                            TransportEvent::Frame(frame) => {
                                handle_host_frame(
                                    frame,
                                    at,
                                    &video_sender,
                                    &mut input_rx,
                                    &mut rate,
                                    &mut pacer,
                                    &mut stream_engine,
                                    &mut p0_queue,
                                    &mut retx_queue,
                                    &hooks,
                                );
                            }
                            TransportEvent::None => {}
                        }
                    }
                    None => {
                        transport.tcp_relay = None;
                        if transport.path.relay_mode().via_tcp() {
                            transport.path.set_relay_mode(RelayMode::None, at);
                            if matches!(transport.path.active(), ActivePath::Relay { .. }) {
                                bail!("中继连接已断开");
                            }
                        }
                    }
                }
            }

            tcp_connected = wait_tcp_opt(&mut transport.tcp_connecting), if transport.tcp_connecting.is_some() => {
                let at = Instant::now();
                match tcp_connected {
                    Ok(handle) => {
                        transport.tcp_relay = Some(handle);
                        transport.udp_reg_retries.clear();
                        transport.path.set_relay_mode(RelayMode::Tcp, at);
                    }
                    Err(_) => {
                        if !transport.path.relay_mode().is_ready() && !transport.path.is_ready() {
                            transport.tcp_fallback_at = Some(at + Duration::from_secs(1));
                        }
                    }
                }
            }

            // 2) Signaling monitor (NativeCandidate & disconnect teardown).
            sig = transport.signal.recv() => {
                if !transport.handle_signal(sig, Instant::now())? {
                    stream_engine.close();
                    return Ok(());
                }
            }

            // 3) Encoded video frame ready when previous frame finished sending.
            encoded = hooks.encoded_rx.recv(), if transport.is_ready() && fresh_video.is_empty() => {
                let Some(sample) = encoded else {
                    stream_engine.close();
                    return Ok(());
                };
                let at = Instant::now();
                let fec_active = pacer.repair_active(at);
                let (frags, fecs) = video_sender.packetize(sample.data, transport.now_us(at), fec_active);
                let total_pkts = frags.len() + fecs.len();
                if total_pkts > 0 {
                    // Interleave each FEC block immediately after its 16-frag group.
                    let mut fec_iter = fecs.into_iter();
                    for chunk in frags.chunks(usize::from(wire::MAX_FEC_GROUP)) {
                        for frag in chunk {
                            fresh_video.push_back(Frame::VideoFrag(frag.clone()));
                        }
                        if let Some(fec) = fec_iter.next() {
                            fresh_video.push_back(Frame::VideoFec(fec));
                        }
                    }
                    burst_clock = Some(SendPacer::plan_bursts(at, total_pkts, true, None));
                    burst_sent = 0;
                }
            }

            // 4) Priority 2: File/clipboard outbound messages & window drain wake.
            pkt = stream_engine.app_outbound_mut().recv(), if transport.is_ready() && app_stream_open => {
                match pkt {
                    Some(pkt) => stream_engine.accept_app_packet(pkt),
                    None => app_stream_open = false,
                }
            }

            _ = win_notify.notified(), if transport.is_ready() => {
                stream_engine.on_app_drained();
            }

            // Events that found the queue full move on as soon as it has room.
            Ok(_) = hooks.input_tx.reserve(), if hooks.input_tx.capacity() == 0 => {}

            // 5) Unified timer tick.
            _ = tokio::time::sleep_until(tokio::time::Instant::from_std(next_wake)) => {
                let at = Instant::now();
                if let Some(_relay) = transport.poll_timers(at).await?
                    && let Some(tx) = hooks.ready_tx.take()
                {
                    let _ = tx.send(());
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_host_frame(
    frame: Frame,
    now: Instant,
    video_sender: &VideoSender,
    input_rx: &mut NativeInputReceiver,
    rate: &mut Rate,
    pacer: &mut SendPacer,
    stream_engine: &mut StreamEngine,
    p0_queue: &mut VecDeque<Frame>,
    retx_queue: &mut VecDeque<VideoFrag>,
    hooks: &HostNativeHooks,
) {
    match frame {
        Frame::Input(ev) => {
            if let Some((ack_order, echo_ts_us)) = input_rx.on_frame(ev) {
                p0_queue.push_back(Frame::InputAck {
                    ack_order,
                    echo_ts_us,
                });
            }
        }
        Frame::VideoNack(seqs) => {
            pacer.on_nack(now);
            for frag in video_sender.retransmit(&seqs) {
                if retx_queue.len() < 128 {
                    retx_queue.push_back(frag);
                }
            }
        }
        Frame::VideoPli { .. } => {
            hooks.force_keyframe.store(true, Ordering::Relaxed);
        }
        Frame::VideoAck {
            highest_seq,
            total_lost,
            rtt_us,
            ..
        } => {
            let rtt_ms = (rtt_us > 0).then_some(rtt_us / 1000);
            let target = rate.feedback_stats(highest_seq, total_lost, rtt_ms);
            hooks.target_bitrate.store(target, Ordering::Relaxed);
        }
        Frame::StreamData(data) => {
            stream_engine.on_data(data, now);
        }
        Frame::StreamAck(ack) => {
            stream_engine.on_ack(ack, now);
        }
        _ => {}
    }
}
