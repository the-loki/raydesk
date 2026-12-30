use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use std::fmt;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct IceServer {
    pub urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct IceCandidate {
    pub candidate: String,
    #[serde(rename = "sdpMid", default, skip_serializing_if = "Option::is_none")]
    pub sdp_mid: Option<String>,
    #[serde(
        rename = "sdpMLineIndex",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub sdp_mline_index: Option<u16>,
    #[serde(
        rename = "usernameFragment",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub username_fragment: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Default, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionCapabilities {
    #[serde(default, skip_serializing_if = "is_false")]
    pub ordered_motion: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub positioned_wheel: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub refresh_video: bool,
    #[serde(
        default,
        skip_serializing_if = "is_false",
        serialize_with = "serialize_feedback_version",
        deserialize_with = "deserialize_feedback_version"
    )]
    pub input_feedback: bool,
}

impl SessionCapabilities {
    pub fn viewer_offer() -> Self {
        Self {
            input_feedback: true,
            ..Self::default()
        }
    }

    pub fn host_answer(offer: Self) -> Self {
        Self {
            ordered_motion: true,
            positioned_wheel: true,
            refresh_video: true,
            input_feedback: offer.input_feedback,
        }
    }
}

fn is_false(flag: &bool) -> bool {
    !*flag
}

fn serialize_feedback_version<S: Serializer>(
    enabled: &bool,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if *enabled {
        serializer.serialize_u8(1)
    } else {
        serializer.serialize_u8(0)
    }
}

fn deserialize_feedback_version<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<bool, D::Error> {
    struct FeedbackVisitor;

    impl<'de> de::Visitor<'de> for FeedbackVisitor {
        type Value = bool;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("an integer feedback protocol version")
        }

        fn visit_u64<E: de::Error>(self, value: u64) -> Result<bool, E> {
            Ok(value == 1)
        }

        fn visit_i64<E: de::Error>(self, value: i64) -> Result<bool, E> {
            Ok(value == 1)
        }

        fn visit_f64<E: de::Error>(self, value: f64) -> Result<bool, E> {
            Ok(value == 1.0)
        }

        fn visit_bool<E: de::Error>(self, _: bool) -> Result<bool, E> {
            Ok(false)
        }

        fn visit_none<E: de::Error>(self) -> Result<bool, E> {
            Ok(false)
        }

        fn visit_unit<E: de::Error>(self) -> Result<bool, E> {
            Ok(false)
        }

        fn visit_some<D2: Deserializer<'de>>(self, deserializer: D2) -> Result<bool, D2::Error> {
            deserializer.deserialize_any(self)
        }
    }

    deserializer.deserialize_any(FeedbackVisitor)
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TransportMode {
    #[default]
    WebRtc,
    Native,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SignalMessage {
    Ready,
    Request {
        user: String,
    },
    Accept,
    Start {
        #[serde(rename = "iceServers")]
        ice_servers: Vec<IceServer>,
        #[serde(default)]
        relay: bool,
    },
    Offer {
        sdp: String,
        #[serde(flatten, default)]
        capabilities: SessionCapabilities,
    },
    Answer {
        sdp: String,
        #[serde(flatten, default)]
        capabilities: SessionCapabilities,
    },
    Candidate {
        candidate: IceCandidate,
    },
    StartNative {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "relayAddr", default, skip_serializing_if = "Option::is_none")]
        relay_addr: Option<String>,
        #[serde(
            rename = "relayToken",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        relay_token: Option<String>,
        #[serde(default)]
        relay: bool,
    },
    NativeOffer {
        #[serde(rename = "publicKey")]
        public_key: String,
        version: u8,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        candidates: Vec<String>,
    },
    NativeAnswer {
        #[serde(rename = "publicKey")]
        public_key: String,
        version: u8,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        candidates: Vec<String>,
    },
    NativeCandidate {
        addr: String,
    },
}
