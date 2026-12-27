use parking_lot::Mutex;
use rf_docfetcher::indexer::DocFetcherIndex;
use rf_docfetcher::{IndexProgress, SearchResult};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Instant;

const LOG_TARGET: &str = "rustyfiles::docfetcher";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DocFetcherConfig {
    pub folders: Vec<PathBuf>,
    pub dwg_converter: Option<PathBuf>,
    pub entire_pc: bool,
    pub exclude_patterns: Vec<String>,
}

impl Default for DocFetcherConfig {
    fn default() -> Self {
        // The whole PC is the default scope; the user can narrow it to picked folders.
        Self {
            folders: Vec::new(),
            dwg_converter: None,
            entire_pc: true,
            exclude_patterns: Vec::new(),
        }
    }
}

pub const SUPPORTED_EXTENSIONS: &[&str] = &[
    "dwg", "dxf", "pdf", "docx", "doc", "xlsx", "xls", "pptx", "ppt",
    "odt", "ods", "odp", "epub", "chm", "pst", "zip",
    "txt", "md", "json", "xml", "csv", "log", "html", "htm", "rs", "toml", "rtf",
];

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DwgDownloadState {
    #[default]
    Idle,
    Downloading {
        pct: u8,
        status: String,
    },
    Done(PathBuf),
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortColumn {
    #[default]
    Score,
    Name,
    Path,
    Size,
    Kind,
}

pub struct DocFetcherState {
    pub config: DocFetcherConfig,
    pub progress: IndexProgress,
    pub results: Vec<SearchResult>,
    pub last_query: String,
    pub type_filter: Option<String>,
    pub type_dropdown_open: bool,
    pub dwg_modal_open: bool,
    pub dwg_download: DwgDownloadState,
    pub dwg_auto_checked: bool,
    pub sort_col: SortColumn,
    pub sort_asc: bool,
}

static STATE: LazyLock<Mutex<DocFetcherState>> = LazyLock::new(|| {
    let config = load_config();
    Mutex::new(DocFetcherState {
        config,
        progress: IndexProgress::default(),
        results: Vec::new(),
        last_query: String::new(),
        type_filter: None,
        type_dropdown_open: false,
        dwg_modal_open: false,
        dwg_download: DwgDownloadState::Idle,
        dwg_auto_checked: false,
        sort_col: SortColumn::Score,
        sort_asc: false,
    })
});

static CACHED_INDEX: LazyLock<Mutex<Option<DocFetcherIndex>>> = LazyLock::new(|| Mutex::new(None));

fn with_index<F, R>(f: F) -> anyhow::Result<R>
where
    F: FnOnce(&DocFetcherIndex) -> anyhow::Result<R>,
{
    let mut guard = CACHED_INDEX.lock();
    if guard.is_none() {
        *guard = Some(DocFetcherIndex::open_or_create(&index_dir())?);
    }
    f(guard.as_ref().expect("index initialized"))
}
fn app_data_dir() -> PathBuf {
    crate::settings::app_dir().unwrap_or_else(|| PathBuf::from("."))
}

fn config_path() -> PathBuf {
    app_data_dir().join("docfetcher.toml")
}

pub fn index_dir() -> PathBuf {
    app_data_dir().join("docfetcher_index")
}

fn load_config() -> DocFetcherConfig {
    let path = config_path();
    match fs::read_to_string(&path) {
        Ok(raw) => match toml::from_str::<DocFetcherConfig>(&raw) {
            Ok(cfg) => {
                log::info!(
                    target: LOG_TARGET,
                    "config loaded from {}: entire_pc={} folders={:?} dwg_converter={:?}",
                    path.display(),
                    cfg.entire_pc,
                    cfg.folders,
                    cfg.dwg_converter
                );
                return cfg;
            }
            Err(e) => {
                log::warn!(target: LOG_TARGET, "config {} is not valid TOML: {e}; using defaults", path.display());
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            log::info!(target: LOG_TARGET, "config {} not found; using defaults (entire_pc=true)", path.display());
        }
        Err(e) => {
            log::warn!(target: LOG_TARGET, "cannot read config {}: {e}; using defaults", path.display());
        }
    }
    DocFetcherConfig::default()
}

pub fn save_config(cfg: &DocFetcherConfig) {
    let path = config_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    match toml::to_string_pretty(cfg) {
        Ok(raw) => {
            if let Err(e) = fs::write(&path, raw) {
                log::warn!(target: LOG_TARGET, "cannot write config {}: {e}", path.display());
            }
        }
        Err(e) => {
            log::warn!(target: LOG_TARGET, "cannot serialize config for {}: {e}", path.display());
        }
    }
}

pub fn snapshot() -> (DocFetcherConfig, IndexProgress, Vec<SearchResult>, String) {
    let st = STATE.lock();
    (
        st.config.clone(),
        st.progress.clone(),
        st.results.clone(),
        st.last_query.clone(),
    )
}

pub fn add_folder(folder: PathBuf) {
    let mut st = STATE.lock();
    if !st.config.folders.contains(&folder) {
        log::info!(target: LOG_TARGET, "config: adding folder {}", folder.display());
        st.config.folders.push(folder);
        save_config(&st.config);
    }
}

pub fn clear_folders() {
    let mut st = STATE.lock();
    log::info!(target: LOG_TARGET, "config: clearing {} picked folder(s)", st.config.folders.len());
    st.config.folders.clear();
    save_config(&st.config);
}

pub fn set_entire_pc(entire_pc: bool) {
    let mut st = STATE.lock();
    log::info!(target: LOG_TARGET, "config: entire_pc set to {entire_pc}");
    st.config.entire_pc = entire_pc;
    save_config(&st.config);
}

fn entire_pc_roots() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let roots: Vec<PathBuf> = rf_win::drives::list_drives()
            .into_iter()
            .filter(|d| d.kind == rf_win::drives::DriveKind::Fixed)
            .map(|d| d.root)
            .collect();
        if !roots.is_empty() {
            return roots;
        }
        log::warn!(target: LOG_TARGET, "entire-pc: no fixed drives found; falling back to C:\\");
        vec![PathBuf::from("C:\\")]
    }
    #[cfg(not(windows))]
    {
        vec![PathBuf::from("/")]
    }
}

