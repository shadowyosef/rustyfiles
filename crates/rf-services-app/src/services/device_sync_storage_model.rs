//! View model and helpers for Device Sync dual-panel storage.
//! Keeps layout modes, sorting, filtering, cross-pane clipboard, and drag state
//! separate from rendering and disk/network I/O.

use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use rf_device_sync::{Entry, Root};

/// Which side of the dual pane is active.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StoragePane {
    #[default]
    Local,
    Remote,
}

/// Whether the command bar is shared above both panes or shown per pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToolbarMode {
    #[default]
    Shared,
    PerPane,
}

/// How files are displayed inside each pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    #[default]
    Details,
    List,
    Grid,
}

impl ViewMode {
    pub fn next(self) -> Self {
        match self {
            Self::Details => Self::List,
            Self::List => Self::Grid,
            Self::Grid => Self::Details,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Details => "Details",
            Self::List => "List",
            Self::Grid => "Grid",
        }
    }
}

/// Sort column for both panes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortKey {
    #[default]
    Name,
    Modified,
    Type,
    Size,
}

impl SortKey {
    pub fn next(self) -> Self {
        match self {
            Self::Name => Self::Modified,
            Self::Modified => Self::Type,
            Self::Type => Self::Size,
            Self::Size => Self::Name,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Modified => "Date modified",
            Self::Type => "Type",
            Self::Size => "Size",
        }
    }
}

/// Sort direction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortDir {
    #[default]
    Asc,
    Desc,
}

impl SortDir {
    pub fn toggle(self) -> Self {
        match self {
            Self::Asc => Self::Desc,
            Self::Desc => Self::Asc,
        }
    }

    pub fn arrow(self) -> &'static str {
        match self {
            Self::Asc => "▲",
            Self::Desc => "▼",
        }
    }
}

/// Cross-pane clipboard operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipOp {
    Copy,
    Cut,
}

/// An item copied or cut from either pane, ready to paste into the other pane
/// (upload/download) or the same pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrossPaneClip {
    pub pane: StoragePane,
    pub base: String,
    pub name: String,
    pub is_dir: bool,
    pub op: ClipOp,
}

/// Payload carried during drag & drop between the two panes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DragItem {
    pub pane: StoragePane,
    pub name: String,
    pub is_dir: bool,
}

/// One row of the local side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalEntry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub modified: Option<u64>,
}

/// The dual pane's state: each side's folder, rows, selection, view modes,
/// sorting, filter, preview pane, and cross-pane clipboard.
#[derive(Default)]
pub struct StorageUi {
    /// The device this pane pair browses.
    pub target: Option<String>,
    pub active_pane: StoragePane,
    pub toolbar_mode: ToolbarMode,
    pub view_mode: ViewMode,
    pub sort_key: SortKey,
    pub sort_dir: SortDir,
    pub filter_open: bool,
    pub filter: String,
    pub preview_open: bool,
    pub clip: Option<CrossPaneClip>,
    pub local_dir: PathBuf,
    pub local_entries: Vec<LocalEntry>,
    pub local_selected: Option<String>,
    /// The remote side is on its root list, not inside a root.
    pub at_roots: bool,
    pub roots: Vec<Root>,
    /// The virtual path inside a root (`label/relative`, empty at the roots).
    pub path: String,
    pub entries: Vec<Entry>,
    pub remote_selected: Option<String>,
    pub loading: bool,
    /// The last done change or transfer.
    pub note: Option<String>,
}

impl StorageUi {
    /// Leaves the remote folder (and both selections); the local folder stays
    /// where the user was.
    pub fn close(&mut self) {
        self.target = None;
        self.at_roots = false;
        self.roots.clear();
        self.path.clear();
        self.entries.clear();
        self.remote_selected = None;
        self.local_selected = None;
        self.loading = false;
        self.note = None;
    }

    pub fn set_sort(&mut self, key: SortKey) {
        if self.sort_key == key {
            self.sort_dir = self.sort_dir.toggle();
        } else {
            self.sort_key = key;
            self.sort_dir = SortDir::Asc;
        }
    }
}

/// Human-readable file type string matching the details column.
pub fn type_label(dir: bool, name: &str) -> String {
    if dir {
        return "File folder".to_string();
    }
    match name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_uppercase()) {
        Some(ext) if !ext.is_empty() && ext.len() <= 8 => format!("{ext} File"),
        _ => "File".to_string(),
    }
}

/// Formats a UNIX epoch timestamp into a short `YYYY-MM-DD HH:MM` string.
pub fn format_modified(ts: Option<u64>) -> String {
    let Some(secs) = ts else { return "—".to_string() };
    let dt = chrono::DateTime::from_timestamp(secs as i64, 0);
    match dt {
        Some(d) => d.format("%Y-%m-%d %H:%M").to_string(),
        None => "—".to_string(),
    }
}

/// Reads a `SystemTime` into UNIX seconds.
pub fn system_time_secs(t: std::io::Result<std::time::SystemTime>) -> Option<u64> {
    t.ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs())
}

/// Filters and sorts local entries according to the current filter and sort.
pub fn visible_local(entries: &[LocalEntry], filter: &str, key: SortKey, dir: SortDir) -> Vec<LocalEntry> {
    let q = filter.trim().to_ascii_lowercase();
    let mut out: Vec<LocalEntry> = entries
        .iter()
        .filter(|e| q.is_empty() || e.name.to_ascii_lowercase().contains(&q))
        .cloned()
        .collect();
    out.sort_by(|a, b| {
        // Folders always stay above files.
        let folder_cmp = b.dir.cmp(&a.dir);
        if folder_cmp != std::cmp::Ordering::Equal {
            return folder_cmp;
        }
        let ord = match key {
            SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortKey::Modified => a.modified.cmp(&b.modified),
            SortKey::Type => type_label(a.dir, &a.name).cmp(&type_label(b.dir, &b.name)),
            SortKey::Size => a.size.cmp(&b.size),
        };
        if dir == SortDir::Desc { ord.reverse() } else { ord }
    });
    out
}

/// Filters and sorts remote entries according to the current filter and sort.
pub fn visible_remote(entries: &[Entry], filter: &str, key: SortKey, dir: SortDir) -> Vec<Entry> {
    let q = filter.trim().to_ascii_lowercase();
    let mut out: Vec<Entry> = entries
        .iter()
        .filter(|e| q.is_empty() || e.name.to_ascii_lowercase().contains(&q))
        .cloned()
        .collect();
    out.sort_by(|a, b| {
        let folder_cmp = b.dir.cmp(&a.dir);
        if folder_cmp != std::cmp::Ordering::Equal {
            return folder_cmp;
        }
        let ord = match key {
            SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortKey::Modified => a.modified.cmp(&b.modified),
            SortKey::Type => type_label(a.dir, &a.name).cmp(&type_label(b.dir, &b.name)),
            SortKey::Size => a.size.cmp(&b.size),
        };
        if dir == SortDir::Desc { ord.reverse() } else { ord }
    });
    out
}

