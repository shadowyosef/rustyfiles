//! Request routing: public assets, the access gate, JSON endpoints and DAV.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tiny_http::Request;

use crate::auth::{Gate, LoginError};
use crate::config::Permissions;
use crate::files::{FsError, RootEntry};
use crate::http::{self, Ctx, make_header};
use crate::server::AppState;
use crate::sessions::{self, Sessions};
use crate::web;
use crate::webdav::{self, DavContext};
use crate::{api, mutate};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn handle(state: Arc<AppState>, request: Request) {
    state.requests.fetch_add(1, Ordering::Relaxed);
    let ctx = Ctx::new(request);
    route(&state, ctx);
}

fn route(state: &Arc<AppState>, ctx: Ctx) {
    let path = ctx.url.path.clone();
    if state.config.expired() {
        return ctx.error(410, "share expired");
    }
    if path == "/" || path == "/index.html" {
        return web::index(ctx);
    }
    if let Some(asset) = web::asset(&path) {
        return web::serve(ctx, asset);
    }
    if path == "/api/info" {
        return info(state, ctx);
    }
    if path == "/api/login" {
        return login(state, ctx);
    }
    if path == "/api/logout" {
        return logout(state, ctx);
    }
    if let Some(token) = path.strip_prefix("/s/") {
        return open_link(state, ctx, token);
    }
    match state.auth.check(&ctx, &state.sessions, &state.approvals) {
        Gate::Allowed => {}
        Gate::Blocked => return ctx.error(429, "too many attempts"),
        Gate::Login => return unauthorized(ctx, path.starts_with("/dav")),
        Gate::Pending => return pending(ctx),
    }
    if unsafe_method(ctx.method()) && cross_origin(&ctx) {
        return ctx.error(403, "cross-origin request refused");
    }
    match path.as_str() {
        "/api/session" => session(state, ctx),
        "/api/sessions" => sessions_list(state, ctx),
        "/api/sessions/clear" => sessions_clear(state, ctx),
        "/api/roots" => roots(state, ctx),
        "/api/list" => api::list(state, ctx),
        "/api/stat" => api::stat(state, ctx),
        "/api/search" => api::search(state, ctx),
        "/api/thumb" => api::thumb(state, ctx),
        "/api/archive" => api::archive(state, ctx),
        "/api/archive/extract" => mutate::archive_extract(state, ctx),
        "/archive/raw" => api::archive_raw(state, ctx),
        "/api/doc" => api::doc(state, ctx),
        "/api/zip" => api::zip_download(state, ctx),
        "/api/tar" => api::tar_download(state, ctx),
        "/raw" => api::raw(state, ctx),
        "/api/qr" => api::qr(state, ctx),
        "/api/mkdir" => mutate::mkdir(state, ctx),
        "/api/rename" => mutate::rename(state, ctx),
        "/api/copy" => mutate::copy_path(state, ctx),
        "/api/delete" => mutate::delete(state, ctx),
        "/api/upload/init" => mutate::upload_init(state, ctx),
        "/api/upload/chunk" => mutate::upload_chunk(state, ctx),
        "/api/upload/complete" => mutate::upload_complete(state, ctx),
        "/api/upload/abort" => mutate::upload_abort(state, ctx),
        "/api/upload/raw" => mutate::upload_raw(state, ctx),
        "/api/links" => links_route(state, ctx),
        "/api/links/revoke" => mutate::links_revoke(state, ctx),
        "/api/sessions/revoke" => sessions_revoke(state, ctx),
        "/api/audit" => audit_list(state, ctx),
        "/api/audit/clear" => audit_clear(state, ctx),
        _ if path.starts_with("/dav") => dav(state, ctx),
        _ => ctx.error(404, "not found"),
    }
}

/// The requested root, or the first one when the id is omitted.
pub fn root_of<'a>(state: &'a AppState, id: Option<&str>) -> Result<&'a RootEntry, FsError> {    match id.filter(|id| !id.is_empty()) {
        Some(id) => state
            .roots
            .iter()
            .find(|root| root.id == id)
            .ok_or(FsError::NotFound),
        None => state.roots.first().ok_or(FsError::NotFound),
    }
}

pub fn fail(ctx: Ctx, error: FsError) {
    ctx.error(error.status(), error.message());
}

#[derive(Clone, Copy)]
pub enum Need {
    Read,
    Upload,
    Delete,
    Rename,
    Mkdir,
}

pub fn require(state: &AppState, need: Need) -> Result<(), FsError> {
    let permissions: Permissions = state.config.permissions;
    let allowed = match need {
        Need::Read => permissions.read,
        Need::Upload => permissions.upload,
        Need::Delete => permissions.delete,
        Need::Rename => permissions.rename,
        Need::Mkdir => permissions.mkdir,
    };
    if allowed {
        Ok(())
    } else {
        Err(FsError::Forbidden)
    }
}

