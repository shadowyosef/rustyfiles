//! Mounts a paired Device Sync device both inside RustyFiles and as a Windows
//! drive letter via a lightweight local WebDAV server + `net use`.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};

use super::device_sync_runtime::{self, DeviceSyncRuntime};

#[derive(Clone, Debug)]
pub struct MountedDevice {
    pub device: String,
    pub name: String,
    pub drive: Option<String>,
    pub port: u16,
}

struct MountEntry {
    info: MountedDevice,
    stop: Arc<AtomicBool>,
}

fn mounts() -> &'static Mutex<Vec<MountEntry>> {
    static MOUNTS: OnceLock<Mutex<Vec<MountEntry>>> = OnceLock::new();
    MOUNTS.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn is_mounted(device: &str) -> Option<MountedDevice> {
    mounts()
        .lock()
        .ok()?
        .iter()
        .find(|m| m.info.device == device)
        .map(|m| m.info.clone())
}

pub fn toggle_mount(runtime: DeviceSyncRuntime, device: String, name: String) -> Result<Option<MountedDevice>, String> {
    if let Some(existing) = is_mounted(&device) {
        unmount(&existing.device);
        return Ok(None);
    }
    let mounted = mount(runtime, device, name)?;
    Ok(Some(mounted))
}

pub fn unmount(device: &str) {
    let removed = {
        let Ok(mut list) = mounts().lock() else { return };
        let Some(pos) = list.iter().position(|m| m.info.device == device) else { return };
        list.remove(pos)
    };
    removed.stop.store(true, Ordering::Relaxed);
    if let Some(drive) = removed.info.drive {
        let _ = std::process::Command::new("net")
            .args(["use", &drive, "/delete", "/y"])
            .output();
    }
}

fn mount(runtime: DeviceSyncRuntime, device: String, name: String) -> Result<MountedDevice, String> {
    ensure_webdav_limit_4gb();
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("WebDAV bind: {e}"))?;
    listener.set_nonblocking(true).map_err(|e| format!("WebDAV nonblocking: {e}"))?;
    let port = listener.local_addr().map_err(|e| format!("WebDAV addr: {e}"))?.port();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
    let dev_clone = device.clone();

    std::thread::spawn(move || {
        while !stop_flag.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let rt = runtime.clone();
                    let dev = dev_clone.clone();
                    std::thread::spawn(move || handle_http(stream, &rt, &dev));
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Err(_) => break,
            }
        }
    });

    let url = format!("http://127.0.0.1:{port}/");
    let drive = std::process::Command::new("net")
        .args(["use", "*", &url, "/persistent:no"])
        .output()
        .ok()
        .and_then(|out| {
            let text = String::from_utf8_lossy(&out.stdout);
            text.split_whitespace()
                .find(|w| w.len() == 2 && w.ends_with(':') && w.chars().next().is_some_and(|c| c.is_ascii_alphabetic()))
                .map(|s| s.to_string())
        });

    let info = MountedDevice { device, name, drive, port };
    if let Ok(mut list) = mounts().lock() {
        list.push(MountEntry { info: info.clone(), stop });
    }
    Ok(info)
}

/// Raises Windows WebClient `FileSizeLimitInBytes` to 4GB via one-time UAC if needed.
fn ensure_webdav_limit_4gb() {
    #[cfg(windows)]
    {
        let out = std::process::Command::new("reg")
            .args(["query", r"HKLM\SYSTEM\CurrentControlSet\Services\WebClient\Parameters", "/v", "FileSizeLimitInBytes"])
            .output();
        let already_max = out
            .as_ref()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains("0xffffffff"))
            .unwrap_or(false);
        if !already_max {
            let cmd = r#"reg add "HKLM\SYSTEM\CurrentControlSet\Services\WebClient\Parameters" /v FileSizeLimitInBytes /t REG_DWORD /d 4294967295 /f && net stop WebClient /y && net start WebClient"#;
            let _ = std::process::Command::new("powershell")
                .args(["-NoProfile", "-Command", &format!("Start-Process cmd -ArgumentList '/c {cmd}' -Verb RunAs -Wait")])
                .status();
        }
    }
}

