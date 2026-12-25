//! Serving a shared tree: listing a folder and streaming a file out.

use std::fs::File;
use std::io::Read;
use std::time::UNIX_EPOCH;

use crate::paths::{self, SharedRoot};
use crate::proto::{CHUNK, Entry};

/// One folder of a shared root, sorted folders-first like the share engine.
pub fn list(roots: &[SharedRoot], virtual_path: &str) -> Result<Vec<Entry>, String> {
    let dir = paths::resolve_read(roots, virtual_path)?;
    if !dir.is_dir() {
        return Err("not a folder".to_string());
    }
    let mut entries = Vec::new();
    for item in std::fs::read_dir(&dir).map_err(|error| format!("{}: {error}", dir.display()))? {
        let Ok(item) = item else { continue };
        let Ok(meta) = item.metadata() else { continue };
        entries.push(Entry {
            name: item.file_name().to_string_lossy().into_owned(),
            dir: meta.is_dir(),
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified: modified_ms(&meta),
        });
    }
    entries.sort_by(|a, b| {
        b.dir
            .cmp(&a.dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

/// Streams a file out in [`CHUNK`] pieces through `send`, then reports its
/// size. The callback keeps this module free of the protocol details.
pub fn read_file(
    roots: &[SharedRoot],
    virtual_path: &str,
    send: &mut impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<u64, String> {
    read_file_range(roots, virtual_path, 0, None, send).map(|(_, total)| total)
}

/// Streams a byte range of a file out in [`CHUNK`] pieces through `send`,
/// returning `(bytes_sent, total_file_size)`.
pub fn read_file_range(
    roots: &[SharedRoot],
    virtual_path: &str,
    offset: u64,
    length: Option<u64>,
    send: &mut impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(u64, u64), String> {
    use std::io::Seek;
    let path = paths::resolve_read(roots, virtual_path)?;
    let mut file = File::open(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let meta = file
        .metadata()
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if !meta.is_file() {
        return Err("not a file".to_string());
    }
    let total = meta.len();
    if offset > 0 {
        file.seek(std::io::SeekFrom::Start(offset))
            .map_err(|error| error.to_string())?;
    }
    let mut remaining = length.unwrap_or_else(|| total.saturating_sub(offset));
    let mut sent = 0u64;
    let mut buffer = vec![0u8; CHUNK];
    while remaining > 0 {
        let to_read = (remaining as usize).min(CHUNK);
        let read = file
            .read(&mut buffer[..to_read])
            .map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        send(&buffer[..read])?;
        sent += read as u64;
        remaining -= read as u64;
    }
    Ok((sent, total))
}

/// Makes one folder (and its parents) under a shared root.
pub fn mkdir(roots: &[SharedRoot], virtual_path: &str) -> Result<(), String> {
    let target = paths::resolve_create(roots, virtual_path)?;
    std::fs::create_dir_all(&target).map_err(|error| format!("{}: {error}", target.display()))
}

/// Renames (or moves) one entry; both paths must stay under a shared root.
pub fn rename(roots: &[SharedRoot], from: &str, to: &str) -> Result<(), String> {
    let source = paths::resolve_read(roots, from)?;
    let target = paths::resolve_create(roots, to)?;
    std::fs::rename(&source, &target).map_err(|error| format!("{}: {error}", source.display()))
}

/// Deletes one file or folder (a folder with everything in it). The shared
/// folder itself is never deleted from the network.
pub fn delete(roots: &[SharedRoot], virtual_path: &str) -> Result<(), String> {
    let target = paths::resolve_read(roots, virtual_path)?;
    if roots.iter().any(|root| target == root.path) {
        return Err("cannot delete the shared folder itself".to_string());
    }
    let meta = std::fs::symlink_metadata(&target).map_err(|error| format!("{}: {error}", target.display()))?;
    let result = if meta.is_dir() {
        std::fs::remove_dir_all(&target)
    } else {
        std::fs::remove_file(&target)
    };
    result.map_err(|error| format!("{}: {error}", target.display()))
}

/// Milliseconds since the Unix epoch (0 when the platform cannot tell).
fn modified_ms(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|delta| delta.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_folders_first_and_streams_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shared");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("z.txt"), b"hello").unwrap();
        std::fs::write(root.join("a.txt"), b"world").unwrap();
        let roots = paths::shared_roots(&[root]);

        let entries = list(&roots, "shared").unwrap();
        let names: Vec<_> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["sub", "a.txt", "z.txt"]);
        assert!(entries[0].dir);
        assert_eq!(entries[1].size, 5);

        let mut streamed = Vec::new();
        let size = read_file(&roots, "shared/z.txt", &mut |data| {
            streamed.extend_from_slice(data);
            Ok(())
        })
        .unwrap();
        assert_eq!(size, 5);
        assert_eq!(streamed, b"hello");

        assert!(read_file(&roots, "shared/sub", &mut |_| Ok(())).is_err());
        assert!(list(&roots, "shared/z.txt").is_err());
    }

    #[test]
    fn makes_renames_and_deletes_inside_the_root_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shared");
        std::fs::create_dir_all(&root).unwrap();
        let roots = paths::shared_roots(std::slice::from_ref(&root));

        mkdir(&roots, "shared/new/deep").unwrap();
        assert!(root.join("new").join("deep").is_dir());

        std::fs::write(root.join("new").join("a.txt"), b"hello").unwrap();
        rename(&roots, "shared/new/a.txt", "shared/new/deep/b.txt").unwrap();
        assert!(!root.join("new").join("a.txt").exists());
        assert_eq!(std::fs::read(root.join("new").join("deep").join("b.txt")).unwrap(), b"hello");

        delete(&roots, "shared/new/deep/b.txt").unwrap();
        assert!(!root.join("new").join("deep").join("b.txt").exists());
        delete(&roots, "shared/new").unwrap();
        assert!(!root.join("new").exists());

        // The shared folder stays, and nothing escapes it.
        assert!(delete(&roots, "shared").is_err());
        assert!(mkdir(&roots, "shared/../escape").is_err());
        assert!(rename(&roots, "shared/../x", "shared/y").is_err());
        assert!(root.exists());
    }
}
