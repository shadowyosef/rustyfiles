//! Minimal WebDAV (class 1 + fake locks) so the share mounts in Windows
//! Explorer, Finder and file managers.
//!
//! URLs: `/dav/` lists the roots, `/dav/<root-id>/<path>` maps into a root.
//! The router does authentication before calling [`handle`].

use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::config::Permissions;
use crate::files::{self, FsError, RootEntry};
use crate::http::{self, Ctx, make_header};
use crate::media;
use crate::stream;
use crate::url::{self, encode_path};
use crate::upload;

pub struct DavContext<'a> {
    pub roots: &'a [RootEntry],
    pub permissions: Permissions,
    pub max_upload: u64,
    pub show_hidden: bool,
    pub bandwidth: u64,
}

pub fn handle(
    ctx: Ctx,
    dav: DavContext<'_>,
    root_id: Option<&str>,
    rel: &str,
) {
    let method = ctx.method().to_string();
    if method == "OPTIONS" {
        options(ctx);
        return;
    }
    let root = root_id.and_then(|id| dav.roots.iter().find(|root| root.id == id));
    if root_id.is_some() && root.is_none() {
        ctx.error(404, "unknown root");
        return;
    }
    match method.as_str() {
        "PROPFIND" => propfind(ctx, &dav, root, rel),
        "GET" | "HEAD" => get(ctx, root, rel, dav.bandwidth),
        "PUT" => put(ctx, &dav, root, rel),
        "DELETE" => delete(ctx, &dav, root, rel),
        "MKCOL" => mkcol(ctx, &dav, root, rel),
        "MOVE" | "COPY" => move_copy(ctx, &dav, root, rel, method == "MOVE"),
        "LOCK" => lock(ctx),
        "UNLOCK" => ctx.empty(204),
        "PROPPATCH" => proppatch(ctx, root, rel),
        _ => ctx.empty(405),
    }
}

fn options(ctx: Ctx) {
    let response = http::response(200, Box::new(std::io::empty()), Some(0));
    let mut response = response;
    response.add_header(make_header(
        "Allow",
        "OPTIONS, GET, HEAD, PUT, DELETE, PROPFIND, PROPPATCH, MKCOL, MOVE, COPY, LOCK, UNLOCK",
    ));
    response.add_header(make_header("DAV", "1, 2"));
    response.add_header(make_header("MS-Author-Via", "DAV"));
    response.add_header(make_header("Content-Length", "0"));
    ctx.respond(response);
}

