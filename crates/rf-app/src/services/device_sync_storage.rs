//! Device Sync storage: one dual pane, this PC on the left and the other
//! device on the right, modeled after RustyFiles' normal local file view.
//! Supports Details/List/Grid views, Shared/Per-Pane command bar, sorting,
//! filtering, cross-pane Cut/Copy/Paste, Drag & Drop, and a local Preview pane.

use std::path::Path;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::t;
use crate::theme::{self, Palette};

use super::device_sync_info;
use super::device_sync_page::card;
use super::device_sync_storage_bar::render_command_bar;
pub use super::device_sync_storage_model::{LocalEntry, StorageUi};
use super::device_sync_storage_model::{
    DragItem, SortDir, SortKey, StoragePane, ToolbarMode, ViewMode, format_modified,
    system_time_secs, type_label, visible_local, visible_remote,
};
use super::view::ServicesView;
use super::widgets;

/// Lists one local folder, or the visible drives when `dir` is empty
/// (blocking: callers run it off the interface thread).
pub fn list_local(dir: &Path) -> Result<Vec<LocalEntry>, String> {
    if dir.as_os_str().is_empty() {
        let entries = rf_win::drives::visible_drives()
            .into_iter()
            .map(|d| LocalEntry {
                name: d.root.to_string_lossy().into_owned(),
                dir: true,
                size: 0,
                modified: None,
            })
            .collect();
        return Ok(entries);
    }
    let read = std::fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let mut entries = Vec::new();
    for item in read.flatten() {
        let Ok(meta) = item.metadata() else { continue };
        entries.push(LocalEntry {
            name: item.file_name().to_string_lossy().into_owned(),
            dir: meta.is_dir(),
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified: system_time_secs(meta.modified()),
        });
    }
    entries.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(entries)
}

struct DragChip(String);

impl Render for DragChip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(theme::RADIUS_SM)
            .bg(rgb(0x2563eb))
            .text_color(rgb(0xffffff))
            .text_xs()
            .child(self.0.clone())
    }
}

