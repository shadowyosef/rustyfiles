//! The HTTP API of Web Share:
//!
//! - `GET /api/info` (no sign-in): what this server is
//! - `GET /api/list?path=` : one folder's rows
//! - `GET /api/download?path=` : one file, with Range support
//! - `PUT /api/upload?path=` : writes a file (writable servers only)
//! - `POST /api/mkdir?path=` : makes a folder (writable servers only)
//! - `DELETE /api/delete?path=` : removes a file or an empty folder
//! - `GET /` : the small page a phone's browser opens
//!
//! Everything but `/api/info` asks for Basic Auth (`auth`).

use axum::body::Body;
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Json, Response};
use axum::routing::{delete, get, post, put};
use axum::Router;
use futures::TryStreamExt as _;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _};

use crate::error::ShareError;
use crate::server::ShareState;

/// The router of the server (`server::start_server` hands it to axum).
pub fn router(state: ShareState) -> Router {
    let open = Router::new().route("/api/info", get(info));
    // Writes also need the app's own header: Basic Auth may already be cached by
    // a browser, and a web page of another site cannot set a header of its own
    // (no CORS preflight passes here), so a form or a link cannot make a change.
    let writes = Router::new()
        .route("/api/upload", put(upload))
        .route("/api/mkdir", post(mkdir))
        .route("/api/delete", delete(remove))
        .route_layer(middleware::from_fn(same_app));
    let guarded = Router::new()
        .route("/", get(page))
        .route("/api/list", get(list))
        .route("/api/download", get(download))
        .merge(writes)
        .route_layer(middleware::from_fn_with_state(state.clone(), require_auth));
    open.merge(guarded).with_state(state)
}

/// The header a write from the app carries (`X-RustyFiles: 1`).
const APP_HEADER: &str = "x-rustyfiles";

async fn same_app(req: Request, next: Next) -> Response {
    let from_app = req.headers().get(APP_HEADER).is_some_and(|v| v.as_bytes() == b"1");
    if from_app {
        next.run(req).await
    } else {
        (StatusCode::FORBIDDEN, "writes are for the rustyfiles app only").into_response()
    }
}

#[derive(Debug, Default, Deserialize)]
struct PathQuery {
    #[serde(default)]
    path: String,
}

async fn info(State(s): State<ShareState>) -> Json<Value> {
    Json(json!({
        "name": s.name,
        "version": env!("CARGO_PKG_VERSION"),
        "auth": true,
        "readOnly": s.read_only,
        "protocol": 1,
    }))
}

async fn require_auth(State(s): State<ShareState>, req: Request, next: Next) -> Response {
    let header = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok());
    if s.auth.check(header, &s.username, &s.password_hash) {
        return next.run(req).await;
    }
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, HeaderValue::from_static("Basic realm=\"rustyfiles Web Share\", charset=\"UTF-8\""))],
        "Unauthorized",
    )
        .into_response()
}

async fn list(State(s): State<ShareState>, Query(q): Query<PathQuery>) -> Result<Json<Value>, ShareError> {
    let (root, rel) = (s.root.clone(), q.path.clone());
    let entries = tokio::task::spawn_blocking(move || crate::fs::list(&root, &rel)).await.map_err(|e| ShareError::Other(e.to_string()))??;
    Ok(Json(json!({ "path": q.path, "entries": entries })))
}

async fn page(State(s): State<ShareState>, Query(q): Query<PathQuery>, headers: HeaderMap) -> Result<Html<String>, ShareError> {
    let (root, rel) = (s.root.clone(), q.path.clone());
    let entries = tokio::task::spawn_blocking(move || crate::fs::list(&root, &rel)).await.map_err(|e| ShareError::Other(e.to_string()))??;
    let lang = crate::page::Lang::of(headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()));
    Ok(Html(crate::page::render(&s.name, &q.path, &entries, lang)))
}

async fn download(State(s): State<ShareState>, Query(q): Query<PathQuery>, headers: HeaderMap) -> Result<Response, ShareError> {
    let path = crate::fs::resolve(&s.root, &q.path)?;
    let md = tokio::fs::metadata(&path).await.map_err(|_| ShareError::NotFound(q.path.clone()))?;
    if !md.is_file() {
        return Err(ShareError::Other(format!("not a file: {}", q.path)));
    }
    let len = md.len();
    let mime = mime_guess::from_path(&path).first_or_octet_stream().to_string();
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).and_then(|v| parse_range(v, len));
    let (start, end) = range.unwrap_or((0, len.saturating_sub(1)));
    let part = len > 0;

    let body = if part {
        let mut file = tokio::fs::File::open(&path).await?;
        file.seek(std::io::SeekFrom::Start(start)).await?;
        let take = file.take(end - start + 1);
        Body::from_stream(tokio_util::io::ReaderStream::new(take))
    } else {
        Body::empty()
    };
    let mut response = Response::new(body);
    *response.status_mut() = if range.is_some() { StatusCode::PARTIAL_CONTENT } else { StatusCode::OK };
    let h = response.headers_mut();
    let set = |h: &mut HeaderMap, k: header::HeaderName, v: String| {
        if let Ok(v) = HeaderValue::from_str(&v) {
            h.insert(k, v);
        }
    };
    set(h, header::CONTENT_TYPE, mime.clone());
    set(h, header::ACCEPT_RANGES, "bytes".into());
    set(h, header::CONTENT_LENGTH, if part { (end - start + 1).to_string() } else { "0".into() });
    if range.is_some() {
        set(h, header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"));
    }
    let inline = mime.starts_with("image/") || mime.starts_with("video/") || mime.starts_with("audio/") || mime.starts_with("text/");
    set(h, header::CONTENT_DISPOSITION, content_disposition(&name, inline));
    Ok(response)
}