fn propfind(ctx: Ctx, dav: &DavContext, root: Option<&RootEntry>, rel: &str) {
    let depth = ctx.header("Depth").unwrap_or("1").to_string();
    let depth = if depth.eq_ignore_ascii_case("0") { 0 } else { 1 };
    let mut responses = String::new();
    match root {
        None => {
            responses.push_str(&prop_dir("/dav/", "Share", None));
            if depth == 1 {
                for item in dav.roots {
                    responses.push_str(&prop_dir(
                        &format!("/dav/{}/", item.id),
                        &item.label,
                        None,
                    ));
                }
            }
        }
        Some(root) => {
            if let Some(remote) = root.remote() {
                return propfind_remote(ctx, root, remote.as_ref(), rel, depth);
            }
            let local = match root.local() {
                Ok(local) => local,
                Err(error) => {
                    ctx.error(error.status(), error.message());
                    return;
                }
            };
            let path = match files::resolve_read(local, rel) {
                Ok(path) => path,
                Err(error) => {
                    ctx.error(error.status(), error.message());
                    return;
                }
            };
            let rel_norm = url::normalize_rel(rel).unwrap_or_default();
            let href = href_for(root, &rel_norm, path.is_dir());
            let meta = std::fs::metadata(&path).ok();
            if path.is_dir() {
                responses.push_str(&prop_dir(&href, &display_name(&path), meta.as_ref()));
                if depth == 1 {
                    match files::list_dir(local, &rel_norm, dav.show_hidden, 0, 5000) {
                        Ok(listing) => {
                            for entry in listing.entries {
                                let child = format!(
                                    "{}/{}",
                                    href.trim_end_matches('/'),
                                    encode_path(&entry.name)
                                );
                                let child = if entry.kind == "dir" {
                                    format!("{child}/")
                                } else {
                                    child
                                };
                                let child_meta = std::fs::metadata(local.join(
                                    entry.path.replace('/', std::path::MAIN_SEPARATOR_STR),
                                ))
                                .ok();
                                responses.push_str(&prop_entry(
                                    &child,
                                    &entry.name,
                                    entry.kind == "dir",
                                    entry.size,
                                    entry.modified,
                                    &entry.mime,
                                    child_meta.as_ref(),
                                ));
                            }
                        }
                        Err(error) => {
                            ctx.error(error.status(), error.message());
                            return;
                        }
                    }
                }
            } else {
                let name = display_name(&path);
                let mime = media::mime(&name);
                responses.push_str(&prop_entry(
                    &href,
                    &name,
                    false,
                    meta.as_ref().map(|meta| meta.len()).unwrap_or(0),
                    meta.as_ref().map(files::modified_ms).unwrap_or(0),
                    &mime,
                    meta.as_ref(),
                ));
            }
        }
    }
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<D:multistatus xmlns:D=\"DAV:\">{responses}</D:multistatus>"
    );
    respond_multistatus(ctx, body);
}

fn respond_multistatus(ctx: Ctx, body: String) {
    let bytes = body.into_bytes();
    let len = bytes.len() as u64;
    let mut response = http::response(207, Box::new(std::io::Cursor::new(bytes)), Some(len));
    response.add_header(make_header("Content-Type", "application/xml; charset=utf-8"));
    response.add_header(make_header("DAV", "1, 2"));
    ctx.respond(response);
}

/// PROPFIND for a root backed by a platform tree (SAF).
fn propfind_remote(
    ctx: Ctx,
    root: &RootEntry,
    remote: &dyn crate::remote::RemoteSource,
    rel: &str,
    depth: u8,
) {
    let rel_norm = url::normalize_rel(rel).unwrap_or_default();
    let meta = match remote.stat(&rel_norm) {
        Ok(meta) => meta,
        Err(message) => return ctx.error(404, &message),
    };
    let is_dir = meta.kind == "dir";
    let href = href_for(root, &rel_norm, is_dir);
    let mut responses = String::new();
    responses.push_str(&prop_dir(&href, &meta.name, None));
    if depth == 1 && is_dir {
        match remote.list(&rel_norm) {
            Ok(entries) => {
                for entry in entries.into_iter().take(5000) {
                    let child_dir = entry.kind == "dir";
                    let child_href = format!(
                        "{}/{}{}",
                        href.trim_end_matches('/'),
                        encode_path(&entry.name),
                        if child_dir { "/" } else { "" }
                    );
                    responses.push_str(&prop_entry(
                        &child_href,
                        &entry.name,
                        child_dir,
                        entry.size,
                        entry.modified,
                        &entry.mime,
                        None,
                    ));
                }
            }
            Err(message) => return ctx.error(500, &message),
        }
    }
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<D:multistatus xmlns:D=\"DAV:\">{responses}</D:multistatus>"
    );
    respond_multistatus(ctx, body);
}

