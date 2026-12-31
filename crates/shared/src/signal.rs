use serde::{Deserialize, Serialize};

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
}

impl SessionCapabilities {
    pub fn host_answer() -> Self {
        Self {
            ordered_motion: true,
            positioned_wheel: true,
            refresh_video: true,
        }
    }
}

fn is_false(flag: &bool) -> bool {
    !*flag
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
    /// Tells a machine what the server knows it as. Older servers send no details.
    Ready {
        #[serde(default)]
        id: i64,
        #[serde(default)]
        organization: String,
        #[serde(default)]
        account: String,
    },
    Request {
        /// Empty when the caller has no account.
        user: String,
        /// The caller's account enrolled this machine.
        #[serde(default)]
        own: bool,
    },
    /// What a caller offers to a machine of someone else, before anything else.
    Unlock {
        secret: String,
    },
    /// The machine did not take what the caller offered.
    Refused,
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
        /// The name of the machine, for the caller.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        name: String,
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
