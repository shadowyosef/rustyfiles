//! Root resolution, safe path joins, directory entries and file operations.
//!
//! Every path coming from the network goes through [`normalize_rel`] and is
//! checked against the canonical root before it touches the filesystem.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use serde::Serialize;

use crate::config::ShareRoot;
use crate::media;
use crate::remote::{RemoteRoot, RemoteSource};
use crate::url::{self, normalize_rel};

/// Where a root's content comes from.
#[derive(Clone, Debug)]
pub enum RootSource {
    Local(PathBuf),
    Remote(Arc<dyn RemoteSource>),
}

/// A root ready to serve: local paths are canonical, remote trees are opaque.
#[derive(Clone, Debug)]
pub struct RootEntry {
    pub id: String,
    pub label: String,
    pub source: RootSource,
    /// Per-root bandwidth in bytes/sec (0 = global limit).
    pub bandwidth: u64,
}

impl RootEntry {
    pub fn prepare(roots: &[ShareRoot], remotes: &[RemoteRoot]) -> Vec<Self> {
        let mut out = Vec::new();
        for root in roots {
            if let Ok(path) = root.path.canonicalize()
                && path.is_dir()
            {
                out.push(Self {
                    id: root.id.clone(),
                    label: root.label.clone(),
                    source: RootSource::Local(path),
                    bandwidth: root.bandwidth,
                });
            }
        }
        for remote in remotes {
            out.push(Self {
                id: remote.id(),
                label: remote.label.clone(),
                source: RootSource::Remote(remote.source.clone()),
                bandwidth: 0,
            });
        }
        out
    }

    /// Effective rate limit: this root's own value, else the global one.
    pub fn rate(&self, global: u64) -> u64 {
        if self.bandwidth > 0 { self.bandwidth } else { global }
    }

    /// The local path, or 501 for a remote root.
    pub fn local(&self) -> Result<&Path, FsError> {
        match &self.source {
            RootSource::Local(path) => Ok(path),
            RootSource::Remote(_) => Err(FsError::Unsupported),
        }
    }

    pub fn remote(&self) -> Option<&Arc<dyn RemoteSource>> {
        match &self.source {
            RootSource::Remote(source) => Some(source),
            RootSource::Local(_) => None,
        }
    }

    pub fn is_remote(&self) -> bool {
        matches!(self.source, RootSource::Remote(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsError {
    BadPath,
    NotFound,
    Forbidden,
    Exists,
    Conflict(String),
    Unsupported,
    Io(String),
}

impl FsError {
    pub fn status(&self) -> u16 {
        match self {
            Self::BadPath => 400,
            Self::NotFound => 404,
            Self::Forbidden => 403,
            Self::Exists | Self::Conflict(_) => 409,
            Self::Unsupported => 501,
            Self::Io(_) => 500,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::BadPath => "invalid path",
            Self::NotFound => "not found",
            Self::Forbidden => "forbidden",
            Self::Exists => "already exists",
            Self::Conflict(message) => message,
            Self::Unsupported => "not supported on this root",
            Self::Io(message) => message,
        }
    }
}

impl From<std::io::Error> for FsError {
    fn from(error: std::io::Error) -> Self {
        match error.kind() {
            std::io::ErrorKind::NotFound => Self::NotFound,
            std::io::ErrorKind::PermissionDenied => Self::Forbidden,
            _ => Self::Io(error.to_string()),
        }
    }
}

/// Free and total bytes of the volume holding `path` (Windows only for now).
#[cfg(windows)]
pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<u16>>();
    let mut available = 0u64;
    let mut total = 0u64;
    let mut free = 0u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, &mut total, &mut free)
    };
    (ok != 0).then_some((available, total))
}

/// Free and total bytes of the volume holding `path`.
#[cfg(not(windows))]
pub fn disk_space(_path: &Path) -> Option<(u64, u64)> {
    None
}

/// Resolves a path for reading: the final target is canonicalized, so a
/// symlink that escapes the root is rejected.
pub fn resolve_read(root: &Path, rel: &str) -> Result<PathBuf, FsError> {
    let rel = normalize_rel(rel).ok_or(FsError::BadPath)?;
    let joined = join(root, &rel);
    let canonical = joined.canonicalize().map_err(FsError::from)?;
    if !canonical.starts_with(root) {
        return Err(FsError::Forbidden);
    }
    Ok(canonical)
}

/// Resolves a path for writing: the parent is validated, the leaf stays
/// untouched so deleting or renaming a symlink acts on the link itself.
pub fn resolve_write(root: &Path, rel: &str) -> Result<PathBuf, FsError> {
    let rel = normalize_rel(rel).ok_or(FsError::BadPath)?;
    if rel.is_empty() {
        return Ok(root.to_path_buf());
    }
    let joined = join(root, &rel);
    let parent = joined.parent().ok_or(FsError::BadPath)?;
    let name = joined.file_name().ok_or(FsError::BadPath)?;
    let parent = parent.canonicalize().map_err(FsError::from)?;
    if !parent.starts_with(root) {
        return Err(FsError::Forbidden);
    }
    Ok(parent.join(name))
}

/// Resolves a path whose leaf (or several trailing components) may not exist
/// yet: the deepest existing ancestor is validated, then the rest is joined.
pub fn resolve_create(root: &Path, rel: &str) -> Result<PathBuf, FsError> {
    let rel = normalize_rel(rel).ok_or(FsError::BadPath)?;
    if rel.is_empty() {
        return Ok(root.to_path_buf());
    }
    let joined = join(root, &rel);
    let mut ancestor = joined.as_path();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if ancestor.exists() {
            let canonical = ancestor.canonicalize().map_err(FsError::from)?;
            if !canonical.starts_with(root) {
                return Err(FsError::Forbidden);
            }
            let mut out = canonical;
            for part in tail.iter().rev() {
                out.push(part);
            }
            return Ok(out);
        }
        let Some(name) = ancestor.file_name() else {
            return Err(FsError::BadPath);
        };
        tail.push(name.to_os_string());
        ancestor = ancestor.parent().ok_or(FsError::BadPath)?;
    }
}

