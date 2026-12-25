//! Cross-pane operations for Device Sync dual-panel storage:
//! Cut/Copy/Paste (supports Local <-> Remote upload/download and same-pane),
//! Drag & Drop across panes, Properties dialog, and Share (copy path).

use std::path::{Path, PathBuf};

use gpui_kit::*;

use crate::prompt::{self, Button, Kind};
use crate::t;

use super::device_sync_info;
use super::device_sync_page::free_path;
use super::device_sync_runtime;
use super::device_sync_storage_model::{
    ClipOp, CrossPaneClip, DragItem, StoragePane, format_modified, type_label,
};
use super::view::ServicesView;

impl ServicesView {
    /// Copies or cuts the currently selected item in `pane`.
    pub(super) fn storage_clip_set(&mut self, pane: StoragePane, cut: bool, cx: &mut Context<Self>) {
        let ui = &mut self.device_sync_ui.storage;
        ui.active_pane = pane;
        let clip = match pane {
            StoragePane::Local => {
                let Some(name) = ui.local_selected.clone() else { return };
                if ui.local_dir.as_os_str().is_empty() {
                    return;
                }
                let is_dir = ui.local_entries.iter().any(|e| e.name == name && e.dir);
                CrossPaneClip {
                    pane,
                    base: ui.local_dir.display().to_string(),
                    name,
                    is_dir,
                    op: if cut { ClipOp::Cut } else { ClipOp::Copy },
                }
            }
            StoragePane::Remote => {
                let Some(name) = ui.remote_selected.clone() else { return };
                if ui.at_roots || ui.path.is_empty() {
                    return;
                }
                let is_dir = ui.entries.iter().any(|e| e.name == name && e.dir);
                CrossPaneClip {
                    pane,
                    base: ui.path.clone(),
                    name,
                    is_dir,
                    op: if cut { ClipOp::Cut } else { ClipOp::Copy },
                }
            }
        };
        let label = if cut { "Cut" } else { "Copied" };
        ui.note = Some(format!("{label}: {}", clip.name));
        ui.clip = Some(clip);
        cx.notify();
    }