pub fn ensure_auto_indexed() {
    static AUTO_INDEXED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if AUTO_INDEXED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let (entire_pc, folders) = {
        let st = STATE.lock();
        (st.config.entire_pc, st.config.folders.clone())
    };
    let has_targets = entire_pc || !folders.is_empty();
    if has_targets {
        log::info!(
            target: LOG_TARGET,
            "auto-index: starting at startup (entire_pc={entire_pc}, folders={folders:?})"
        );
        start_indexing();
    } else {
        log::warn!(
            target: LOG_TARGET,
            "auto-index: skipped because entire_pc=false and no folders are selected"
        );
    }
}

pub fn start_indexing() {
    let config = {
        let mut st = STATE.lock();
        if st.progress.is_indexing {
            log::info!(target: LOG_TARGET, "index: already running; start request ignored");
            return;
        }
        st.progress.is_indexing = true;
        st.progress.indexed_files = 0;
        st.progress.total_files = 0;
        st.progress.last_error = None;
        st.config.clone()
    };
    let folders = if config.entire_pc {
        entire_pc_roots()
    } else {
        config.folders.clone()
    };
    let converter = config.dwg_converter.clone();
    log::info!(
        target: LOG_TARGET,
        "index: starting (entire_pc={}, roots={:?}, dwg_converter={:?})",
        config.entire_pc,
        folders,
        converter
    );

    std::thread::spawn(move || {
        let started = Instant::now();
        let last_logged = std::sync::atomic::AtomicUsize::new(0);
        let res = with_index(|idx| {
            idx.index_folders_with_progress(
                &folders,
                converter.as_deref(),
                Some(&|indexed, total| {
                    {
                        let mut st = STATE.lock();
                        st.progress.indexed_files = indexed;
                        st.progress.total_files = total;
                    }
                    let prev = last_logged.load(std::sync::atomic::Ordering::Relaxed);
                    if prev == 0 || indexed.saturating_sub(prev) >= 5000 {
                        last_logged.store(indexed, std::sync::atomic::Ordering::Relaxed);
                        log::info!(
                            target: LOG_TARGET,
                            "index: progress processed={indexed} discovered={total} elapsed={:.1?}",
                            started.elapsed()
                        );
                    }
                }),
            )
        });

        let mut st = STATE.lock();
        st.progress.is_indexing = false;
        match res {
            Ok(count) => {
                st.progress.indexed_files = count;
                st.progress.total_files = count;
                log::info!(
                    target: LOG_TARGET,
                    "index: finished, {count} file(s) added/updated in {:.2?}",
                    started.elapsed()
                );
            }
            Err(err) => {
                log::warn!(
                    target: LOG_TARGET,
                    "index: failed after {:.2?}: {err}",
                    started.elapsed()
                );
                st.progress.last_error = Some(err.to_string());
            }
        }
    });
}

