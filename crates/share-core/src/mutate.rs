//! Write endpoints: folders, rename, delete and uploads.

use serde::Deserialize;
use serde_json::json;

use crate::files::{self, FsError};
use crate::http::Ctx;
use crate::router::{self, Need};
use crate::server::AppState;
use crate::upload::{Conflict, InitRequest};
use crate::url;

fn root_for<'a>(
    state: &'a AppState,
    ctx: &Ctx,
    need: Need,
) -> Result<&'a files::RootEntry, FsError> {
    router::require(state, need)?;
    router::root_of(state, ctx.url.get("root"))
}

fn local_root_for<'a>(
    state: &'a AppState,
    ctx: &Ctx,
    need: Need,
) -> Result<(&'a files::RootEntry, &'a std::path::Path), FsError> {
    router::require(state, need)?;
    let root = router::root_of(state, ctx.url.get("root"))?;
    let local = root.local()?;
    Ok((root, local))
}

fn audit(state: &AppState, ctx: &Ctx, action: &'static str, path: &str, bytes: u64, ok: bool) {
    state.audit.record(&ctx.peer, action, path, bytes, ok);
}

#[derive(Deserialize)]
struct MkdirBody {
    path: String,
}

pub fn mkdir(state: &AppState, mut ctx: Ctx) {
    if !ctx.is("POST") {
        return ctx.error(405, "POST only");
    }
    let root = match root_for(state, &ctx, Need::Mkdir) {
        Ok(root) => root,
        Err(error) => return router::fail(ctx, error),
    };
    let Some(body): Option<MkdirBody> = ctx.read_json(64 * 1024) else {
        return ctx.error(400, "bad body");
    };
    if let Some(remote) = root.remote() {
        let result = remote.create_dir(&body.path);
        audit(state, &ctx, "mkdir", &body.path, 0, result.is_ok());
        return match result {
            Ok(()) => ctx.json(200, &json!({ "ok": true })),
            Err(message) => ctx.error(500, &message),
        };
    }
    let Ok(local) = root.local() else {
        return ctx.error(501, "unsupported root");
    };
    match files::create_dir_all(local, &body.path) {
        Ok(()) => {
            audit(state, &ctx, "mkdir", &body.path, 0, true);
            state.search.invalidate_all();
            ctx.json(200, &json!({ "ok": true }));
        }
        Err(error) => router::fail(ctx, error),
    }
}

#[derive(Deserialize)]
struct RenameBody {
    from: String,
    to: String,
    #[serde(default)]
    overwrite: bool,
}

pub fn rename(state: &AppState, mut ctx: Ctx) {
    if !ctx.is("POST") {
        return ctx.error(405, "POST only");
    }
    let root = match root_for(state, &ctx, Need::Rename) {
        Ok(root) => root,
        Err(error) => return router::fail(ctx, error),
    };
    let Some(body): Option<RenameBody> = ctx.read_json(64 * 1024) else {
        return ctx.error(400, "bad body");
    };
    if let Some(remote) = root.remote() {
        let result = remote.rename(&body.from, &body.to);
        audit(state, &ctx, "rename", &body.to, 0, result.is_ok());
        return match result {
            Ok(()) => ctx.json(200, &json!({ "ok": true })),
            Err(message) => ctx.error(500, &message),
        };
    }
    let Ok(local) = root.local() else {
        return ctx.error(501, "unsupported root");
    };
    match files::rename(local, &body.from, &body.to, body.overwrite) {
        Ok(()) => {
            audit(state, &ctx, "rename", &body.to, 0, true);
            state.search.invalidate_all();
            ctx.json(200, &json!({ "ok": true }));
        }
        Err(error) => router::fail(ctx, error),
    }
}

#[derive(Deserialize)]
struct DeleteBody {
    paths: Vec<String>,
}

pub fn delete(state: &AppState, mut ctx: Ctx) {
    if !ctx.is("POST") {
        return ctx.error(405, "POST only");
    }
    let root = match root_for(state, &ctx, Need::Delete) {
        Ok(root) => root,
        Err(error) => return router::fail(ctx, error),
    };
    let Some(body): Option<DeleteBody> = ctx.read_json(256 * 1024) else {
        return ctx.error(400, "bad body");
    };
    if let Some(remote) = root.remote() {
        let mut deleted = 0usize;
        let mut errors = Vec::new();
        for rel in body.paths.into_iter().take(1000) {
            match remote.remove(&rel) {
                Ok(()) => deleted += 1,
                Err(message) => errors.push(json!({ "path": rel, "error": message })),
            }
        }
        audit(state, &ctx, "delete", "", deleted as u64, errors.is_empty());
        return ctx.json(200, &json!({ "deleted": deleted, "errors": errors }));
    }
    let Ok(local) = root.local() else {
        return ctx.error(501, "unsupported root");
    };
    let mut deleted = 0usize;
    let mut errors = Vec::new();
    for rel in body.paths.into_iter().take(1000) {
        match files::remove(local, &rel, true) {
            Ok(()) => deleted += 1,
            Err(error) => errors.push(json!({ "path": rel, "error": error.message() })),
        }
    }
    state.search.invalidate_all();
    audit(state, &ctx, "delete", "", deleted as u64, errors.is_empty());
    ctx.json(200, &json!({ "deleted": deleted, "errors": errors }));
}

