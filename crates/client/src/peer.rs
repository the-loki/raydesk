use crate::{
    codec::VideoFormat,
    input_wire::feedback,
    signal::{Signal, StartConfig},
};
use anyhow::{Context, Result, bail};
use raydesk_shared::signal::{IceCandidate, SessionCapabilities, SignalMessage};
use std::sync::Arc;
use tokio::sync::watch;
use webrtc::{
    api::{
        APIBuilder,
        interceptor_registry::configure_twcc_receiver_only,
        media_engine::{MIME_TYPE_H264, MediaEngine},
        setting_engine::SettingEngine,
    },
    ice_transport::{
        RTCIceTransport, ice_candidate::RTCIceCandidateInit,
        ice_candidate_type::RTCIceCandidateType, ice_server::RTCIceServer,
    },
    interceptor::{
        nack::responder::Responder,
        registry::Registry,
        report::{receiver::ReceiverReport, sender::SenderReport},
    },
    peer_connection::{
        RTCPeerConnection, configuration::RTCConfiguration,
        peer_connection_state::RTCPeerConnectionState as State,
        policy::ice_transport_policy::RTCIceTransportPolicy,
        sdp::session_description::RTCSessionDescription,
    },
    rtp_transceiver::RTCPFeedback,
    rtp_transceiver::rtp_codec::{
        RTCRtpCodecCapability, RTCRtpCodecParameters, RTCRtpHeaderExtensionCapability, RTPCodecType,
    },
};

const EARLY_CANDIDATE_LIMIT: usize = 64;

pub(crate) fn video_codec(format: VideoFormat) -> RTCRtpCodecCapability {
    let (mime, parameters) = match format {
        VideoFormat::H264 => (
            MIME_TYPE_H264,
            "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f",
        ),
        #[cfg(ffmpeg)]
        VideoFormat::Vp8 => (webrtc::api::media_engine::MIME_TYPE_VP8, ""),
    };
    RTCRtpCodecCapability {
        mime_type: mime.into(),
        sdp_fmtp_line: parameters.into(),
        clock_rate: 90000,
        ..Default::default()
    }
}

pub(crate) async fn uses_relay(transport: &RTCIceTransport) -> Option<bool> {
    let pair = transport.get_selected_candidate_pair().await?;
    Some([pair.local.typ, pair.remote.typ].contains(&RTCIceCandidateType::Relay))
}

fn to_rtc_candidate(candidate: IceCandidate) -> RTCIceCandidateInit {
    RTCIceCandidateInit {
        candidate: candidate.candidate,
        sdp_mid: candidate.sdp_mid,
        sdp_mline_index: candidate.sdp_mline_index,
        username_fragment: candidate.username_fragment,
    }
}

pub(crate) struct Remote {
    sdp: RTCSessionDescription,
    pending: Vec<IceCandidate>,
    capabilities: SessionCapabilities,
}

impl Remote {
    pub async fn receive_offer(link: &mut Signal) -> Result<Self> {
        let mut pending = Vec::new();
        loop {
            match link.recv().await.context("信令已断开")? {
                SignalMessage::Candidate { candidate } => {
                    if pending.len() < EARLY_CANDIDATE_LIMIT {
                        pending.push(candidate);
                    }
                }
                SignalMessage::Offer { sdp, capabilities } => {
                    return Ok(Self {
                        sdp: RTCSessionDescription::offer(sdp)?,
                        pending,
                        capabilities,
                    });
                }
                _ => bail!("视频协商失败"),
            }
        }
    }

    pub async fn receive_answer(link: &mut Signal) -> Result<Self> {
        let mut pending = Vec::new();
        loop {
            match link.recv().await.context("信令已断开")? {
                SignalMessage::Candidate { candidate } => {
                    if pending.len() < EARLY_CANDIDATE_LIMIT {
                        pending.push(candidate);
                    }
                }
                SignalMessage::Answer { sdp, capabilities } => {
                    return Ok(Self {
                        sdp: RTCSessionDescription::answer(sdp)?,
                        pending,
                        capabilities,
                    });
                }
                _ => bail!("视频协商失败"),
            }
        }
    }

    pub fn video(&self) -> Result<VideoFormat> {
        let sdp = self.sdp.unmarshal()?;
        let supports = |name: &str| {
            sdp.get_payload_type_for_codec(&webrtc::sdp::util::Codec {
                name: name.into(),
                clock_rate: 90000,
                ..Default::default()
            })
            .is_ok()
        };
        if supports("H264") {
            return Ok(VideoFormat::H264);
        }
        #[cfg(ffmpeg)]
        if supports("VP8") {
            return Ok(VideoFormat::Vp8);
        }
        bail!("双方没有可用的视频编码格式")
    }
}

pub(crate) struct Peer {
    pub pc: Arc<RTCPeerConnection>,
    state: watch::Receiver<State>,
}