pub fn cancel_indexing() {
    let mut st = STATE.lock();
    log::info!(target: LOG_TARGET, "index: cancel requested");
    st.progress.is_indexing = false;
}

pub fn search(query: &str) {
    let q = query.trim().to_string();
    {
        let mut st = STATE.lock();
        st.last_query = q.clone();
        if q.is_empty() {
            st.results.clear();
            return;
        }
    }

    std::thread::spawn(move || {
        let results = match with_index(|idx| idx.search(&q, 200)) {
            Ok(results) => results,
            Err(err) => {
                log::warn!(target: LOG_TARGET, "search '{q}' failed: {err}");
                Vec::new()
            }
        };
        log::debug!(target: LOG_TARGET, "search '{q}' returned {} result(s)", results.len());
        let mut st = STATE.lock();
        if st.last_query == q {
            st.results = results;
        }
    });
}

pub fn set_dwg_converter(path: Option<PathBuf>) {
    let mut st = STATE.lock();
    st.config.dwg_converter = path;
    save_config(&st.config);
}

pub fn open_file(path: &Path) {
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", &path.to_string_lossy()])
        .spawn();
}

pub fn ui_filters() -> (Option<String>, bool, SortColumn, bool) {
    let st = STATE.lock();
    (st.type_filter.clone(), st.type_dropdown_open, st.sort_col, st.sort_asc)
}

pub fn set_type_filter(ext: Option<String>) {
    let mut st = STATE.lock();
    st.type_filter = ext;
    st.type_dropdown_open = false;
}

pub fn toggle_type_dropdown() {
    let mut st = STATE.lock();
    st.type_dropdown_open = !st.type_dropdown_open;
}

pub fn set_type_dropdown_open(open: bool) {
    let mut st = STATE.lock();
    st.type_dropdown_open = open;
}

pub fn dwg_modal_open() -> bool {
    STATE.lock().dwg_modal_open
}

pub fn set_dwg_modal_open(open: bool) {
    STATE.lock().dwg_modal_open = open;
}

pub fn dwg_download_state() -> DwgDownloadState {
    STATE.lock().dwg_download.clone()
}

pub fn tools_dir() -> PathBuf {
    app_data_dir().join("tools")
}

pub fn dwg2dxf_default_path() -> PathBuf {
    tools_dir().join("dwg2dxf.exe")
}

/// Checks if a DWG converter is configured or already downloaded; if not, starts auto-download once.
pub fn ensure_dwg_tool_checked() {
    let should_download = {
        let mut st = STATE.lock();
        if st.dwg_auto_checked {
            return;
        }
        st.dwg_auto_checked = true;
        if st.config.dwg_converter.as_ref().is_some_and(|p| p.exists()) {
            return;
        }
        let default_exe = dwg2dxf_default_path();
        if default_exe.exists() {
            st.config.dwg_converter = Some(default_exe.clone());
            save_config(&st.config);
            st.dwg_download = DwgDownloadState::Done(default_exe);
            return;
        }
        true
    };
    if should_download {
        start_dwg2dxf_download();
    }
}

pub fn start_dwg2dxf_download() {
    {
        let mut st = STATE.lock();
        if matches!(st.dwg_download, DwgDownloadState::Downloading { .. }) {
            return;
        }
        st.dwg_download = DwgDownloadState::Downloading {
            pct: 0,
            status: "Fetching LibreDWG release...".into(),
        };
    }
    std::thread::spawn(|| {
        if let Err(e) = download_dwg2dxf_impl() {
            STATE.lock().dwg_download = DwgDownloadState::Error(e);
        }
    });
}

