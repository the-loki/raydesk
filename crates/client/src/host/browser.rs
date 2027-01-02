use super::{
    Host, HostOptions, Told,
    encode::{Source, produce},
};
use crate::{
    codec::VideoFormat,
    gamepads::{GamepadLink, Rumble, gamepad_pair},
    input_wire::{self, InboundFrame, Message},
    native::{BURST_GAP, BURST_PACKETS},
    peer::{self, Peer, RemoteOffer},
    rate::round_trip,
    signal::{Signal, StartWebRtc},
    sound::{self, MAX_WAITING, PIECE},
    steering::Steering,
    transfer::wire::Wire,
    video_settings::VideoReport,
};
use anyhow::{Context, Result};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::task::AbortOnDropHandle;
use webrtc::{
    data_channel::RTCDataChannel,
    rtcp::{
        packet::Packet, payload_feedbacks::picture_loss_indication::PictureLossIndication,
        receiver_report::ReceiverReport,
    },
    rtp::{self, extension::HeaderExtension, packetizer::Packetizer},
    rtp_transceiver::rtp_sender::RTCRtpSender,
    track::track_local::{TrackLocalWriter, track_local_static_rtp::TrackLocalStaticRTP},
};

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
        let (sound, sound_rx) = mpsc::channel(MAX_WAITING as usize);
        let _sound = if offer.takes_sound()? {
            // The browser would hold the picture back for sound in the same stream.
            let (id, stream) = ("sound".into(), "raydesk-sound".into());
            let track = Arc::new(TrackLocalStaticRTP::new(peer::sound_codec(), id, stream));
            peer.pc.add_track(track.clone()).await?;
            Some(AbortOnDropHandle::new(tokio::spawn(stream_sound(
                sound_rx, track,
            ))))
        } else {
            None
        };
        let (input_tx, input) = mpsc::channel(256);
        let (file_tx, mut file_rx) = mpsc::channel(1);
        let (steering, desk) = Steering::new(Instant::now(), self.options.mbps);
        let (link_to_pads, gamepads) = gamepad_pair();
        let asked = steering.clone();
        peer.pc.on_data_channel(Box::new(move |dc| {
            let input_tx = input_tx.clone();
            let file_tx = file_tx.clone();
            let steering = asked.clone();
            let gamepads = link_to_pads.clone();
            Box::pin(async move {
                match dc.label() {
                    "files" => {
                        let _ = file_tx.try_send(Wire::open(dc).await);
                    }
                    "pointer" => receive_input(dc, true, input_tx, steering, gamepads),
                    "control" => {
                        let (reports, rumble) = (steering.reports(), gamepads.rumble.clone());
                        receive_input(dc.clone(), false, input_tx, steering, gamepads);
                        send_reports(dc, reports, rumble);
                    }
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
            Told {
                desk,
                gamepads,
                sound,
            },
            |source| stream_webrtc(source, options, track, sender, format, steering),
        )
        .await
    }
}

fn receive_input(
    dc: Arc<RTCDataChannel>,
    pointer: bool,
    input: mpsc::Sender<Message>,
    steering: Steering,
    gamepads: GamepadLink,
) {
    let reply = Arc::downgrade(&dc);
    dc.on_message(Box::new(move |msg| {
        let (message, ack) = match input_wire::decode_frame(pointer, msg.is_string, &msg.data) {
            Some(InboundFrame::Event { message, ack }) => (message, ack),
            Some(InboundFrame::RefreshVideo) => {
                steering.refresh(Instant::now());
                return Box::pin(async {});
            }
            Some(InboundFrame::Video(wanted)) => {
                steering.ask(wanted);
                return Box::pin(async {});
            }
            Some(InboundFrame::Gamepads(state)) => {
                gamepads.take(state);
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

/// Tells the browser what the host does, over the channel that loses nothing.
fn send_reports(
    dc: Arc<RTCDataChannel>,
    mut reports: watch::Receiver<VideoReport>,
    mut rumble: watch::Receiver<Rumble>,
) {
    let channel = Arc::downgrade(&dc);
    dc.on_open(Box::new(move || {
        Box::pin(async move {
            tokio::spawn(async move {
                loop {
                    let message = tokio::select! {
                        Ok(()) = rumble.changed() => {
                            ReportMessage::Rumble(*rumble.borrow_and_update())
                        }
                        Ok(()) = reports.changed() => {
                            ReportMessage::Report(reports.borrow_and_update().clone())
                        }
                        else => return,
                    };
                    let Ok(text) = serde_json::to_string(&message) else {
                        return;
                    };
                    let Some(dc) = channel.upgrade() else { return };
                    if dc.send_text(text).await.is_err() {
                        return;
                    }
                }
            });
        })
    }));
}

#[derive(serde::Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum ReportMessage {
    Report(VideoReport),
    Rumble(Rumble),
}

/// Passes on what the browser tells about the pictures that arrived.
fn on_rtcp(packets: &[Box<dyn Packet + Send + Sync>], steering: &Steering, now: Instant) {
    for packet in packets.iter().map(|packet| packet.as_any()) {
        if let Some(receiver) = packet.downcast_ref::<ReceiverReport>()
            && let Some(report) = receiver.reports.first()
        {
            let (last, lost) = (report.last_sequence_number, report.total_lost);
            steering.feedback(now, last, lost, round_trip(report));
        } else if packet.is::<PictureLossIndication>() {
            steering.ask_keyframe();
        }
    }
}

async fn stream_sound(
    mut packets: mpsc::Receiver<sound::Packet>,
    track: Arc<TrackLocalStaticRTP>,
) -> Result<()> {
    let codec = peer::sound_codec();
    let mut rtp = rtp::packetizer::new_packetizer(
        1200,
        0,
        0,
        codec.payloader_for_codec()?,
        Box::new(rtp::sequence::new_random_sequencer()),
        codec.clock_rate,
    );
    let samples = PIECE as u32 / 2;
    let mut next = None;
    while let Some(packet) = packets.recv().await {
        // Pieces that were left out take their time too.
        let missing = packet.seq.wrapping_sub(next.unwrap_or(packet.seq));
        rtp.skip_samples(missing.wrapping_mul(samples));
        next = Some(packet.seq.wrapping_add(1));
        for packet in rtp.packetize(&packet.pieces[0], samples)? {
            // One that cannot be sent is as good as lost. The next ones may get through.
            let _ = track.write_rtp(&packet).await;
        }
    }
    Ok(())
}

async fn stream_webrtc(
    source: Source,
    options: HostOptions,
    track: Arc<TrackLocalStaticRTP>,
    sender: Arc<RTCRtpSender>,
    format: VideoFormat,
    steering: Steering,
) -> Result<()> {
    let codec = peer::video_codec(format);
    let mut packets = rtp::packetizer::new_packetizer(
        1200,
        0,
        0,
        codec.payloader_for_codec()?,
        Box::new(rtp::sequence::new_random_sequencer()),
        codec.clock_rate,
    );
    let (tx, mut rx) = mpsc::channel(1);
    let encoder = steering.clone();
    let mut worker =
        tokio::task::spawn_blocking(move || produce(source, options, tx, encoder, format));
    loop {
        tokio::select! {
            result=&mut worker=>return result?,
            incoming=sender.read_rtcp()=>on_rtcp(&incoming?.0, &steering, Instant::now()),
            Some(sample)=rx.recv()=>{
                if track.all_binding_paused().await {
                    steering.ask_keyframe();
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

#[cfg(test)]
mod tests {
    use super::*;
    use webrtc::rtcp::reception_report::ReceptionReport;

    #[test]
    fn a_browser_lowers_the_bitrate_by_lasting_losses_only_and_asks_for_keyframes() {
        let mut now = Instant::now();
        let (steering, _desk) = Steering::new(now, 30);
        let initial = steering.bitrate();
        let mut report = ReceptionReport::default();
        let mut tell = |packets, lost, fraction| {
            report.last_sequence_number += packets;
            report.total_lost += lost;
            report.fraction_lost = fraction;
            now += Duration::from_millis(250);
            let report = ReceiverReport {
                reports: vec![report.clone()],
                ..Default::default()
            };
            on_rtcp(&[Box::new(report)], &steering, now);
            steering.bitrate()
        };
        assert_eq!(tell(1000, 0, 0), initial);
        // One packet out of three is a large fraction, but says little.
        assert_eq!(tell(3, 1, 85), initial);
        assert_eq!(tell(300, 0, 0), initial);
        assert!(tell(300, 60, 51) < initial);

        assert!(steering.take_keyframe());
        on_rtcp(&[], &steering, now);
        assert!(!steering.take_keyframe());
        let lost = PictureLossIndication::default();
        on_rtcp(&[Box::new(lost)], &steering, now);
        assert!(steering.take_keyframe());
    }
}
