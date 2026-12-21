//! Read endpoints: browse, search, thumbnails, archives, documents,
//! streaming and zip downloads.

use std::io::Cursor;

use crate::archive;
use crate::docs;
use crate::files::{self, FsError};
use crate::http::{self, Ctx, make_header};
use crate::media;
use crate::remote::{RemoteEntry, RemoteSource};
use crate::router::{self, Need};
use crate::server::AppState;
use crate::stream;
use crate::url;
use crate::zip_download;

fn root_for<'a>(state: &'a AppState, ctx: &Ctx) -> Result<&'a files::RootEntry, FsError> {
    router::require(state, Need::Read)?;
    router::root_of(state, ctx.url.get("root"))
}

pub fn list(state: &AppState, ctx: Ctx) {
    let root = match root_for(state, &ctx) {
        Ok(root) => root,
        Err(error) => return router::fail(ctx, error),
    };
    let path = ctx.url.get("path").unwrap_or("").to_string();
    let offset = ctx.url.u64("offset").unwrap_or(0) as usize;
    let limit = ctx.url.u64("limit").unwrap_or(500).clamp(1, 5000) as usize;
    if let Some(remote) = root.remote() {
        return match remote.list(&path) {
            Ok(entries) => ctx.json(200, &remote_listing(&path, entries, offset, limit)),
            Err(message) => ctx.error(500, &message),
        };
    }
    let local = match root.local() {
        Ok(local) => local,
        Err(error) => return router::fail(ctx, error),
    };
    match files::list_dir(local, &path, state.config.show_hidden, offset, limit) {
        Ok(listing) => ctx.json(200, &listing),
        Err(error) => router::fail(ctx, error),
    }
}

pub fn stat(state: &AppState, ctx: Ctx) {
    let root = match root_for(state, &ctx) {
        Ok(root) => root,
        Err(error) => return router::fail(ctx, error),
    };
    let path = ctx.url.get("path").unwrap_or("").to_string();
    if let Some(remote) = root.remote() {
        return match remote.stat(&path) {
            Ok(entry) => ctx.json(200, &entry),
            Err(message) => ctx.error(404, &message),
        };
    }
    let local = match root.local() {
        Ok(local) => local,
        Err(error) => return router::fail(ctx, error),
    };
    match files::stat(local, &path) {
        Ok(entry) => ctx.json(200, &entry),
        Err(error) => router::fail(ctx, error),
    }
}

pub fn search(state: &AppState, ctx: Ctx) {
    if !state.config.search {
        return ctx.error(404, "search disabled");
    }
    let root = match root_for(state, &ctx) {
        Ok(root) => root,
        Err(error) => return router::fail(ctx, error),
    };
    let query = ctx.url.get("q").unwrap_or("").to_string();
    let local = match root.local() {
        Ok(local) => local,
        Err(error) => return router::fail(ctx, error),
    };
    let reply = state
        .search
        .search(&root.id, local, &query, state.config.show_hidden, 100);
    ctx.json(200, &reply);
}

pub fn thumb(state: &AppState, ctx: Ctx) {
    if !state.config.thumbnails {
        return ctx.error(404, "thumbnails disabled");
    }
    let root = match root_for(state, &ctx) {
        Ok(root) => root,
        Err(error) => return router::fail(ctx, error),
    };
    let path = ctx.url.get("path").unwrap_or("").to_string();
    let width = ctx.url.u64("w").unwrap_or(256) as u32;
    if let Some(remote) = root.remote() {
        if !media::is_image(&path) {
            return ctx.error(415, "not an image");
        }
        let meta = match remote.stat(&path) {
            Ok(meta) => meta,
            Err(message) => return ctx.error(404, &message),
        };
        let mut reader = match remote.open(&path) {
            Ok(reader) => reader,
            Err(message) => return ctx.error(500, &message),
        };
        let key = format!("{}:{}:{}:{}", root.id, path, meta.size, meta.modified);
        return match state.thumbs.get_reader(&key, &mut reader, width) {
            Ok(bytes) => respond_thumb(ctx, bytes),
            Err(message) => ctx.error(415, &message),
        };
    }
    let local = match root.local() {
        Ok(local) => local,
        Err(error) => return router::fail(ctx, error),
    };
    let absolute = match files::resolve_read(local, &path) {
        Ok(path) => path,
        Err(error) => return router::fail(ctx, error),
    };
    if !absolute.is_file() || !media::is_image(&path) {
        return ctx.error(415, "not an image");
    }
    match state.thumbs.get(&absolute, width) {
        Ok(bytes) => respond_thumb(ctx, bytes),
        Err(message) => ctx.error(415, &message),
    }
}

