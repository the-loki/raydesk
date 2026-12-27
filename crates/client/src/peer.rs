use crate::{codec::VideoFormat, input_wire::feedback, signal::Signal};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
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

pub(crate) struct Remote {
    sdp: RTCSessionDescription,
    pending: Vec<Value>,
    input: InputCapabilities,
}

pub(crate) struct InputCapabilities {
    pub ordered_motion: bool,
    pub positioned_wheel: bool,
    pub input_feedback: bool,
}

impl Remote {
    pub async fn receive(link: &mut Signal, kind: &str) -> Result<Self> {
        let mut pending = Vec::new();
        loop {
            let msg = link.incoming.recv().await.context("信令已断开")?;
            if msg["type"] == "candidate" && pending.len() < 64 {
                pending.push(msg);
                continue;
            }
            ensure!(msg["type"] == kind, "视频协商失败");
            return Ok(Self {
                input: InputCapabilities {
                    ordered_motion: msg["orderedMotion"] == true,
                    positioned_wheel: msg["positionedWheel"] == true,
                    input_feedback: msg["inputFeedback"] == 1,
                },
                sdp: serde_json::from_value(msg)?,
                pending,
            });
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
        start: Value,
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
        let mut ice_servers = vec![];
        for entry in start["iceServers"].as_array().context("无效的网络配置")? {
            ice_servers.push(RTCIceServer {
                urls: serde_json::from_value(entry["urls"].clone())?,
                username: entry["username"].as_str().unwrap_or_default().to_owned(),
                credential: entry["credential"].as_str().unwrap_or_default().to_owned(),
            });
        }
        let relay_only = start["relay"] == true;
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
        let outgoing = link.outgoing.clone();
        pc.on_ice_candidate(Box::new(move |candidate| {
            let output = outgoing.clone();
            Box::pin(async move {
                if let Some(c) = candidate
                    && let Ok(mut init) = c.to_json()
                {
                    // The bundled video m-line is first. An empty mid is invalid in browsers.
                    init.sdp_mid = None;
                    let _ = output
                        .send(json!({"type":"candidate","candidate":init}))
                        .await;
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
    ) -> Result<InputCapabilities> {
        let offerer = offer.is_none();
        let pc = &self.pc;
        if offerer {
            let offer = pc.create_offer(None).await?;
            pc.set_local_description(offer.clone()).await?;
            let mut message = serde_json::to_value(offer)?;
            message["inputFeedback"] = json!(1);
            link.outgoing.send(message).await?;
        }
        let remote = match offer {
            Some(offer) => offer,
            None => Remote::receive(link, "answer").await?,
        };
        pc.set_remote_description(remote.sdp).await?;
        for candidate in remote.pending {
            self.add(candidate).await?;
        }
        if !offerer {
            let answer = pc.create_answer(None).await?;
            pc.set_local_description(answer.clone()).await?;
            let mut message = serde_json::to_value(answer)?;
            message["orderedMotion"] = json!(true);
            message["positionedWheel"] = json!(true);
            message["refreshVideo"] = json!(true);
            if remote.input.input_feedback {
                message["inputFeedback"] = json!(1);
            }
            link.outgoing.send(message).await?;
        }
        Ok(remote.input)
    }

    async fn add(&self, msg: Value) -> Result<()> {
        ensure!(msg["type"] == "candidate", "不支持重新协商");
        let candidate: RTCIceCandidateInit = serde_json::from_value(msg["candidate"].clone())?;
        self.pc.add_ice_candidate(candidate).await?;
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
                msg=link.incoming.recv()=>match msg {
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