pub fn render(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let target = view.device_sync_ui.selected.clone().unwrap_or_default();
    let device_name = view.device_sync_ui.target_name(&target);
    let ui = &view.device_sync_ui.storage;
    let active_pane = ui.active_pane;
    let toolbar_mode = ui.toolbar_mode;
    let view_mode = ui.view_mode;
    let sort_key = ui.sort_key;
    let sort_dir = ui.sort_dir;
    let filter_text = ui.filter.clone();
    let filter_open = ui.filter_open;
    let preview_open = ui.preview_open;
    let local_dir = ui.local_dir.clone();
    let local_entries = visible_local(&ui.local_entries, &filter_text, sort_key, sort_dir);
    let local_selected = ui.local_selected.clone();
    let at_roots = ui.at_roots;
    let remote_path = ui.path.clone();
    let roots = ui.roots.clone();
    let entries = visible_remote(&ui.entries, &filter_text, sort_key, sort_dir);
    let remote_selected = ui.remote_selected.clone();
    let loading = ui.loading;
    let note = ui.note.clone();
    let at_local_drives = local_dir.as_os_str().is_empty();

    // Shared command bar (when ToolbarMode::Shared)
    let shared_bar = (toolbar_mode == ToolbarMode::Shared)
        .then(|| render_command_bar(view, active_pane, "st-bar", true, p, cx));

    // Per-pane bars (when ToolbarMode::PerPane)
    let local_bar = (toolbar_mode == ToolbarMode::PerPane)
        .then(|| render_command_bar(view, StoragePane::Local, "st-lbar", false, p, cx));
    let remote_bar = (toolbar_mode == ToolbarMode::PerPane)
        .then(|| render_command_bar(view, StoragePane::Remote, "st-rbar", true, p, cx));

    // ---- Local pane (left) ----
    let local_head = h_flex()
        .gap_1()
        .items_center()
        .child(Icon::new(L::Monitor).size(px(14.)).flex_shrink_0().text_color(p.accent))
        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(t!("This PC")))
        .child(div().flex_1())
        .child(
            widgets::icon_button("st-local-up", L::ArrowUp, "Up one level", p)
                .when(at_local_drives, |b| b.opacity(0.4))
                .on_click(cx.listener(|v, _, _, cx| v.storage_local_up(cx))),
        )
        .child(widgets::icon_button("st-local-refresh", L::RefreshCw, "Refresh", p).on_click(cx.listener(|v, _, _, cx| v.storage_local_load(cx))));

    let mut local_body = v_flex().id("st-local-rows").flex_1().min_h_0().overflow_y_scroll().gap_0p5();
    if view_mode == ViewMode::Details && !local_entries.is_empty() {
        local_body = local_body.child(details_header("st-lh", sort_key, sort_dir, p, cx));
    }
    if local_entries.is_empty() {
        local_body = local_body.child(widgets::empty_state(t!("This folder is empty."), p));
    } else if view_mode == ViewMode::Grid {
        let mut grid = h_flex().flex_wrap().gap_1().p_1();
        for (i, entry) in local_entries.iter().enumerate() {
            let is_dir = entry.dir;
            let name = entry.name.clone();
            let picked = name.clone();
            let drag = DragItem { pane: StoragePane::Local, name: name.clone(), is_dir };
            let selected = local_selected.as_deref() == Some(name.as_str());
            let icon = if at_local_drives { L::HardDrive } else if is_dir { L::Folder } else { L::FileText };
            grid = grid.child(
                grid_tile(("st-lg", i), icon, name.clone(), selected, p)
                    .on_drag(drag, |item, _, _, cx| cx.new(|_| DragChip(item.name.clone())))
                    .on_click(cx.listener(move |v, ev: &ClickEvent, _, cx| {
                        v.device_sync_ui.storage.active_pane = StoragePane::Local;
                        v.storage_local_select(picked.clone(), cx);
                        if ev.click_count() >= 2 {
                            if is_dir {
                                v.storage_local_enter(picked.clone(), cx);
                            } else {
                                v.storage_local_open(picked.clone(), cx);
                            }
                        }
                    })),
            );
        }
        local_body = local_body.child(grid);
    } else {
        for (i, entry) in local_entries.iter().enumerate() {
            let is_dir = entry.dir;
            let name = entry.name.clone();
            let picked = name.clone();
            let drag = DragItem { pane: StoragePane::Local, name: name.clone(), is_dir };
            let selected = local_selected.as_deref() == Some(name.as_str());
            let icon = if at_local_drives { L::HardDrive } else if is_dir { L::Folder } else { L::FileText };
            let size_s = (!is_dir).then(|| device_sync_info::size_text(entry.size));
            let row = if view_mode == ViewMode::Details {
                details_row(("st-l", i), icon, name.clone(), format_modified(entry.modified), type_label(is_dir, &name), size_s.unwrap_or_default(), selected, p)
            } else {
                list_row(("st-l", i), icon, name.clone(), size_s, selected, p)
            };
            local_body = local_body.child(
                row.on_drag(drag, |item, _, _, cx| cx.new(|_| DragChip(item.name.clone())))
                    .on_click(cx.listener(move |v, ev: &ClickEvent, _, cx| {
                        v.device_sync_ui.storage.active_pane = StoragePane::Local;
                        v.storage_local_select(picked.clone(), cx);
                        if ev.click_count() >= 2 {
                            if is_dir {
                                v.storage_local_enter(picked.clone(), cx);
                            } else {
                                v.storage_local_open(picked.clone(), cx);
                            }
                        }
                    })),
            );
        }
    }

    let mut local_panel = v_flex()
        .id("st-local-pane")
        .flex_1()
        .min_w_0()
        .min_h_0()
        .p_1p5()
        .gap_1()
        .rounded(theme::RADIUS_SM)
        .border_1()
        .border_color(if active_pane == StoragePane::Local { p.accent } else { p.border })
        .on_click(cx.listener(|v, _, _, cx| {
            v.device_sync_ui.storage.active_pane = StoragePane::Local;
            cx.notify();
        }))
        .on_drop(cx.listener(|v, item: &DragItem, _, cx| {
            v.storage_drop(item.clone(), StoragePane::Local, cx);
        }))
        .child(local_head)
        .child(div().text_xs().text_color(p.text_tertiary).truncate().child(if at_local_drives { t!("This PC").to_string() } else { local_dir.display().to_string() }));
    if let Some(bar) = local_bar {
        local_panel = local_panel.child(bar);
    }
    local_panel = local_panel.child(local_body);

    // ---- Remote pane (right) ----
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
        .child(widgets::icon_button("st-remote-refresh", L::RefreshCw, "Refresh", p).on_click(cx.listener(|v, _, _, cx| v.storage_remote_refresh(cx))));

    let mut remote_body = v_flex().id("st-remote-rows").flex_1().min_h_0().overflow_y_scroll().gap_0p5();
    if loading {
        remote_body = remote_body.child(div().px_3().py_2().text_xs().text_color(p.text_secondary).child(t!("Loading...")));
    } else if at_roots {
        if roots.is_empty() {
            remote_body = remote_body.child(widgets::empty_state(t!("This device shares no folder."), p));
        }
        for (i, root) in roots.into_iter().enumerate() {
            let label = root.label.clone();
            remote_body = remote_body.child(
                list_row(("st-remote-root", i), L::Folder, root.label, Some(root.path), false, p)
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.device_sync_ui.storage.active_pane = StoragePane::Remote;
                        v.storage_remote_enter(label.clone(), cx);
                    })),
            );
        }
    } else {
        if view_mode == ViewMode::Details && !entries.is_empty() {
            remote_body = remote_body.child(details_header("st-rh", sort_key, sort_dir, p, cx));
        }
        if entries.is_empty() {
            remote_body = remote_body.child(widgets::empty_state(t!("This folder is empty."), p));
        } else if view_mode == ViewMode::Grid {
            let mut grid = h_flex().flex_wrap().gap_1().p_1();
            for (i, entry) in entries.iter().enumerate() {
                let is_dir = entry.dir;
                let name = entry.name.clone();
                let picked = name.clone();
                let drag = DragItem { pane: StoragePane::Remote, name: name.clone(), is_dir };
                let selected = remote_selected.as_deref() == Some(name.as_str());
                grid = grid.child(
                    grid_tile(("st-rg", i), if is_dir { L::Folder } else { L::FileText }, name.clone(), selected, p)
                        .on_drag(drag, |item, _, _, cx| cx.new(|_| DragChip(item.name.clone())))
                        .on_click(cx.listener(move |v, ev: &ClickEvent, _, cx| {
                            v.device_sync_ui.storage.active_pane = StoragePane::Remote;
                            v.storage_remote_select(picked.clone(), cx);
                            if ev.click_count() >= 2 {
                                if is_dir {
                                    v.storage_remote_enter(picked.clone(), cx);
                                } else {
                                    v.storage_remote_open(picked.clone(), cx);
                                }
                            }
                        })),
                );
            }
            remote_body = remote_body.child(grid);
        } else {
            for (i, entry) in entries.iter().enumerate() {
                let is_dir = entry.dir;
                let name = entry.name.clone();
                let picked = name.clone();
                let drag = DragItem { pane: StoragePane::Remote, name: name.clone(), is_dir };
                let selected = remote_selected.as_deref() == Some(name.as_str());
                let size_s = (!is_dir).then(|| device_sync_info::size_text(entry.size));
                let row = if view_mode == ViewMode::Details {
                    details_row(("st-r", i), if is_dir { L::Folder } else { L::FileText }, name.clone(), format_modified(Some(entry.modified)), type_label(is_dir, &name), size_s.unwrap_or_default(), selected, p)
                } else {
                    list_row(("st-r", i), if is_dir { L::Folder } else { L::FileText }, name.clone(), size_s, selected, p)
                };
                remote_body = remote_body.child(
                    row.on_drag(drag, |item, _, _, cx| cx.new(|_| DragChip(item.name.clone())))
                        .on_click(cx.listener(move |v, ev: &ClickEvent, _, cx| {
                            v.device_sync_ui.storage.active_pane = StoragePane::Remote;
                            v.storage_remote_select(picked.clone(), cx);
                            if ev.click_count() >= 2 {
                                if is_dir {
                                    v.storage_remote_enter(picked.clone(), cx);
                                } else {
                                    v.storage_remote_open(picked.clone(), cx);
                                }
                            }
                        })),
                );
            }
        }
    }

    let mut remote_panel = v_flex()
        .id("st-remote-pane")
        .flex_1()
        .min_w_0()
        .min_h_0()
        .p_1p5()
        .gap_1()
        .rounded(theme::RADIUS_SM)
        .border_1()
        .border_color(if active_pane == StoragePane::Remote { p.accent } else { p.border })
        .on_click(cx.listener(|v, _, _, cx| {
            v.device_sync_ui.storage.active_pane = StoragePane::Remote;
            cx.notify();
        }))
        .on_drop(cx.listener(|v, item: &DragItem, _, cx| {
            v.storage_drop(item.clone(), StoragePane::Remote, cx);
        }))
        .child(remote_head)
        .child(crumbs);
    if let Some(bar) = remote_bar {
        remote_panel = remote_panel.child(bar);
    }
    remote_panel = remote_panel.child(remote_body);

    // ---- Optional right Preview Pane (local selection) ----
    let preview_pane = preview_open.then(|| {
        let info = local_selected
            .as_ref()
            .and_then(|n| local_entries.iter().find(|e| &e.name == n))
            .map(|e| {
                v_flex()
                    .gap_1()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).truncate().child(e.name.clone()))
                    .child(div().text_xs().text_color(p.text_secondary).child(format!("Type: {}", type_label(e.dir, &e.name))))
                    .child(div().text_xs().text_color(p.text_secondary).child(format!("Modified: {}", format_modified(e.modified))))
                    .child(div().text_xs().text_color(p.text_secondary).child(format!("Size: {}", if e.dir { "—".to_string() } else { device_sync_info::size_text(e.size) })))
            })
            .unwrap_or_else(|| {
                v_flex()
                    .items_center()
                    .justify_center()
                    .flex_1()
                    .gap_1()
                    .child(Icon::new(L::PanelRight).size(px(20.)).text_color(p.text_tertiary))
                    .child(div().text_xs().text_color(p.text_tertiary).child("Select an item to preview"))
            });
        v_flex()
            .w(px(190.))
            .flex_shrink_0()
            .p_2()
            .gap_1()
            .rounded(theme::RADIUS_SM)
            .border_1()
            .border_color(p.border)
            .bg(p.content_bg)
            .child(info)
    });

    let mut split = h_flex().flex_1().min_h_0().gap_2().items_stretch().child(local_panel).child(remote_panel);
    if let Some(prev) = preview_pane {
        split = split.child(prev);
    }

    let mut body = v_flex().flex_1().min_h_0().gap_2();
    if let Some(bar) = shared_bar {
        body = body.child(bar);
    }
    if filter_open {
        body = body.child(
            h_flex()
                .px_2()
                .py_1()
                .gap_2()
                .items_center()
                .rounded(theme::RADIUS_SM)
                .bg(p.content_bg)
                .border_1()
                .border_color(p.border)
                .child(Icon::new(L::Search).size(px(13.)).text_color(p.text_tertiary))
                .child(div().text_xs().text_color(p.text_secondary).child(if filter_text.is_empty() { "Filter active — click Filter icon to clear".to_string() } else { filter_text })),
        );
    }
    body = body.child(split);
    if let Some(note) = note {
        body = body.child(div().text_xs().text_color(p.text_secondary).child(note));
    }

    let full = view.device_sync_ui.storage_full;
    let end = h_flex()
        .gap_1()
        .items_center()
        .child(
            widgets::icon_button("st-full", if full { L::Minimize2 } else { L::Maximize2 }, "Full screen", p)
                .on_click(cx.listener(|v, _, _, cx| v.device_sync_storage_full(cx))),
        )
        .child(widgets::icon_button("st-close", L::X, "Close", p).on_click(cx.listener(|v, _, _, cx| v.device_sync_close(cx))));
    card(L::Folder, t!("Storage").to_string(), Some(end.into_any_element()), body.into_any_element(), p)
        .flex_1()
        .min_h_0()
        .on_key_down(cx.listener(|v, ev: &KeyDownEvent, _, cx| {
            let key = ev.keystroke.key.as_str();
            if key == "f5" {
                v.storage_remote_refresh(cx);
            } else if key == "backspace" {
                if v.device_sync_ui.storage.active_pane == StoragePane::Local {
                    v.storage_local_up(cx);
                } else {
                    v.storage_remote_up(cx);
                }
            }
        }))
        .into_any_element()
}