impl Peer {
    pub async fn new(
        start: StartConfig,
        link: &Signal,
        format: VideoFormat,
        retries: Option<feedback::Pending>,
    ) -> Result<Self> {
        let mut media = MediaEngine::default();
        media.register_codec(
            RTCRtpCodecParameters {
                capability: video_codec(format),
                payload_type: 106,
                ..Default::default()
            },
            RTPCodecType::Video,
        )?;
        media.register_header_extension(
            RTCRtpHeaderExtensionCapability {
                uri: "http://www.webrtc.org/experiments/rtp-hdrext/playout-delay".into(),
            },
            RTPCodecType::Video,
            None,
        )?;
        // The viewer requests a gap once, immediately. A second, periodic NACK
        // generator would keep requesting expired frames during congestion.
        for parameter in ["", "pli"] {
            media.register_feedback(
                RTCPFeedback {
                    typ: "nack".into(),
                    parameter: parameter.into(),
                },
                RTPCodecType::Video,
            );
        }
        let mut registry = Registry::new();
        registry.add(Box::new(Responder::builder().with_log2_size(9)));
        let interval = std::time::Duration::from_millis(250);
        let reports = if let Some(pending) = retries {
            // Wrap only outgoing feedback, before the report generator binds its writer.
            registry.add(Box::new(pending));
            feedback::SAMPLE_INTERVAL
        } else {
            interval
        };
        registry.add(Box::new(ReceiverReport::builder().with_interval(reports)));
        registry.add(Box::new(SenderReport::builder().with_interval(interval)));
        let registry = configure_twcc_receiver_only(registry, &mut media)?;
        let ice_servers = start
            .ice_servers
            .into_iter()
            .map(|entry| RTCIceServer {
                urls: entry.urls,
                username: entry.username.unwrap_or_default(),
                credential: entry.credential.unwrap_or_default(),
            })
            .collect();
        let relay_only = start.relay;
        let config = RTCConfiguration {
            ice_servers,
            ice_transport_policy: if relay_only {
                RTCIceTransportPolicy::Relay
            } else {
                RTCIceTransportPolicy::All
            },
            ..Default::default()
        };
        // Keep authenticated late packets for the same interval as the RTP reorder queue.
        let mut settings = SettingEngine::default();
        settings.set_srtp_replay_protection_window(512);
        if relay_only {
            // There are no direct candidates to wait for under a relay-only policy.
            settings.set_relay_acceptance_min_wait(Some(std::time::Duration::ZERO));
        }
        let api = APIBuilder::new()
            .with_setting_engine(settings)
            .with_media_engine(media)
            .with_interceptor_registry(registry)
            .build();
        let pc = Arc::new(api.new_peer_connection(config).await?);
        let outgoing = link.sender();
        pc.on_ice_candidate(Box::new(move |candidate| {
            let output = outgoing.clone();
            Box::pin(async move {
                if let Some(c) = candidate
                    && let Ok(init) = c.to_json()
                {
                    // The bundled video m-line is first. An empty mid is invalid in browsers.
                    let candidate = IceCandidate {
                        candidate: init.candidate,
                        sdp_mid: None,
                        sdp_mline_index: init.sdp_mline_index,
                        username_fragment: init.username_fragment,
                    };
                    let _ = output.send(SignalMessage::Candidate { candidate }).await;
                }
            })
        }));
        let (states, state) = watch::channel(State::New);
        pc.on_peer_connection_state_change(Box::new(move |next| {
            states.send_replace(next);
            Box::pin(async {})
        }));
        Ok(Self { pc, state })
    }

    pub async fn negotiate(
        &self,
        link: &mut Signal,
        offer: Option<Remote>,
    ) -> Result<SessionCapabilities> {
        let offerer = offer.is_none();
        let pc = &self.pc;
        if offerer {
            let created = pc.create_offer(None).await?;
            let sdp = created.sdp.clone();
            pc.set_local_description(created).await?;
            link.send(SignalMessage::Offer {
                sdp,
                capabilities: SessionCapabilities::viewer_offer(),
            })
            .await?;
        }
        let remote = match offer {
            Some(offer) => offer,
            None => Remote::receive_answer(link).await?,
        };
        pc.set_remote_description(remote.sdp).await?;
        for candidate in remote.pending {
            pc.add_ice_candidate(to_rtc_candidate(candidate)).await?;
        }
        if !offerer {
            let answer = pc.create_answer(None).await?;
            let sdp = answer.sdp.clone();
            pc.set_local_description(answer).await?;
            link.send(SignalMessage::Answer {
                sdp,
                capabilities: SessionCapabilities::host_answer(remote.capabilities),
            })
            .await?;
        }
        Ok(remote.capabilities)
    }

    async fn add(&self, msg: SignalMessage) -> Result<()> {
        let SignalMessage::Candidate { candidate } = msg else {
            bail!("不支持重新协商");
        };
        self.pc
            .add_ice_candidate(to_rtc_candidate(candidate))
            .await?;
        Ok(())
    }

