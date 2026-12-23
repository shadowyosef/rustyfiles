//! The storage pane's actions: opening both sides, moving between folders,
//! and every file operation between the local and the remote side. Each disk
//! or network call runs on the background executor; the page only keeps what
//! the user sees.

use std::path::{Path, PathBuf};

use gpui_kit::*;

use crate::prompt::{self, Button, Kind};
use crate::t;

use super::device_sync_page::free_path;
use super::device_sync_runtime;
use super::device_sync_storage::list_local;
use super::view::ServicesView;

impl ServicesView {
    /// Opens the storage pane on the selected device: the local folder (the
    /// Downloads one first) and the device's roots.
    pub(super) fn storage_open(&mut self, cx: &mut Context<Self>) {
        let target = self.device_sync_ui.selected.clone().unwrap_or_default();
        self.device_sync_ui.storage.target = Some(target);
        if self.device_sync_ui.storage.local_dir.as_os_str().is_empty() {
            self.device_sync_ui.storage.local_dir = start_dir();
        }
        self.storage_local_load(cx);
        self.storage_remote_roots(cx);
    }

    // ---- the local side ----

    pub(super) fn storage_local_load(&mut self, cx: &mut Context<Self>) {
        let dir = self.device_sync_ui.storage.local_dir.clone();
        self.run_ds(cx, move || list_local(&dir), |v, entries, _cx| {
            v.device_sync_ui.storage.local_entries = entries;
        });
    }

    pub(super) fn storage_local_enter(&mut self, name: String, cx: &mut Context<Self>) {
        self.device_sync_ui.storage.local_dir = self.device_sync_ui.storage.local_dir.join(name);
        self.device_sync_ui.storage.local_selected = None;
        self.storage_local_load(cx);
    }

    pub(super) fn storage_local_up(&mut self, cx: &mut Context<Self>) {
        let Some(parent) = self.device_sync_ui.storage.local_dir.parent().map(std::path::Path::to_path_buf) else { return };
        self.device_sync_ui.storage.local_dir = parent;
        self.device_sync_ui.storage.local_selected = None;
        self.storage_local_load(cx);
    }

    pub(super) fn storage_local_select(&mut self, name: String, cx: &mut Context<Self>) {
        self.device_sync_ui.storage.local_selected = Some(name);
        cx.notify();
    }

