//! Basic Auth for the Web Share server and the Argon2 hash of its password.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use argon2::Argon2;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use base64::Engine as _;

/// How long a right `Authorization` header is remembered, so the Argon2 check
/// (deliberately slow) runs once per session and not on every request, video
/// ranges included.
const REMEMBER: Duration = Duration::from_secs(10 * 60);
/// The most headers remembered at once.
const MAX_REMEMBERED: usize = 64;

/// Hashes a password for `ShareConfig::password_hash` (Argon2id, PHC string).
pub fn hash_password(password: &str) -> anyhow::Result<String> {
    let salt = random_salt();
    let hash = Argon2::default()
        .hash_password_with_salt(password.as_bytes(), &salt)
        .map_err(|e| anyhow::anyhow!("password hash: {e}"))?;
    Ok(hash.to_string())
}

/// Whether `password` is the one `hash` was made from.
pub fn verify_password(hash: &str, password: &str) -> bool {
    Argon2::default().verify_password(password.as_bytes(), hash).is_ok()
}

/// Whether a Basic `Authorization` header carries this user and password.
pub fn check_basic(header: Option<&str>, username: &str, password_hash: &str) -> bool {
    let Some(value) = header else { return false };
    let Some(encoded) = value.strip_prefix("Basic ").or_else(|| value.strip_prefix("basic ")) else { return false };
    let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(encoded.trim()) else { return false };
    let Ok(text) = String::from_utf8(raw) else { return false };
    let Some((user, password)) = text.split_once(':') else { return false };
    user == username && verify_password(password_hash, password)
}

/// The value of the `Authorization` header for a user and password (the client's side).
pub fn basic_header(username: &str, password: &str) -> String {
    let raw = format!("{username}:{password}");
    format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(raw))
}

/// Right headers already checked, so the password is hashed once per session.
#[derive(Default)]
pub struct AuthCache(Mutex<HashMap<String, Instant>>);

impl AuthCache {
    /// Whether the header is right: remembered from an earlier check or checked
    /// now against the stored hash.
    pub fn check(&self, header: Option<&str>, username: &str, password_hash: &str) -> bool {
        let Some(header) = header else { return false };
        {
            let mut seen = self.0.lock().unwrap_or_else(|e| e.into_inner());
            seen.retain(|_, at| at.elapsed() < REMEMBER);
            if seen.contains_key(header) {
                return true;
            }
        }
        if !check_basic(Some(header), username, password_hash) {
            return false;
        }
        let mut seen = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if seen.len() >= MAX_REMEMBERED {
            seen.clear();
        }
        seen.insert(header.to_string(), Instant::now());
        true
    }
}

/// A salt for one hash: unique is what it must be (it is not a secret), so the
/// clock, the process and a counter are mixed instead of adding a random crate.
fn random_salt() -> [u8; 16] {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut a = nanos ^ (std::process::id() as u64).rotate_left(32) ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut b = n ^ 0xA24B_AED4_963E_E407 ^ nanos.rotate_left(17);
    let mut out = [0u8; 16];
    for (i, chunk) in out.chunks_mut(8).enumerate() {
        // splitmix64
        let seed = if i == 0 { &mut a } else { &mut b };
        *seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = *seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        chunk.copy_from_slice(&z.to_le_bytes()[..chunk.len()]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_round_trips() {
        let hash = hash_password("correct horse").unwrap();
        assert!(verify_password(&hash, "correct horse"));
        assert!(!verify_password(&hash, "wrong horse"));
        // two hashes of one password differ (their salt does)
        assert_ne!(hash, hash_password("correct horse").unwrap());
    }

    #[test]
    fn basic_auth_reads_user_and_password() {
        let hash = hash_password("pw:with:colons").unwrap();
        let header = basic_header("me", "pw:with:colons");
        assert!(check_basic(Some(&header), "me", &hash));
        assert!(!check_basic(Some(&header), "you", &hash));
        assert!(!check_basic(Some("Basic !!!"), "me", &hash));
        assert!(!check_basic(None, "me", &hash));
        // the password may hold the colon
        assert!(verify_password(&hash, "pw:with:colons"));
    }

    #[test]
    fn the_cache_remembers_a_right_header() {
        let hash = hash_password("pw").unwrap();
        let cache = AuthCache::default();
        let header = basic_header("u", "pw");
        assert!(cache.check(Some(&header), "u", &hash));
        assert!(cache.check(Some(&header), "u", &hash));
        assert!(!cache.check(Some(&basic_header("u", "no")), "u", &hash));
    }
}