fn respond_thumb(ctx: Ctx, bytes: Vec<u8>) {
    let len = bytes.len() as u64;
    let mut response = http::response(200, Box::new(Cursor::new(bytes)), Some(len));
    response.add_header(make_header("Content-Type", "image/jpeg"));
    response.add_header(make_header("Cache-Control", "private, max-age=300"));
    ctx.respond(response);
}

pub fn archive(state: &AppState, ctx: Ctx) {
    let root = match root_for(state, &ctx) {
        Ok(root) => root,
        Err(error) => return router::fail(ctx, error),
    };
    let path = ctx.url.get("path").unwrap_or("").to_string();
    let password = ctx.url.get("password").unwrap_or("").to_string();
    let absolute = match archive_file(state, root, &path) {
        Ok(path) => path,
        Err(error) => return ctx.error(error.status(), error.message()),
    };
    match state.archives.listing_with_password(&absolute, &password) {
        Ok(listing) => ctx.json(200, &*listing),
        Err(message) => ctx.error(415, &message),
    }
}

pub fn archive_raw(state: &AppState, ctx: Ctx) {
    let root = match root_for(state, &ctx) {
        Ok(root) => root,
        Err(error) => return router::fail(ctx, error),
    };
    let path = ctx.url.get("path").unwrap_or("").to_string();
    let entry = ctx.url.get("entry").unwrap_or("").to_string();
    let password = ctx.url.get("password").unwrap_or("").to_string();
    if entry.is_empty() {
        return ctx.error(400, "missing entry");
    }
    let absolute = match archive_file(state, root, &path) {
        Ok(path) => path,
        Err(error) => return ctx.error(error.status(), error.message()),
    };
    match archive::entry_reader(&absolute, &entry, &password) {
        Ok(reader) => {
            let mime = media::mime(&entry);
            let name = url::file_name(&entry);
            let mut response = http::response(200, Box::new(reader), None);
            response.add_header(make_header("Content-Type", &mime));
            response.add_header(make_header(
                "Content-Disposition",
                &media::content_disposition(name, true),
            ));
            response.add_header(make_header("Accept-Ranges", "none"));
            response.add_header(make_header("Cache-Control", "no-store"));
            ctx.respond(response);
        }
        Err(error) => ctx.error(500, &error.to_string()),
    }
}

pub fn doc(state: &AppState, ctx: Ctx) {
    let root = match root_for(state, &ctx) {
        Ok(root) => root,
        Err(error) => return router::fail(ctx, error),
    };
    let path = ctx.url.get("path").unwrap_or("").to_string();
    let local = match root.local() {
        Ok(local) => local,
        Err(error) => return router::fail(ctx, error),
    };
    let absolute = match files::resolve_read(local, &path) {
        Ok(path) => path,
        Err(error) => return router::fail(ctx, error),
    };
    if !absolute.is_file() {
        return ctx.error(400, "not a file");
    }
    match docs::extract(&absolute) {
        Ok(preview) => ctx.json(200, &preview),
        Err(message) => ctx.error(415, &message),
    }
}

pub fn zip_download(state: &AppState, ctx: Ctx) {
    let root = match root_for(state, &ctx) {
        Ok(root) => root,
        Err(error) => return router::fail(ctx, error),
    };
    let selection = ctx
        .url
        .all("sel")
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>();
    let local = match root.local() {
        Ok(local) => local,
        Err(error) => return router::fail(ctx, error),
    };
    let result = if selection.is_empty() {
        let path = ctx.url.get("path").unwrap_or("").to_string();
        let name = format!("{}.zip", zip_base(&root.label, &path));
        zip_download::folder(local, &path, state.config.show_hidden).map(|reader| (reader, name))
    } else {
        zip_download::selection(local, &selection, state.config.show_hidden)
            .map(|reader| (reader, "selection.zip".to_string()))
    };
    match result {
        Ok((reader, name)) => {
            let mut response = http::response(200, Box::new(reader), None);
            response.add_header(make_header("Content-Type", "application/zip"));
            response.add_header(make_header(
                "Content-Disposition",
                &format!("attachment; filename*=UTF-8''{}", url::encode_segment(&name)),
            ));
            response.add_header(make_header("Cache-Control", "no-store"));
            ctx.respond(response);
        }
        Err(error) => router::fail(ctx, error),
    }
}