fn download_dwg2dxf_impl() -> Result<(), String> {
    let api_url = "https://api.github.com/repos/LibreDWG/libredwg/releases/latest";
    let resp = ureq::get(api_url)
        .header("User-Agent", "RustyFiles-DocFetcher")
        .call()
        .map_err(|e| format!("GitHub API error: {e}"))?;
    let body = resp
        .into_body()
        .read_to_string()
        .map_err(|e| format!("Read JSON body error: {e}"))?;
    let json: serde_json::Value = serde_json::from_str(&body)
        .map_err(|e| format!("Invalid JSON: {e}"))?;
    let assets = json["assets"]
        .as_array()
        .ok_or_else(|| "No release assets found".to_string())?;
    let asset = assets
        .iter()
        .find(|a| {
            let name = a["name"].as_str().unwrap_or("");
            name.contains("win64") && name.ends_with(".zip")
        })
        .ok_or_else(|| "No Windows x64 zip asset found in latest LibreDWG release".to_string())?;
    let dl_url = asset["browser_download_url"]
        .as_str()
        .ok_or_else(|| "Missing download URL".to_string())?
        .to_string();
    let total_size = asset["size"].as_u64().unwrap_or(0);

    STATE.lock().dwg_download = DwgDownloadState::Downloading {
        pct: 5,
        status: "Downloading LibreDWG...".into(),
    };

    let dl_resp = ureq::get(&dl_url)
        .header("User-Agent", "RustyFiles-DocFetcher")
        .call()
        .map_err(|e| format!("Download failed: {e}"))?;

    let mut reader = dl_resp.into_body().into_reader();
    let mut buf = Vec::with_capacity(total_size as usize);
    let mut chunk = [0u8; 64 * 1024];
    loop {
        use std::io::Read;
        let n = reader.read(&mut chunk).map_err(|e| format!("Read error: {e}"))?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if total_size > 0 {
            let pct = ((buf.len() as u64 * 85) / total_size).min(85) as u8 + 5;
            STATE.lock().dwg_download = DwgDownloadState::Downloading {
                pct,
                status: format!("Downloading LibreDWG... {pct}%"),
            };
        }
    }

    STATE.lock().dwg_download = DwgDownloadState::Downloading {
        pct: 92,
        status: "Extracting dwg2dxf.exe...".into(),
    };

    let out_dir = tools_dir();
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("Create dir failed: {e}"))?;
    let tmp_zip = out_dir.join("libredwg_tmp.zip");
    std::fs::write(&tmp_zip, &buf).map_err(|e| format!("Write zip failed: {e}"))?;
    let status = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!(
                "Expand-Archive -Path '{}' -DestinationPath '{}' -Force",
                tmp_zip.display(),
                out_dir.display()
            ),
        ])
        .status()
        .map_err(|e| format!("Expand-Archive failed: {e}"))?;
    let _ = std::fs::remove_file(&tmp_zip);
    if !status.success() {
        return Err("Failed to extract LibreDWG zip".to_string());
    }

    let mut found_exe = None;
    fn find_dwg2dxf(dir: &std::path::Path) -> Option<PathBuf> {
        for entry in std::fs::read_dir(dir).ok()?.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if let Some(found) = find_dwg2dxf(&p) {
                    return Some(found);
                }
            } else if p.file_name().and_then(|s| s.to_str()).is_some_and(|n| n.eq_ignore_ascii_case("dwg2dxf.exe")) {
                return Some(p);
            }
        }
        None
    }
    if let Some(exe) = find_dwg2dxf(&out_dir) {
        let dest = out_dir.join("dwg2dxf.exe");
        if exe != dest {
            if let Some(parent) = exe.parent() {
                if let Ok(entries) = std::fs::read_dir(parent) {
                    for entry in entries.flatten() {
                        let p = entry.path();
                        if p.extension().and_then(|s| s.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("dll")) {
                            if let Some(fname) = p.file_name() {
                                let _ = std::fs::copy(&p, out_dir.join(fname));
                            }
                        }
                    }
                }
            }
            let _ = std::fs::copy(&exe, &dest);
        }
        found_exe = Some(dest);
    }

    let exe_path = found_exe.ok_or_else(|| "dwg2dxf.exe not found in archive".to_string())?;
    let mut st = STATE.lock();
    st.config.dwg_converter = Some(exe_path.clone());
    save_config(&st.config);
    st.dwg_download = DwgDownloadState::Done(exe_path);
    Ok(())
}

