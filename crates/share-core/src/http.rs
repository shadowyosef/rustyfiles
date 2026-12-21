//! Thin layer over `tiny_http`: one request context and uniform responses.

use std::io::{self, Read};

use serde::Serialize;
use tiny_http::{Header, Request, Response, StatusCode};

use crate::url::Url;

/// Any streaming body: a file, an archive entry or a generated zip.
pub type Body = Box<dyn Read + Send>;

pub struct Ctx {
    pub req: Request,
    pub url: Url,
    pub peer: String,
}

impl Ctx {
    pub fn new(req: Request) -> Self {
        let url = Url::parse(req.url());
        let peer = req
            .remote_addr()
            .map(|addr| addr.ip().to_string())
            .unwrap_or_default();
        Self { req, url, peer }
    }

    pub fn method(&self) -> &str {
        self.req.method().as_str()
    }

    pub fn is(&self, method: &str) -> bool {
        self.method().eq_ignore_ascii_case(method)
    }

    pub fn header(&self, name: &'static str) -> Option<&str> {
        self.req
            .headers()
            .iter()
            .find(|header| header.field.equiv(name))
            .map(|header| header.value.as_str())
    }

    pub fn cookie(&self, name: &str) -> Option<String> {
        let raw = self.header("Cookie")?;
        for part in raw.split(';') {
            let Some((key, value)) = part.trim().split_once('=') else {
                continue;
            };
            if key == name {
                return Some(value.to_string());
            }
        }
        None
    }

    /// Reads the request body fully, refusing more than `limit` bytes.
    pub fn read_body(&mut self, limit: u64) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        self.req.as_reader().take(limit + 1).read_to_end(&mut out)?;
        if out.len() as u64 > limit {
            return Err(io::Error::other("body too large"));
        }
        Ok(out)
    }

    pub fn read_json<T: serde::de::DeserializeOwned>(&mut self, limit: u64) -> Option<T> {
        let body = self.read_body(limit).ok()?;
        serde_json::from_slice(&body).ok()
    }

    pub fn read_form(&mut self) -> Vec<(String, String)> {
        let Ok(body) = self.read_body(64 * 1024) else {
            return Vec::new();
        };
        form_pairs(&String::from_utf8_lossy(&body))
    }

    /// Peer address plus the `Host` header, used to build links.
    pub fn host(&self) -> String {
        self.header("Host").unwrap_or("localhost").to_string()
    }

    pub fn respond<R: Read>(self, response: Response<R>) {
        let _ = self.req.respond(response);
    }

    pub fn json<T: Serialize>(self, status: u16, value: &T) {
        let bytes = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
        self.bytes(status, "application/json; charset=utf-8", bytes);
    }

    pub fn text(self, status: u16, content_type: &str, text: impl Into<String>) {
        self.bytes(status, content_type, text.into().into_bytes());
    }

    pub fn html(self, status: u16, html: impl Into<String>) {
        self.text(status, "text/html; charset=utf-8", html);
    }

    pub fn bytes(self, status: u16, content_type: &str, bytes: Vec<u8>) {
        let len = bytes.len() as u64;
        let mut response = response(status, Box::new(io::Cursor::new(bytes)), Some(len));
        response.add_header(make_header("Content-Type", content_type));
        response.add_header(make_header("X-Content-Type-Options", "nosniff"));
        self.respond(response);
    }

    pub fn empty(self, status: u16) {
        self.respond(Response::empty(StatusCode(status)));
    }

    pub fn error(self, status: u16, message: &str) {
        self.json(
            status,
            &serde_json::json!({ "error": message, "status": status }),
        );
    }

    pub fn redirect(self, location: &str) {
        let mut response = Response::empty(StatusCode(302));
        response.add_header(make_header("Location", location));
        self.respond(response);
    }

    pub fn stream(self, status: u16, content_type: &str, len: Option<u64>, body: Body) {
        let mut response = response(status, body, len);
        response.add_header(make_header("Content-Type", content_type));
        self.respond(response);
    }
}

pub fn response(status: u16, body: Body, len: Option<u64>) -> Response<Body> {
    Response::new(
        StatusCode(status),
        Vec::new(),
        body,
        len.map(|value| value as usize),
        None,
    )
}

pub fn make_header(name: &str, value: &str) -> Header {
    let name = name.replace(['\r', '\n'], "");
    let value = value.replace(['\r', '\n'], "");
    Header::from_bytes(name.as_bytes(), value.as_bytes())
        .expect("static header name and sanitized value")
}

/// Builds a header, dropping invalid values instead of panicking.
pub fn try_header(name: &str, value: &str) -> Option<Header> {
    if name.contains(['\r', '\n', ':']) || value.contains(['\r', '\n']) {
        return None;
    }
    Header::from_bytes(name.as_bytes(), value.as_bytes()).ok()
}

pub fn form_pairs(text: &str) -> Vec<(String, String)> {
    text.split('&')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            (
                crate::url::decode(&key.replace('+', " ")),
                crate::url::decode(&value.replace('+', " ")),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_pairs_decode() {
        let pairs = form_pairs("a=1&name=My+File.txt&x=%D8%B5");
        assert_eq!(pairs[0], ("a".into(), "1".into()));
        assert_eq!(pairs[1], ("name".into(), "My File.txt".into()));
        assert_eq!(pairs[2], ("x".into(), "ص".into()));
    }

    #[test]
    fn headers_are_valid() {
        assert_eq!(
            make_header("Content-Type", "text/plain").value.as_str(),
            "text/plain"
        );
        assert!(try_header("X-Test", "bad\r\nvalue").is_none());
    }
}