fn zip_base(root_label: &str, path: &str) -> String {
    if path.trim_matches('/').is_empty() {
        root_label.to_string()
    } else {
        url::file_name(path).to_string()
    }
}

pub fn tar_download(state: &AppState, ctx: Ctx) {
    let root = match root_for(state, &ctx) {
        Ok(root) => root,
        Err(error) => return router::fail(ctx, error),
    };
    let path = ctx.url.get("path").unwrap_or("").to_string();
    let local = match root.local() {
        Ok(local) => local,
        Err(error) => return router::fail(ctx, error),
    };
    let name = format!("{}.tar", zip_base(&root.label, &path));
    match crate::tar_download::folder(local, &path, state.config.show_hidden) {
        Ok(reader) => {
            let mut response = http::response(200, Box::new(reader), None);
            response.add_header(make_header("Content-Type", "application/x-tar"));
            response.add_header(make_header(
                "Content-Disposition",
                &format!("attachment; filename*=UTF-8''{}", url::encode_segment(&name)),
            ));
            response.add_header(make_header("Cache-Control", "no-store"));
            ctx.respond(response);
        }
        Err(error) => router::fail(ctx, error),
    }
}

pub fn raw(state: &AppState, ctx: Ctx) {    let root = match root_for(state, &ctx) {
        Ok(root) => root,
        Err(error) => return router::fail(ctx, error),
    };
    let path = ctx.url.get("path").unwrap_or("").to_string();
    let inline = !ctx.url.flag("dl");
    let rate = root.rate(state.config.bandwidth_limit);
    if let Some(remote) = root.remote() {
        let meta = match remote.stat(&path) {
            Ok(meta) => meta,
            Err(message) => return ctx.error(404, &message),
        };
        if meta.kind == "dir" {
            return ctx.error(400, "is a folder");
        }
        state.audit.record(&ctx.peer, "download", &path, meta.size, true);
        let requested = ctx.header("Range").map(str::to_string);
        let selected = match requested.as_deref().map(|value| stream::parse_range(value, meta.size)) {
            Some(stream::RangeRequest::Partial(range)) => Some(range),
            Some(stream::RangeRequest::Unsatisfiable) => {
                let mut response = tiny_http::Response::empty(tiny_http::StatusCode(416));
                response.add_header(make_header(
                    "Content-Range",
                    &format!("bytes */{}", meta.size),
                ));
                return ctx.respond(response);
            }
            _ => None,
        };
        let start = selected.map(|range| range.start).unwrap_or(0);
        return match remote.open_range(&path, start) {
            Ok(reader) => match selected {
                Some(range) => {
                    stream::serve_reader_range(ctx, &path, meta.size, range, inline, reader, rate)
                }
                None => stream::serve_reader(ctx, &path, Some(meta.size), inline, reader, rate),
            },
            Err(message) => ctx.error(500, &message),
        };
    }
    let local = match root.local() {
        Ok(local) => local,
        Err(error) => return router::fail(ctx, error),
    };
    let absolute = match files::resolve_read(local, &path) {
        Ok(path) => path,
        Err(error) => return router::fail(ctx, error),
    };
    if absolute.is_dir() {
        return ctx.error(400, "is a folder");
    }
    let size = std::fs::metadata(&absolute).map(|meta| meta.len()).unwrap_or(0);
    state.audit.record(&ctx.peer, "download", &path, size, true);
    stream::serve(ctx, &absolute, inline, rate);
}

