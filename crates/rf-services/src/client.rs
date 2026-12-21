//! The other side of Web Share: browsing a device's server (listing,
//! downloading), with the sign-in kept in memory for this session.

use std::path::{Path, PathBuf};

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};

use crate::auth::basic_header;
use crate::error::ShareError;
use crate::fs::Entry;

/// What a server says about itself (`GET /api/info`, no sign-in needed).
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct RemoteInfo {
    pub name: String,
    pub version: String,
    #[serde(rename = "readOnly")]
    pub read_only: bool,
    pub auth: bool,
    pub protocol: u32,
}

/// The answer of `GET /api/list`.
#[derive(Debug, Deserialize)]
struct Listing {
    #[allow(dead_code)]
    path: String,
    entries: Vec<Entry>,
}

/// A client of one device's server. The sign-in (if any) stays in memory: it
/// is gone when the app closes, and [`sign_out`](Self::sign_out) drops it.
#[derive(Clone)]
pub struct RemoteClient {
    agent: ureq::Agent,
    base: String,
    auth: Option<(String, String)>,
}

impl RemoteClient {
    pub fn new(base: impl Into<String>) -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(std::time::Duration::from_secs(5)))
            .timeout_global(Some(std::time::Duration::from_secs(30)))
            .http_status_as_error(false)
            .build()
            .into();
        Self { agent, base: base.into().trim_end_matches('/').to_string(), auth: None }
    }

    /// The same client with a sign-in (after the auth dialog).
    pub fn with_auth(mut self, username: impl Into<String>, password: impl Into<String>) -> Self {
        self.auth = Some((username.into(), password.into()));
        self
    }

    pub fn has_auth(&self) -> bool {
        self.auth.is_some()
    }

    /// Forgets the sign-in (the page's "sign out").
    pub fn sign_out(&mut self) {
        self.auth = None;
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    /// Whether a sign-in is likely needed: the server's info says so.
    pub fn info(&self) -> Result<RemoteInfo, ShareError> {
        let body = self.get("/api/info")?;
        serde_json::from_reader(body.into_reader()).map_err(|e| ShareError::Other(format!("the device's answer: {e}")))
    }

    /// One folder's rows on the device.
    pub fn list(&self, path: &str) -> Result<Vec<Entry>, ShareError> {
        let body = self.get(&format!("/api/list?path={}", encode(path)))?;
        let listing: Listing = serde_json::from_reader(body.into_reader()).map_err(|e| ShareError::Other(format!("the device's answer: {e}")))?;
        Ok(listing.entries)
    }

    /// Downloads one file into `dest_dir`, under the server's name for it, and
    /// returns where it was written.
    pub fn download(&self, path: &str, dest_dir: &Path) -> Result<PathBuf, ShareError> {
        let name = path.rsplit('/').find(|p| !p.is_empty()).unwrap_or("file");
        let name = sanitize(name);
        std::fs::create_dir_all(dest_dir)?;
        let body = self.get(&format!("/api/download?path={}", encode(path)))?;
        let mut reader = body.into_reader();
        let part = dest_dir.join(format!(".{name}.part"));
        let full = dest_dir.join(&name);
        {
            let mut file = std::fs::File::create(&part)?;
            std::io::copy(&mut reader, &mut file)?;
        }
        std::fs::rename(&part, &full)?;
        Ok(full)
    }

    /// Uploads a local file into the device's folder `dir` (writable servers
    /// only). Returns the path it was written at, on the device.
    pub fn upload(&self, dir: &str, file: &Path) -> Result<String, ShareError> {
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        let target = if dir.is_empty() { name } else { format!("{dir}/{name}") };
        let body = std::fs::File::open(file)?;
        let url = format!("{}/api/upload?path={}", self.base, encode(&target));
        let mut req = self.agent.put(&url).header("X-RustyFiles", "1");
        if let Some((user, pw)) = &self.auth {
            req = req.header("Authorization", basic_header(user, pw));
        }
        let resp = req.send(body).map_err(|e| ShareError::Other(e.to_string()))?;
        match resp.status().as_u16() {
            200..=299 => Ok(target),
            401 => Err(ShareError::Other("wrong user name or password".into())),
            403 => Err(ShareError::Other("the device does not allow changes".into())),
            code => Err(ShareError::Other(format!("the device answered HTTP {code}"))),
        }
    }

    fn get(&self, uri: &str) -> Result<ureq::Body, ShareError> {
        let url = format!("{}{}", self.base, uri);
        let mut req = self.agent.get(&url);
        if let Some((user, pw)) = &self.auth {
            req = req.header("Authorization", basic_header(user, pw));
        }
        let resp = req.call().map_err(|e| ShareError::Other(e.to_string()))?;
        match resp.status().as_u16() {
            200..=299 => Ok(resp.into_body()),
            401 => Err(ShareError::Other("wrong user name or password".into())),
            404 => Err(ShareError::NotFound(url)),
            code => Err(ShareError::Other(format!("the device answered HTTP {code}"))),
        }
    }
}

/// The name of a downloaded file, kept from being a path of its own.
pub fn sanitize(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let cleaned = cleaned.trim().trim_matches('.').to_string();
    if cleaned.is_empty() { "file".into() } else { cleaned }
}

fn encode(path: &str) -> String {
    utf8_percent_encode(path, NON_ALPHANUMERIC).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_downloaded_name_cannot_be_a_path() {
        assert_eq!(sanitize("a/b.txt"), "a_b.txt");
        assert_eq!(sanitize(".."), "file");
        assert_eq!(sanitize("photo.jpg"), "photo.jpg");
        assert_eq!(sanitize("x:y\\z"), "x_y_z");
    }

    #[test]
    fn paths_are_encoded_as_one_query_value() {
        assert_eq!(encode("a b/c.txt"), "a%20b%2Fc%2Etxt");
    }
}