pub fn upload_init(state: &AppState, mut ctx: Ctx) {
    if !ctx.is("POST") {
        return ctx.error(405, "POST only");
    }
    let root = match root_for(state, &ctx, Need::Upload) {
        Ok(root) => root,
        Err(error) => return router::fail(ctx, error),
    };
    let Some(body): Option<InitRequest> = ctx.read_json(64 * 1024) else {
        return ctx.error(400, "bad body");
    };
    if let Some(remote) = root.remote() {
        return match state
            .uploads
            .init_remote(remote.clone(), &body.path, &body.name, body.size)
        {
            Ok(reply) => ctx.json(200, &reply),
            Err(error) => router::fail(ctx, error),
        };
    }
    let Ok(local) = root.local() else {
        return ctx.error(501, "unsupported root");
    };
    match state.uploads.init(local, body) {
        Ok(reply) => ctx.json(200, &reply),
        Err(error) => router::fail(ctx, error),
    }
}

pub fn upload_chunk(state: &AppState, mut ctx: Ctx) {
    if !ctx.is("PUT") {
        return ctx.error(405, "PUT only");
    }
    if let Err(error) = router::require(state, Need::Upload) {
        return router::fail(ctx, error);
    }
    let id = ctx.url.get("id").unwrap_or("").to_string();
    let offset = ctx.url.u64("offset").unwrap_or(0);
    if id.is_empty() {
        return ctx.error(400, "missing id");
    }
    let max = state.config.max_upload_bytes;
    let result = {
        let mut reader = crate::throttle::Throttled::new(
            ctx.req.as_reader(),
            state.config.bandwidth_limit,
        );
        state.uploads.append(&id, offset, &mut reader, max)
    };
    match result {
        Ok(offset) => ctx.json(200, &json!({ "offset": offset })),
        Err(error) => router::fail(ctx, error),
    }
}

#[derive(Deserialize)]
struct IdBody {
    id: String,
}

pub fn upload_complete(state: &AppState, mut ctx: Ctx) {
    if !ctx.is("POST") {
        return ctx.error(405, "POST only");
    }
    if let Err(error) = router::require(state, Need::Upload) {
        return router::fail(ctx, error);
    }
    let Some(body): Option<IdBody> = ctx.read_json(8 * 1024) else {
        return ctx.error(400, "bad body");
    };
    match state.uploads.complete(&body.id) {
        Ok(path) => {
            audit(state, &ctx, "upload", &path, 0, true);
            state.search.invalidate_all();
            ctx.json(200, &json!({ "path": path }));
        }
        Err(error) => router::fail(ctx, error),
    }
}

pub fn upload_abort(state: &AppState, mut ctx: Ctx) {
    if !ctx.is("POST") {
        return ctx.error(405, "POST only");
    }
    let Some(body): Option<IdBody> = ctx.read_json(8 * 1024) else {
        return ctx.error(400, "bad body");
    };
    state.uploads.abort(&body.id);
    ctx.json(200, &json!({ "ok": true }));
}

pub fn upload_raw(state: &AppState, mut ctx: Ctx) {
    if !ctx.is("PUT") {
        return ctx.error(405, "PUT only");
    }
    let root = match root_for(state, &ctx, Need::Upload) {
        Ok(root) => root,
        Err(error) => return router::fail(ctx, error),
    };
    let dir = ctx.url.get("path").unwrap_or("").to_string();
    let name = ctx.url.get("name").unwrap_or("").to_string();
    let conflict = Conflict::parse(ctx.url.get("conflict"));
    let max = state.config.max_upload_bytes;
    if let Some(remote) = root.remote() {
        if let Err(error) = crate::upload::safe_name(&name) {
            return router::fail(ctx, error);
        }
        let relative = if dir.is_empty() {
            name.clone()
        } else {
            format!("{dir}/{name}")
        };
        let result = {
            let mut reader = crate::throttle::Throttled::new(
                ctx.req.as_reader(),
                state.config.bandwidth_limit,
            );
            remote.create_file(&relative, &mut reader)
        };
        let ok = result.is_ok();
        let size = result.as_ref().copied().unwrap_or(0);
        audit(state, &ctx, "upload", &relative, size, ok);
        return match result {
            Ok(size) => ctx.json(200, &json!({ "path": relative, "size": size })),
            Err(message) => ctx.error(500, &message),
        };
    }
    let Ok(local) = root.local() else {
        return ctx.error(501, "unsupported root");
    };
    let result = {
        let mut reader = crate::throttle::Throttled::new(
            ctx.req.as_reader(),
            state.config.bandwidth_limit,
        );
        state
            .uploads
            .raw(local, &dir, &name, conflict, &mut reader, max)
    };
    match result {
        Ok(path) => {
            audit(state, &ctx, "upload", &path, 0, true);
            state.search.invalidate_all();
            ctx.json(200, &json!({ "path": path }));
        }
        Err(error) => router::fail(ctx, error),
    }
}