pub fn matches_size_filter(bytes: u64, filter: &str) -> bool {
    let s = filter.trim();
    if s.is_empty() {
        return true;
    }
    if let Some((a, b)) = s.split_once("..").or_else(|| s.split_once('-')) {
        let min = parse_size_bytes(a.trim());
        let max = parse_size_bytes(b.trim());
        return match (min, max) {
            (Some(lo), Some(hi)) => bytes >= lo && bytes <= hi,
            _ => true,
        };
    }
    let (op, rest) = if let Some(r) = s.strip_prefix(">=") {
        (">=", r.trim())
    } else if let Some(r) = s.strip_prefix("<=") {
        ("<=", r.trim())
    } else if let Some(r) = s.strip_prefix('>') {
        (">", r.trim())
    } else if let Some(r) = s.strip_prefix('<') {
        ("<", r.trim())
    } else if let Some(r) = s.strip_prefix('=') {
        ("=", r.trim())
    } else {
        (">=", s)
    };
    let Some(target) = parse_size_bytes(rest) else {
        return true;
    };
    match op {
        ">=" => bytes >= target,
        "<=" => bytes <= target,
        ">" => bytes > target,
        "<" => bytes < target,
        "=" => bytes == target,
        _ => true,
    }
}

fn parse_size_bytes(s: &str) -> Option<u64> {
    let lower = s.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    let (num_str, mult) = if let Some(n) = lower.strip_suffix("gb").or_else(|| lower.strip_suffix('g')) {
        (n.trim(), 1024.0 * 1024.0 * 1024.0)
    } else if let Some(n) = lower.strip_suffix("mb").or_else(|| lower.strip_suffix('m')) {
        (n.trim(), 1024.0 * 1024.0)
    } else if let Some(n) = lower.strip_suffix("kb").or_else(|| lower.strip_suffix('k')) {
        (n.trim(), 1024.0)
    } else if let Some(n) = lower.strip_suffix('b') {
        (n.trim(), 1.0)
    } else {
        (lower.as_str(), 1.0)
    };
    let val: f64 = num_str.parse().ok()?;
    if val < 0.0 {
        return None;
    }
    Some((val * mult) as u64)
}

pub fn toggle_sort(col: SortColumn) {
    let mut st = STATE.lock();
    if st.sort_col == col {
        st.sort_asc = !st.sort_asc;
    } else {
        st.sort_col = col;
        st.sort_asc = true;
    }
}

pub fn append_query_char(ch: &str) {
    let q = {
        let mut st = STATE.lock();
        st.last_query.push_str(ch);
        st.last_query.clone()
    };
    search(&q);
}

pub fn backspace_query() {
    let q = {
        let mut st = STATE.lock();
        st.last_query.pop();
        st.last_query.clone()
    };
    search(&q);
}

static CONTEXT_PATH: parking_lot::Mutex<Option<PathBuf>> = parking_lot::Mutex::new(None);
static INPUT_MENU_OPEN: parking_lot::Mutex<bool> = parking_lot::Mutex::new(false);
static INPUT_FOCUSED: parking_lot::Mutex<bool> = parking_lot::Mutex::new(false);

pub fn set_input_focused(focused: bool) {
    *INPUT_FOCUSED.lock() = focused;
}

pub fn input_focused() -> bool {
    *INPUT_FOCUSED.lock()
}

pub fn set_input_menu_open(open: bool) {
    *INPUT_MENU_OPEN.lock() = open;
}

pub fn input_menu_open() -> bool {
    *INPUT_MENU_OPEN.lock()
}
static PREVIEW_PATH: parking_lot::Mutex<Option<PathBuf>> = parking_lot::Mutex::new(None);
static WATCHER: LazyLock<Mutex<Option<(Vec<PathBuf>, notify::RecommendedWatcher)>>> =
    LazyLock::new(|| Mutex::new(None));

fn watcher_key() -> Vec<PathBuf> {
    let st = STATE.lock();
    if st.config.entire_pc {
        vec![PathBuf::from("::entire_pc::")]
    } else {
        st.config.folders.clone()
    }
}

fn is_ignored_watch_path(path: &Path) -> bool {
    if path.starts_with(index_dir()) {
        return true;
    }
    path.components().any(|component| {
        matches!(component, std::path::Component::Normal(name) if name.to_str().is_some_and(|s| {
            rf_docfetcher::indexer::EXCLUDED_DIRS.iter().any(|ex| ex.eq_ignore_ascii_case(s))
        }))
    })
}