fn href_for(root: &RootEntry, rel: &str, is_dir: bool) -> String {
    if rel.is_empty() {
        return format!("/dav/{}/", root.id);
    }
    let mut href = format!("/dav/{}/{}", root.id, encode_path(rel));
    if is_dir {
        href.push('/');
    }
    href
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn prop_dir(href: &str, name: &str, meta: Option<&std::fs::Metadata>) -> String {
    let mut out = format!(
        "<D:response><D:href>{}</D:href><D:propstat><D:prop><D:displayname>{}</D:displayname><D:resourcetype><D:collection/></D:resourcetype>",
        escape(href),
        escape(name)
    );
    if let Some(meta) = meta
        && let Ok(modified) = meta.modified()
    {
        out.push_str(&format!(
            "<D:getlastmodified>{}</D:getlastmodified>",
            stream::http_date(modified)
        ));
    }
    out.push_str(
        "<D:supportedlock><D:lockentry><D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype></D:lockentry></D:supportedlock>",
    );
    out.push_str("</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>");
    out
}

fn prop_entry(
    href: &str,
    name: &str,
    is_dir: bool,
    size: u64,
    modified: u64,
    mime: &str,
    meta: Option<&std::fs::Metadata>,
) -> String {
    let resource = if is_dir {
        "<D:resourcetype><D:collection/></D:resourcetype>".to_string()
    } else {
        format!(
            "<D:resourcetype/><D:getcontentlength>{size}</D:getcontentlength><D:getcontenttype>{}</D:getcontenttype>",
            escape(mime)
        )
    };
    let date = meta
        .and_then(|meta| meta.modified().ok())
        .map(stream::http_date)
        .unwrap_or_else(|| "Thu, 01 Jan 1970 00:00:00 GMT".into());
    let etag = format!("\"{:x}-{:x}\"", size, modified / 1000);
    format!(
        "<D:response><D:href>{}</D:href><D:propstat><D:prop><D:displayname>{}</D:displayname>{}<D:getlastmodified>{date}</D:getlastmodified><D:getetag>{etag}</D:getetag></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>",
        escape(href),
        escape(name),
        resource
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn get(ctx: Ctx, root: Option<&RootEntry>, rel: &str, bandwidth: u64) {
    let Some(root) = root else {
        ctx.error(405, "collection");
        return;
    };
    let bandwidth = root.rate(bandwidth);
    if let Some(remote) = root.remote() {
        let meta = match remote.stat(rel) {
            Ok(meta) => meta,
            Err(message) => return ctx.error(404, &message),
        };
        if meta.kind == "dir" {
            return ctx.error(405, "collection");
        }
        return match remote.open(rel) {
            Ok(reader) => stream::serve_reader(ctx, rel, Some(meta.size), true, reader, bandwidth),
            Err(message) => ctx.error(500, &message),
        };
    }
    let Ok(local) = root.local() else {
        ctx.error(501, "remote root: read it from the web page");
        return;
    };
    match files::resolve_read(local, rel) {
        Ok(path) if path.is_file() => stream::serve(ctx, &path, true, bandwidth),
        Ok(_) => ctx.error(405, "collection"),
        Err(error) => ctx.error(error.status(), error.message()),
    }
}

fn put(ctx: Ctx, dav: &DavContext, root: Option<&RootEntry>, rel: &str) {
    let Some(root) = root else {
        ctx.error(403, "no root");
        return;
    };
    if !dav.permissions.upload || rel.trim_matches('/').is_empty() {
        ctx.error(403, "read only");
        return;
    }
    if let Some(remote) = root.remote() {
        let existed = remote.stat(rel).is_ok();
        let mut ctx = ctx;
        let result = {
            let mut reader = ctx.req.as_reader();
            remote.create_file(rel, &mut reader)
        };
        return match result {
            Ok(_) => ctx.empty(if existed { 204 } else { 201 }),
            Err(message) => ctx.error(500, &message),
        };
    }
    let Ok(local) = root.local() else {
        ctx.error(501, "remote root is read only");
        return;
    };
    let existed = local.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR)).exists();
    let mut ctx = ctx;
    let result = {
        let mut reader = crate::throttle::Throttled::new(ctx.req.as_reader(), dav.bandwidth);
        upload::dav_put(local, rel, &mut reader, dav.max_upload)
    };
    match result {
        Ok(_) => ctx.empty(if existed { 204 } else { 201 }),
        Err(error) => ctx.error(error.status(), error.message()),
    }
}

fn delete(ctx: Ctx, dav: &DavContext, root: Option<&RootEntry>, rel: &str) {
    let Some(root) = root else {
        ctx.error(403, "no root");
        return;
    };
    if !dav.permissions.delete || rel.trim_matches('/').is_empty() {
        ctx.error(403, "not allowed");
        return;
    }
    if let Some(remote) = root.remote() {
        return match remote.remove(rel) {
            Ok(()) => ctx.empty(204),
            Err(message) => ctx.error(500, &message),
        };
    }
    let Ok(local) = root.local() else {
        ctx.error(501, "remote root is read only");
        return;
    };
    match files::remove(local, rel, true) {
        Ok(()) => ctx.empty(204),
        Err(error) => ctx.error(error.status(), error.message()),
    }
}

fn mkcol(ctx: Ctx, dav: &DavContext, root: Option<&RootEntry>, rel: &str) {
    let Some(root) = root else {
        ctx.error(403, "no root");
        return;
    };
    if !dav.permissions.mkdir {
        ctx.error(403, "read only");
        return;
    }
    if let Some(remote) = root.remote() {
        if remote.stat(rel).is_ok() {
            return ctx.error(405, "already exists");
        }
        return match remote.create_dir(rel) {
            Ok(()) => ctx.empty(201),
            Err(message) => ctx.error(500, &message),
        };
    }
    let Ok(local) = root.local() else {
        ctx.error(501, "remote root is read only");
        return;
    };
    match files::create_dir(local, rel) {
        Ok(()) => ctx.empty(201),
        Err(FsError::Exists) => ctx.error(405, "already exists"),
        Err(FsError::NotFound) => ctx.error(409, "missing parent"),
        Err(error) => ctx.error(error.status(), error.message()),
    }
}

fn move_copy(ctx: Ctx, dav: &DavContext, root: Option<&RootEntry>, rel: &str, is_move: bool) {
    let Some(root) = root else {
        ctx.error(403, "no root");
        return;
    };
    if !(dav.permissions.rename || dav.permissions.upload) {
        ctx.error(403, "read only");
        return;
    }
    let Some(destination) = ctx.header("Destination").map(str::to_string) else {
        ctx.error(400, "missing Destination");
        return;
    };
    let overwrite = ctx
        .header("Overwrite")
        .map(|value| !value.eq_ignore_ascii_case("F"))
        .unwrap_or(true);
    let Some((target_root_id, target_rel)) = parse_destination(&destination) else {
        ctx.error(400, "bad Destination");
        return;
    };
    let Some(target_root) = dav.roots.iter().find(|item| item.id == target_root_id) else {
        ctx.error(404, "unknown destination root");
        return;
    };
    let source_rel = url::normalize_rel(rel).unwrap_or_default();
    if let Some(remote) = root.remote() {
        if target_root.id != root.id {
            return ctx.error(501, "cross-root move from a remote root");
        }
        return match remote.rename(&source_rel, &target_rel) {
            Ok(()) => ctx.empty(201),
            Err(message) => ctx.error(500, &message),
        };
    }
    let (Ok(local), Ok(target_local)) = (root.local(), target_root.local()) else {
        ctx.error(501, "remote root is read only");
        return;
    };
    let result = if target_root.id == root.id {
        if is_move {
            files::rename(local, &source_rel, &target_rel, overwrite)
        } else {
            files::copy(local, &source_rel, &target_rel, overwrite)
        }
    } else if is_move {
        // Cross-root move: resolve both sides and rename (or copy) directly.
        let source = files::resolve_read(local, &source_rel);
        let target = files::resolve_create(target_local, &target_rel);
        match (source, target) {
            (Ok(source), Ok(target)) => {
                if let Some(parent) = target.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                std::fs::rename(&source, &target)
                    .map_err(|error| FsError::Io(error.to_string()))
            }
            (Err(error), _) | (_, Err(error)) => Err(error),
        }
    } else {
        ctx.error(502, "cross-root copy unsupported");
        return;
    };
    match result {
        Ok(()) => ctx.empty(if overwrite { 204 } else { 201 }),
        Err(error) => ctx.error(error.status(), error.message()),
    }
}

/// `/dav/<root-id>/<path>` (absolute URL or path) -> (root, rel).
fn parse_destination(value: &str) -> Option<(String, String)> {
    let value = value.trim();
    let path = if value.starts_with("http://") || value.starts_with("https://") {
        let after_scheme = value.split_once("://")?.1;
        let index = after_scheme.find('/')?;
        &after_scheme[index..]
    } else {
        value
    };
    let decoded = url::decode(path.split('?').next().unwrap_or(path));
    let rest = decoded.strip_prefix("/dav/")?;
    let (root, rel) = rest.split_once('/').unwrap_or((rest, ""));
    Some((root.to_string(), url::normalize_rel(rel)?))
}

fn lock(ctx: Ctx) {
    let token = format!("opaquelocktoken:{}", uuid::Uuid::new_v4());
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<D:prop xmlns:D=\"DAV:\"><D:lockdiscovery><D:activelock><D:locktype><D:write/></D:locktype><D:lockscope><D:exclusive/></D:lockscope><D:depth>infinity</D:depth><D:timeout>Second-3600</D:timeout><D:locktoken><D:href>{token}</D:href></D:locktoken></D:activelock></D:lockdiscovery></D:prop>"
    );
    let bytes = body.into_bytes();
    let len = bytes.len() as u64;
    let mut response = http::response(200, Box::new(std::io::Cursor::new(bytes)), Some(len));
    response.add_header(make_header("Content-Type", "application/xml; charset=utf-8"));
    if let Some(header) = http::try_header("Lock-Token", &format!("<{token}>")) {
        response.add_header(header);
    }
    ctx.respond(response);
}