    /// Pastes the clipboard item into `dest_pane`, uploading/downloading across
    /// panes when source and destination differ.
    pub(super) fn storage_clip_paste(&mut self, dest_pane: StoragePane, cx: &mut Context<Self>) {
        let Some(clip) = self.device_sync_ui.storage.clip.clone() else { return };
        self.device_sync_ui.storage.active_pane = dest_pane;
        let moving = clip.op == ClipOp::Cut;
        match (clip.pane, dest_pane) {
            (StoragePane::Local, StoragePane::Remote) => {
                let src = PathBuf::from(&clip.base).join(&clip.name);
                let remote_dir = self.device_sync_ui.storage.path.clone();
                if self.device_sync_ui.storage.at_roots || remote_dir.is_empty() {
                    return;
                }
                let target = self.device_sync_ui.selected.clone().unwrap_or_default();
                let runtime = self.device_sync.clone();
                let name = clip.name.clone();
                self.run_ds(
                    cx,
                    move || {
                        upload_tree(&runtime, &target, &src, &remote_dir)?;
                        if moving {
                            remove_local(&src)?;
                        }
                        Ok(())
                    },
                    move |v, _, cx| {
                        v.device_sync_ui.storage.note = Some(format!("Uploaded {name}"));
                        if moving {
                            v.device_sync_ui.storage.clip = None;
                        }
                        v.storage_local_load(cx);
                        v.storage_remote_refresh(cx);
                    },
                );
            }
            (StoragePane::Remote, StoragePane::Local) => {
                let local_dir = self.device_sync_ui.storage.local_dir.clone();
                if local_dir.as_os_str().is_empty() {
                    return;
                }
                let target = self.device_sync_ui.selected.clone().unwrap_or_default();
                let remote = device_sync_runtime::join_path(&clip.base, &clip.name);
                let local = if clip.is_dir {
                    local_dir.join(&clip.name)
                } else {
                    free_path(&local_dir, &clip.name)
                };
                let runtime = self.device_sync.clone();
                let is_dir = clip.is_dir;
                let name = clip.name.clone();
                self.run_ds(
                    cx,
                    move || {
                        download_tree(&runtime, &target, &remote, &local, is_dir)?;
                        if moving {
                            runtime.delete(&target, &remote)?;
                        }
                        Ok(())
                    },
                    move |v, _, cx| {
                        v.device_sync_ui.storage.note = Some(format!("Downloaded {name}"));
                        if moving {
                            v.device_sync_ui.storage.clip = None;
                        }
                        v.storage_local_load(cx);
                        v.storage_remote_refresh(cx);
                    },
                );
            }
            (StoragePane::Local, StoragePane::Local) => {
                let dest_dir = self.device_sync_ui.storage.local_dir.clone();
                if dest_dir.as_os_str().is_empty() {
                    return;
                }
                let src = PathBuf::from(&clip.base).join(&clip.name);
                let dst = if moving {
                    dest_dir.join(&clip.name)
                } else {
                    free_path(&dest_dir, &clip.name)
                };
                self.run_ds(
                    cx,
                    move || {
                        if moving {
                            std::fs::rename(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))
                        } else {
                            copy_local_tree(&src, &dst)
                        }
                    },
                    move |v, _, cx| {
                        if moving {
                            v.device_sync_ui.storage.clip = None;
                        }
                        v.storage_local_load(cx);
                    },
                );
            }
            (StoragePane::Remote, StoragePane::Remote) => {
                if !moving {
                    self.device_sync_ui.storage.note = Some("Remote copy in same pane is not supported yet.".to_string());
                    cx.notify();
                    return;
                }
                let target = self.device_sync_ui.selected.clone().unwrap_or_default();
                let from = device_sync_runtime::join_path(&clip.base, &clip.name);
                let to = device_sync_runtime::join_path(&self.device_sync_ui.storage.path, &clip.name);
                let runtime = self.device_sync.clone();
                self.run_ds(
                    cx,
                    move || runtime.rename(&target, &from, &to),
                    |v, _, cx| {
                        v.device_sync_ui.storage.clip = None;
                        v.storage_remote_refresh(cx);
                    },
                );
            }
        }
    }

    /// Handles a drag-and-drop item released over `dest_pane` (copies between panes).
    pub(super) fn storage_drop(&mut self, item: DragItem, dest_pane: StoragePane, cx: &mut Context<Self>) {
        if item.pane == dest_pane {
            return;
        }
        match item.pane {
            StoragePane::Local => {
                self.device_sync_ui.storage.local_selected = Some(item.name);
                self.storage_upload(false, cx);
            }
            StoragePane::Remote => {
                self.device_sync_ui.storage.remote_selected = Some(item.name);
                self.storage_download(false, cx);
            }
        }
    }

    /// Copies the selected item's full path to the system clipboard.
    pub(super) fn storage_share_selected(&mut self, pane: StoragePane, cx: &mut Context<Self>) {
        let ui = &mut self.device_sync_ui.storage;
        let text = match pane {
            StoragePane::Local => ui
                .local_selected
                .as_ref()
                .map(|n| ui.local_dir.join(n).display().to_string()),
            StoragePane::Remote => ui
                .remote_selected
                .as_ref()
                .map(|n| device_sync_runtime::join_path(&ui.path, n)),
        };
        if let Some(path) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
            ui.note = Some(format!("Copied path: {path}"));
            cx.notify();
        }
    }

    /// Opens a properties dialog for the selected item in `pane`.
    pub(super) fn storage_properties(&mut self, pane: StoragePane, window: &mut Window, cx: &mut Context<Self>) {
        let ui = &self.device_sync_ui.storage;
        let (title, body) = match pane {
            StoragePane::Local => {
                let Some(name) = ui.local_selected.clone() else { return };
                let Some(e) = ui.local_entries.iter().find(|x| x.name == name) else { return };
                let path = ui.local_dir.join(&e.name).display().to_string();
                (
                    e.name.clone(),
                    format!(
                        "Type: {}\nSize: {}\nModified: {}\nLocation: {}",
                        type_label(e.dir, &e.name),
                        if e.dir { "—".to_string() } else { device_sync_info::size_text(e.size) },
                        format_modified(e.modified),
                        path
                    ),
                )
            }
            StoragePane::Remote => {
                let Some(name) = ui.remote_selected.clone() else { return };
                let Some(e) = ui.entries.iter().find(|x| x.name == name) else { return };
                let path = device_sync_runtime::join_path(&ui.path, &e.name);
                (
                    e.name.clone(),
                    format!(
                        "Type: {}\nSize: {}\nModified: {}\nRemote path: {}",
                        type_label(e.dir, &e.name),
                        if e.dir { "—".to_string() } else { device_sync_info::size_text(e.size) },
                        format_modified(Some(e.modified)),
                        path
                    ),
                )
            }
        };
        prompt::show(
            &title,
            Some(body),
            None,
            vec![Button::new(t!("Tamam"), Kind::Primary, |_, _, _| Ok(()))],
            window,
            cx,
        );
    }
}

