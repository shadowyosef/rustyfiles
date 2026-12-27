//! Folder sync between a local folder and a Web Share folder on another
//! device: a setup the user makes (direction, conflicts, deletions) and a plan
//! read from the two listings, then carried out.
//!
//! The plan is pure (two lists of files in, a list of actions out) and tested
//! on its own; the run is the part that touches the disk and the network.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::share_client::ShareClient;

/// Which way files go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    /// Local to the device.
    Push,
    /// The device to local.
    Pull,
    #[default]
    Both,
}

/// What a file that changed on both sides does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Conflict {
    /// The newer copy wins.
    #[default]
    NewerWins,
    /// Nothing is touched; the page says which files.
    Skip,
}

/// One sync the user set up.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncSetup {
    pub local: PathBuf,
    /// `http://ip:port` of the device.
    pub remote_base: String,
    pub remote_root: String,
    /// The folder on the device (empty: its root).
    pub remote_path: String,
    pub direction: Direction,
    pub conflict: Conflict,
    /// Files gone on one side are deleted on the other.
    pub delete_missing: bool,
    /// Folder or file names left out (a name, or a `a/b` prefix).
    pub exclusions: Vec<String>,
}

impl SyncSetup {
    pub fn label(&self) -> String {
        let name = self.local.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| self.local.display().to_string());
        let remote = format!("{}{}", self.remote_base.trim_start_matches("http://"), if self.remote_path.is_empty() { String::new() } else { format!("/{}", self.remote_path) });
        format!("{name} ↔ {remote}")
    }

    pub fn direction_label(&self) -> &'static str {
        match self.direction {
            Direction::Push => "→",
            Direction::Pull => "←",
            Direction::Both => "↔",
        }
    }
}

/// One file, named the same on both sides (relative, `/`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelFile {
    pub path: String,
    pub size: u64,
    pub modified: u64,
}

/// What one sync does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Upload(RelFile),
    Download(RelFile),
    DeleteRemote(String),
    DeleteLocal(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncPlan {
    pub actions: Vec<Action>,
    pub conflicts: Vec<String>,
}

impl SyncPlan {
    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }
}

/// What happened in a run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub uploaded: usize,
    pub downloaded: usize,
    pub deleted: usize,
    pub failed: Vec<String>,
    pub conflicts: Vec<String>,
}

impl Report {
    pub fn summary(&self) -> String {
        format!(
            "↑{} ↓{} ✕{}  ({} conflicts, {} failed)",
            self.uploaded,
            self.downloaded,
            self.deleted,
            self.conflicts.len(),
            self.failed.len()
        )
    }
}

/// Two seconds apart counts as the same time (FAT keeps times to two seconds).
fn same_time(a: u64, b: u64) -> bool {
    a.abs_diff(b) <= 2
}

/// The actions that make the two lists agree, as `setup` asks.
pub fn plan(local: &[RelFile], remote: &[RelFile], setup: &SyncSetup) -> SyncPlan {
    use std::collections::HashMap;
    let local_map: HashMap<&str, &RelFile> = local.iter().map(|f| (f.path.as_str(), f)).collect();
    let remote_map: HashMap<&str, &RelFile> = remote.iter().map(|f| (f.path.as_str(), f)).collect();
    let push = matches!(setup.direction, Direction::Push | Direction::Both);
    let pull = matches!(setup.direction, Direction::Pull | Direction::Both);
    let mut out = SyncPlan::default();

    for l in local {
        match remote_map.get(l.path.as_str()) {
            None if push => out.actions.push(Action::Upload(l.clone())),
            None if pull && setup.delete_missing => out.actions.push(Action::DeleteLocal(l.path.clone())),
            None => {}
            Some(r) => {
                if r.size == l.size && same_time(r.modified, l.modified) {
                    continue;
                }
                if setup.conflict == Conflict::Skip {
                    out.conflicts.push(l.path.clone());
                    continue;
                }
                if l.modified >= r.modified {
                    if push {
                        out.actions.push(Action::Upload(l.clone()));
                    } else {
                        out.conflicts.push(l.path.clone());
                    }
                } else if pull {
                    out.actions.push(Action::Download((*r).clone()));
                } else {
                    out.conflicts.push(l.path.clone());
                }
            }
        }
    }
    for r in remote {
        if local_map.contains_key(r.path.as_str()) {
            continue;
        }
        if pull {
            out.actions.push(Action::Download(r.clone()));
        } else if setup.delete_missing {
            out.actions.push(Action::DeleteRemote(r.path.clone()));
        }
    }
    out
}