    pub async fn monitor(
        &mut self,
        link: &mut Signal,
        connected: tokio::sync::oneshot::Sender<()>,
    ) -> Result<()> {
        let mut ready = Some(connected);
        let deadline = tokio::time::sleep(std::time::Duration::from_secs(30));
        tokio::pin!(deadline);
        loop {
            let state = *self.state.borrow_and_update();
            match state {
                State::Failed | State::Closed | State::Disconnected => bail!("媒体连接已断开"),
                State::Connected => {
                    if let Some(notify) = ready.take() {
                        let _ = notify.send(());
                    }
                }
                _ => {}
            }
            tokio::select! {
                _=&mut deadline, if ready.is_some()=>bail!("媒体连接超时，请检查中继配置"),
                result=self.state.changed()=>result?,
                msg=link.recv()=>match msg {
                    Some(v)=>self.add(v).await?,
                    None=>return Ok(()),
                },
            }
        }
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        let pc = self.pc.clone();
        tokio::spawn(async move {
            let _ = pc.close().await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::sync::oneshot;

    #[tokio::test]
    async fn early_candidates_buffer_up_to_limit_and_peers_connect_over_memory_signal() {
        // 1) Early trickle-ICE candidates arriving before Offer are capped at 64, and browser-style
        // offers without input_feedback keep input_feedback disabled in host_answer.
        let (mut host_sig, viewer_sig) = Signal::memory_pair();
        for i in 0..70 {
            viewer_sig
                .send(SignalMessage::Candidate {
                    candidate: IceCandidate {
                        candidate: format!(
                            "candidate:{i} 1 UDP 2122252543 127.0.0.1 50000 typ host"
                        ),
                        sdp_mid: None,
                        sdp_mline_index: Some(0),
                        username_fragment: None,
                    },
                })
                .await
                .unwrap();
        }

        // Build a minimal real WebRTC offer SDP via Peer over another memory pair.
        let (mut viewer_link, mut host_link) = Signal::memory_pair();
        let mut viewer_peer = Peer::new(
            StartConfig {
                ice_servers: vec![],
                relay: false,
            },
            &viewer_link,
            VideoFormat::H264,
            None,
        )
        .await
        .unwrap();
        let mut host_peer = Peer::new(
            StartConfig {
                ice_servers: vec![],
                relay: false,
            },
            &host_link,
            VideoFormat::H264,
            None,
        )
        .await
        .unwrap();
        viewer_peer
            .pc
            .add_transceiver_from_kind(
                RTPCodecType::Video,
                Some(webrtc::rtp_transceiver::RTCRtpTransceiverInit {
                    direction: webrtc::rtp_transceiver::rtp_transceiver_direction::RTCRtpTransceiverDirection::Recvonly,
                    send_encodings: vec![],
                }),
            )
            .await
            .unwrap();
        let _dc = viewer_peer
            .pc
            .create_data_channel("control", None)
            .await
            .unwrap();

        let (v_caps, h_caps) =
            tokio::try_join!(viewer_peer.negotiate(&mut viewer_link, None), async {
                let offer = Remote::receive_offer(&mut host_link).await?;
                assert!(matches!(offer.video()?, VideoFormat::H264));
                host_peer.negotiate(&mut host_link, Some(offer)).await
            })
            .unwrap();
        assert_eq!(
            v_caps,
            SessionCapabilities {
                ordered_motion: true,
                positioned_wheel: true,
                refresh_video: true,
                input_feedback: true,
            }
        );
        assert!(h_caps.input_feedback);

        // Reuse the valid SDP to verify the 64-candidate cap and browser capability negotiation.
        let sdp = viewer_peer.pc.local_description().await.unwrap().sdp;
        viewer_sig
            .send(SignalMessage::Offer {
                sdp,
                capabilities: SessionCapabilities::default(),
            })
            .await
            .unwrap();
        let buffered = Remote::receive_offer(&mut host_sig).await.unwrap();
        assert_eq!(buffered.pending.len(), EARLY_CANDIDATE_LIMIT);
        let browser_answer = SessionCapabilities::host_answer(buffered.capabilities);
        assert!(
            browser_answer.ordered_motion
                && browser_answer.positioned_wheel
                && browser_answer.refresh_video
                && !browser_answer.input_feedback
        );

        // 2) Full monitor reaches Connected over memory signaling, then rejects mid-session renegotiation.
        let (v_ready_tx, v_ready_rx) = oneshot::channel();
        let (h_ready_tx, h_ready_rx) = oneshot::channel();
        let v_sender = viewer_link.sender();
        let monitor_host =
            tokio::spawn(async move { host_peer.monitor(&mut host_link, h_ready_tx).await });
        let monitor_viewer =
            tokio::spawn(async move { viewer_peer.monitor(&mut viewer_link, v_ready_tx).await });

        tokio::time::timeout(Duration::from_secs(5), async {
            let _ = tokio::join!(v_ready_rx, h_ready_rx);
        })
        .await
        .unwrap();

        v_sender
            .send(SignalMessage::Offer {
                sdp: String::new(),
                capabilities: SessionCapabilities::default(),
            })
            .await
            .unwrap();
        let host_err = tokio::time::timeout(Duration::from_secs(2), monitor_host)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert!(host_err.to_string().contains("不支持重新协商"));
        monitor_viewer.abort();
    }
}
