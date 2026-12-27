use super::*;
use crate::codec::Decoder;
use anyhow::{bail, ensure};
use std::time::Instant;
use webrtc::{
    peer_connection::RTCPeerConnection,
    rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication,
    track::track_remote::TrackRemote,
};

#[derive(Default)]
struct AccessUnit {
    data: Vec<u8>,
    fragment: bool,
    idr: bool,
}

impl AccessUnit {
    fn nal(&mut self, bytes: &[u8]) -> Result<()> {
        ensure!(!self.fragment && !bytes.is_empty(), "无效视频分片");
        self.idr |= bytes[0] & 31 == 5;
        self.data.extend_from_slice(&[0, 0, 0, 1]);
        self.data.extend_from_slice(bytes);
        Ok(())
    }

    // RFC 6184 non-interleaved mode. Finish at the marker without waiting a frame for a timestamp change.
    fn push(&mut self, packet: &[u8], marker: bool) -> Result<()> {
        ensure!(
            !packet.is_empty() && self.data.len() + packet.len() <= 8 << 20,
            "无效视频包"
        );
        match packet[0] & 31 {
            1..=23 => self.nal(packet)?,
            24 => {
                let mut rest = &packet[1..];
                while !rest.is_empty() {
                    ensure!(rest.len() >= 2, "无效聚合包");
                    let len = u16::from_be_bytes([rest[0], rest[1]]) as usize;
                    self.nal(rest.get(2..2 + len).context("聚合包不完整")?)?;
                    rest = &rest[2 + len..];
                }
            }
            28 if packet.len() > 2 => {
                if packet[1] & 128 != 0 {
                    self.nal(&[(packet[0] & 0xe0) | (packet[1] & 31)])?;
                    self.fragment = true;
                }
                ensure!(self.fragment, "视频帧缺少起始包");
                self.data.extend_from_slice(&packet[2..]);
                self.fragment = packet[1] & 64 == 0;
            }
            _ => bail!("不支持的视频包"),
        }
        ensure!(
            !marker || (!self.fragment && !self.data.is_empty()),
            "视频帧不完整"
        );
        Ok(())
    }
}

pub(super) async fn receive(
    track: Arc<TrackRemote>,
    pc: Arc<RTCPeerConnection>,
    frame: Arc<Mutex<Picture>>,
    events: mpsc::UnboundedSender<Event>,
    mut blocks: mpsc::Receiver<bytes::Bytes>,
) -> Result<()> {
    let (tx, mut rx) = mpsc::channel::<(Vec<u8>, Instant)>(4);
    let (loss, mut lost) = mpsc::channel(1);
    let mut worker = tokio::task::spawn_blocking(move || {
        let mut decoder = Decoder::new()?;
        let log = std::env::var_os("RAYDESK_RENDER_LOG").is_some();
        let mut reported = "";
        let mut started = Instant::now();
        let (mut count, mut direct, mut eligible) = (0, 0, 0);
        let (mut decoding, mut queue) = (Duration::ZERO, Duration::ZERO);
        while let Some((packet, queued)) = rx.blocking_recv() {
            let at = Instant::now();
            let ((w, h), targets) = {
                let picture = frame.lock().unwrap();
                (picture.viewport, picture.targets.clone())
            };
            let decoded = decoder.decode_to_display(
                &packet,
                w,
                h,
                targets.as_ref().map_or(&[], |t| t.as_slice()),
            );
            match decoded {
                Ok(Some(image)) => {
                    if log {
                        count += 1;
                        queue += at - queued;
                        decoding += at.elapsed();
                        if let Some(buffers) = &targets
                            && buffers[0].byte_len() == image.bgra.len()
                        {
                            eligible += 1;
                            if buffers.iter().any(|b| b.contains(&image.bgra)) {
                                direct += 1;
                            }
                        }
                        if started.elapsed() >= Duration::from_secs(1) {
                            eprintln!(
                                "decoded={count} decode_us={} queue_us={} direct={direct} eligible={eligible}",
                                decoding.as_micros(),
                                queue.as_micros()
                            );
                            started = Instant::now();
                            (count, direct, eligible) = (0, 0, 0);
                            (decoding, queue) = (Duration::ZERO, Duration::ZERO);
                        }
                    }
                    if log && reported != decoder.backend() {
                        reported = decoder.backend();
                        eprintln!("Video decoder {reported}");
                    }
                    if frame.lock().unwrap().latest.replace(image).is_none()
                        && events.send(Event::Frame).is_err()
                    {
                        break;
                    }
                }
                Ok(None) => {}
                Err(_) => {
                    let _ = loss.try_send(());
                }
            }
        }
        drop(decoder);
        drop(frame);
        raydesk_shared::release_idle_memory();
        Ok::<(), anyhow::Error>(())
    });
    let mut packets = super::reorder::Reorder::default();
    let mut unit = AccessUnit::default();
    let mut next = None;
    let mut stamp = None;
    let mut wait_idr = true;
    let mut last_pli = Instant::now() - Duration::from_secs(1);
    loop {
        let packet = tokio::select! {
            result=&mut worker=>return result?,
            Some(())=lost.recv()=>{wait_idr=true;continue},
            packet=packets.read(&track, &pc, &mut blocks)=>packet?,
        };
        let h = packet.header;
        if next.is_some_and(|seq| seq != h.sequence_number)
            || stamp.is_some_and(|ts| ts != h.timestamp)
        {
            unit = AccessUnit::default();
            wait_idr = true;
        }
        next = Some(h.sequence_number.wrapping_add(1));
        stamp = (!h.marker).then_some(h.timestamp);
        if unit.push(&packet.payload, h.marker).is_err() {
            unit = AccessUnit::default();
            wait_idr = true;
        } else if h.marker {
            let finished = std::mem::take(&mut unit);
            if !wait_idr || finished.idr {
                wait_idr = tx.try_send((finished.data, Instant::now())).is_err();
            }
        }
        if wait_idr && h.marker && last_pli.elapsed() >= Duration::from_millis(250) {
            last_pli = Instant::now();
            pc.write_rtcp(&[Box::new(PictureLossIndication {
                sender_ssrc: 0,
                media_ssrc: track.ssrc(),
            })])
            .await?;
        }
    }
}
