//! Walking a folder into a list of files, with gitignore-style exclusions.
//!
//! Relative paths use '/' on every OS, so the two folders of a job compare
//! equal on Windows and Linux and a saved exclusion reads the same everywhere.

use std::path::Path;
use std::time::UNIX_EPOCH;

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use walkdir::WalkDir;

/// One file found by [`scan`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileInfo {
    /// Path inside the root, with '/'.
    pub rel: String,
    pub size: u64,
    /// Seconds since the Unix epoch (0 when the filesystem has no time).
    pub modified: u64,
}

/// Every file under `root`, sorted by path, with exclusions applied.
///
/// Unreadable entries are logged and skipped: one locked folder should not
/// hide the rest of the tree.
pub fn scan(root: &Path, exclusions: &[String]) -> Vec<FileInfo> {
    let set = matcher(exclusions);
    let mut files = Vec::new();

    let walk = WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            // Prune excluded folders before descending: node_modules can be huge.
            if entry.depth() == 0 || !entry.file_type().is_dir() {
                return true;
            }
            set.as_ref()
                .is_none_or(|set| !matches(set, &rel_path(root, entry.path())))
        });

    for entry in walk {
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                log::warn!("rf-sync: cannot walk {}: {err}", root.display());
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let rel = rel_path(root, entry.path());
        if set.as_ref().is_some_and(|set| matches(set, &rel)) {
            continue;
        }
        match entry.metadata() {
            Ok(meta) => files.push(FileInfo {
                rel,
                size: meta.len(),
                modified: modified_secs(&meta),
            }),
            Err(err) => log::warn!("rf-sync: no metadata for {rel}: {err}"),
        }
    }

    files.sort_by(|x, y| x.rel.cmp(&y.rel));
    files
}

/// Whether `rel` (a '/' path) is kept out by these patterns.
pub fn is_excluded(exclusions: &[String], rel: &str) -> bool {
    matcher(exclusions)
        .as_ref()
        .is_some_and(|set| matches(set, rel))
}

/// A pattern hits when it matches the whole relative path, an ancestor folder
/// (the walk prunes those), or one path part: ".git" and "*.tmp" work at any depth.
fn matches(set: &GlobSet, rel: &str) -> bool {
    let mut prefix = String::new();
    for part in rel.split('/') {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(part);
        if set.is_match(&prefix) || set.is_match(part) {
            return true;
        }
    }
    false
}

fn matcher(patterns: &[String]) -> Option<GlobSet> {
    let mut builder = GlobSetBuilder::new();
    let mut any = false;
    for pattern in patterns {
        let pattern = pattern.trim().trim_end_matches('/').replace('\\', "/");
        if pattern.is_empty() || pattern.starts_with('#') {
            continue;
        }
        // `*` stops at '/': "sub/*.txt" is one level, "sub/**/*.txt" any depth.
        match GlobBuilder::new(&pattern).literal_separator(true).build() {
            Ok(glob) => {
                builder.add(glob);
                any = true;
            }
            Err(err) => log::warn!("rf-sync: bad exclusion {pattern:?}: {err}"),
        }
    }
    if any { builder.build().ok() } else { None }
}

fn rel_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn modified_secs(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|age| age.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (rel, text) in files {
            let path = dir.path().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    fn rels(files: &[FileInfo]) -> Vec<&str> {
        files.iter().map(|f| f.rel.as_str()).collect()
    }

    #[test]
    fn default_exclusions_drop_temp_folders_and_git() {
        let dir = tree(&[
            ("keep.txt", "k"),
            ("sub/keep.txt", "k"),
            ("a.tmp", "t"),
            ("sub/b.tmp", "t"),
            ("node_modules/pkg/i.js", "j"),
            (".git/config", "c"),
            ("Thumbs.db", "t"),
        ]);
        let exclusions: Vec<String> = ["*.tmp", "Thumbs.db", ".git", "node_modules"]
            .map(String::from)
            .to_vec();
        let files = scan(dir.path(), &exclusions);
        assert_eq!(rels(&files), ["keep.txt", "sub/keep.txt"]);
        assert!(files.iter().all(|f| f.size == 1));
    }

    #[test]
    fn a_pattern_can_match_a_relative_path() {
        let dir = tree(&[
            ("sub/skip.txt", "s"),
            ("sub/keep.txt", "k"),
            ("other/skip.txt", "s"),
        ]);
        let files = scan(dir.path(), &["sub/skip.txt".to_string()]);
        assert_eq!(rels(&files), ["other/skip.txt", "sub/keep.txt"]);
    }

    #[test]
    fn a_missing_root_is_an_empty_scan() {
        let dir = tempfile::tempdir().unwrap();
        assert!(scan(&dir.path().join("nope"), &[]).is_empty());
    }

    #[test]
    fn is_excluded_reads_names_and_paths() {
        let exclusions: Vec<String> = ["*.tmp", "build/"].map(String::from).to_vec();
        assert!(is_excluded(&exclusions, "a/b/c.tmp"));
        assert!(is_excluded(&exclusions, "build/out.exe"));
        assert!(!is_excluded(&exclusions, "src/main.rs"));
    }
}