    pub(super) fn storage_local_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.storage_name_prompt(t!("New folder"), String::new(), window, cx, |v, name, cx| {
            let dir = v.device_sync_ui.storage.local_dir.clone();
            let path = dir.join(&name);
            v.run_ds(
                cx,
                move || std::fs::create_dir(&path).map_err(|error| format!("{}: {error}", path.display())),
                |v, _, cx| v.storage_local_load(cx),
            );
        });
    }

    pub(super) fn storage_local_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(from) = self.device_sync_ui.storage.local_selected.clone() else { return };
        self.storage_name_prompt(t!("Rename"), from.clone(), window, cx, move |v, name, cx| {
            let dir = v.device_sync_ui.storage.local_dir.clone();
            let (source, target) = (dir.join(&from), dir.join(&name));
            v.run_ds(
                cx,
                move || std::fs::rename(&source, &target).map_err(|error| format!("{}: {error}", source.display())),
                move |v, _, cx| {
                    v.device_sync_ui.storage.local_selected = Some(name.clone());
                    v.storage_local_load(cx);
                },
            );
        });
    }

    pub(super) fn storage_local_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.device_sync_ui.storage.local_selected.clone() else { return };
        let path = self.device_sync_ui.storage.local_dir.join(&name);
        let is_dir = self.device_sync_ui.storage.local_entries.iter().any(|entry| entry.name == name && entry.dir);
        let answer = prompt::ask(t!("Delete permanently?"), path.display().to_string(), window, cx);
        cx.spawn(async move |this, cx| {
            if !answer.await.unwrap_or(false) {
                return;
            }
            let removed = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    if is_dir {
                        std::fs::remove_dir_all(&removed)
                    } else {
                        std::fs::remove_file(&removed)
                    }
                    .map_err(|error| format!("{}: {error}", removed.display()))
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                match result {
                    Ok(()) => v.device_sync_ui.storage.local_selected = None,
                    Err(error) => v.error = Some(error),
                }
                v.storage_local_load(cx);
                cx.notify();
            });
        })
        .detach();
    }

    // ---- the remote side ----

    pub(super) fn storage_remote_roots(&mut self, cx: &mut Context<Self>) {
        let target = self.device_sync_ui.selected.clone().unwrap_or_default();
        let runtime = self.device_sync.clone();
        self.device_sync_ui.storage.at_roots = true;
        self.device_sync_ui.storage.path.clear();
        self.device_sync_ui.storage.remote_selected = None;
        self.device_sync_ui.storage.loading = true;
        self.run_ds(cx, move || runtime.roots(&target), |v, roots, _cx| {
            v.device_sync_ui.storage.loading = false;
            v.device_sync_ui.storage.roots = roots;
        });
    }

    pub(super) fn storage_remote_enter(&mut self, name: String, cx: &mut Context<Self>) {
        let path = if self.device_sync_ui.storage.at_roots {
            self.device_sync_ui.storage.at_roots = false;
            name
        } else {
            device_sync_runtime::join_path(&self.device_sync_ui.storage.path, &name)
        };
        self.device_sync_ui.storage.path = path;
        self.device_sync_ui.storage.remote_selected = None;
        self.storage_remote_list(cx);
    }

    pub(super) fn storage_remote_up(&mut self, cx: &mut Context<Self>) {
        let path = self.device_sync_ui.storage.path.clone();
        match path.rsplit_once('/') {
            Some((parent, _)) if !parent.is_empty() => {
                self.device_sync_ui.storage.path = parent.to_string();
                self.storage_remote_list(cx);
            }
            _ => self.storage_remote_roots(cx),
        }
    }

    pub(super) fn storage_remote_go(&mut self, path: String, cx: &mut Context<Self>) {
        if path.is_empty() {
            self.storage_remote_roots(cx);
            return;
        }
        self.device_sync_ui.storage.at_roots = false;
        self.device_sync_ui.storage.path = path;
        self.storage_remote_list(cx);
    }

    pub(super) fn storage_remote_refresh(&mut self, cx: &mut Context<Self>) {
        if self.device_sync_ui.storage.at_roots {
            self.storage_remote_roots(cx);
        } else {
            self.storage_remote_list(cx);
        }
    }

    fn storage_remote_list(&mut self, cx: &mut Context<Self>) {
        let target = self.device_sync_ui.selected.clone().unwrap_or_default();
        let path = self.device_sync_ui.storage.path.clone();
        let runtime = self.device_sync.clone();
        self.device_sync_ui.storage.loading = true;
        self.run_ds(cx, move || runtime.list(&target, &path), |v, entries, _cx| {
            v.device_sync_ui.storage.loading = false;
            v.device_sync_ui.storage.entries = entries;
        });
    }

    pub(super) fn storage_remote_select(&mut self, name: String, cx: &mut Context<Self>) {
        self.device_sync_ui.storage.remote_selected = Some(name);
        cx.notify();
    }

    pub(super) fn storage_remote_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.device_sync_ui.storage.at_roots || self.device_sync_ui.storage.path.is_empty() {
            return;
        }
        self.storage_name_prompt(t!("New folder"), String::new(), window, cx, |v, name, cx| {
            let target = v.device_sync_ui.selected.clone().unwrap_or_default();
            let path = device_sync_runtime::join_path(&v.device_sync_ui.storage.path, &name);
            let runtime = v.device_sync.clone();
            v.run_ds(cx, move || runtime.mkdir(&target, &path), |v, _, cx| v.storage_remote_list(cx));
        });
    }

    pub(super) fn storage_remote_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(from) = self.device_sync_ui.storage.remote_selected.clone() else { return };
        self.storage_name_prompt(t!("Rename"), from.clone(), window, cx, move |v, name, cx| {
            let target = v.device_sync_ui.selected.clone().unwrap_or_default();
            let folder = v.device_sync_ui.storage.path.clone();
            let (source, to) = (device_sync_runtime::join_path(&folder, &from), device_sync_runtime::join_path(&folder, &name));
            let runtime = v.device_sync.clone();
            v.run_ds(cx, move || runtime.rename(&target, &source, &to), move |v, _, cx| {
                v.device_sync_ui.storage.remote_selected = Some(name.clone());
                v.storage_remote_list(cx);
            });
        });
    }

    pub(super) fn storage_remote_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.device_sync_ui.storage.remote_selected.clone() else { return };
        let target = self.device_sync_ui.selected.clone().unwrap_or_default();
        let path = device_sync_runtime::join_path(&self.device_sync_ui.storage.path, &name);
        let answer = prompt::ask(t!("Delete permanently?"), path.clone(), window, cx);
        cx.spawn(async move |this, cx| {
            if !answer.await.unwrap_or(false) {
                return;
            }
            let runtime = this.update(cx, |v, _| v.device_sync.clone()).ok();
            let Some(runtime) = runtime else { return };
            let removed = path.clone();
            let result = cx.background_executor().spawn(async move { runtime.delete(&target, &removed) }).await;
            let _ = this.update(cx, |v, cx| {
                match result {
                    Ok(()) => v.device_sync_ui.storage.remote_selected = None,
                    Err(error) => v.error = Some(error),
                }
                v.storage_remote_list(cx);
                cx.notify();
            });
        })
        .detach();
    }

    // ---- between the two sides ----

    /// Sends the picked local file or folder into the remote folder (and,
    /// moving, takes it off this disk).
    pub(super) fn storage_upload(&mut self, moving: bool, cx: &mut Context<Self>) {
        let (Some(name), false) = (self.device_sync_ui.storage.local_selected.clone(), self.device_sync_ui.storage.at_roots) else { return };
        if self.device_sync_ui.storage.path.is_empty() {
            return;
        }
        let target = self.device_sync_ui.selected.clone().unwrap_or_default();
        let local = self.device_sync_ui.storage.local_dir.join(&name);
        let folder = self.device_sync_ui.storage.path.clone();
        let runtime = self.device_sync.clone();
        let sent = name.clone();
        self.run_ds(
            cx,
            move || {
                upload_tree(&runtime, &target, &local, &folder)?;
                if moving {
                    remove_local(&local)?;
                }
                Ok(())
            },
            move |v, _, cx| {
                v.device_sync_ui.storage.note = Some(format!("{} {sent}", t!("Uploaded")));
                v.device_sync_ui.storage.local_selected = None;
                v.storage_local_load(cx);
                v.storage_remote_list(cx);
            },
        );
    }

    /// Brings the picked remote file or folder into the local folder (and,
    /// moving, deletes it on the device when it allows writes).
    pub(super) fn storage_download(&mut self, moving: bool, cx: &mut Context<Self>) {
        let Some(name) = self.device_sync_ui.storage.remote_selected.clone() else { return };
        let is_dir = self.device_sync_ui.storage.entries.iter().any(|entry| entry.name == name && entry.dir);
        let target = self.device_sync_ui.selected.clone().unwrap_or_default();
        let remote = device_sync_runtime::join_path(&self.device_sync_ui.storage.path, &name);
        let local_dir = self.device_sync_ui.storage.local_dir.clone();
        let local = if is_dir { local_dir.join(&name) } else { free_path(&local_dir, &name) };
        let runtime = self.device_sync.clone();
        let kept = local.clone();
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
                v.device_sync_ui.storage.note = Some(t!("Downloaded to {path}").replace("{path}", &kept.display().to_string()));
                v.device_sync_ui.storage.remote_selected = None;
                v.storage_local_load(cx);
                v.storage_remote_list(cx);
            },
        );
    }

    /// Asks for a name (a new folder's, a rename's) and hands it to `done`.
    fn storage_name_prompt(
        &mut self,
        title: &'static str,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl Fn(&mut Self, String, &mut Context<Self>) + 'static,
    ) {
        let me = cx.entity().downgrade();
        let done = std::rc::Rc::new(done);
        prompt::show(
            title,
            None,
            Some((initial, String::new())),
            vec![
                Button::new(t!("Tamam"), Kind::Primary, move |text, _, cx| {
                    let name = text.unwrap_or_default().trim().to_string();
                    if name.is_empty() {
                        return Err(t!("A name is needed").to_string());
                    }
                    let done = done.clone();
                    let _ = me.update(cx, |v, cx| done(v, name, cx));
                    Ok(())
                }),
                Button::cancel(),
            ],
            window,
            cx,
        );
    }
}

