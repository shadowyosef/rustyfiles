//! Embedded web client.
//!
//! The in-app UI is Slint; this page is what other devices open in their
//! browser. Keeping the assets as separate files (HTML/CSS/JS) keeps Rust
//! sources free of web markup while still shipping one self-contained binary.

use std::io::Cursor;

use crate::http::{self, Ctx, make_header};

pub struct Asset {
    pub mime: &'static str,
    pub body: &'static [u8],
}

const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
img-src 'self' data: blob:; media-src 'self' blob:; connect-src 'self'; frame-src 'self' blob:; \
object-src 'none'; base-uri 'none'; form-action 'self'";

pub fn index_html() -> &'static str {
    include_str!("../web/index.html")
}

/// Static assets by URL path. `None` means 404.
pub fn asset(path: &str) -> Option<Asset> {
    let (mime, body): (&'static str, &'static [u8]) = match path {
        "/app.css" => ("text/css; charset=utf-8", include_bytes!("../web/app.css")),
        "/js/utils.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../web/js/utils.js"),
        ),
        "/js/i18n.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../web/js/i18n.js"),
        ),
        "/js/api.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../web/js/api.js"),
        ),
        "/js/state.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../web/js/state.js"),
        ),
        "/js/browser.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../web/js/browser.js"),
        ),
        "/js/viewer.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../web/js/viewer.js"),
        ),
        "/js/player.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../web/js/player.js"),
        ),
        "/js/upload.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../web/js/upload.js"),
        ),
        "/js/archive.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../web/js/archive.js"),
        ),
        "/js/gestures.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../web/js/gestures.js"),
        ),
        "/js/app.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../web/js/app.js"),
        ),
        "/manifest.webmanifest" => (
            "application/manifest+json",
            include_bytes!("../web/manifest.webmanifest"),
        ),
        "/sw.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../web/sw.js"),
        ),
        "/icon.svg" => ("image/svg+xml", include_bytes!("../web/icon.svg")),
        _ => return None,
    };
    Some(Asset { mime, body })
}

pub fn index(ctx: Ctx) {
    let bytes = index_html().as_bytes().to_vec();
    let len = bytes.len() as u64;
    let mut response = http::response(200, Box::new(Cursor::new(bytes)), Some(len));
    response.add_header(make_header("Content-Type", "text/html; charset=utf-8"));
    response.add_header(make_header("Content-Security-Policy", CSP));
    response.add_header(make_header("X-Frame-Options", "DENY"));
    response.add_header(make_header("Referrer-Policy", "no-referrer"));
    response.add_header(make_header("Cache-Control", "no-cache"));
    ctx.respond(response);
}

pub fn serve(ctx: Ctx, asset: Asset) {
    let len = asset.body.len() as u64;
    let mut response = http::response(
        200,
        Box::new(Cursor::new(asset.body.to_vec())),
        Some(len),
    );
    response.add_header(make_header("Content-Type", asset.mime));
    response.add_header(make_header("X-Content-Type-Options", "nosniff"));
    response.add_header(make_header("Cache-Control", "no-cache"));
    ctx.respond(response);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_script_is_served() {
        let html = index_html();
        for path in ["/js/app.js", "/js/browser.js", "/app.css", "/icon.svg", "/sw.js"] {
            assert!(asset(path).is_some(), "{path}");
        }
        // Every script referenced by the page must exist in the asset table.
        for part in html.split("src=\"").skip(1) {
            let src = part.split('"').next().unwrap_or("");
            if src.starts_with("/js/") {
                assert!(asset(src).is_some(), "missing {src}");
            }
        }
    }
}
