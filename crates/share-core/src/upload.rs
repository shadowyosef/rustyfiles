//! Uploads: resumable chunked sessions and one-shot raw streams.
//!
//! A chunked upload writes to a staging file; only `complete` moves it to the
//! shared folder. Raw uploads write a sibling `.part` file and rename it when
//! the body ends, so a failed transfer never leaves a half file in place.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::files::{self, FsError};
use crate::remote::RemoteSource;

const JOB_TTL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    Rename,
    Overwrite,
    Skip,
}

impl Conflict {
    pub fn parse(value: Option<&str>) -> Self {
        match value.map(str::to_ascii_lowercase).as_deref() {
            Some("overwrite") => Self::Overwrite,
            Some("skip") => Self::Skip,
            _ => Self::Rename,
        }
    }

    /// Final destination according to the policy.
    pub fn resolve(self, path: PathBuf) -> Result<PathBuf, FsError> {
        if !path.exists() {
            return Ok(path);
        }
        match self {
            Self::Rename => Ok(files::free_name(&path)),
            Self::Overwrite => Ok(path),
            Self::Skip => Err(FsError::Exists),
        }
    }
}

/// A single path component, safe on Windows and Unix.
pub fn safe_name(name: &str) -> Result<&str, FsError> {
    let name = name.trim();
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.len() > 255
        || name.contains(['/', '\\', '\0', ':'])
    {
        return Err(FsError::BadPath);
    }
    Ok(name)
}

/// Where a finished upload lands.
enum Destination {
    Local {
        root: PathBuf,
        path: PathBuf,
        overwrite: bool,
    },
    Remote {
        source: Arc<dyn RemoteSource>,
        path: String,
    },
}

struct Job {
    destination: Destination,
    part: PathBuf,
    expected: u64,
    created: Instant,
}

#[derive(Default)]
pub struct Uploads {
    staging: PathBuf,
    jobs: Mutex<HashMap<String, Job>>,
}

#[derive(Debug, Deserialize)]
pub struct InitRequest {
    pub path: String,
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub conflict: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct InitReply {
    pub id: String,
    pub offset: u64,
    pub path: String,
}

impl Uploads {
    pub fn new(staging: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&staging);
        Self {
            staging,
            jobs: Mutex::new(HashMap::new()),
        }
    }

    pub fn init(&self, root: &Path, request: InitRequest) -> Result<InitReply, FsError> {
        let name = safe_name(&request.name)?;
        let conflict = Conflict::parse(request.conflict.as_deref());
        let parent = files::resolve_write(root, &request.path)?;
        if !parent.is_dir() {
            return Err(FsError::BadPath);
        }
        let dest = conflict.resolve(parent.join(name))?;
        self.cleanup();
        let id = uuid::Uuid::new_v4().to_string();
        let part = self.staging.join(format!("{id}.part"));
        std::fs::create_dir_all(&self.staging).map_err(|error| FsError::Io(error.to_string()))?;
        std::fs::File::create(&part).map_err(|error| FsError::Io(error.to_string()))?;
        let reply_path = files::relative(root, &dest);
        self.jobs
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(
                id.clone(),
                Job {
                    destination: Destination::Local {
                        root: root.to_path_buf(),
                        path: dest,
                        overwrite: conflict == Conflict::Overwrite,
                    },
                    part,
                    expected: request.size,
                    created: Instant::now(),
                },
            );
        Ok(InitReply {
            id,
            offset: 0,
            path: reply_path,
        })
    }

    /// Starts a resumable upload that lands in a remote tree (Android SAF).
    pub fn init_remote(
        &self,
        source: Arc<dyn RemoteSource>,
        dir: &str,
        name: &str,
        size: u64,
    ) -> Result<InitReply, FsError> {
        let name = safe_name(name)?;
        let dir = dir.trim_matches('/');
        let base = if dir.is_empty() {
            name.to_string()
        } else {
            format!("{dir}/{name}")
        };
        let path = free_remote_name(source.as_ref(), &base);
        self.cleanup();
        let id = uuid::Uuid::new_v4().to_string();
        let part = self.staging.join(format!("{id}.part"));
        std::fs::create_dir_all(&self.staging).map_err(|error| FsError::Io(error.to_string()))?;
        std::fs::File::create(&part).map_err(|error| FsError::Io(error.to_string()))?;
        self.jobs
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(
                id.clone(),
                Job {
                    destination: Destination::Remote {
                        source,
                        path: path.clone(),
                    },
                    part,
                    expected: size,
                    created: Instant::now(),
                },
            );
        Ok(InitReply {
            id,
            offset: 0,
            path,
        })
    }

    /// Appends a chunk at `offset`; returns the new offset.
    pub fn append(
        &self,
        id: &str,
        offset: u64,
        reader: &mut dyn Read,
        max_bytes: u64,
    ) -> Result<u64, FsError> {
        let job = {
            let mut map = self.jobs.lock().unwrap_or_else(|poison| poison.into_inner());
            map.remove(id).ok_or(FsError::NotFound)?
        };
        let result = self.append_job(&job, offset, reader, max_bytes);
        self.jobs
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(id.to_string(), job);
        result
    }

