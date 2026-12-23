//! Device Sync storage: one dual pane, this PC on the left and the other
//! device on the right, with the file operations between them. The local side
//! is the disk here; the remote side is the device's shared roots through the
//! runtime's open connection. Both sides only hold view state: the runtime
//! does the network work (see `device_sync_storage_ops`).

use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rf_device_sync::{Entry, Root};

use crate::t;
use crate::theme::{self, Palette};

use super::device_sync_info;
use super::device_sync_page::card;
use super::view::ServicesView;
use super::widgets;

/// One row of the local side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalEntry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
}

/// The dual pane's state: each side's folder, rows and selection.
#[derive(Default)]
pub struct StorageUi {
    /// The device this pane pair browses.
    pub target: Option<String>,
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
}

/// Lists one local folder, folders first (blocking: callers run it off the
/// interface thread).
pub fn list_local(dir: &Path) -> Result<Vec<LocalEntry>, String> {
    let read = std::fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let mut entries = Vec::new();
    for item in read.flatten() {
        let Ok(meta) = item.metadata() else { continue };
        entries.push(LocalEntry {
            name: item.file_name().to_string_lossy().into_owned(),
            dir: meta.is_dir(),
            size: if meta.is_dir() { 0 } else { meta.len() },
        });
    }
    entries.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(entries)
}

