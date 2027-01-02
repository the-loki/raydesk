use crate::{
    codec::VideoFormat,
    signal::{Signal, StartWebRtc},
    sound::RATE,
};
use anyhow::{Context, Result, bail};
use raydesk_shared::signal::{IceCandidate, SessionCapabilities, SignalMessage};
use std::sync::Arc;
use tokio::sync::watch;
use webrtc::{
    api::{
        APIBuilder,
        interceptor_registry::configure_twcc_receiver_only,
        media_engine::{MIME_TYPE_H264, MIME_TYPE_OPUS, MediaEngine},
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
    rtp_transceiver::{
        RTCPFeedback,
        rtp_codec::{
            RTCRtpCodecCapability, RTCRtpCodecParameters, RTCRtpHeaderExtensionCapability,
            RTPCodecType,
        },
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

pub(crate) fn sound_codec() -> RTCRtpCodecCapability {
    RTCRtpCodecCapability {
        mime_type: MIME_TYPE_OPUS.into(),
        sdp_fmtp_line: "minptime=5;stereo=1".into(),
        clock_rate: RATE,
        channels: 2,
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

pub(crate) struct RemoteOffer {
    sdp: RTCSessionDescription,
    pending: Vec<IceCandidate>,
}

impl RemoteOffer {
    pub async fn receive(link: &mut Signal) -> Result<Self> {
        let mut pending = Vec::new();
        loop {
            match link
                .recv()
                .await
                .context(t!("error.session.signaling_lost"))?
            {
                SignalMessage::Candidate { candidate } => {
                    if pending.len() < EARLY_CANDIDATE_LIMIT {
                        pending.push(candidate);
                    }
                }
                SignalMessage::Offer { sdp, .. } => {
                    return Ok(Self {
                        sdp: RTCSessionDescription::offer(sdp)?,
                        pending,
                    });
                }
                _ => bail!(t!("error.session.video_negotiation")),
            }
        }
    }

    /// Older pages have no place for sound.
    pub fn takes_sound(&self) -> Result<bool> {
        let sdp = self.sdp.unmarshal()?;
        let parts = &sdp.media_descriptions;
        Ok(parts.iter().any(|part| part.media_name.media == "audio"))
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
        bail!(t!("error.session.video_format"))
    }
}

pub(crate) struct Peer {
    pub pc: Arc<RTCPeerConnection>,
    state: watch::Receiver<State>,
}

impl Peer {
    pub async fn new(start: StartWebRtc, link: &Signal, format: VideoFormat) -> Result<Self> {
        let mut media = MediaEngine::default();
        media.register_codec(
            RTCRtpCodecParameters {
                capability: video_codec(format),
                payload_type: 106,
                ..Default::default()
            },
            RTPCodecType::Video,
        )?;
        media.register_codec(
            RTCRtpCodecParameters {
                capability: sound_codec(),
                payload_type: 111,
                ..Default::default()
            },
            RTPCodecType::Audio,
        )?;
        media.register_header_extension(
            RTCRtpHeaderExtensionCapability {
                uri: "http://www.webrtc.org/experiments/rtp-hdrext/playout-delay".into(),
            },
            RTPCodecType::Video,
            None,
        )?;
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
        registry.add(Box::new(ReceiverReport::builder().with_interval(interval)));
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
        let mut settings = SettingEngine::default();
        settings.set_srtp_replay_protection_window(512);
        if relay_only {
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

    pub async fn answer(&self, link: &mut Signal, offer: RemoteOffer) -> Result<()> {
        let pc = &self.pc;
        pc.set_remote_description(offer.sdp).await?;
        for candidate in offer.pending {
            pc.add_ice_candidate(to_rtc_candidate(candidate)).await?;
        }
        let answer = pc.create_answer(None).await?;
        let sdp = answer.sdp.clone();
        pc.set_local_description(answer).await?;
        link.send(SignalMessage::Answer {
            sdp,
            capabilities: SessionCapabilities::host_answer(),
        })
        .await?;
        Ok(())
    }

    async fn add(&self, msg: SignalMessage) -> Result<()> {
        let SignalMessage::Candidate { candidate } = msg else {
            bail!(t!("error.session.renegotiation"));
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
                State::Failed | State::Closed | State::Disconnected => {
                    bail!(t!("error.session.media_lost"))
                }
                State::Connected => {
                    if let Some(notify) = ready.take() {
                        let _ = notify.send(());
                    }
                }
                _ => {}
            }
            tokio::select! {
                _=&mut deadline, if ready.is_some()=>bail!(t!("error.session.media_timeout")),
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
    use webrtc::rtp_transceiver::{
        RTCRtpTransceiverInit, rtp_transceiver_direction::RTCRtpTransceiverDirection,
    };

    #[tokio::test]
    async fn browser_offer_buffers_candidates_connects_to_host_answerer_and_rejects_renegotiation()
    {
        let mut media = MediaEngine::default();
        media
            .register_codec(
                RTCRtpCodecParameters {
                    capability: video_codec(VideoFormat::H264),
                    payload_type: 106,
                    ..Default::default()
                },
                RTPCodecType::Video,
            )
            .unwrap();
        let browser_api = APIBuilder::new().with_media_engine(media).build();
        let browser = Arc::new(
            browser_api
                .new_peer_connection(RTCConfiguration::default())
                .await
                .unwrap(),
        );
        browser
            .add_transceiver_from_kind(
                RTPCodecType::Video,
                Some(RTCRtpTransceiverInit {
                    direction: RTCRtpTransceiverDirection::Recvonly,
                    send_encodings: vec![],
                }),
            )
            .await
            .unwrap();
        let _dc = browser.create_data_channel("control", None).await.unwrap();

        // 1) Verify 64-candidate early buffering limit before Offer arrives.
        let (mut early_host, early_browser) = Signal::memory_pair();
        for i in 0..70 {
            early_browser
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
        let offer = browser.create_offer(None).await.unwrap();
        early_browser
            .send(SignalMessage::Offer {
                sdp: offer.sdp.clone(),
                capabilities: SessionCapabilities::default(),
            })
            .await
            .unwrap();
        let buffered = RemoteOffer::receive(&mut early_host).await.unwrap();
        assert_eq!(buffered.pending.len(), EARLY_CANDIDATE_LIMIT);

        // 2) End-to-end Browser offer -> Host Peer answer -> Connected -> reject renegotiation.
        let (mut browser_link, mut host_link) = Signal::memory_pair();
        let b_out = browser_link.sender();
        browser.on_ice_candidate(Box::new(move |cand| {
            let out = b_out.clone();
            Box::pin(async move {
                if let Some(c) = cand
                    && let Ok(init) = c.to_json()
                {
                    let _ = out
                        .send(SignalMessage::Candidate {
                            candidate: IceCandidate {
                                candidate: init.candidate,
                                sdp_mid: None,
                                sdp_mline_index: init.sdp_mline_index,
                                username_fragment: init.username_fragment,
                            },
                        })
                        .await;
                }
            })
        }));

        browser.set_local_description(offer.clone()).await.unwrap();
        browser_link
            .send(SignalMessage::Offer {
                sdp: offer.sdp,
                capabilities: SessionCapabilities::default(),
            })
            .await
            .unwrap();

        let received = RemoteOffer::receive(&mut host_link).await.unwrap();
        assert!(matches!(received.video().unwrap(), VideoFormat::H264));
        let mut host_peer = Peer::new(
            StartWebRtc {
                ice_servers: vec![],
                relay: false,
            },
            &host_link,
            VideoFormat::H264,
        )
        .await
        .unwrap();
        host_peer.answer(&mut host_link, received).await.unwrap();

        let (h_ready_tx, h_ready_rx) = oneshot::channel();
        let monitor_host =
            tokio::spawn(async move { host_peer.monitor(&mut host_link, h_ready_tx).await });

        loop {
            match browser_link.recv().await.unwrap() {
                SignalMessage::Answer { sdp, capabilities } => {
                    assert_eq!(capabilities, SessionCapabilities::host_answer());
                    browser
                        .set_remote_description(RTCSessionDescription::answer(sdp).unwrap())
                        .await
                        .unwrap();
                    break;
                }
                SignalMessage::Candidate { candidate } => {
                    browser
                        .add_ice_candidate(to_rtc_candidate(candidate))
                        .await
                        .unwrap();
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        let b_clone = browser.clone();
        let b_sender = browser_link.sender();
        let trickle = tokio::spawn(async move {
            while let Some(SignalMessage::Candidate { candidate }) = browser_link.recv().await {
                let _ = b_clone.add_ice_candidate(to_rtc_candidate(candidate)).await;
            }
        });

        tokio::time::timeout(Duration::from_secs(5), h_ready_rx)
            .await
            .unwrap()
            .unwrap();

        b_sender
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
        assert!(
            host_err
                .to_string()
                .contains("Renegotiation is not supported")
        );
        trickle.abort();
        let _ = browser.close().await;
    }
}
