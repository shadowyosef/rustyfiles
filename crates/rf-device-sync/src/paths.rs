//! Virtual paths and safe resolution under a shared root.
//!
//! A virtual path is `label/relative/...`: `label` names one of the roots a
//! device shares, the rest is a relative path. Paths come from the network,
//! so every part is checked before it touches the disk: no `..`, no absolute
//! or drive path, no NUL, and the canonical result must stay under the root.
//! These are the share engine's rules, re-implemented here so this crate
//! stays independent of it.

use std::path::{Path, PathBuf};

/// One shared folder. The path is canonical at server start, so every later
/// check is a plain prefix test.
#[derive(Debug, Clone)]
pub struct SharedRoot {
    pub label: String,
    pub path: PathBuf,
}

/// Labels the configured roots by folder name and canonicalizes them.
/// A folder that no longer exists is skipped, like the share engine does.
pub fn shared_roots(roots: &[PathBuf]) -> Vec<SharedRoot> {
    let mut out: Vec<SharedRoot> = Vec::new();
    for configured in roots {
        let Ok(path) = configured.canonicalize() else {
            continue;
        };
        if !path.is_dir() {
            continue;
        }
        let base = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .or_else(|| drive_label(&path))
            .unwrap_or_else(|| "root".to_string());
        // Two shared folders may have the same name; the virtual labels
        // must stay unique or a request could not say which one it means.
        let mut label = base.clone();
        let mut n = 2;
        while out.iter().any(|root| root.label == label) {
            label = format!("{base}-{n}");
            n += 1;
        }
        out.push(SharedRoot { label, path });
    }
    out
}

/// Extracts a readable drive letter label (e.g. `C`, `D`) for Windows drive roots
/// whose `file_name()` is `None` (including canonicalized `\\?\C:\` paths).
fn drive_label(path: &Path) -> Option<String> {
    let raw = path.to_string_lossy();
    let trimmed = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Some((bytes[0].to_ascii_uppercase() as char).to_string());
    }
    None
}

/// Normalises a peer-supplied relative path.
///
/// Returns `None` for anything that could escape a root: absolute paths,
/// drive/UNC prefixes, `..`, or NUL bytes. Empty and `.` mean the root itself.
pub fn normalize_rel(input: &str) -> Option<String> {
    if input.contains('\0') {
        return None;
    }
    // UNC shares arrive as \\server\share or //server/share.
    if input.starts_with("\\\\") || input.starts_with("//") {
        return None;
    }
    let trimmed = input.trim_matches('/');
    if trimmed.is_empty() || trimmed == "." {
        return Some(String::new());
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        return None;
    }
    let mut parts = Vec::new();
    for part in trimmed.split(['/', '\\']) {
        match part {
            "" | "." => continue,
            ".." => return None,
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

/// Splits `label/relative` and resolves the label to its root.
fn split<'a>(
    roots: &'a [SharedRoot],
    virtual_path: &str,
) -> Result<(&'a SharedRoot, String), String> {
    let trimmed = virtual_path.trim_matches('/');
    let (label, rest) = trimmed.split_once('/').unwrap_or((trimmed, ""));
    let root = roots
        .iter()
        .find(|root| root.label == label)
        .ok_or_else(|| format!("unknown shared folder: {label:?}"))?;
    let rel = normalize_rel(rest).ok_or_else(|| format!("invalid path: {virtual_path:?}"))?;
    Ok((root, rel))
}

/// Resolves a path for reading. The final target is canonicalized, so a
/// symlink that escapes the root is refused too.
pub fn resolve_read(roots: &[SharedRoot], virtual_path: &str) -> Result<PathBuf, String> {
    let (root, rel) = split(roots, virtual_path)?;
    let joined = join(&root.path, &rel);
    let canonical = joined
        .canonicalize()
        .map_err(|error| format!("{}: {error}", joined.display()))?;
    if !canonical.starts_with(&root.path) {
        return Err("path escapes its shared folder".to_string());
    }
    Ok(canonical)
}

/// Resolves a path for writing: the deepest existing ancestor is validated,
/// then the missing tail is joined after it, so a first write can create
/// folders inside the root but never outside it.
pub fn resolve_create(roots: &[SharedRoot], virtual_path: &str) -> Result<PathBuf, String> {
    let (root, rel) = split(roots, virtual_path)?;
    if rel.is_empty() {
        return Err("cannot write the shared folder itself".to_string());
    }
    let joined = join(&root.path, &rel);
    let mut ancestor = joined.as_path();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if ancestor.exists() {
            let canonical = ancestor
                .canonicalize()
                .map_err(|error| format!("{}: {error}", ancestor.display()))?;
            if !canonical.starts_with(&root.path) {
                return Err("path escapes its shared folder".to_string());
            }
            let mut out = canonical;
            for part in tail.iter().rev() {
                out.push(part);
            }
            return Ok(out);
        }
        let Some(name) = ancestor.file_name() else {
            return Err("invalid path".to_string());
        };
        tail.push(name.to_os_string());
        ancestor = ancestor
            .parent()
            .ok_or_else(|| "invalid path".to_string())?;
    }
}

fn join(root: &Path, rel: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for part in rel.split('/').filter(|part| !part.is_empty()) {
        path.push(part);
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots() -> (tempfile::TempDir, Vec<SharedRoot>) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shared");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        std::fs::write(root.join("sub").join("b.txt"), b"world").unwrap();
        let roots = shared_roots(&[root]);
        assert_eq!(roots[0].label, "shared");
        (dir, roots)
    }

    #[test]
    fn rejects_escaping_relative_paths() {
        assert_eq!(normalize_rel("a/b").as_deref(), Some("a/b"));
        assert_eq!(normalize_rel("/a//b/").as_deref(), Some("a/b"));
        assert_eq!(normalize_rel("").as_deref(), Some(""));
        assert_eq!(normalize_rel(".."), None);
        assert_eq!(normalize_rel("a/../../b"), None);
        assert_eq!(normalize_rel("C:/Windows"), None);
        assert_eq!(normalize_rel("\\\\server\\share"), None);
        assert_eq!(normalize_rel("a\0b"), None);
    }

    #[test]
    fn reads_inside_the_root_only() {
        let (_dir, roots) = roots();
        let read = resolve_read(&roots, "shared/sub/b.txt").unwrap();
        assert!(read.ends_with("b.txt"));
        assert!(resolve_read(&roots, "shared/../x").is_err());
        assert!(resolve_read(&roots, "shared/C:/Windows").is_err());
        assert!(resolve_read(&roots, "elsewhere/a.txt").is_err());
    }

    #[test]
    fn creates_missing_folders_inside_the_root_only() {
        let (_dir, roots) = roots();
        let target = resolve_create(&roots, "shared/new/deep/file.txt").unwrap();
        assert!(target.ends_with("file.txt"));
        assert!(target.starts_with(&roots[0].path));
        assert!(resolve_create(&roots, "shared/..").is_err());
        assert!(resolve_create(&roots, "shared").is_err());
    }

    #[test]
    fn duplicate_labels_get_a_suffix() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("one");
        let b = dir.path().join("two");
        std::fs::create_dir_all(a.join("same")).unwrap();
        std::fs::create_dir_all(b.join("same")).unwrap();
        let roots = shared_roots(&[a.join("same"), b.join("same")]);
        assert_eq!(roots[0].label, "same");
        assert_eq!(roots[1].label, "same-2");
    }
}