    fn append_job(
        &self,
        job: &Job,
        offset: u64,
        reader: &mut dyn Read,
        max_bytes: u64,
    ) -> Result<u64, FsError> {
        let current = std::fs::metadata(&job.part)
            .map(|meta| meta.len())
            .unwrap_or(0);
        if offset != current {
            return Err(FsError::Conflict(format!("offset mismatch: {current}")));
        }
        if current > max_bytes {
            return Err(FsError::Conflict("upload too large".into()));
        }
        let allowed = max_bytes - current;
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&job.part)
            .map_err(|error| FsError::Io(error.to_string()))?;
        let copied = std::io::copy(&mut reader.take(allowed + 1), &mut file)
            .map_err(|error| FsError::Io(error.to_string()))?;
        if copied > allowed {
            drop(file);
            let _ = std::fs::remove_file(&job.part);
            return Err(FsError::Conflict("upload too large".into()));
        }
        let total = current + copied;
        if job.expected > 0 && total > job.expected {
            let _ = file.set_len(job.expected);
            return Err(FsError::Conflict(format!(
                "more than declared: {}",
                job.expected
            )));
        }
        Ok(total)
    }

    /// Finalises an upload and returns the destination relative to its root.
    pub fn complete(&self, id: &str) -> Result<String, FsError> {
        let job = self
            .jobs
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(id)
            .ok_or(FsError::NotFound)?;
        let actual = std::fs::metadata(&job.part)
            .map(|meta| meta.len())
            .unwrap_or(0);
        if job.expected > 0 && actual != job.expected {
            self.jobs
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .insert(id.to_string(), job);
            return Err(FsError::Conflict(format!("incomplete: {actual}")));
        }
        match job.destination {
            Destination::Local {
                root,
                mut path,
                overwrite,
            } => {
                if path.exists() {
                    if overwrite {
                        let _ = std::fs::remove_file(&path);
                    } else {
                        path = files::free_name(&path);
                    }
                }
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                finalize(&job.part, &path)?;
                Ok(files::relative(&root, &path))
            }
            Destination::Remote { source, path } => {
                let attempt = std::fs::File::open(&job.part)
                    .map_err(|error| FsError::Io(error.to_string()))
                    .and_then(|mut file| {
                        source
                            .create_file(&path, &mut file)
                            .map_err(FsError::Io)
                    });
                match attempt {
                    Ok(_) => {
                        let _ = std::fs::remove_file(&job.part);
                        Ok(path)
                    }
                    Err(error) => {
                        self.jobs
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner())
                            .insert(
                                id.to_string(),
                                Job {
                                    destination: Destination::Remote { source, path },
                                    part: job.part,
                                    expected: job.expected,
                                    created: job.created,
                                },
                            );
                        Err(error)
                    }
                }
            }
        }
    }

    pub fn abort(&self, id: &str) {
        if let Some(job) = self
            .jobs
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(id)
        {
            let _ = std::fs::remove_file(&job.part);
        }
    }

    /// One-shot streamed upload to `dir/name`.
    pub fn raw(
        &self,
        root: &Path,
        dir: &str,
        name: &str,
        conflict: Conflict,
        reader: &mut dyn Read,
        max_bytes: u64,
    ) -> Result<String, FsError> {
        let name = safe_name(name)?;
        let parent = files::resolve_write(root, dir)?;
        if !parent.is_dir() {
            return Err(FsError::BadPath);
        }
        let dest = conflict.resolve(parent.join(name))?;
        let temp = parent.join(format!(".sn-upload-{}.part", uuid::Uuid::new_v4()));
        let result = (|| -> Result<u64, FsError> {
            let mut file =
                std::fs::File::create(&temp).map_err(|error| FsError::Io(error.to_string()))?;
            let copied = std::io::copy(&mut reader.take(max_bytes + 1), &mut file)
                .map_err(|error| FsError::Io(error.to_string()))?;
            file.flush().map_err(|error| FsError::Io(error.to_string()))?;
            if copied > max_bytes {
                return Err(FsError::Conflict("upload too large".into()));
            }
            Ok(copied)
        })();
        match result {
            Ok(_) => {
                if dest.exists() {
                    let _ = std::fs::remove_file(&dest);
                }
                finalize(&temp, &dest)?;
                Ok(files::relative(root, &dest))
            }
            Err(error) => {
                let _ = std::fs::remove_file(&temp);
                Err(error)
            }
        }
    }

    fn cleanup(&self) {
        let mut map = self.jobs.lock().unwrap_or_else(|poison| poison.into_inner());
        let stale = map
            .iter()
            .filter(|(_, job)| job.created.elapsed() > JOB_TTL)
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for id in stale {
            if let Some(job) = map.remove(&id) {
                let _ = std::fs::remove_file(job.part);
            }
        }
    }

    pub fn active(&self) -> usize {
        self.jobs
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .len()
    }
}