pub fn render(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let target = view.device_sync_ui.selected.clone().unwrap_or_default();
    let device_name = view.device_sync_ui.target_name(&target);
    let local_dir = view.device_sync_ui.storage.local_dir.clone();
    let local_entries = view.device_sync_ui.storage.local_entries.clone();
    let local_selected = view.device_sync_ui.storage.local_selected.clone();
    let at_roots = view.device_sync_ui.storage.at_roots;
    let remote_path = view.device_sync_ui.storage.path.clone();
    let roots = view.device_sync_ui.storage.roots.clone();
    let entries = view.device_sync_ui.storage.entries.clone();
    let remote_selected = view.device_sync_ui.storage.remote_selected.clone();
    let loading = view.device_sync_ui.storage.loading;
    let note = view.device_sync_ui.storage.note.clone();
    let connected = view.device_sync.is_connected(&target);

    // What the middle column can do with the two selections.
    let local_picked = local_selected.as_ref().is_some_and(|name| local_entries.iter().any(|entry| &entry.name == name));
    let remote_picked = remote_selected.as_ref().is_some_and(|name| entries.iter().any(|entry| &entry.name == name));
    let remote_here = !at_roots && !remote_path.is_empty();

    let up_local = local_dir.parent().map(Path::to_path_buf);
    let local_head = h_flex()
        .gap_1()
        .items_center()
        .child(Icon::new(L::Monitor).size(px(14.)).flex_shrink_0().text_color(p.accent))
        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(t!("This PC")))
        .child(div().flex_1())
        .child(
            widgets::icon_button("st-local-up", L::ArrowUp, "Up one level", p)
                .when(up_local.is_none(), |button| button.opacity(0.4))
                .on_click(cx.listener(|v, _, _, cx| v.storage_local_up(cx))),
        )
        .child(widgets::icon_button("st-local-refresh", L::RefreshCw, "Refresh", p).on_click(cx.listener(|v, _, _, cx| v.storage_local_load(cx))))
        .child(widgets::icon_button("st-local-new", L::FolderPlus, "New folder", p).on_click(cx.listener(|v, _, window, cx| {
            v.storage_local_new_folder(window, cx)
        })))
        .child(
            widgets::icon_button("st-local-rename", L::Pencil, "Rename", p)
                .when(local_selected.is_none(), |button| button.opacity(0.4))
                .on_click(cx.listener(|v, _, window, cx| v.storage_local_rename(window, cx))),
        )
        .child(
            widgets::icon_button("st-local-delete", L::Trash, "Delete", p)
                .when(local_selected.is_none(), |button| button.opacity(0.4))
                .on_click(cx.listener(|v, _, window, cx| v.storage_local_delete(window, cx))),
        );

    let mut local_rows = v_flex().gap_0p5();
    if local_entries.is_empty() {
        local_rows = local_rows.child(widgets::empty_state(t!("This folder is empty."), p));
    }
    for (i, entry) in local_entries.iter().enumerate() {
        let is_dir = entry.dir;
        let name = entry.name.clone();
        let picked = name.clone();
        let selected = local_selected.as_deref() == Some(name.as_str());
        let note = (!is_dir).then(|| device_sync_info::size_text(entry.size));
        local_rows = local_rows.child(
            file_row(("st-local", i), if is_dir { L::Folder } else { L::FileText }, name, note, selected, p).on_click(
                cx.listener(move |v, ev: &ClickEvent, _, cx| {
                    v.storage_local_select(picked.clone(), cx);
                    // A folder opens on the second press, as in the app's browser.
                    if is_dir && ev.click_count() >= 2 {
                        v.storage_local_enter(picked.clone(), cx);
                    }
                }),
            ),
        );
    }
    let local_panel = v_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(local_head)
        .child(div().text_xs().text_color(p.text_tertiary).truncate().child(local_dir.display().to_string()))
        .child(local_rows);

    let can_upload = connected && remote_here && local_picked;
    let can_download = connected && remote_picked;
    let middle = v_flex()
        .gap_1()
        .items_center()
        .child(
            widgets::button("st-upload", t!("Upload"), false, p)
                .when(!can_upload, |button| button.opacity(0.4))
                .on_click(cx.listener(|v, _, _, cx| v.storage_upload(false, cx))),
        )
        .child(
            widgets::button("st-upload-move", t!("Move here"), false, p)
                .when(!can_upload, |button| button.opacity(0.4))
                .on_click(cx.listener(|v, _, _, cx| v.storage_upload(true, cx))),
        )
        .child(
            widgets::button("st-download", t!("Download"), false, p)
                .when(!can_download, |button| button.opacity(0.4))
                .on_click(cx.listener(|v, _, _, cx| v.storage_download(false, cx))),
        )
        .child(
            widgets::button("st-download-move", t!("Move here"), false, p)
                .when(!can_download, |button| button.opacity(0.4))
                .on_click(cx.listener(|v, _, _, cx| v.storage_download(true, cx))),
        );

    let mut crumbs = h_flex().gap_1().items_center().child(crumb("st-crumb-all", t!("All").to_string(), p, cx, String::new()));
    let mut so_far = String::new();
    for (i, part) in remote_path.split('/').filter(|part| !part.is_empty()).enumerate() {
        so_far = super::device_sync_runtime::join_path(&so_far, part);
        crumbs = crumbs.child(div().text_xs().text_color(p.text_tertiary).child("/"));
        crumbs = crumbs.child(crumb(("st-crumb", i), part.to_string(), p, cx, so_far.clone()));
    }
    let remote_head = h_flex()
        .gap_1()
        .items_center()
        .child(Icon::new(L::HardDrive).size(px(14.)).flex_shrink_0().text_color(p.accent))
        .child(div().text_sm().font_weight(FontWeight::MEDIUM).truncate().child(device_name))
        .child(div().flex_1())
        .child(widgets::icon_button("st-remote-up", L::ArrowUp, "Up one level", p).on_click(cx.listener(|v, _, _, cx| v.storage_remote_up(cx))))
        .child(
            widgets::icon_button("st-remote-refresh", L::RefreshCw, "Refresh", p)
                .on_click(cx.listener(|v, _, _, cx| v.storage_remote_refresh(cx))),
        )
        .child(
            widgets::icon_button("st-remote-new", L::FolderPlus, "New folder", p)
                .when(!connected || at_roots, |button| button.opacity(0.4))
                .on_click(cx.listener(|v, _, window, cx| v.storage_remote_new_folder(window, cx))),
        )
        .child(
            widgets::icon_button("st-remote-rename", L::Pencil, "Rename", p)
                .when(remote_selected.is_none(), |button| button.opacity(0.4))
                .on_click(cx.listener(|v, _, window, cx| v.storage_remote_rename(window, cx))),
        )
        .child(
            widgets::icon_button("st-remote-delete", L::Trash, "Delete", p)
                .when(remote_selected.is_none(), |button| button.opacity(0.4))
                .on_click(cx.listener(|v, _, window, cx| v.storage_remote_delete(window, cx))),
        );

    let mut remote_rows = v_flex().gap_0p5();
    if loading {
        remote_rows = remote_rows.child(div().px_3().py_2().text_xs().text_color(p.text_secondary).child(t!("Loading...")));
    } else if at_roots {
        if roots.is_empty() {
            remote_rows = remote_rows.child(widgets::empty_state(t!("This device shares no folder."), p));
        }
        for (i, root) in roots.into_iter().enumerate() {
            let label = root.label.clone();
            remote_rows = remote_rows.child(
                file_row(("st-remote-root", i), L::Folder, root.label, Some(root.path), false, p)
                    .on_click(cx.listener(move |v, _, _, cx| v.storage_remote_enter(label.clone(), cx))),
            );
        }
    } else {
        if entries.is_empty() {
            remote_rows = remote_rows.child(widgets::empty_state(t!("This folder is empty."), p));
        }
        for (i, entry) in entries.iter().enumerate() {
            let is_dir = entry.dir;
            let name = entry.name.clone();
            let picked = name.clone();
            let selected = remote_selected.as_deref() == Some(name.as_str());
            let note = (!is_dir).then(|| device_sync_info::size_text(entry.size));
            remote_rows = remote_rows.child(
                file_row(("st-remote", i), if is_dir { L::Folder } else { L::FileText }, name, note, selected, p).on_click(
                    cx.listener(move |v, ev: &ClickEvent, _, cx| {
                        v.storage_remote_select(picked.clone(), cx);
                        if ev.click_count() >= 2 {
                            if is_dir {
                                v.storage_remote_enter(picked.clone(), cx);
                            } else {
                                v.storage_download(false, cx);
                            }
                        }
                    }),
                ),
            );
        }
    }
    let remote_panel = v_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(remote_head)
        .child(crumbs)
        .child(remote_rows);

    let mut body = v_flex().gap_2().child(h_flex().gap_2().items_start().child(local_panel).child(middle).child(remote_panel));
    if let Some(note) = note {
        body = body.child(div().text_xs().text_color(p.text_secondary).child(note));
    }
    let end = widgets::icon_button("st-close", L::X, "Close", p).on_click(cx.listener(|v, _, _, cx| v.device_sync_close(cx)));
    card(L::Folder, t!("Storage").to_string(), Some(end.into_any_element()), body.into_any_element(), p)
}