/// PNG QR code for a link the user wants to open on another device.
pub fn qr(state: &AppState, ctx: Ctx) {
    if let Err(error) = router::require(state, Need::Read) {
        return router::fail(ctx, error);
    }
    let data = ctx.url.get("data").unwrap_or("").to_string();
    if data.is_empty() || data.len() > 3000 {
        return ctx.error(400, "bad data");
    }
    let code = match qrcode::QrCode::new(data.as_bytes()) {
        Ok(code) => code,
        Err(_) => return ctx.error(400, "data too long"),
    };
    let luma = code
        .render::<image::Luma<u8>>()
        .min_dimensions(240, 240)
        .quiet_zone(true)
        .build();
    let mut png = Vec::new();
    if luma
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .is_err()
    {
        return ctx.error(500, "qr failed");
    }
    let len = png.len() as u64;
    let mut response = http::response(200, Box::new(Cursor::new(png)), Some(len));
    response.add_header(make_header("Content-Type", "image/png"));
    response.add_header(make_header("Cache-Control", "private, max-age=3600"));
    ctx.respond(response);
}

/// Local file for an archive path: direct for local roots, a cached copy for
/// remote roots (ZIP/TAR need random access, which SAF documents lack).
fn archive_file(
    state: &AppState,
    root: &files::RootEntry,
    path: &str,
) -> Result<std::path::PathBuf, FsError> {
    if let Some(remote) = root.remote() {
        return materialize(state, root, remote.as_ref(), path).map_err(FsError::Io);
    }
    let local = root.local()?;
    let absolute = files::resolve_read(local, path)?;
    if !absolute.is_file() {
        return Err(FsError::BadPath);
    }
    Ok(absolute)
}

fn materialize(
    state: &AppState,
    root: &files::RootEntry,
    remote: &dyn RemoteSource,
    path: &str,
) -> Result<std::path::PathBuf, String> {
    let meta = remote.stat(path)?;
    if meta.kind == "dir" {
        return Err("not a file".into());
    }
    let key = format!("{}:{}:{}:{}", root.id, path, meta.size, meta.modified);
    let hash = blake3::hash(key.as_bytes()).to_hex()[..24].to_string();
    let dir = state.config.cache_dir.join("remote-archives");
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    // Keep the suffix so the archive detector still recognizes the copy.
    let name = path.rsplit('/').next().unwrap_or("archive");
    let suffix = name.find('.').map(|dot| &name[dot..]).unwrap_or(".bin");
    let cached = dir.join(format!("{hash}{suffix}"));
    if cached.exists() {
        return Ok(cached);
    }
    let mut reader = remote.open(path)?;
    let temp = cached.with_extension("part");
    {
        let mut file = std::fs::File::create(&temp).map_err(|error| error.to_string())?;
        std::io::copy(&mut reader, &mut file).map_err(|error| error.to_string())?;
    }
    std::fs::rename(&temp, &cached).map_err(|error| error.to_string())?;
    prune(&dir, 24);
    Ok(cached)
}

/// Keeps the archive cache bounded: oldest files go first.
fn prune(dir: &std::path::Path, keep: usize) {
    let Ok(items) = std::fs::read_dir(dir) else { return };
    let mut files = items
        .filter_map(|item| item.ok())
        .filter_map(|item| {
            let meta = item.metadata().ok()?;
            meta.is_file().then(|| (meta.modified().ok(), item.path()))
        })
        .collect::<Vec<_>>();
    if files.len() <= keep {
        return;
    }
    let excess = files.len() - keep;
    files.sort_by_key(|(modified, _)| *modified);
    for (_, path) in files.into_iter().take(excess) {
        let _ = std::fs::remove_file(path);
    }
}

/// JSON listing shaped like [`files::Listing`] for remote roots.
fn remote_listing(
    path: &str,
    mut entries: Vec<RemoteEntry>,
    offset: usize,
    limit: usize,
) -> serde_json::Value {
    entries.sort_by(|a, b| {
        (a.kind != "dir")
            .cmp(&(b.kind != "dir"))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let total = entries.len();
    let page = entries
        .into_iter()
        .skip(offset)
        .take(limit)
        .collect::<Vec<_>>();
    serde_json::json!({
        "path": path,
        "parent": url::parent_rel(path),
        "entries": page,
        "has_more": offset.saturating_add(limit) < total,
    })
}