fn upload_tree(runtime: &device_sync_runtime::DeviceSyncRuntime, target: &str, local: &Path, remote_dir: &str) -> Result<(), String> {
    let name = local
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| format!("{}: no name", local.display()))?;
    let remote = device_sync_runtime::join_path(remote_dir, &name);
    if local.is_dir() {
        runtime.mkdir(target, &remote)?;
        let read = std::fs::read_dir(local).map_err(|e| format!("{}: {e}", local.display()))?;
        for item in read.flatten() {
            upload_tree(runtime, target, &item.path(), &remote)?;
        }
        Ok(())
    } else {
        let size = std::fs::metadata(local).map(|m| m.len()).unwrap_or(0);
        let id = super::device_sync_transfers::start_transfer(name, size, Some(local.to_path_buf()));
        let res = runtime.write_file(target, &remote, local);
        let status = if res.is_ok() {
            super::device_sync_transfers::TransferStatus::Done
        } else {
            super::device_sync_transfers::TransferStatus::Error
        };
        super::device_sync_transfers::update_transfer(id, size, 0, status);
        res
    }
}

fn download_tree(runtime: &device_sync_runtime::DeviceSyncRuntime, target: &str, remote: &str, local: &Path, is_dir: bool) -> Result<(), String> {
    if !is_dir {
        let name = local.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| remote.to_string());
        let id = super::device_sync_transfers::start_transfer(name, 0, Some(local.to_path_buf()));
        let res = runtime.read_to_file(target, remote, local);
        let size = std::fs::metadata(local).map(|m| m.len()).unwrap_or(0);
        let status = if res.is_ok() {
            super::device_sync_transfers::TransferStatus::Done
        } else {
            super::device_sync_transfers::TransferStatus::Error
        };
        super::device_sync_transfers::update_transfer(id, size, 0, status);
        return res.map(|_| ());
    }
    std::fs::create_dir_all(local).map_err(|e| format!("{}: {e}", local.display()))?;
    for entry in runtime.list(target, remote)? {
        let child = device_sync_runtime::join_path(remote, &entry.name);
        download_tree(runtime, target, &child, &local.join(&entry.name), entry.dir)?;
    }
    Ok(())
}

fn copy_local_tree(src: &Path, dst: &Path) -> Result<(), String> {
    if src.is_dir() {
        std::fs::create_dir_all(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        let read = std::fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))?;
        for item in read.flatten() {
            copy_local_tree(&item.path(), &dst.join(item.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(src, dst)
            .map(|_| ())
            .map_err(|e| format!("{}: {e}", src.display()))
    }
}

fn remove_local(path: &Path) -> Result<(), String> {
    let r = if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    r.map_err(|e| format!("{}: {e}", path.display()))
}