fn details_header(prefix: &'static str, sort_key: SortKey, sort_dir: SortDir, p: &Palette, cx: &mut Context<ServicesView>) -> impl IntoElement {
    let col = |id: String, key: SortKey, width: Option<Pixels>, align_right: bool| {
        let label = if sort_key == key { format!("{} {}", key.label(), sort_dir.arrow()) } else { key.label().to_string() };
        let mut d = div()
            .id(id)
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.text_tertiary)
            .cursor_pointer()
            .hover(|s| s.text_color(p.text))
            .on_click(cx.listener(move |v, _, _, cx| {
                v.device_sync_ui.storage.set_sort(key);
                cx.notify();
            }))
            .child(label);
        if let Some(w) = width {
            d = d.w(w).flex_shrink_0();
        } else {
            d = d.flex_1().min_w_0();
        }
        if align_right {
            d = d.text_right();
        }
        d
    };
    h_flex()
        .h(px(24.))
        .px_2()
        .gap_2()
        .items_center()
        .border_b_1()
        .border_color(p.border)
        .child(col(format!("{prefix}-n"), SortKey::Name, None, false))
        .child(col(format!("{prefix}-m"), SortKey::Modified, Some(px(110.)), false))
        .child(col(format!("{prefix}-t"), SortKey::Type, Some(px(80.)), false))
        .child(col(format!("{prefix}-s"), SortKey::Size, Some(px(64.)), true))
}