fn handle_http(mut stream: TcpStream, runtime: &DeviceSyncRuntime, target: &str) {
    let mut buf = [0u8; 16384];
    let Ok(n) = stream.read(&mut buf) else { return };
    if n == 0 {
        return;
    }
    let req = String::from_utf8_lossy(&buf[..n]);
    let mut lines = req.lines();
    let Some(first) = lines.next() else { return };
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("/");
    let path = percent_decode(raw_path.split('?').next().unwrap_or("/"));
    let depth = lines
        .find(|l| l.to_ascii_lowercase().starts_with("depth:"))
        .and_then(|l| l.split(':').nth(1))
        .map(|s| s.trim())
        .unwrap_or("1");

    match method {
        "OPTIONS" => {
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nConnection: close\r\nDAV: 1, 2\r\nAllow: OPTIONS, PROPFIND, GET, HEAD, PUT, MKCOL, DELETE, MOVE\r\nContent-Length: 0\r\n\r\n",
            );
        }
        "PROPFIND" => {
            let xml = build_propfind(runtime, target, &path, depth);
            let hdr = format!(
                "HTTP/1.1 207 Multi-Status\r\nConnection: close\r\nContent-Type: application/xml; charset=utf-8\r\nContent-Length: {}\r\n\r\n",
                xml.len()
            );
            let _ = stream.write_all(hdr.as_bytes());
            let _ = stream.write_all(xml.as_bytes());
        }
        "GET" | "HEAD" => {
            let vpath = path.trim_start_matches('/');
            let tmp = std::env::temp_dir().join(format!("rf-dav-{}", std::process::id()));
            if runtime.read_to_file(target, vpath, &tmp).is_ok() {
                let data = std::fs::read(&tmp).unwrap_or_default();
                let _ = std::fs::remove_file(&tmp);
                let hdr = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", data.len());
                let _ = stream.write_all(hdr.as_bytes());
                if method == "GET" {
                    let _ = stream.write_all(&data);
                }
            } else {
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
            }
        }
        "MKCOL" => {
            let vpath = path.trim_start_matches('/');
            let code = if runtime.mkdir(target, vpath).is_ok() { "201 Created" } else { "403 Forbidden" };
            let _ = stream.write_all(format!("HTTP/1.1 {code}\r\nContent-Length: 0\r\n\r\n").as_bytes());
        }
        "DELETE" => {
            let vpath = path.trim_start_matches('/');
            let code = if runtime.delete(target, vpath).is_ok() { "204 No Content" } else { "403 Forbidden" };
            let _ = stream.write_all(format!("HTTP/1.1 {code}\r\nContent-Length: 0\r\n\r\n").as_bytes());
        }
        _ => {
            let _ = stream.write_all(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\n\r\n");
        }
    }
}

fn build_propfind(runtime: &DeviceSyncRuntime, target: &str, path: &str, depth: &str) -> String {
    let clean = path.trim_matches('/');
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\">");
    out.push_str(&prop_resp(if clean.is_empty() { "/" } else { path }, true, 0));
    if depth != "0" {
        if clean.is_empty() {
            if let Ok(roots) = runtime.roots(target) {
                for r in roots {
                    let href = format!("/{}/", r.label);
                    out.push_str(&prop_resp(&href, true, 0));
                }
            }
        } else if let Ok(entries) = runtime.list(target, clean) {
            for e in entries {
                let child = device_sync_runtime::join_path(clean, &e.name);
                let href = if e.dir { format!("/{child}/") } else { format!("/{child}") };
                out.push_str(&prop_resp(&href, e.dir, e.size));
            }
        }
    }
    out.push_str("</D:multistatus>");
    out
}

fn prop_resp(href: &str, is_dir: bool, size: u64) -> String {
    let rtype = if is_dir { "<D:resourcetype><D:collection/></D:resourcetype>" } else { "<D:resourcetype/>" };
    let escaped = href
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        "<D:response><D:href>{escaped}</D:href><D:propstat><D:prop>{rtype}<D:getcontentlength>{size}</D:getcontentlength></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"
    )
}

fn percent_decode(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
