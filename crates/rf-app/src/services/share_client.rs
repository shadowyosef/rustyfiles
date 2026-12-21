//! The client side of a Web Share server: what the app reads when it browses
//! another device's share itself (the session's cookie stays in memory).
//!
//! The server is `share-core` (the same one this app runs), so the endpoints
//! are its own: `/api/info`, `/api/login`, `/api/roots`, `/api/list` and `/raw`.

use std::path::{Path, PathBuf};

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use serde::de::DeserializeOwned;

/// What a server says about itself (`/api/info`, no sign-in needed).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Info {
    pub name: String,
    /// No password: anyone on the network may open it.
    #[serde(default)]
    pub open: bool,
    #[serde(default)]
    pub password: bool,
}

/// One shared root of the other device (a drive or a folder).
#[derive(Clone, Debug, Deserialize)]
pub struct Root {
    pub id: String,
    pub label: String,
}

/// One row of a listing.
#[derive(Clone, Debug, Deserialize)]
pub struct Entry {
    pub name: String,
    pub path: String,
    /// "dir", "file" (or the archive's kinds).
    pub kind: String,
    #[serde(default)]
    pub size: u64,
    /// Seconds since the Unix epoch, as the device sees them.
    #[serde(default)]
    pub modified: u64,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.kind == "dir"
    }
}

#[derive(Deserialize)]
struct RootsReply {
    roots: Vec<Root>,
}

#[derive(Deserialize)]
struct Listing {
    entries: Vec<Entry>,
}

/// A client of one device's server. The cookie of the sign-in is kept here for
/// this app run only.
#[derive(Clone)]
pub struct ShareClient {
    agent: ureq::Agent,
    base: String,
    cookie: Option<String>,
}

impl ShareClient {
    pub fn new(base: &str) -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(std::time::Duration::from_secs(5)))
            .timeout_global(Some(std::time::Duration::from_secs(60)))
            .http_status_as_error(false)
            .build()
            .into();
        Self { agent, base: base.trim_end_matches('/').to_string(), cookie: None }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn signed_in(&self) -> bool {
        self.cookie.is_some()
    }

    /// Forgets the sign-in.
    pub fn sign_out(&mut self) {
        self.cookie = None;
    }

    pub fn info(&self) -> Result<Info, String> {
        self.get_json("/api/info")
    }

    /// Signs in with the share's password (the session's cookie is kept here).
    pub fn login(&mut self, password: &str) -> Result<(), String> {
        let body = serde_json::to_vec(&serde_json::json!({ "password": password })).map_err(|e| e.to_string())?;
        let resp = self
            .agent
            .post(format!("{}/api/login", self.base))
            .header("Content-Type", "application/json")
            .send(body)
            .map_err(|e| e.to_string())?;
        match resp.status().as_u16() {
            200..=299 => {}
            401 => return Err("wrong password".into()),
            429 => return Err("too many attempts, wait a minute".into()),
            code => return Err(format!("the device answered HTTP {code}")),
        }
        self.cookie = resp
            .headers()
            .get("set-cookie")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(';').next())
            .map(str::to_string);
        if self.cookie.is_none() {
            return Err("the device gave no session".into());
        }
        Ok(())
    }

    pub fn roots(&self) -> Result<Vec<Root>, String> {
        Ok(self.get_json::<RootsReply>("/api/roots")?.roots)
    }

    /// One folder on the device: `root` is a root's id, `path` is relative to it.
    pub fn list(&self, root: &str, path: &str) -> Result<Vec<Entry>, String> {
        Ok(self.get_json::<Listing>(&format!("/api/list?root={}&path={}", encode(root), encode(path)))?.entries)
    }

    /// Downloads one file into `dest_dir` (under `name`) and returns where it was written.
    pub fn download(&self, root: &str, path: &str, dest_dir: &Path, name: &str) -> Result<PathBuf, String> {
        let body = self.request(&format!("/raw?root={}&path={}", encode(root), encode(path)))?;
        std::fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
        let name = safe_name(name);
        let part = dest_dir.join(format!(".{name}.part"));
        let full = dest_dir.join(&name);
        {
            let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
            std::io::copy(&mut body.into_reader(), &mut file).map_err(|e| e.to_string())?;
        }
        std::fs::rename(&part, &full).map_err(|e| e.to_string())?;
        Ok(full)
    }

    /// Makes a folder on the device.
    pub fn mkdir(&self, root: &str, path: &str) -> Result<(), String> {
        self.post_json(&format!("/api/mkdir?root={}", encode(root)), &serde_json::json!({ "path": path }))
    }

    /// Renames one item on the device.
    pub fn rename(&self, root: &str, from: &str, to: &str) -> Result<(), String> {
        self.post_json(&format!("/api/rename?root={}", encode(root)), &serde_json::json!({ "from": from, "to": to, "overwrite": false }))
    }

    /// Removes one item on the device.
    pub fn delete(&self, root: &str, path: &str) -> Result<(), String> {
        self.post_json(&format!("/api/delete?root={}", encode(root)), &serde_json::json!({ "paths": [path] }))
    }

    /// Uploads a local file into the device's folder `dir` (the server's
    /// "rename" conflict: an existing name becomes `name (2)`), and returns its
    /// name there.
    pub fn upload(&self, root: &str, dir: &str, file: &Path) -> Result<String, String> {
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        let uri = format!("/api/upload/raw?root={}&path={}&name={}&conflict=rename", encode(root), encode(dir), encode(&name));
        let body = std::fs::File::open(file).map_err(|e| e.to_string())?;
        let mut req = self.agent.put(format!("{}{uri}", self.base));
        if let Some(cookie) = &self.cookie {
            req = req.header("Cookie", cookie);
        }
        let resp = req.send(body).map_err(|e| e.to_string())?;
        match resp.status().as_u16() {
            200..=299 => Ok(name),
            401 => Err("the device asks for its password".into()),
            403 => Err("the device does not allow changes".into()),
            code => Err(format!("the device answered HTTP {code}")),
        }
    }

    fn post_json(&self, uri: &str, body: &serde_json::Value) -> Result<(), String> {
        let bytes = serde_json::to_vec(body).map_err(|e| e.to_string())?;
        let mut req = self.agent.post(format!("{}{uri}", self.base)).header("Content-Type", "application/json");
        if let Some(cookie) = &self.cookie {
            req = req.header("Cookie", cookie);
        }
        let resp = req.send(bytes).map_err(|e| e.to_string())?;
        match resp.status().as_u16() {
            200..=299 => Ok(()),
            401 => Err("the device asks for its password".into()),
            403 => Err("the device does not allow changes".into()),
            code => Err(format!("the device answered HTTP {code}")),
        }
    }

    fn get_json<T: DeserializeOwned>(&self, uri: &str) -> Result<T, String> {
        let body = self.request(uri)?;
        serde_json::from_reader(body.into_reader()).map_err(|e| format!("the device's answer: {e}"))
    }

    fn request(&self, uri: &str) -> Result<ureq::Body, String> {
        let mut req = self.agent.get(format!("{}{uri}", self.base));
        if let Some(cookie) = &self.cookie {
            req = req.header("Cookie", cookie);
        }
        let resp = req.call().map_err(|e| e.to_string())?;
        match resp.status().as_u16() {
            200..=299 => Ok(resp.into_body()),
            401 => Err("the device asks for its password".into()),
            403 => Err("the device refused".into()),
            404 => Err("not there on the device".into()),
            code => Err(format!("the device answered HTTP {code}")),
        }
    }
}

