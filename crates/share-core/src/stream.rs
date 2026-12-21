//! Byte-range aware file streaming with ETag/Last-Modified validators.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::http::{self, Body, Ctx, make_header};
use crate::media;

#[derive(Debug, Clone)]
pub struct FileMeta {
    pub len: u64,
    pub modified: SystemTime,
    pub etag: String,
}

impl FileMeta {
    pub fn http_date(&self) -> String {
        http_date(self.modified)
    }
}

pub fn meta(path: &Path) -> io::Result<FileMeta> {
    let meta = std::fs::metadata(path)?;
    let len = meta.len();
    let modified = meta.modified().unwrap_or(UNIX_EPOCH);
    let secs = modified.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    Ok(FileMeta {
        len,
        modified,
        etag: format!("\"{len:x}-{secs:x}\""),
    })
}

/// RFC 7231 IMF-fixdate, always GMT.
pub fn http_date(time: SystemTime) -> String {
    let secs = time
        .duration_since(UNIX_EPOCH)
        .map(|delta| delta.as_secs() as i64)
        .unwrap_or(0);
    match chrono::DateTime::from_timestamp(secs, 0) {
        Some(datetime) => datetime.format("%a, %d %b %Y %H:%M:%S GMT").to_string(),
        None => "Thu, 01 Jan 1970 00:00:00 GMT".into(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    pub end: u64,
}

impl ByteRange {
    pub fn len(&self) -> u64 {
        self.end - self.start + 1
    }

    pub fn is_empty(&self) -> bool {
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeRequest {
    /// No usable range header: serve the whole file.
    Full,
    Partial(ByteRange),
    Unsatisfiable,
}

/// Parses `bytes=...`. Only the first range of a multi-range request is used.
pub fn parse_range(value: &str, len: u64) -> RangeRequest {
    let Some(spec) = value.trim().strip_prefix("bytes=") else {
        return RangeRequest::Full;
    };
    let Some(first) = spec.split(',').next() else {
        return RangeRequest::Full;
    };
    let Some((start, end)) = first.trim().split_once('-') else {
        return RangeRequest::Full;
    };
    if len == 0 {
        return RangeRequest::Full;
    }
    let (start, end) = if start.is_empty() {
        // suffix: last N bytes
        let Some(suffix) = end.parse::<u64>().ok().filter(|n| *n > 0) else {
            return RangeRequest::Full;
        };
        let start = len.saturating_sub(suffix);
        (start, len - 1)
    } else {
        let Ok(start) = start.parse::<u64>() else {
            return RangeRequest::Full;
        };
        let end = if end.is_empty() {
            len - 1
        } else {
            match end.parse::<u64>() {
                Ok(end) => end.min(len - 1),
                Err(_) => return RangeRequest::Full,
            }
        };
        (start, end)
    };
    if start >= len || start > end {
        return RangeRequest::Unsatisfiable;
    }
    RangeRequest::Partial(ByteRange { start, end })
}

/// Serves one file, honouring `Range`, `If-None-Match` and `If-Range`.
pub fn serve(ctx: Ctx, path: &Path, inline: bool, rate: u64) {
    let meta = match meta(path) {
        Ok(meta) => meta,
        Err(error) => {
            let status = match error.kind() {
                io::ErrorKind::NotFound => 404,
                io::ErrorKind::PermissionDenied => 403,
                _ => 500,
            };
            ctx.error(status, &error.to_string());
            return;
        }
    };
    if !path.is_file() {
        ctx.error(400, "not a file");
        return;
    }

    let if_none_match = ctx.header("If-None-Match").map(str::to_string);
    if if_none_match.as_deref() == Some(meta.etag.as_str()) {
        let mut response =
            tiny_http::Response::empty(tiny_http::StatusCode(304));
        response.add_header(make_header("ETag", &meta.etag));
        ctx.respond(response);
        return;
    }

    let range_header = ctx.header("Range").map(str::to_string);
    let if_range = ctx.header("If-Range").map(str::to_string);
    let range_ok = match (&range_header, &if_range) {
        (Some(_), Some(validator)) => {
            validator == &meta.etag || validator == &meta.http_date()
        }
        (Some(_), None) => true,
        _ => false,
    };
    let mut status = 200;
    let mut selected: Option<ByteRange> = None;
    if range_ok {
        match parse_range(range_header.as_deref().unwrap_or(""), meta.len) {
            RangeRequest::Partial(range) => {
                status = 206;
                selected = Some(range);
            }
            RangeRequest::Unsatisfiable => {
                let mut response =
                    tiny_http::Response::empty(tiny_http::StatusCode(416));
                response.add_header(make_header(
                    "Content-Range",
                    &format!("bytes */{}", meta.len),
                ));
                ctx.respond(response);
                return;
            }
            RangeRequest::Full => {}
        }
    }

    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let content_type = media::mime(&name);
    let (len, body): (u64, Body) = match selected {
        Some(range) => match open_range(path, range) {
            Ok((file, len)) => (len, Box::new(file)),
            Err(error) => {
                ctx.error(500, &error.to_string());
                return;
            }
        },
        None => match File::open(path) {
            Ok(file) => (meta.len, Box::new(file)),
            Err(error) => {
                ctx.error(500, &error.to_string());
                return;
            }
        },
    };

    let mut response = http::response(status, limited(body, rate), Some(len));
    response.add_header(make_header("Content-Type", &content_type));
    response.add_header(make_header("Accept-Ranges", "bytes"));
    response.add_header(make_header("ETag", &meta.etag));
    response.add_header(make_header("Last-Modified", &meta.http_date()));
    response.add_header(make_header(
        "Cache-Control",
        "private, max-age=30, must-revalidate",
    ));
    response.add_header(make_header(
        "Content-Disposition",
        &media::content_disposition(&name, inline),
    ));
    if let Some(range) = selected {
        response.add_header(make_header(
            "Content-Range",
            &format!("bytes {}-{}/{}", range.start, range.end, meta.len),
        ));
    }
    if sandboxed(&content_type) {
        // A shared HTML/SVG/XML file must never run scripts with our origin.
        response.add_header(make_header("Content-Security-Policy", "sandbox"));
    }
    ctx.respond(response);
}

/// Wraps a body with the bandwidth limiter when a rate is set.
fn limited(body: Body, rate: u64) -> Body {
    if rate == 0 {
        body
    } else {
        Box::new(crate::throttle::Throttled::new(body, rate))
    }
}

/// Types that can execute when a browser navigates to them directly.
fn sandboxed(content_type: &str) -> bool {    let base = content_type.split(';').next().unwrap_or("").trim();
    matches!(
        base,
        "text/html"
            | "application/xhtml+xml"
            | "image/svg+xml"
            | "text/xml"
            | "application/xml"
            | "text/javascript"
            | "application/javascript"
    )
}

fn open_range(path: &Path, range: ByteRange) -> io::Result<(std::io::Take<File>, u64)> {
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(range.start))?;
    let len = range.len();
    Ok((file.take(len), len))
}

/// Streams an already opened reader (remote roots, archive entries).
pub fn serve_reader(
    ctx: Ctx,
    name: &str,
    len: Option<u64>,
    inline: bool,
    reader: Box<dyn Read + Send>,
    rate: u64,
) {
    let content_type = media::mime(name);
    let body: Box<dyn Read + Send> = match len {
        Some(len) => Box::new(reader.take(len)),
        None => reader,
    };
    let body = limited(body, rate);
    let mut response = http::response(200, body, len);
    response.add_header(make_header("Content-Type", &content_type));
    response.add_header(make_header(
        "Content-Disposition",
        &media::content_disposition(name.rsplit('/').next().unwrap_or(name), inline),
    ));
    response.add_header(make_header("Accept-Ranges", "none"));
    response.add_header(make_header("Cache-Control", "private, max-age=30"));
    if sandboxed(&content_type) {
        response.add_header(make_header("Content-Security-Policy", "sandbox"));
    }
    ctx.respond(response);
}

/// Partial content from a reader that was positioned at the range start.
pub fn serve_reader_range(
    ctx: Ctx,
    name: &str,
    total: u64,
    range: ByteRange,
    inline: bool,
    reader: Box<dyn Read + Send>,
    rate: u64,
) {
    let content_type = media::mime(name);
    let mut response = http::response(
        206,
        limited(Box::new(reader.take(range.len())), rate),
        Some(range.len()),
    );
    response.add_header(make_header("Content-Type", &content_type));
    response.add_header(make_header("Accept-Ranges", "bytes"));
    response.add_header(make_header(
        "Content-Range",
        &format!("bytes {}-{}/{}", range.start, range.end, total),
    ));
    response.add_header(make_header(
        "Content-Disposition",
        &media::content_disposition(name.rsplit('/').next().unwrap_or(name), inline),
    ));
    response.add_header(make_header("Cache-Control", "private, max-age=30"));
    if sandboxed(&content_type) {
        response.add_header(make_header("Content-Security-Policy", "sandbox"));
    }
    ctx.respond(response);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ranges() {
        assert_eq!(
            parse_range("bytes=0-99", 1000),
            RangeRequest::Partial(ByteRange { start: 0, end: 99 })
        );
        assert_eq!(
            parse_range("bytes=500-", 1000),
            RangeRequest::Partial(ByteRange {
                start: 500,
                end: 999
            })
        );
        assert_eq!(
            parse_range("bytes=-100", 1000),
            RangeRequest::Partial(ByteRange {
                start: 900,
                end: 999
            })
        );
        assert_eq!(
            parse_range("bytes=900-5000", 1000),
            RangeRequest::Partial(ByteRange {
                start: 900,
                end: 999
            })
        );
        assert_eq!(parse_range("bytes=1000-", 1000), RangeRequest::Unsatisfiable);
        assert_eq!(parse_range("items=0-1", 1000), RangeRequest::Full);
        assert_eq!(parse_range("bytes=abc", 1000), RangeRequest::Full);
        assert_eq!(parse_range("bytes=0-0", 0), RangeRequest::Full);
    }

    #[test]
    fn etag_changes_with_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        std::fs::write(&path, b"hello").unwrap();
        let first = meta(&path).unwrap();
        std::fs::write(&path, b"hello world").unwrap();
        let second = meta(&path).unwrap();
        assert_ne!(first.etag, second.etag);
        assert_eq!(second.len, 11);
    }

    #[test]
    fn http_date_is_gmt() {
        let date = http_date(UNIX_EPOCH);
        assert_eq!(date, "Thu, 01 Jan 1970 00:00:00 GMT");
    }
}