/// Public endpoint for temporary share links (no session needed).
fn open_link(state: &AppState, ctx: Ctx, token: &str) {
    let Some(link) = state.links.get(token) else {
        return ctx.error(404, "link expired or unknown");
    };
    let Some(root) = state.roots.iter().find(|root| root.id == link.root_id) else {
        return ctx.error(404, "root unavailable");
    };
    let Ok(local) = root.local() else {
        return ctx.error(404, "root unavailable");
    };
    match crate::files::resolve_read(local, &link.path) {
        Ok(path) if path.is_file() => crate::stream::serve(ctx, &path, true, state.config.bandwidth_limit),
        _ => ctx.error(404, "file moved or removed"),
    }
}

/// Approval mode: the device is known but the host has not trusted it yet.
fn pending(ctx: Ctx) {
    ctx.json(
        401,
        &json!({ "pending": true, "error": "waiting for the host to approve this device" }),
    )
}

fn unauthorized(ctx: Ctx, dav: bool) {    if dav {
        let mut response = tiny_http::Response::empty(tiny_http::StatusCode(401));
        response.add_header(make_header(
            "WWW-Authenticate",
            "Basic realm=\"Shadow Notch\"",
        ));
        ctx.respond(response);
    } else {
        ctx.json(
            401,
            &json!({ "error": "login required", "login": true }),
        );
    }
}

#[derive(Serialize)]
struct Info {
    name: String,
    version: &'static str,
    open: bool,
    password: bool,
    approval: bool,
}

fn info(state: &AppState, ctx: Ctx) {
    ctx.json(
        200,
        &Info {
            name: state.config.device_name.clone(),
            version: VERSION,
            open: state.config.access.is_open(),
            password: matches!(state.config.access, crate::config::AccessMode::Password(_)),
            approval: state.config.access.needs_approval(),
        },
    );
}

#[derive(Deserialize)]
struct LoginBody {
    password: String,
}

fn login(state: &AppState, mut ctx: Ctx) {
    if !ctx.is("POST") {
        return ctx.error(405, "POST only");
    }
    let Some(body): Option<LoginBody> = ctx.read_json(8 * 1024) else {
        return ctx.error(400, "bad body");
    };
    let agent = ctx.header("User-Agent").unwrap_or("").to_string();
    match state
        .auth
        .login(&ctx.peer, &body.password, &state.sessions, &agent)
    {
        Ok(token) => {
            state.audit.record(&ctx.peer, "login", "", 0, true);
            let bytes = serde_json::to_vec(&json!({ "ok": true })).unwrap_or_default();
            let len = bytes.len() as u64;
            let mut response =
                http::response(200, Box::new(std::io::Cursor::new(bytes)), Some(len));
            response.add_header(make_header("Content-Type", "application/json"));
            response.add_header(make_header("Set-Cookie", &sessions::cookie(&token)));
            ctx.respond(response);
        }
        Err(LoginError::Wrong) => {
            state.audit.record(&ctx.peer, "login", "", 0, false);
            ctx.error(401, "wrong password")
        }
        Err(LoginError::Blocked) => ctx.error(429, "too many attempts"),
    }
}

fn logout(state: &AppState, ctx: Ctx) {
    if let Some(token) = ctx.cookie(sessions::COOKIE) {
        state.sessions.remove(&token);
    }
    let bytes = serde_json::to_vec(&json!({ "ok": true })).unwrap_or_default();
    let len = bytes.len() as u64;
    let mut response = http::response(200, Box::new(std::io::Cursor::new(bytes)), Some(len));
    response.add_header(make_header("Content-Type", "application/json"));
    response.add_header(make_header("Set-Cookie", &sessions::clear_cookie()));
    ctx.respond(response);
}

#[derive(Serialize)]
struct RootInfo {
    id: String,
    label: String,
    kind: &'static str,
    remote: bool,
    free: u64,
    total: u64,
}

fn root_kind(root: &RootEntry) -> &'static str {
    let Ok(path) = root.local() else {
        return "saf";
    };
    if cfg!(windows) && path.parent().is_none() {
        return "drive";
    }
    let text = path.to_string_lossy();
    if text.starts_with("/storage/") || text.starts_with("/sdcard") {
        return "storage";
    }
    "folder"
}

fn root_infos(state: &AppState) -> Vec<RootInfo> {
    state
        .roots
        .iter()
        .map(|root| {
            let space = root.local().ok().and_then(crate::files::disk_space);
            RootInfo {
                id: root.id.clone(),
                label: root.label.clone(),
                kind: root_kind(root),
                remote: root.is_remote(),
                free: space.map(|(free, _)| free).unwrap_or(0),
                total: space.map(|(_, total)| total).unwrap_or(0),
            }
        })
        .collect()
}