/// The file name kept from being a path of its own.
pub fn safe_name(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let cleaned = cleaned.trim().trim_matches('.').to_string();
    if cleaned.is_empty() { "file".into() } else { cleaned }
}

fn encode(text: &str) -> String {
    utf8_percent_encode(text, NON_ALPHANUMERIC).to_string()
}

/// An address typed by the user (`192.168.1.100:8080`, `http://host:8080/`)
/// as a device row. A missing port is 8080; a missing scheme is HTTP.
pub fn parse_address(text: &str) -> Result<share_core::discovery::DiscoveredServer, String> {
    let text = text.trim().trim_end_matches('/');
    let text = text.strip_prefix("http://").or_else(|| text.strip_prefix("https://")).unwrap_or(text);
    if text.is_empty() {
        return Err("an address like 192.168.1.100:8080".to_string());
    }
    let (host, port) = match text.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() => (host, port.parse::<u16>().map_err(|_| "the port is not a number".to_string())?),
        _ => (text, 8080),
    };
    if host.is_empty() || host.contains('/') || host.contains(' ') {
        return Err("an address like 192.168.1.100:8080".to_string());
    }
    if port == 0 {
        return Err("the port is not a number".to_string());
    }
    Ok(share_core::discovery::DiscoveredServer { name: host.to_string(), host: host.to_string(), port })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rf-share-client-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_downloaded_name_is_not_a_path() {
        assert_eq!(safe_name("a/b.txt"), "a_b.txt");
        assert_eq!(safe_name(".."), "file");
        assert_eq!(safe_name("photo.jpg"), "photo.jpg");
    }

    #[test]
    fn a_typed_address_reads_as_host_and_port() {
        let d = parse_address("192.168.1.100:8080").unwrap();
        assert_eq!((d.host.as_str(), d.port), ("192.168.1.100", 8080));
        let d = parse_address(" http://phone:1000/ ").unwrap();
        assert_eq!((d.host.as_str(), d.port), ("phone", 1000));
        assert_eq!(parse_address("pc").unwrap().port, 8080, "no port: the default");
        assert!(parse_address("").is_err());
        assert!(parse_address("host:notaport").is_err());
        assert!(parse_address("a/b:1").is_err());
    }

    #[test]
    fn signs_in_lists_and_downloads() {
        use share_core::{AccessMode, Server, ShareConfig};
        let root = temp("served");
        std::fs::write(root.join("hello.txt"), b"from the other device").unwrap();
        let cache = temp("cache");
        let mut config = ShareConfig::for_root(root.clone());
        config.port = 0;
        config.access = AccessMode::Password("pw".into());
        config.cache_dir = cache.clone();
        let server = Server::start(config).unwrap();
        let base = format!("http://127.0.0.1:{}/", server.port());

        let mut client = ShareClient::new(&base);
        assert!(client.info().unwrap().password);
        assert!(client.login("wrong").is_err());
        client.login("pw").unwrap();
        let roots = client.roots().unwrap();
        assert!(roots.iter().any(|r| r.label.to_lowercase().contains("served")));
        let served_root = roots.iter().find(|r| r.label.to_lowercase().contains("served")).unwrap();
        let entries = client.list(&served_root.id, "").unwrap();
        assert!(entries.iter().any(|e| e.name == "hello.txt"));
        let dest = temp("downloaded");
        let path = client.download(&served_root.id, "hello.txt", &dest, "hello.txt").unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "from the other device");

        let src = root.join("up.txt");
        std::fs::write(&src, b"up").unwrap();
        assert_eq!(client.upload(&served_root.id, "", &src).unwrap(), "up.txt");
        assert!(client.list(&served_root.id, "").unwrap().iter().any(|e| e.name == "up.txt"));

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&dest);
        let _ = std::fs::remove_dir_all(&cache);
    }
}