/// A free name in a remote tree: `file.txt` -> `file (1).txt`.
fn free_remote_name(source: &dyn RemoteSource, path: &str) -> String {
    if source.stat(path).is_err() {
        return path.to_string();
    }
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    for n in 1..1000 {
        let candidate = format!("{stem} ({n}){ext}");
        let full = if dir.is_empty() {
            candidate
        } else {
            format!("{dir}/{candidate}")
        };
        if source.stat(&full).is_err() {
            return full;
        }
    }
    path.to_string()
}

fn finalize(from: &Path, to: &Path) -> Result<(), FsError> {    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(_) => {
            // Different volume: copy then remove the staging file.
            std::fs::copy(from, to).map_err(|error| FsError::Io(error.to_string()))?;
            let _ = std::fs::remove_file(from);
            Ok(())
        }
    }
}

/// Destination for a WebDAV `PUT`: create parents, honour overwrite.
pub fn dav_put(root: &Path, rel: &str, reader: &mut dyn Read, max_bytes: u64) -> Result<u64, FsError> {
    let dest = files::resolve_create(root, rel)?;
    if dest == root {
        return Err(FsError::BadPath);
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|error| FsError::Io(error.to_string()))?;
    }
    let temp = dest.with_file_name(format!(".sn-upload-{}.part", uuid::Uuid::new_v4()));
    let mut file = std::fs::File::create(&temp).map_err(|error| FsError::Io(error.to_string()))?;
    let copied = match std::io::copy(&mut reader.take(max_bytes + 1), &mut file) {
        Ok(copied) => copied,
        Err(error) => {
            let _ = std::fs::remove_file(&temp);
            return Err(FsError::Io(error.to_string()));
        }
    };
    drop(file);
    if copied > max_bytes {
        let _ = std::fs::remove_file(&temp);
        return Err(FsError::Conflict("upload too large".into()));
    }
    if dest.exists() {
        let _ = std::fs::remove_file(&dest);
    }
    finalize(&temp, &dest)?;
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, PathBuf, Uploads) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let uploads = Uploads::new(dir.path().join("staging"));
        (dir, root, uploads)
    }

    fn init(uploads: &Uploads, root: &Path, name: &str, size: u64, conflict: &str) -> InitReply {
        uploads
            .init(
                root,
                InitRequest {
                    path: String::new(),
                    name: name.into(),
                    size,
                    conflict: Some(conflict.into()),
                },
            )
            .unwrap()
    }

    #[test]
    fn chunked_upload_roundtrip() {
        let (_dir, root, uploads) = setup();
        let reply = init(&uploads, &root, "big.bin", 11, "rename");
        let offset = uploads
            .append(&reply.id, 0, &mut &b"hello "[..], 1024)
            .unwrap();
        assert_eq!(offset, 6);
        let offset = uploads
            .append(&reply.id, 6, &mut &b"world"[..], 1024)
            .unwrap();
        assert_eq!(offset, 11);
        let saved = uploads.complete(&reply.id).unwrap();
        assert_eq!(saved, "big.bin");
        assert_eq!(std::fs::read(root.join("big.bin")).unwrap(), b"hello world");
    }

    #[test]
    fn wrong_offset_is_rejected() {
        let (_dir, root, uploads) = setup();
        let reply = init(&uploads, &root, "a.bin", 0, "rename");
        uploads.append(&reply.id, 0, &mut &b"abc"[..], 1024).unwrap();
        let error = uploads
            .append(&reply.id, 0, &mut &b"xyz"[..], 1024)
            .unwrap_err();
        assert!(matches!(error, FsError::Conflict(_)));
    }

    #[test]
    fn conflicts_rename_overwrite_skip() {
        let (_dir, root, uploads) = setup();
        std::fs::write(root.join("same.txt"), b"old").unwrap();
        let renamed = init(&uploads, &root, "same.txt", 3, "rename");
        assert_eq!(renamed.path, "same (1).txt");
        let overwrite = init(&uploads, &root, "same.txt", 3, "overwrite");
        assert_eq!(overwrite.path, "same.txt");
        assert!(
            uploads
                .init(
                    &root,
                    InitRequest {
                        path: String::new(),
                        name: "same.txt".into(),
                        size: 3,
                        conflict: Some("skip".into()),
                    }
                )
                .is_err()
        );
    }

    #[test]
    fn raw_upload_streams_to_disk() {
        let (_dir, root, uploads) = setup();
        let saved = uploads
            .raw(
                &root,
                "",
                "raw.txt",
                Conflict::Rename,
                &mut &b"raw data"[..],
                1024,
            )
            .unwrap();
        assert_eq!(saved, "raw.txt");
        assert_eq!(std::fs::read(root.join("raw.txt")).unwrap(), b"raw data");
    }

    #[test]
    fn rejects_dangerous_names() {
        assert!(safe_name("good.txt").is_ok());
        assert!(safe_name("../evil").is_err());
        assert!(safe_name("a/b").is_err());
        assert!(safe_name("C:name").is_err());
        assert!(safe_name("").is_err());
        assert!(safe_name("..").is_err());
    }
}