/// Starts (or refreshes) the file watcher so changes under the current scope refresh the index.
pub fn ensure_watcher_started() {
    let key = watcher_key();
    let (entire_pc, folders) = {
        let st = STATE.lock();
        (st.config.entire_pc, st.config.folders.clone())
    };
    if key.is_empty() {
        if WATCHER.lock().take().is_some() {
            log::info!(target: LOG_TARGET, "watcher: stopped (no folders selected)");
        }
        return;
    }
    if WATCHER.lock().as_ref().is_some_and(|(current, _)| *current == key) {
        return;
    }
    let roots = if entire_pc { entire_pc_roots() } else { folders };
    let (tx, rx) = std::sync::mpsc::channel();
    let mut watcher = match notify::RecommendedWatcher::new(tx, notify::Config::default()) {
        Ok(w) => w,
        Err(e) => {
            log::warn!(target: LOG_TARGET, "watcher: cannot create watcher: {e}");
            return;
        }
    };
    use notify::Watcher as _;
    let mut watched = 0usize;
    for root in &roots {
        match watcher.watch(root, notify::RecursiveMode::Recursive) {
            Ok(()) => watched += 1,
            Err(e) => log::warn!(target: LOG_TARGET, "watcher: cannot watch {}: {e}", root.display()),
        }
    }
    log::info!(
        target: LOG_TARGET,
        "watcher: watching {watched} root(s): {:?}",
        roots
    );
    *WATCHER.lock() = Some((key, watcher));

    std::thread::spawn(move || {
        while let Ok(event) = rx.recv() {
            let Ok(event) = event else { continue };
            if !event.paths.iter().any(|p| !is_ignored_watch_path(p)) {
                continue;
            }
            // Coalesce bursts of events (copying a folder emits hundreds) into one refresh.
            let deadline = Instant::now() + std::time::Duration::from_millis(1500);
            while let Ok(next) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                let _ = next;
            }
            log::info!(target: LOG_TARGET, "watcher: change detected, refreshing index");
            start_indexing();
        }
    });
}

pub fn start_watcher() {
    ensure_watcher_started();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_config_defaults_to_entire_pc() {
        let cfg = DocFetcherConfig::default();
        assert!(cfg.entire_pc, "a fresh install should index the whole PC by default");
        assert!(cfg.folders.is_empty());
    }

    #[test]
    fn config_without_entire_pc_key_defaults_to_true() {
        let cfg: DocFetcherConfig = toml::from_str("folders = []\n").unwrap();
        assert!(cfg.entire_pc);
    }

    #[test]
    fn explicit_entire_pc_false_is_kept() {
        let cfg: DocFetcherConfig = toml::from_str("folders = []\nentire_pc = false\n").unwrap();
        assert!(!cfg.entire_pc);
    }

    #[test]
    fn watcher_ignores_excluded_directories() {
        let ignored = Path::new("root").join("Windows").join("System32").join("x.dll");
        let kept = Path::new("root").join("Users").join("doc.pdf");
        assert!(is_ignored_watch_path(&ignored));
        assert!(!is_ignored_watch_path(&kept));
    }

    #[test]
    fn entire_pc_roots_are_not_empty() {
        assert!(!entire_pc_roots().is_empty());
    }
}

pub fn set_preview_path(path: Option<PathBuf>) {
    *PREVIEW_PATH.lock() = path;
}

pub fn preview_path() -> Option<PathBuf> {
    PREVIEW_PATH.lock().clone()
}

pub fn preview_text(path: &Path) -> String {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let kind = rf_docfetcher::FileKind::from_extension(ext);
    let dwg = STATE.lock().config.dwg_converter.clone();
    let text = rf_docfetcher::parsers::extract_text(path, kind, dwg.as_deref());
    text.chars().take(12000).collect()
}

pub fn set_context_path(path: Option<PathBuf>) {
    *CONTEXT_PATH.lock() = path;
}

pub fn context_path() -> Option<PathBuf> {
    CONTEXT_PATH.lock().clone()
}

pub fn delete_file(path: &Path) {
    let _ = fs::remove_file(path);
}

pub fn open_parent_folder(path: &Path) {
    if let Some(parent) = path.parent() {
        let _ = std::process::Command::new("explorer")
            .arg(parent)
            .spawn();
    }
}