fn proppatch(ctx: Ctx, root: Option<&RootEntry>, rel: &str) {
    if let Some(root) = root
        && let Ok(local) = root.local()
        && files::resolve_read(local, rel).is_err()
    {
        ctx.error(404, "not found");
        return;
    }
    let href = root
        .map(|root| {
            format!(
                "/dav/{}/{}",
                root.id,
                encode_path(&url::normalize_rel(rel).unwrap_or_default())
            )
        })
        .unwrap_or_else(|| "/dav/".into());
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<D:multistatus xmlns:D=\"DAV:\"><D:response><D:href>{}</D:href><D:propstat><D:prop/><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>",
        escape(&href)
    );
    let bytes = body.into_bytes();
    let len = bytes.len() as u64;
    let mut response = http::response(207, Box::new(std::io::Cursor::new(bytes)), Some(len));
    response.add_header(make_header("Content-Type", "application/xml; charset=utf-8"));
    ctx.respond(response);
}

/// Unix seconds of a metadata timestamp, 0 when unknown.
pub fn modified_secs(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|delta| delta.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_absolute_destinations() {
        let (root, rel) =
            parse_destination("http://192.168.1.5:8080/dav/abc/docs/a%20b.txt").unwrap();
        assert_eq!(root, "abc");
        assert_eq!(rel, "docs/a b.txt");
        let (root, rel) = parse_destination("/dav/abc/").unwrap();
        assert_eq!(root, "abc");
        assert_eq!(rel, "");
    }

    #[test]
    fn rejects_escaping_destinations() {
        assert!(parse_destination("/dav/abc/../x").is_none());
        assert!(parse_destination("/other/abc/x").is_none());
    }

    #[test]
    fn escapes_xml() {
        assert_eq!(escape("<a&b>"), "&lt;a&amp;b&gt;");
    }
}