/// `bytes=start-end`, `bytes=start-` or `bytes=-suffix`, clamped to the file.
pub fn parse_range(value: &str, len: u64) -> Option<(u64, u64)> {
    if len == 0 {
        return None;
    }
    let rest = value.trim().strip_prefix("bytes=")?;
    let (a, b) = rest.split_once('-')?;
    let (start, end) = if a.is_empty() {
        let suffix: u64 = b.parse().ok()?;
        (len.saturating_sub(suffix), len - 1)
    } else {
        let start: u64 = a.parse().ok()?;
        let end = if b.is_empty() { len - 1 } else { b.parse::<u64>().ok()?.min(len - 1) };
        (start, end)
    };
    (start <= end && start < len).then_some((start, end))
}

/// The name kept as one line, quoted for old readers and UTF-8 for the rest.
fn content_disposition(name: &str, inline: bool) -> String {
    use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
    let fallback: String = name.chars().map(|c| if c.is_ascii() && !c.is_control() && c != '"' && c != '\\' { c } else { '_' }).collect();
    format!(
        "{}; filename=\"{fallback}\"; filename*=UTF-8''{}",
        if inline { "inline" } else { "attachment" },
        utf8_percent_encode(name, NON_ALPHANUMERIC)
    )
}

async fn upload(State(s): State<ShareState>, Query(q): Query<PathQuery>, body: Body) -> Result<Json<Value>, ShareError> {
    if s.read_only {
        return Err(ShareError::ReadOnly);
    }
    let target = crate::fs::resolve(&s.root, &q.path)?;
    if target.is_dir() {
        return Err(ShareError::Other(format!("a folder is in the way: {}", q.path)));
    }
    let mut file = tokio::fs::File::create(&target).await?;
    let stream = body.into_data_stream().map_err(std::io::Error::other);
    let mut reader = tokio_util::io::StreamReader::new(stream);
    let written = tokio::io::copy(&mut reader, &mut file).await?;
    Ok(Json(json!({ "written": written, "path": q.path })))
}

async fn mkdir(State(s): State<ShareState>, Query(q): Query<PathQuery>) -> Result<Json<Value>, ShareError> {
    if s.read_only {
        return Err(ShareError::ReadOnly);
    }
    let target = crate::fs::resolve(&s.root, &q.path)?;
    tokio::fs::create_dir_all(&target).await?;
    Ok(Json(json!({ "ok": true, "path": q.path })))
}

async fn remove(State(s): State<ShareState>, Query(q): Query<PathQuery>) -> Result<Json<Value>, ShareError> {
    if s.read_only {
        return Err(ShareError::ReadOnly);
    }
    let target = crate::fs::resolve(&s.root, &q.path)?;
    if target == crate::fs::root_of(&s.root) {
        return Err(ShareError::OutsideRoot);
    }
    let md = tokio::fs::metadata(&target).await.map_err(|_| ShareError::NotFound(q.path.clone()))?;
    if md.is_dir() {
        tokio::fs::remove_dir(&target).await?;
    } else {
        tokio::fs::remove_file(&target).await?;
    }
    Ok(Json(json!({ "ok": true, "path": q.path })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_are_clamped() {
        assert_eq!(parse_range("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(parse_range("bytes=900-", 1000), Some((900, 999)));
        assert_eq!(parse_range("bytes=-100", 1000), Some((900, 999)));
        assert_eq!(parse_range("bytes=990-2000", 1000), Some((990, 999)));
        assert_eq!(parse_range("bytes=1000-", 1000), None);
        assert_eq!(parse_range("bytes=5-1", 1000), None);
        assert_eq!(parse_range("nonsense", 1000), None);
        assert_eq!(parse_range("bytes=0-", 0), None, "an empty file has no range");
    }

    #[test]
    fn the_name_is_both_quoted_and_utf8() {
        let d = content_disposition("تقرير \"A\".pdf", false);
        assert!(d.starts_with("attachment; filename="));
        assert!(d.contains("filename*=UTF-8''%D8%AA"));
    }
}
