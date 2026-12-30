use super::{
    crypto::Role,
    input::NativeInputSender,
    path::{ActivePath, RelayMode},
    stream::StreamEngine,
    transport::{TransportEvent, TransportIo, recv_tcp_opt, wait_tcp_opt},
    video::{self, NativeVideoAssembler},
    wire::Frame,
};
use crate::{
    platform::Input,
    signal::{Signal, StartNative},
};
use anyhow::{Result, bail};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

const VIDEO_ACK_INTERVAL: Duration = Duration::from_millis(125);

pub(crate) struct ViewerSessionIo {
    pub input_rx: mpsc::Receiver<Input>,
    pub frame_tx: mpsc::Sender<(Vec<u8>, Instant)>,
    pub decode_loss_rx: mpsc::Receiver<()>,
    pub wire_bytes: Arc<AtomicU64>,
    pub on_ready: Box<dyn FnMut(bool) + Send>,
    pub on_rtt: Box<dyn FnMut(f32) + Send>,
}

pub(crate) async fn run_viewer(
    signal: Signal,
    start: StartNative,
    mut stream_engine: StreamEngine,
    mut io: ViewerSessionIo,
) -> Result<()> {
    let mut transport = TransportIo::establish(Role::Viewer, signal, start).await?;
    let mut assembler = NativeVideoAssembler::default();
    let mut inputs = NativeInputSender::default();
    let win_notify = stream_engine.window_notifier();
    let mut next_video_ack = Instant::now() + VIDEO_ACK_INTERVAL;
    let mut udp_buf = [0u8; 2048];
    let mut p0_queue: VecDeque<Frame> = VecDeque::new();
    let mut loss_open = true;
    let mut app_stream_open = true;

    // Kick initial probes immediately.
    if let Some(relay) = transport.poll_timers(Instant::now()).await? {
        (io.on_ready)(relay);
    }

    loop {
        let now = Instant::now();

        // Strict priority flush: P0 (inputs/nacks/plis) -> P1 (VideoAck) -> P2 (Stream).
        if transport.is_ready() {
            while let Some(frame) = p0_queue.pop_front() {
                transport.send_active(&frame).await?;
            }
            if now >= next_video_ack {
                next_video_ack = now + VIDEO_ACK_INTERVAL;
                if let Some(stats) = assembler.take_ack_stats(now) {
                    let ack = Frame::VideoAck {
                        highest_seq: stats.highest_seq,
                        total_lost: stats.total_lost,
                        rtt_us: transport.rtt_us(),
                        recv_rate_kbps: stats.recv_rate_kbps,
                    };
                    transport.send_active(&ack).await?;
                }
            }
            if p0_queue.is_empty() {
                let frames = stream_engine.poll_send(now, 8);
                for frame in frames {
                    transport.send_active(&frame).await?;
                }
            }
        }

        let mut next_wake = transport.next_deadline();
        if transport.is_ready() {
            next_wake = next_wake.min(next_video_ack);
            if let Some(d) = assembler.deadline() {
                next_wake = next_wake.min(d);
            }
            if let Some(d) = inputs.next_deadline() {
                next_wake = next_wake.min(d);
            }
            if let Some(d) = stream_engine.next_deadline(now) {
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
                    TransportEvent::Ready { relay } => {
                        (io.on_ready)(relay);
                        if let Some(rtt) = transport.rtt_ms() {
                            (io.on_rtt)(rtt);
                        }
                    }
                    TransportEvent::Frame(frame) => {
                        handle_viewer_frame(
                            frame,
                            at,
                            &transport,
                            &mut assembler,
                            &mut inputs,
                            &mut stream_engine,
                            &mut p0_queue,
                            &mut io,
                        );
                    }
                    TransportEvent::None => {
                        if let Some(rtt) = transport.rtt_ms() {
                            (io.on_rtt)(rtt);
                        }
                    }
                }
            }

            tcp_msg = recv_tcp_opt(&mut transport.tcp_relay), if transport.tcp_relay.is_some() => {
                let at = Instant::now();
                match tcp_msg {
                    Some(raw) => {
                        match transport.handle_relay_bytes(&raw, true, at).await? {
                            TransportEvent::Ready { relay } => {
                                (io.on_ready)(relay);
                                if let Some(rtt) = transport.rtt_ms() {
                                    (io.on_rtt)(rtt);
                                }
                            }
                            TransportEvent::Frame(frame) => {
                                handle_viewer_frame(
                                    frame,
                                    at,
                                    &transport,
                                    &mut assembler,
                                    &mut inputs,
                                    &mut stream_engine,
                                    &mut p0_queue,
                                    &mut io,
                                );
                            }
                            TransportEvent::None => {
                                if let Some(rtt) = transport.rtt_ms() {
                                    (io.on_rtt)(rtt);
                                }
                            }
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

            // 2) Priority 0: local user inputs & decoder loss PLI.
            ev = io.input_rx.recv(), if transport.is_ready() => {
                let Some(ev) = ev else {
                    stream_engine.close();
                    return Ok(());
                };
                let at = Instant::now();
                inputs.push(ev, at);
                p0_queue.extend(inputs.poll(at, transport.now_us(at)).into_iter().map(Frame::Input));
            }

            lost = io.decode_loss_rx.recv(), if transport.is_ready() && loss_open => {
                match lost {
                    Some(()) => {
                        let at = Instant::now();
                        if assembler.request_keyframe(at) {
                            p0_queue.push_back(Frame::VideoPli {
                                last_good_frame_id: assembler.last_good_frame_id(),
                            });
                        }
                    }
                    None => loss_open = false,
                }
            }

            // 3) Signaling monitor (NativeCandidate & disconnect teardown).
            sig = transport.signal.recv() => {
                if !transport.handle_signal(sig, Instant::now())? {
                    stream_engine.close();
                    return Ok(());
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

            // 5) Unified timer tick.
            _ = tokio::time::sleep_until(tokio::time::Instant::from_std(next_wake)) => {
                let at = Instant::now();
                if let Some(relay) = transport.poll_timers(at).await? {
                    (io.on_ready)(relay);
                }
                if transport.is_ready() {
                    let retries = inputs.poll(at, transport.now_us(at));
                    for retry in retries {
                        p0_queue.push_back(Frame::Input(retry));
                    }
                    let step = assembler.on_timeout(at);
                    apply_assembler_step(step, at, &mut assembler, &mut p0_queue, &mut io);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_viewer_frame(
    frame: Frame,
    now: Instant,
    transport: &TransportIo,
    assembler: &mut NativeVideoAssembler,
    inputs: &mut NativeInputSender,
    stream_engine: &mut StreamEngine,
    p0_queue: &mut VecDeque<Frame>,
    io: &mut ViewerSessionIo,
) {
    match frame {
        Frame::VideoFrag(frag) => {
            let step = assembler.push_frag(frag, now);
            apply_assembler_step(step, now, assembler, p0_queue, io);
        }
        Frame::VideoFec(fec) => {
            let step = assembler.push_fec(fec, now);
            apply_assembler_step(step, now, assembler, p0_queue, io);
        }
        Frame::InputAck {
            ack_order,
            echo_ts_us,
        } => {
            if let Some(rtt_ms) = inputs.on_ack(ack_order, echo_ts_us, transport.now_us(now)) {
                (io.on_rtt)(rtt_ms);
            }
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

fn apply_assembler_step(
    step: video::AssemblerStep,
    now: Instant,
    assembler: &mut NativeVideoAssembler,
    p0_queue: &mut VecDeque<Frame>,
    io: &mut ViewerSessionIo,
) {
    if step.wire_bytes > 0 {
        io.wire_bytes.fetch_add(step.wire_bytes, Ordering::Relaxed);
    }
    if !step.nack.is_empty() {
        p0_queue.push_back(Frame::VideoNack(step.nack));
    }
    let mut need_pli = step.send_pli;
    for unit in step.frames {
        if io.frame_tx.try_send((unit, now)).is_err() {
            need_pli |= assembler.request_keyframe(now);
        }
    }
    if need_pli {
        p0_queue.push_back(Frame::VideoPli {
            last_good_frame_id: assembler.last_good_frame_id(),
        });
    }
}
