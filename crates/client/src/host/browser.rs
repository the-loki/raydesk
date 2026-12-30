use super::{Host, HostOptions, encode::produce};
use crate::{
    codec::VideoFormat,
    input_wire::{self, InboundFrame, Message},
    native::{BURST_GAP, BURST_PACKETS},
    peer::{self, Peer, RemoteOffer},
    platform::Capture,
    rate::Rate,
    signal::{Signal, StartWebRtc},
    transfer::wire::Wire,
};
use anyhow::{Context, Result};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};
use webrtc::{
    data_channel::RTCDataChannel,
    rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication,
    rtcp::receiver_report::ReceiverReport,
    rtp::{self, extension::HeaderExtension, packetizer::Packetizer},
    rtp_transceiver::rtp_sender::RTCRtpSender,
    track::track_local::track_local_static_rtp::TrackLocalStaticRTP,
};

const REFRESH_INTERVAL: Duration = Duration::from_millis(250);

impl Host<'_> {
    pub(super) async fn serve_webrtc(self, mut link: Signal, start: StartWebRtc) -> Result<()> {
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
            async move {
                file_rx
                    .recv()
                    .await
                    .context(t!("error.transfer.channel_closed"))
            },
            |capture, wake| {
                stream_webrtc(capture, options, track, sender, wake, refresh_rx, format)
            },
        )
        .await
    }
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
