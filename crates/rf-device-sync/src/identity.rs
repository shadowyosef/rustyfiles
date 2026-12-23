//! The device's own id and the short fingerprint a user compares.
//!
//! The id is random and made once (kept in `device-sync.toml`), so two
//! devices never share one. The fingerprint is a readable slice of a hash of
//! it: short enough to read aloud or type into a chat, long enough that two
//! devices do not look alike by accident. It is not a secret - discovery
//! announces it - it only helps a person tell devices apart.

use crate::auth;

/// A new random device id: 32 hex characters (16 bytes).
pub fn new_device() -> Result<String, String> {
    auth::random_hex(16)
}

/// 8 hex characters: stable for one device, different for another.
pub fn fingerprint(device: &str) -> String {
    // FNV-1a: a fixed, dependency-free hash, so the same id gives the same
    // fingerprint on every platform and in every release (a std hasher is
    // allowed to change between releases, and a fingerprint that changes
    // would make users distrust a device they already approved).
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in device.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    // Mix the high bits in: FNV's low bits alone are the weaker half.
    let mixed = hash ^ (hash >> 32);
    format!("{:08x}", (mixed & 0xffff_ffff) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_id_is_32_hex_and_random() {
        let first = new_device().unwrap();
        assert_eq!(first.len(), 32);
        assert!(first.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(first, new_device().unwrap());
    }

    #[test]
    fn a_fingerprint_is_short_stable_and_distinct() {
        let device = "0123456789abcdef0123456789abcdef";
        let print = fingerprint(device);
        assert_eq!(print.len(), 8);
        assert!(print.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(print, fingerprint(device), "the same id, the same print");
        assert_ne!(print, fingerprint("0123456789abcdef0123456789abcdee"));
        // A one-character change flips the print, not just its end.
        assert_ne!(fingerprint("abc"), fingerprint("abd"));
    }
}
