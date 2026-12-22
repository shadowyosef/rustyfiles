//! The jobs file: `sync_jobs.toml` in the app's data folder.
//!
//! Loading is tolerant: a missing or broken file gives an empty store, so the
//! app still starts and the user can fix the file from the UI.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::job::Job;

/// The file's name in the data folder.
pub const FILE_NAME: &str = "sync_jobs.toml";

pub fn file_path(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

/// Every sync job, as saved on disk.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct JobStore {
    #[serde(default)]
    pub jobs: Vec<Job>,
}

impl JobStore {
    pub fn load(dir: &Path) -> Self {
        let path = file_path(dir);
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).unwrap_or_else(|err| {
                log::warn!("rf-sync: {} is not a jobs file: {err}", path.display());
                Self::default()
            }),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(err) => {
                log::warn!("rf-sync: cannot read {}: {err}", path.display());
                Self::default()
            }
        }
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(file_path(dir), text.as_bytes())
    }

    pub fn get(&self, id: &str) -> Option<&Job> {
        self.jobs.iter().find(|job| job.id == id)
    }

    /// Replaces the job with the same id, or adds it.
    pub fn upsert(&mut self, job: Job) {
        match self.jobs.iter_mut().find(|saved| saved.id == job.id) {
            Some(slot) => *slot = job,
            None => self.jobs.push(job),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::{LogEntry, LogKind, Schedule};

    #[test]
    fn jobs_round_trip_through_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut job = Job::new("j1", "docs", "C:/a", "D:/b");
        job.schedule = Schedule::Interval { minutes: 15 };
        job.push_log(LogEntry::now(LogKind::Copied, "x.txt", "copied"));
        let store = JobStore { jobs: vec![job] };

        store.save(dir.path()).unwrap();
        assert!(dir.path().join(FILE_NAME).exists());
        assert_eq!(JobStore::load(dir.path()), store);
    }

    #[test]
    fn a_missing_file_loads_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(JobStore::load(&dir.path().join("nope")).jobs.is_empty());
    }

    #[test]
    fn upsert_replaces_by_id() {
        let mut store = JobStore::default();
        store.upsert(Job::new("j1", "one", "a", "b"));
        store.upsert(Job::new("j2", "two", "a", "b"));
        store.upsert(Job::new("j1", "one again", "a", "b"));
        assert_eq!(store.jobs.len(), 2);
        assert_eq!(store.get("j1").unwrap().name, "one again");
    }
}