fn join(root: &Path, rel: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for part in rel.split('/').filter(|part| !part.is_empty()) {
        path.push(part);
    }
    path
}

/// Mountable volumes: drive letters on Windows, main storage on Android.
#[cfg(windows)]
pub fn drives() -> Vec<PathBuf> {    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    use windows_sys::Win32::System::WindowsProgramming::{
        DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE,
    };
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for letter in b'A'..=b'Z' {
        if mask & (1 << (letter - b'A')) == 0 {
            continue;
        }
        let name = format!("{}:\\", letter as char);
        let wide = name
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<u16>>();
        let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
        if matches!(kind, DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK) {
            out.push(PathBuf::from(name));
        }
    }
    out
}

/// Mountable volumes: main storage on Android, `/` elsewhere.
#[cfg(not(windows))]
pub fn drives() -> Vec<PathBuf> {
    let main = PathBuf::from("/storage/emulated/0");
    if main.is_dir() {
        return vec![main];
    }
    vec![PathBuf::from("/")]
}

/// Relative path of `path` under `root`, using `/` separators.
pub fn relative(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub kind: &'static str,
    pub size: u64,
    pub modified: u64,
    pub ext: String,
    pub mime: String,
    pub preview: &'static str,
    pub playable: bool,
    pub archive: bool,
    pub hidden: bool,
}

impl Entry {
    pub fn from_path(root: &Path, rel: &str, path: &Path) -> Option<Self> {
        let link_meta = std::fs::symlink_metadata(path).ok()?;
        let mut meta = link_meta.clone();
        let hidden = is_hidden(path, &link_meta);
        if link_meta.file_type().is_symlink() {
            let target = path.canonicalize().ok()?;
            if !target.starts_with(root) {
                return None;
            }
            meta = std::fs::metadata(path).ok()?;
        }
        let is_dir = meta.is_dir();
        let name = url::file_name(rel).to_string();
        let kind = if is_dir { "dir" } else { "file" };
        let preview = if is_dir {
            "folder"
        } else {
            media::preview(&name).as_str()
        };
        Some(Self {
            name,
            path: rel.to_string(),
            kind,
            size: if is_dir { 0 } else { meta.len() },
            modified: modified_ms(&meta),
            ext: url::extension(rel),
            mime: if is_dir {
                String::new()
            } else {
                media::mime(rel)
            },
            preview,
            playable: !is_dir && media::playable(rel),
            archive: !is_dir && media::is_archive(rel),
            hidden,
        })
    }
}

