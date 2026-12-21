//! The device's long-term Link identity (X25519 keypair + fingerprint).

use crate::paths;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Stored {
    private: String,
    public: String,
}

#[derive(Clone)]
pub struct Identity {
    pub private: [u8; 32],
    pub public: [u8; 32],
}

impl Identity {
    pub fn load_or_create() -> Self {
        if let Some(identity) = Self::load() {
            return identity;
        }
        let identity = Self::generate();
        identity.save();
        identity
    }

    /// Human-checkable short fingerprint (shown during pairing).
    pub fn fingerprint(&self) -> String {
        use sha2::{Digest, Sha256};
        let hash = Sha256::digest(self.public);
        hash.iter()
            .take(6)
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":")
    }

    fn load() -> Option<Self> {
        let raw = std::fs::read_to_string(path()).ok()?;
        let stored: Stored = serde_json::from_str(&raw).ok()?;
        Some(Self {
            private: parse_hex(&stored.private)?,
            public: parse_hex(&stored.public)?,
        })
    }

    fn save(&self) {
        let _ = paths::ensure_config_dir();
        let stored = Stored {
            private: to_hex(&self.private),
            public: to_hex(&self.public),
        };
        if let Ok(json) = serde_json::to_string_pretty(&stored) {
            let _ = std::fs::write(path(), json);
        }
    }

    /// A fresh random identity that is not saved (tests, ephemeral peers).
    pub fn generate() -> Self {
        let Ok(params) = "Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s".parse() else {
            return Self {
                private: [0; 32],
                public: [0; 32],
            };
        };
        let builder = snow::Builder::new(params);
        let Ok(keypair) = builder.generate_keypair() else {
            return Self {
                private: [0; 32],
                public: [0; 32],
            };
        };
        let mut private = [0u8; 32];
        let mut public = [0u8; 32];
        private.copy_from_slice(&keypair.private);
        public.copy_from_slice(&keypair.public);
        Self { private, public }
    }
}

fn path() -> std::path::PathBuf {
    paths::config_dir().join("link-identity.json")
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn parse_hex(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, chunk) in text.as_bytes().chunks(2).enumerate() {
        let s = std::str::from_utf8(chunk).ok()?;
        out[i] = u8::from_str_radix(s, 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_roundtrip() {
        let bytes = [7u8; 32];
        assert_eq!(parse_hex(&to_hex(&bytes)), Some(bytes));
        assert_eq!(parse_hex("zz"), None);
    }

    #[test]
    fn fingerprint_is_short_and_stable() {
        let identity = Identity::generate();
        let fp = identity.fingerprint();
        assert_eq!(fp.matches(':').count(), 5);
        assert_eq!(fp, identity.fingerprint());
        assert_ne!(fp, Identity::generate().fingerprint());
    }
}