/// One file row of either side: an icon, the name, a size, and the selected fill.
fn file_row(id: impl Into<ElementId>, icon: L, name: String, note: Option<String>, selected: bool, p: &Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(28.))
        .px_2()
        .gap_2()
        .items_center()
        .rounded(theme::RADIUS_SM)
        .text_xs()
        .cursor_pointer()
        .when(selected, |row| row.bg(p.selection))
        .hover(|row| row.bg(p.hover))
        .child(Icon::new(icon).size(px(13.)).flex_shrink_0().text_color(p.text_secondary))
        .child(div().flex_1().min_w_0().truncate().child(name))
        .when_some(note, |row, note| row.child(div().flex_shrink_0().text_color(p.text_tertiary).child(note)))
}

fn crumb(id: impl Into<ElementId>, label: String, p: &Palette, cx: &mut Context<ServicesView>, target: String) -> Stateful<Div> {
    div()
        .id(id)
        .px_1()
        .rounded(theme::RADIUS_SM)
        .text_xs()
        .cursor_pointer()
        .text_color(p.text_secondary)
        .hover(|style| style.bg(p.hover).text_color(p.text))
        .child(label)
        .on_click(cx.listener(move |v, _, _, cx| v.storage_remote_go(target.clone(), cx)))
}

#[cfg(test)]
mod tests {
    use super::list_local;

    #[test]
    fn a_local_folder_lists_folders_first() {
        let dir = std::env::temp_dir().join(format!("rf-ds-storage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("b.txt"), b"hello").unwrap();
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        let entries = list_local(&dir).unwrap();
        let names: Vec<_> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["sub", "a.txt", "b.txt"]);
        assert!(entries[0].dir);
        assert_eq!(entries[2].size, 5);
        assert!(list_local(&dir.join("missing")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