fn is_hidden(path: &Path, meta: &std::fs::Metadata) -> bool {
    if path
        .file_name()
        .map(|name| name.to_string_lossy().starts_with('.'))
        .unwrap_or(false)
    {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const HIDDEN: u32 = 0x2;
        const SYSTEM: u32 = 0x4;
        meta.file_attributes() & (HIDDEN | SYSTEM) != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

pub fn modified_ms(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|delta| delta.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Serialize)]
pub struct Listing {
    pub path: String,
    pub parent: String,
    pub entries: Vec<Entry>,
    pub has_more: bool,
}

pub fn list_dir(
    root: &Path,
    rel: &str,
    show_hidden: bool,
    offset: usize,
    limit: usize,
) -> Result<Listing, FsError> {
    let dir = resolve_read(root, rel)?;
    if !dir.is_dir() {
        return Err(FsError::BadPath);
    }
    let rel_norm = normalize_rel(rel).ok_or(FsError::BadPath)?;
    let mut entries = Vec::new();
    for item in std::fs::read_dir(&dir).map_err(FsError::from)? {
        let Ok(item) = item else { continue };
        let name = item.file_name().to_string_lossy().into_owned();
        let path = url::join_rel(&rel_norm, &name);
        let Some(entry) = Entry::from_path(root, &path, &item.path()) else {
            continue;
        };
        if entry.hidden && !show_hidden {
            continue;
        }
        entries.push(entry);
    }
    entries.sort_by(|a, b| {
        (a.kind != "dir")
            .cmp(&(b.kind != "dir"))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let total = entries.len();
    let has_more = offset.saturating_add(limit) < total;
    let entries = entries
        .into_iter()
        .skip(offset)
        .take(limit)
        .collect::<Vec<_>>();
    Ok(Listing {
        parent: url::parent_rel(&rel_norm),
        path: rel_norm,
        entries,
        has_more,
    })
}

pub fn stat(root: &Path, rel: &str) -> Result<Entry, FsError> {
    let rel = normalize_rel(rel).ok_or(FsError::BadPath)?;
    let path = resolve_read(root, &rel)?;
    let display = if rel.is_empty() {
        root.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.to_string_lossy().into_owned())
    } else {
        rel.clone()
    };
    let mut entry = Entry::from_path(root, &display, &path).ok_or(FsError::NotFound)?;
    entry.path = rel;
    Ok(entry)
}

/// Creates one directory (parents must exist).
pub fn create_dir(root: &Path, rel: &str) -> Result<(), FsError> {
    let path = resolve_write(root, rel)?;
    if path == root {
        return Err(FsError::BadPath);
    }
    std::fs::create_dir(&path).map_err(FsError::from)
}

/// Creates a directory and its missing parents, staying inside the root.
pub fn create_dir_all(root: &Path, rel: &str) -> Result<(), FsError> {
    let path = resolve_create(root, rel)?;
    if path == root {
        return Err(FsError::BadPath);
    }
    std::fs::create_dir_all(&path).map_err(FsError::from)
}

pub fn rename(root: &Path, from: &str, to: &str, overwrite: bool) -> Result<(), FsError> {
    let source = resolve_write(root, from)?;
    let target = resolve_write(root, to)?;
    if source == root || target == root {
        return Err(FsError::BadPath);
    }
    if !source.exists() {
        return Err(FsError::NotFound);
    }
    if target.exists() {
        if !overwrite {
            return Err(FsError::Exists);
        }
        remove_path(&target)?;
    }
    std::fs::rename(&source, &target).map_err(FsError::from)
}

pub fn copy(root: &Path, from: &str, to: &str, overwrite: bool) -> Result<(), FsError> {
    let source = resolve_read(root, from)?;
    let target = resolve_write(root, to)?;
    if source == root || target == root {
        return Err(FsError::BadPath);
    }
    if target.exists() {
        if !overwrite {
            return Err(FsError::Exists);
        }
        remove_path(&target)?;
    }
    if source.is_dir() {
        copy_dir(&source, &target)?;
    } else {
        std::fs::copy(&source, &target).map_err(FsError::from)?;
    }
    Ok(())
}

fn copy_dir(source: &Path, target: &Path) -> Result<(), FsError> {
    std::fs::create_dir_all(target).map_err(FsError::from)?;
    for item in std::fs::read_dir(source).map_err(FsError::from)? {
        let item = item.map_err(FsError::from)?;
        let child_target = target.join(item.file_name());
        if item.path().is_dir() {
            copy_dir(&item.path(), &child_target)?;
        } else {
            std::fs::copy(item.path(), &child_target).map_err(FsError::from)?;
        }
    }
    Ok(())
}

/// Deletes a file or a folder tree. The share root itself is never removable.
pub fn remove(root: &Path, rel: &str, recursive: bool) -> Result<(), FsError> {
    let path = resolve_write(root, rel)?;
    if path == root || rel.trim_matches('/').is_empty() {
        return Err(FsError::BadPath);
    }
    let meta = std::fs::symlink_metadata(&path).map_err(FsError::from)?;
    if meta.is_dir() {
        if recursive {
            std::fs::remove_dir_all(&path).map_err(FsError::from)
        } else {
            std::fs::remove_dir(&path).map_err(FsError::from)
        }
    } else {
        std::fs::remove_file(&path).map_err(FsError::from)
    }
}

fn remove_path(path: &Path) -> Result<(), FsError> {
    let meta = std::fs::symlink_metadata(path).map_err(FsError::from)?;
    if meta.is_dir() {
        std::fs::remove_dir_all(path).map_err(FsError::from)
    } else {
        std::fs::remove_file(path).map_err(FsError::from)
    }
}

/// A free sibling name: `photo.jpg` -> `photo (1).jpg`.
pub fn free_name(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or(Path::new(""));
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let ext = path
        .extension()
        .map(|ext| format!(".{}", ext.to_string_lossy()))
        .unwrap_or_default();
    for n in 1..10_000 {
        let candidate = parent.join(format!("{stem} ({n}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!("{stem}-{}{ext}", uuid::Uuid::new_v4()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        std::fs::write(root.join("sub").join("b.mp4"), b"video").unwrap();
        (dir, root)
    }

    #[test]
    fn per_root_rate_wins_over_the_global_limit() {
        let (_dir, root) = root();
        let entries = RootEntry::prepare(&[ShareRoot::new(&root).with_bandwidth(1_000_000)], &[]);
        assert_eq!(entries[0].rate(5), 1_000_000);
        let entries = RootEntry::prepare(&[ShareRoot::new(&root)], &[]);
        assert_eq!(entries[0].rate(5), 5);
    }

    #[test]
    fn lists_sorted_and_paged() {
        let (_dir, root) = root();
        let listing = list_dir(&root, "", false, 0, 10).unwrap();
        assert_eq!(listing.entries.len(), 2);
        assert_eq!(listing.entries[0].kind, "dir");
        assert_eq!(listing.entries[1].name, "a.txt");
        assert!(!listing.has_more);
        let page = list_dir(&root, "", false, 0, 1).unwrap();
        assert_eq!(page.entries.len(), 1);
        assert!(page.has_more);
    }

    #[test]
    fn listing_hides_dotfiles_by_default() {
        let (_dir, root) = root();
        std::fs::write(root.join(".secret"), b"x").unwrap();
        let visible = list_dir(&root, "", false, 0, 10).unwrap();
        assert!(!visible.entries.iter().any(|entry| entry.name == ".secret"));
        let all = list_dir(&root, "", true, 0, 10).unwrap();
        assert!(all.entries.iter().any(|entry| entry.name == ".secret"));
    }

    #[test]
    fn rejects_traversal_and_absolute() {
        let (_dir, root) = root();
        assert_eq!(resolve_read(&root, "../x").unwrap_err(), FsError::BadPath);
        assert_eq!(resolve_read(&root, "C:/Windows").unwrap_err(), FsError::BadPath);
        let read = resolve_read(&root, "a.txt").unwrap();
        assert!(read.starts_with(&root));
    }

    #[test]
    fn refuses_to_delete_root() {
        let (_dir, root) = root();
        assert_eq!(remove(&root, "", true).unwrap_err(), FsError::BadPath);
        assert_eq!(remove(&root, "/", true).unwrap_err(), FsError::BadPath);
    }

    #[test]
    fn rename_creates_free_names() {
        let (_dir, root) = root();
        let existing = root.join("a.txt");
        let free = free_name(&existing);
        assert_eq!(free.file_name().unwrap(), "a (1).txt");
        rename(&root, "a.txt", "renamed.txt", false).unwrap();
        assert!(root.join("renamed.txt").exists());
        assert!(!root.join("a.txt").exists());
    }

    #[test]
    fn mkdir_and_remove_tree() {
        let (_dir, root) = root();
        create_dir_all(&root, "x/y/z").unwrap();
        std::fs::write(root.join("x/y/z/f"), b"1").unwrap();
        remove(&root, "x", true).unwrap();
        assert!(!root.join("x").exists());
    }
}