/// Reads one folder tree on this disk into relative files.
pub fn scan_local(root: &Path, exclusions: &[String], limit: usize) -> Result<Vec<RelFile>, String> {
    let mut out = Vec::new();
    let walk = walkdir::WalkDir::new(root).into_iter().filter_entry(|e| !excluded(&relative_name(root, e.path()), exclusions));
    for entry in walk {
        let entry = entry.map_err(|e| e.to_string())?;
        if !entry.file_type().is_file() {
            continue;
        }
        let rel = relative_name(root, entry.path());
        let md = entry.metadata().map_err(|e| e.to_string())?;
        let modified = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
        out.push(RelFile { path: rel, size: md.len(), modified });
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

/// Reads one folder tree on the device into relative files (one level at a
/// time; the listing is the device's own).
pub fn scan_remote(client: &ShareClient, root: &str, base: &str, exclusions: &[String], limit: usize) -> Result<Vec<RelFile>, String> {
    let mut out = Vec::new();
    let mut todo = vec![base.to_string()];
    while let Some(dir) = todo.pop() {
        for entry in client.list(root, &dir)? {
            let rel = join(&dir, &entry.name);
            if excluded(&rel, exclusions) {
                continue;
            }
            if entry.is_dir() {
                todo.push(rel);
            } else {
                out.push(RelFile { path: rel, size: entry.size, modified: entry.modified });
                if out.len() >= limit {
                    return Ok(out);
                }
            }
        }
    }
    Ok(out)
}

/// Carries out a plan (blocking: the page runs it in the background). `progress`
/// hears about each action and `done` gets the report.
pub fn run(client: &ShareClient, setup: &SyncSetup, plan: &SyncPlan, mut progress: impl FnMut(String)) -> Report {
    let mut report = Report { conflicts: plan.conflicts.clone(), ..Default::default() };
    for action in &plan.actions {
        let result: Result<(), String> = match action {
            Action::Upload(f) => {
                let local = setup.local.join(f.path.replace('/', "\\"));
                let dir = join(&setup.remote_path, &parent_of(&f.path));
                if !dir.is_empty() {
                    // (an existing folder answers an error too: the upload below says if it is really unusable)
                    let _ = client.mkdir(&setup.remote_root, &dir);
                }
                client.upload(&setup.remote_root, &dir, &local).map(|_| ()).map_err(|e| e.to_string()).inspect(|_| report.uploaded += 1)
            }
            Action::Download(f) => {
                let name = file_name(&f.path);
                let dir = parent_of(&f.path);
                let remote = join(&setup.remote_path, &f.path);
                let temp = setup.local.join(".rf-sync").join(dir.replace('/', "\\"));
                client
                    .download(&setup.remote_root, &remote, &temp, &name)
                    .and_then(|from| {
                        let to_dir = setup.local.join(dir.replace('/', "\\"));
                        std::fs::create_dir_all(&to_dir).map_err(|e| e.to_string())?;
                        let to = to_dir.join(&name);
                        let _ = std::fs::remove_file(&to);
                        std::fs::rename(&from, &to).map_err(|e| e.to_string())
                    })
                    .inspect(|_| report.downloaded += 1)
            }
            Action::DeleteRemote(path) => client
                .delete(&setup.remote_root, &join(&setup.remote_path, path))
                .inspect(|_| report.deleted += 1),
            Action::DeleteLocal(path) => std::fs::remove_file(setup.local.join(path.replace('/', "\\")))
                .map_err(|e| e.to_string())
                .inspect(|_| report.deleted += 1),
        };
        match result {
            Ok(()) => progress(format!("{action:?}")),
            Err(e) => {
                report.failed.push(format!("{action:?}: {e}"));
                progress(format!("{action:?}: {e}"));
            }
        }
    }
    let _ = std::fs::remove_dir_all(setup.local.join(".rf-sync"));
    report
}

fn relative_name(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).components().map(|c| c.as_os_str().to_string_lossy()).filter(|c| !c.is_empty()).collect::<Vec<_>>().join("/")
}

fn excluded(path: &str, exclusions: &[String]) -> bool {
    exclusions.iter().any(|e| {
        let e = e.trim_matches('/');
        !e.is_empty() && (path == e || path.starts_with(&format!("{e}/")) || path.split('/').any(|part| part.eq_ignore_ascii_case(e)))
    })
}

fn join(base: &str, rel: &str) -> String {
    match (base.is_empty(), rel.is_empty()) {
        (true, _) => rel.to_string(),
        (_, true) => base.to_string(),
        _ => format!("{base}/{rel}"),
    }
}

fn parent_of(path: &str) -> String {
    path.rsplit_once('/').map(|(p, _)| p.to_string()).unwrap_or_default()
}

fn file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

/// The names left out of a sync unless the setup says otherwise.
pub fn default_exclusions() -> Vec<String> {
    ["$RECYCLE.BIN", "System Volume Information", ".git", "node_modules", "target"].map(String::from).to_vec()
}

/// The setups kept in `sync.toml`.
pub fn setups_path() -> PathBuf {
    crate::services::runtime::data_dir().join("sync.toml")
}

#[derive(Default, Serialize, Deserialize)]
struct SetupsFile {
    #[serde(default)]
    setups: Vec<SyncSetup>,
}

pub fn load_setups() -> Vec<SyncSetup> {
    std::fs::read_to_string(setups_path())
        .ok()
        .and_then(|text| toml::from_str::<SetupsFile>(&text).ok())
        .map(|f| f.setups)
        .unwrap_or_default()
}

pub fn save_setups(setups: &[SyncSetup]) -> std::io::Result<()> {
    let path = setups_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = toml::to_string(&SetupsFile { setups: setups.to_vec() }).map_err(std::io::Error::other)?;
    std::fs::write(path, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(path: &str, size: u64, modified: u64) -> RelFile {
        RelFile { path: path.into(), size, modified }
    }

    fn setup(direction: Direction, conflict: Conflict, delete_missing: bool) -> SyncSetup {
        SyncSetup { direction, conflict, delete_missing, ..SyncSetup::default() }
    }

    #[test]
    fn both_ways_copies_each_side() {
        let local = [f("a.txt", 5, 100)];
        let remote = [f("b.txt", 7, 100)];
        let p = plan(&local, &remote, &setup(Direction::Both, Conflict::NewerWins, false));
        assert!(p.actions.contains(&Action::Upload(f("a.txt", 5, 100))));
        assert!(p.actions.contains(&Action::Download(f("b.txt", 7, 100))));
    }

    #[test]
    fn push_ignores_remote_extras_unless_deleting() {
        let local = [];
        let remote = [f("b.txt", 7, 100)];
        assert!(plan(&local, &remote, &setup(Direction::Push, Conflict::NewerWins, false)).is_empty());
        let p = plan(&local, &remote, &setup(Direction::Push, Conflict::NewerWins, true));
        assert_eq!(p.actions, vec![Action::DeleteRemote("b.txt".into())]);
    }

    #[test]
    fn pull_mirrors_the_device_and_may_delete_local() {
        let local = [f("a.txt", 5, 100)];
        let remote = [];
        assert!(plan(&local, &remote, &setup(Direction::Pull, Conflict::NewerWins, false)).is_empty());
        let p = plan(&local, &remote, &setup(Direction::Pull, Conflict::NewerWins, true));
        assert_eq!(p.actions, vec![Action::DeleteLocal("a.txt".into())]);
    }

    #[test]
    fn the_newer_copy_wins_or_nothing_happens() {
        let local = [f("a.txt", 5, 200)];
        let remote = [f("a.txt", 6, 100)];
        let p = plan(&local, &remote, &setup(Direction::Both, Conflict::NewerWins, false));
        assert_eq!(p.actions, vec![Action::Upload(f("a.txt", 5, 200))]);
        let p = plan(&local, &remote, &setup(Direction::Both, Conflict::Skip, false));
        assert!(p.actions.is_empty());
        assert_eq!(p.conflicts, vec!["a.txt".to_string()]);
    }

    #[test]
    fn the_same_size_and_time_is_left_alone() {
        let local = [f("a.txt", 5, 100)];
        let remote = [f("a.txt", 5, 101)];
        assert!(plan(&local, &remote, &setup(Direction::Both, Conflict::NewerWins, false)).is_empty());
    }

    #[test]
    fn exclusions_match_a_name_or_a_prefix() {
        let ex = vec!["node_modules".to_string(), ".git".to_string()];
        assert!(excluded("node_modules/x/y.js", &ex));
        assert!(excluded("src/.git/config", &ex));
        assert!(!excluded("src/main.rs", &ex));
    }

    #[test]
    fn setups_round_trip() {
        let s = SyncSetup { local: PathBuf::from(r"D:\Media"), remote_base: "http://1.2.3.4:8080".into(), remote_root: "abc".into(), remote_path: "Phone".into(), exclusions: vec!["tmp".into()], ..SyncSetup::default() };
        let text = toml::to_string(&SetupsFile { setups: vec![s.clone()] }).unwrap();
        let back: SetupsFile = toml::from_str(&text).unwrap();
        assert_eq!(back.setups, vec![s]);
    }
}