#[allow(clippy::too_many_arguments)]
fn details_row(id: impl Into<ElementId>, icon: L, name: String, modified: String, kind: String, size: String, selected: bool, p: &Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(26.))
        .px_2()
        .gap_2()
        .items_center()
        .rounded(theme::RADIUS_SM)
        .text_xs()
        .cursor_pointer()
        .when(selected, |r| r.bg(p.selection))
        .hover(|r| r.bg(p.hover))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_1p5()
                .items_center()
                .child(Icon::new(icon).size(px(13.)).flex_shrink_0().text_color(p.text_secondary))
                .child(div().flex_1().min_w_0().truncate().child(name)),
        )
        .child(div().w(px(110.)).flex_shrink_0().truncate().text_color(p.text_tertiary).child(modified))
        .child(div().w(px(80.)).flex_shrink_0().truncate().text_color(p.text_tertiary).child(kind))
        .child(div().w(px(64.)).flex_shrink_0().text_right().text_color(p.text_tertiary).child(size))
}

fn list_row(id: impl Into<ElementId>, icon: L, name: String, note: Option<String>, selected: bool, p: &Palette) -> Stateful<Div> {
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

fn grid_tile(id: impl Into<ElementId>, icon: L, name: String, selected: bool, p: &Palette) -> Stateful<Div> {
    v_flex()
        .id(id)
        .w(px(84.))
        .p_1p5()
        .gap_1()
        .items_center()
        .rounded(theme::RADIUS_SM)
        .cursor_pointer()
        .when(selected, |t| t.bg(p.selection))
        .hover(|t| t.bg(p.hover))
        .child(Icon::new(icon).size(px(24.)).text_color(p.text_secondary))
        .child(div().w_full().text_xs().text_center().truncate().child(name))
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
        .on_click(cx.listener(move |v, _, _, cx| {
            v.device_sync_ui.storage.active_pane = StoragePane::Remote;
            v.storage_remote_go(target.clone(), cx);
        }))
}
