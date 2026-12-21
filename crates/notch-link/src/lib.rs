//! Shadow Link: the shared cross-platform core (no UI).
//!
//! Split by responsibility: identity, framing, (next) handshake, session and
//! feature channels. Used by the desktop app, the Android shell and the relay.

pub mod discovery;
pub mod framing;
pub mod handshake;
pub mod hex;
pub mod identity;
pub mod pairing;
pub mod paths;
pub mod peer;
pub mod session;
pub mod transport;
pub mod trusted;

pub use notch_link_proto as proto;