/// Uploads one local file or folder (and everything in it) under `remote_dir`.
fn upload_tree(runtime: &device_sync_runtime::DeviceSyncRuntime, target: &str, local: &Path, remote_dir: &str) -> Result<(), String> {
    let name = local
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| format!("{}: no name", local.display()))?;
    let remote = device_sync_runtime::join_path(remote_dir, &name);
    if local.is_dir() {
        runtime.mkdir(target, &remote)?;
        let read = std::fs::read_dir(local).map_err(|error| format!("{}: {error}", local.display()))?;
        for item in read.flatten() {
            upload_tree(runtime, target, &item.path(), &remote)?;
        }
        Ok(())
    } else {
        runtime.write_file(target, &remote, local)
    }
}

/// Downloads one remote file or folder (and everything in it) under `local`.
fn download_tree(runtime: &device_sync_runtime::DeviceSyncRuntime, target: &str, remote: &str, local: &Path, is_dir: bool) -> Result<(), String> {
    if !is_dir {
        runtime.read_to_file(target, remote, local)?;
        return Ok(());
    }
    std::fs::create_dir_all(local).map_err(|error| format!("{}: {error}", local.display()))?;
    for entry in runtime.list(target, remote)? {
        let child = device_sync_runtime::join_path(remote, &entry.name);
        download_tree(runtime, target, &child, &local.join(&entry.name), entry.dir)?;
    }
    Ok(())
}

/// Deletes one local file or folder.
fn remove_local(path: &Path) -> Result<(), String> {
    let result = if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    result.map_err(|error| format!("{}: {error}", path.display()))
}

/// The local folder a storage pane starts in.
pub(super) fn start_dir() -> PathBuf {
    dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default()
}