#[derive(Deserialize)]
struct CopyBody {
    from: String,
    to: String,
    #[serde(default)]
    overwrite: bool,
}

pub fn copy_path(state: &AppState, mut ctx: Ctx) {
    if !ctx.is("POST") {
        return ctx.error(405, "POST only");
    }
    let root = match root_for(state, &ctx, Need::Rename) {
        Ok(root) => root,
        Err(error) => return router::fail(ctx, error),
    };
    let Some(body): Option<CopyBody> = ctx.read_json(64 * 1024) else {
        return ctx.error(400, "bad body");
    };
    let Ok(local) = root.local() else {
        return ctx.error(501, "unsupported root");
    };
    match files::copy(local, &body.from, &body.to, body.overwrite) {
        Ok(()) => ctx.json(200, &json!({ "ok": true })),
        Err(error) => router::fail(ctx, error),
    }
}

#[derive(Deserialize)]
struct ExtractBody {
    path: String,
    dest: String,
}

/// Extracts an archive into a folder inside the share.
pub fn archive_extract(state: &AppState, mut ctx: Ctx) {
    if !ctx.is("POST") {
        return ctx.error(405, "POST only");
    }
    let (_, local) = match local_root_for(state, &ctx, Need::Upload) {
        Ok(pair) => pair,
        Err(error) => return router::fail(ctx, error),
    };
    let Some(body): Option<ExtractBody> = ctx.read_json(64 * 1024) else {
        return ctx.error(400, "bad body");
    };
    let archive = match files::resolve_read(local, &body.path) {
        Ok(path) => path,
        Err(error) => return router::fail(ctx, error),
    };
    if !archive.is_file() {
        return ctx.error(400, "not a file");
    }
    let dest = match files::resolve_create(local, &body.dest) {
        Ok(path) => path,
        Err(error) => return router::fail(ctx, error),
    };
    match crate::archive_extract::extract(&archive, &dest) {
        Ok(report) => ctx.json(200, &report),
        Err(message) => ctx.error(500, &message),
    }
}

#[derive(Deserialize)]
struct LinkBody {    path: String,
    #[serde(default)]
    minutes: u32,
}

/// Creates a temporary public link for one file.
pub fn links_create(state: &AppState, mut ctx: Ctx) {
    if !ctx.is("POST") {
        return ctx.error(405, "POST only");
    }
    let (root, local) = match local_root_for(state, &ctx, Need::Read) {
        Ok(pair) => pair,
        Err(error) => return router::fail(ctx, error),
    };
    let Some(body): Option<LinkBody> = ctx.read_json(16 * 1024) else {
        return ctx.error(400, "bad body");
    };
    let absolute = match files::resolve_read(local, &body.path) {
        Ok(path) => path,
        Err(error) => return router::fail(ctx, error),
    };
    if !absolute.is_file() {
        return ctx.error(400, "only files can be linked");
    }
    let name = url::file_name(&body.path).to_string();
    let token = state.links.create(&root.id, &body.path, &name, body.minutes);
    audit(state, &ctx, "link", &body.path, 0, true);
    let scheme = if state.config.https { "https" } else { "http" };
    let url = format!("{scheme}://{}/s/{token}", ctx.host());
    ctx.json(200, &json!({ "token": token, "url": url }));
}

#[derive(Deserialize)]
struct RevokeBody {
    token: String,
}

pub fn links_revoke(state: &AppState, mut ctx: Ctx) {
    if !ctx.is("POST") {
        return ctx.error(405, "POST only");
    }
    if let Err(error) = router::require(state, Need::Read) {
        return router::fail(ctx, error);
    }
    let Some(body): Option<RevokeBody> = ctx.read_json(8 * 1024) else {
        return ctx.error(400, "bad body");
    };
    let revoked = state.links.revoke_prefix(&body.token);
    ctx.json(200, &json!({ "revoked": revoked }));
}