fn roots(state: &AppState, ctx: Ctx) {
    ctx.json(200, &json!({ "roots": root_infos(state) }));
}

#[derive(Serialize)]
struct SessionInfo {
    name: String,
    open: bool,
    permissions: Vec<&'static str>,
    roots: Vec<RootInfo>,
    expires_at: Option<String>,
    max_upload: u64,
    dav: &'static str,
    version: &'static str,
}

fn session(state: &AppState, ctx: Ctx) {
    ctx.json(
        200,
        &SessionInfo {
            name: state.config.device_name.clone(),
            open: state.config.access.is_open(),
            permissions: state.config.permissions.labels(),
            roots: root_infos(state),
            expires_at: state.config.expires_at.map(|at| at.to_rfc3339()),
            max_upload: state.config.max_upload_bytes,
            dav: "/dav/",
            version: VERSION,
        },
    );
}

fn sessions_list(state: &AppState, ctx: Ctx) {
    if state.config.access.is_open() {
        return ctx.json(200, &json!({ "sessions": [] }));
    }
    ctx.json(200, &json!({ "sessions": state.sessions.list() }))
}

/// Signs out every device except the one asking.
fn sessions_clear(state: &AppState, ctx: Ctx) {
    if !ctx.is("POST") {
        return ctx.error(405, "POST only");
    }
    let keep = ctx.cookie(sessions::COOKIE);
    let removed = state.sessions.clear_except(keep.as_deref());
    ctx.json(200, &json!({ "removed": removed }))
}

#[derive(serde::Deserialize)]
struct IdBody {
    id: String,
}

/// Signs out one device by its short id.
fn sessions_revoke(state: &AppState, mut ctx: Ctx) {
    if !ctx.is("POST") {
        return ctx.error(405, "POST only");
    }
    let Some(body): Option<IdBody> = ctx.read_json(8 * 1024) else {
        return ctx.error(400, "bad body");
    };
    let keep = ctx.cookie(sessions::COOKIE);
    let revoked = state.sessions.revoke_prefix(&body.id, keep.as_deref());
    ctx.json(200, &json!({ "revoked": revoked }))
}

fn links_route(state: &AppState, ctx: Ctx) {
    if ctx.is("GET") {
        ctx.json(200, &json!({ "links": state.links.list() }))
    } else {
        crate::mutate::links_create(state, ctx)
    }
}

fn audit_list(state: &AppState, ctx: Ctx) {
    ctx.json(200, &json!({ "entries": state.audit.list(200) }))
}

fn audit_clear(state: &AppState, ctx: Ctx) {
    if !ctx.is("POST") {
        return ctx.error(405, "POST only");
    }
    state.audit.clear();
    ctx.json(200, &json!({ "ok": true }))
}

fn dav(state: &AppState, ctx: Ctx) {
    let path = ctx.url.path.clone();
    let rest = path.strip_prefix("/dav").unwrap_or("").trim_start_matches('/');
    let (root_id, rel) = match rest.split_once('/') {
        Some((root, rel)) => (Some(root), rel),
        None => (if rest.is_empty() { None } else { Some(rest) }, ""),
    };
    let dav = DavContext {
        roots: &state.roots,
        permissions: state.config.permissions,
        max_upload: state.config.max_upload_bytes,
        show_hidden: state.config.show_hidden,
        bandwidth: state.config.bandwidth_limit,
    };
    webdav::handle(ctx, dav, root_id, rel);
}

/// Methods that change state: cross-site requests to them are refused.
fn unsafe_method(method: &str) -> bool {
    matches!(
        method,
        "POST" | "PUT" | "DELETE" | "PATCH" | "PROPFIND" | "PROPPATCH" | "MKCOL" | "MOVE"
            | "COPY" | "LOCK" | "UNLOCK"
    )
}

/// True when a browser says the request came from another site. Non-browser
/// clients (curl, WebDAV) send neither header and pass.
fn cross_origin(ctx: &Ctx) -> bool {
    if let Some(origin) = ctx.header("Origin") {
        let host = ctx.header("Host").unwrap_or("");
        if !host.is_empty() && !origin.ends_with(&format!("//{host}")) {
            return true;
        }
    }
    matches!(ctx.header("Sec-Fetch-Site"), Some(site) if site != "same-origin" && site != "none")
}

/// Shared by the login page and tests: the cookie name.
pub fn cookie_name() -> &'static str {
    sessions::COOKIE
}

/// Used by the module view to show how many devices are connected.
pub fn session_count(sessions: &Sessions) -> usize {
    sessions.count()
}
