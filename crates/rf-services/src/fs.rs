//! What the server shares: the files under one root, listed and read, and the
//! one path check every request goes through.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::ShareError;

/// One row of a listing.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    /// Seconds since the Unix epoch (0 when unknown).
    pub modified: u64,
}

impl Entry {
    pub fn of(path: &Path, name: String) -> Self {
        let md = std::fs::metadata(path).ok();
        let dir = md.as_ref().is_some_and(|m| m.is_dir());
        let size = md.as_ref().map(|m| m.len()).unwrap_or(0);
        let modified = md
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Self { name, dir, size, modified }
    }
}

/// The root folder, made absolute (and kept as it is when it does not exist:
/// [`resolve`] says it).
pub fn root_of(root: &Path) -> PathBuf {
    root.canonicalize().unwrap_or_else(|_| root.to_path_buf())
}

/// The path a request names, checked against the root: a relative path inside
/// it, with no `..` and no drive or UNC prefix. It may not exist yet (an upload
/// names a new file), but its folder must be inside the root.
pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf, ShareError> {
    let root = root_of(root);
    if !root.is_dir() {
        return Err(ShareError::NoRoot(root.display().to_string()));
    }
    let rel = rel.replace('\\', "/");
    let mut out = root.clone();
    for part in rel.split('/') {
        match part {
            "" | "." => {}
            ".." => return Err(ShareError::OutsideRoot),
            p => {
                if p.contains([':', '*', '?', '"', '<', '>', '|']) || p.as_bytes().ends_with(b"\0") {
                    return Err(ShareError::OutsideRoot);
                }
                out.push(p);
            }
        }
    }
    // An existing path is canonicalized (a junction or a symlink must not lead out),
    // and so is a new one's folder.
    match out.canonicalize() {
        Ok(real) if real.starts_with(&root) => Ok(real),
        Ok(_) => Err(ShareError::OutsideRoot),
        Err(_) => {
            let parent = out.parent().unwrap_or(&root).canonicalize().map_err(|_| ShareError::NotFound(out.display().to_string()))?;
            if !parent.starts_with(&root) {
                return Err(ShareError::OutsideRoot);
            }
            Ok(out)
        }
    }
}

/// The path as the API names it: relative to the root, with `/` separators.
pub fn relative(root: &Path, path: &Path) -> String {
    let canon_root = root_of(root);
    // The two are compared in the same form: Windows canonicalizes to a `\\?\` path
    // (and a drive may be spelled with a short name), so a raw join does not strip.
    let canon_path = path.canonicalize().ok();
    let rest = canon_path
        .as_deref()
        .and_then(|p| p.strip_prefix(&canon_root).ok())
        .or_else(|| path.strip_prefix(&canon_root).ok())
        .or_else(|| path.strip_prefix(root).ok())
        .unwrap_or(path);
    rest.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// The rows of one folder: folders first, then by name (case-insensitive).
pub fn list(root: &Path, rel: &str) -> Result<Vec<Entry>, ShareError> {
    let dir = resolve(root, rel)?;
    if !dir.is_dir() {
        return Err(ShareError::NotAFolder(dir.display().to_string()));
    }
    let mut rows = Vec::new();
    for e in std::fs::read_dir(&dir)? {
        let Ok(e) = e else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        rows.push(Entry::of(&e.path(), name));
    }
    rows.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn root(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rf-services-fs-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("a.txt"), b"hello").unwrap();
        fs::write(d.join("sub").join("b.txt"), b"world!").unwrap();
        d
    }

    #[test]
    fn paths_stay_inside() {
        let r = root("inside");
        assert!(resolve(&r, "a.txt").is_ok());
        assert!(resolve(&r, "sub/b.txt").is_ok());
        assert!(resolve(&r, "sub\\b.txt").is_ok());
        assert!(resolve(&r, "new file.txt").is_ok(), "an upload's new name");
        for bad in ["..", "../x", "sub/../..", "C:\\Windows", "\\\\server\\share", "a/../../b"] {
            assert!(matches!(resolve(&r, bad), Err(ShareError::OutsideRoot) | Err(ShareError::NotFound(_))), "{bad}");
        }
        let _ = fs::remove_dir_all(&r);
    }

    #[test]
    fn lists_folders_first() {
        let r = root("list");
        fs::write(r.join("Z.txt"), b"z").unwrap();
        let rows = list(&r, "").unwrap();
        let names: Vec<_> = rows.iter().map(|e| (e.name.as_str(), e.dir)).collect();
        assert_eq!(names, [("sub", true), ("a.txt", false), ("Z.txt", false)]);
        assert_eq!(rows[1].size, 5);
        assert_eq!(list(&r, "sub").unwrap()[0].name, "b.txt");
        assert!(matches!(list(&r, "a.txt"), Err(ShareError::NotAFolder(_))));
        let _ = fs::remove_dir_all(&r);
    }

    #[test]
    fn the_api_name_is_relative() {
        let r = root("relative");
        assert_eq!(relative(&r, &r.join("sub").join("b.txt")), "sub/b.txt");
        let _ = fs::remove_dir_all(&r);
    }
}
