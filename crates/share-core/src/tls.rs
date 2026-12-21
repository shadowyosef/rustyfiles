//! Self-signed TLS material for the optional HTTPS mode.
//!
//! Browsers still warn about a self-signed certificate, but after accepting
//! it the page is a secure context: service workers, clipboard and PWA work.

use std::path::Path;

use base64::Engine;

pub struct TlsFiles {
    pub cert_pem: Vec<u8>,
    pub key_pem: Vec<u8>,
}

/// Reuses `<dir>/tls-cert.pem` + `tls-key.pem`, or creates them.
pub fn ensure(dir: &Path, alt_names: &[String]) -> Result<TlsFiles, String> {
    let cert_path = dir.join("tls-cert.pem");
    let key_path = dir.join("tls-key.pem");
    if let (Ok(cert), Ok(key)) = (std::fs::read(&cert_path), std::fs::read(&key_path)) {
        return Ok(TlsFiles {
            cert_pem: cert,
            key_pem: key,
        });
    }
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let mut names = vec!["localhost".to_string(), "shadow-notch.local".to_string()];
    names.extend(alt_names.iter().cloned());
    let certified =
        rcgen::generate_simple_self_signed(names).map_err(|error| error.to_string())?;
    let cert_pem = certified.cert.pem();
    let key_pem = encode_pem("PRIVATE KEY", &certified.signing_key.serialize_der());
    std::fs::write(&cert_path, cert_pem.as_bytes()).map_err(|error| error.to_string())?;
    std::fs::write(&key_path, key_pem.as_bytes()).map_err(|error| error.to_string())?;
    Ok(TlsFiles {
        cert_pem: cert_pem.into_bytes(),
        key_pem: key_pem.into_bytes(),
    })
}

/// PKCS#8 PEM with 64-column base64, as rustls-pemfile expects.
fn encode_pem(label: &str, der: &[u8]) -> String {
    let encoded = base64::engine::general_purpose::STANDARD.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for chunk in encoded.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_and_reuses_certificate() {
        let dir = tempfile::tempdir().unwrap();
        let first = ensure(dir.path(), &["192.168.1.5".to_string()]).unwrap();
        assert!(first.cert_pem.starts_with(b"-----BEGIN CERTIFICATE-----"));
        assert!(first.key_pem.starts_with(b"-----BEGIN PRIVATE KEY-----"));
        let second = ensure(dir.path(), &[]).unwrap();
        assert_eq!(first.cert_pem, second.cert_pem);
        assert_eq!(first.key_pem, second.key_pem);
    }

    #[test]
    fn pem_is_wrapped_at_64_columns() {
        let pem = encode_pem("PRIVATE KEY", &[7u8; 100]);
        for line in pem.lines().filter(|line| !line.starts_with("-----")) {
            assert!(line.len() <= 64);
        }
    }
}
