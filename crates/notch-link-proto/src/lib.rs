//! Wire types shared by every Shadow Link endpoint (Windows, Android, relay).

use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Platform {
    Windows,
    Android,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub name: String,
    pub platform: Platform,
    pub version: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Capability {
    Sync,
    Clipboard,
    Notifications,
    Media,
    Calls,
    Camera,
    Screen,
    Input,
    Storage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CallKind {
    Dial,
    Answer,
    Hangup,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputEvent {
    /// move, down, up, wheel, key, text.
    pub kind: String,
    pub x: f32,
    pub y: f32,
    pub key: String,
}

/// One protocol message. Sent inside encrypted frames.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum Message {
    Hello {
        version: u32,
        device: DeviceInfo,
        capabilities: Vec<Capability>,
    },
    PairRequest {
        code: String,
        device: DeviceInfo,
    },
    PairAccepted,
    PairRejected {
        reason: String,
    },
    Clipboard {
        text: String,
        sensitive: bool,
    },
    Notification {
        app: String,
        title: String,
        body: String,
    },
    Media {
        title: String,
        artist: String,
        playing: bool,
    },
    MediaCommand {
        action: String,
    },
    Input {
        event: InputEvent,
    },
    CallAction {
        number: String,
        action: CallKind,
    },
    Sms {
        number: String,
        text: String,
    },
    FileOffer {
        name: String,
        size: u64,
        hash: String,
    },
    FileChunk {
        /// Base64 of the raw bytes (JSON frames are text).
        data: String,
    },
    FileDone,
    ScreenFrame {
        /// Base64 of the JPEG frame.
        jpeg: String,
    },
    CameraFrame {
        /// Base64 of the JPEG frame.
        jpeg: String,
    },
    /// Opaque payload of a module sync channel (Monefy state, ...).
    ModuleSync {
        module: String,
        kind: String,
        payload: serde_json::Value,
    },
    Ping,
    Pong,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_roundtrip() {
        let msg = Message::Hello {
            version: PROTOCOL_VERSION,
            device: DeviceInfo {
                name: "laptop".into(),
                platform: Platform::Windows,
                version: "0.1.0".into(),
            },
            capabilities: vec![Capability::Clipboard, Capability::Screen],
        };
        let json = serde_json::to_string(&msg).unwrap();
        let back: Message = serde_json::from_str(&json).unwrap();
        assert_eq!(msg, back);
    }

    #[test]
    fn clipboard_roundtrip() {
        let msg = Message::Clipboard {
            text: "مرحبا".into(),
            sensitive: false,
        };
        let json = serde_json::to_vec(&msg).unwrap();
        assert_eq!(serde_json::from_slice::<Message>(&json).unwrap(), msg);
    }

    #[test]
    fn module_sync_roundtrip() {
        let msg = Message::ModuleSync {
            module: "monefy".into(),
            kind: "monefy_sync".into(),
            payload: serde_json::json!({ "action": "push", "state": { "baseCurrency": "JOD" } }),
        };
        let json = serde_json::to_vec(&msg).unwrap();
        assert_eq!(serde_json::from_slice::<Message>(&json).unwrap(), msg);
    }
}
