//! Top command bar for Device Sync dual-panel storage.
//! Matches RustyFiles' local command bar (New, Cut, Copy, Paste, Rename, Share,
//! Delete, Properties, Filter, Sort, View, Preview pane) and can render either
//! once for the active pane or separately above each pane.

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::{self, Palette};

use super::device_sync_storage_model::{StoragePane, ToolbarMode, ViewMode};
use super::view::ServicesView;
use super::widgets;

/// Renders the command bar targeting `pane`. When `show_layout_controls` is
/// true (shared bar or right pane), Filter/Sort/View/Preview/ToolbarMode are
/// included on the right side.
pub fn render_command_bar(
    view: &mut ServicesView,
    pane: StoragePane,
    id_prefix: &'static str,
    show_layout_controls: bool,
    p: &Palette,
    cx: &mut Context<ServicesView>,
) -> AnyElement {
    let ui = &view.device_sync_ui.storage;
    let is_local = pane == StoragePane::Local;
    let at_drives = is_local && ui.local_dir.as_os_str().is_empty();
    let at_roots = !is_local && (ui.at_roots || ui.path.is_empty());
    let has_sel = if is_local {
        ui.local_selected.is_some()
    } else {
        ui.remote_selected.is_some()
    };
    let can_new = !at_drives && !at_roots;
    let can_act = can_new && has_sel;
    let can_paste = ui.clip.is_some() && !at_drives && !at_roots;
    let view_mode = ui.view_mode;
    let sort_key = ui.sort_key;
    let sort_dir = ui.sort_dir;
    let filter_open = ui.filter_open;
    let preview_open = ui.preview_open;
    let toolbar_mode = ui.toolbar_mode;

    let mut bar = h_flex()
        .gap_1()
        .px_2()
        .py_1()
        .items_center()
        .rounded(theme::RADIUS_SM)
        .bg(p.content_bg)
        .border_1()
        .border_color(p.border)
        .child(
            bar_text_button(format!("{id_prefix}-new"), L::FolderPlus, "New", can_new, p).on_click(
                cx.listener(move |v, _, window, cx| {
                    v.device_sync_ui.storage.active_pane = pane;
                    if pane == StoragePane::Local {
                        if !v.device_sync_ui.storage.local_dir.as_os_str().is_empty() {
                            v.storage_local_new_folder(window, cx);
                        }
                    } else {
                        v.storage_remote_new_folder(window, cx);
                    }
                }),
            ),
        )
        .child(
            bar_text_button(format!("{id_prefix}-transfer"), L::ArrowDownUp, "Transfer", can_act, p).on_click(
                cx.listener(move |v, _, _, cx| {
                    if !can_act {
                        return;
                    }
                    v.device_sync_ui.storage.active_pane = pane;
                    if pane == StoragePane::Local {
                        v.storage_upload(false, cx);
                    } else {
                        v.storage_download(false, cx);
                    }
                }),
            ),
        )
        .child(
            bar_text_button(format!("{id_prefix}-move"), L::FolderInput, "Move", can_act, p).on_click(
                cx.listener(move |v, _, _, cx| {
                    if !can_act {
                        return;
                    }
                    v.device_sync_ui.storage.active_pane = pane;
                    if pane == StoragePane::Local {
                        v.storage_upload(true, cx);
                    } else {
                        v.storage_download(true, cx);
                    }
                }),
            ),
        )
        .when(!is_local, |b| {
            let mounted = view
                .device_sync_ui
                .selected
                .as_deref()
                .and_then(super::device_sync_mount::is_mounted)
                .is_some();
            b.child(
                bar_text_button(
                    format!("{id_prefix}-mount"),
                    L::HardDrive,
                    if mounted { "Unmount" } else { "Mount" },
                    true,
                    p,
                )
                .on_click(cx.listener(|v, _, _, cx| v.device_sync_toggle_mount(cx))),
            )
        })
        .child(divider(p))
        .child(
            widgets::icon_button(format!("{id_prefix}-cut"), L::Scissors, "Cut", p)
                .when(!can_act, |b| b.opacity(0.4))
                .on_click(cx.listener(move |v, _, _, cx| v.storage_clip_set(pane, true, cx))),
        )
        .child(
            widgets::icon_button(format!("{id_prefix}-copy"), L::Copy, "Copy", p)
                .when(!can_act, |b| b.opacity(0.4))
                .on_click(cx.listener(move |v, _, _, cx| v.storage_clip_set(pane, false, cx))),
        )
        .child(
            widgets::icon_button(format!("{id_prefix}-paste"), L::ClipboardPaste, "Paste", p)
                .when(!can_paste, |b| b.opacity(0.4))
                .on_click(cx.listener(move |v, _, _, cx| v.storage_clip_paste(pane, cx))),
        )
        .child(
            widgets::icon_button(format!("{id_prefix}-rename"), L::Pencil, "Rename", p)
                .when(!can_act, |b| b.opacity(0.4))
                .on_click(cx.listener(move |v, _, window, cx| {
                    v.device_sync_ui.storage.active_pane = pane;
                    if pane == StoragePane::Local {
                        if !v.device_sync_ui.storage.local_dir.as_os_str().is_empty() {
                            v.storage_local_rename(window, cx);
                        }
                    } else {
                        v.storage_remote_rename(window, cx);
                    }
                })),
        )
        .child(
            widgets::icon_button(format!("{id_prefix}-share"), L::Share2, "Copy path", p)
                .when(!can_act, |b| b.opacity(0.4))
                .on_click(cx.listener(move |v, _, _, cx| v.storage_share_selected(pane, cx))),
        )
        .child(
            widgets::icon_button(format!("{id_prefix}-delete"), L::Trash, "Delete", p)
                .when(!can_act, |b| b.opacity(0.4))
                .on_click(cx.listener(move |v, _, window, cx| {
                    v.device_sync_ui.storage.active_pane = pane;
                    if pane == StoragePane::Local {
                        if !v.device_sync_ui.storage.local_dir.as_os_str().is_empty() {
                            v.storage_local_delete(window, cx);
                        }
                    } else {
                        v.storage_remote_delete(window, cx);
                    }
                })),
        )
        .child(
            widgets::icon_button(format!("{id_prefix}-props"), L::Info, "Properties", p)
                .when(!can_act, |b| b.opacity(0.4))
                .on_click(cx.listener(move |v, _, window, cx| v.storage_properties(pane, window, cx))),
        )
        .child(div().flex_1());

    if show_layout_controls {
        bar = bar
            .child(
                widgets::icon_button(format!("{id_prefix}-filter"), L::Search, "Filter", p)
                    .when(filter_open, |b| b.bg(p.selection))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.device_sync_ui.storage.filter_open = !v.device_sync_ui.storage.filter_open;
                        if !v.device_sync_ui.storage.filter_open {
                            v.device_sync_ui.storage.filter.clear();
                        }
                        cx.notify();
                    })),
            )
            .child(
                bar_label_button(
                    format!("{id_prefix}-sort"),
                    L::ArrowUpDown,
                    format!("{} {}", sort_key.label(), sort_dir.arrow()),
                    p,
                )
                .on_click(cx.listener(|v, _, _, cx| {
                    let next = v.device_sync_ui.storage.sort_key.next();
                    v.device_sync_ui.storage.set_sort(next);
                    cx.notify();
                })),
            )
            .child(
                bar_label_button(
                    format!("{id_prefix}-view"),
                    match view_mode {
                        ViewMode::Details => L::List,
                        ViewMode::List => L::TextAlignJustify,
                        ViewMode::Grid => L::LayoutGrid,
                    },
                    view_mode.label().to_string(),
                    p,
                )
                .on_click(cx.listener(|v, _, _, cx| {
                    v.device_sync_ui.storage.view_mode = v.device_sync_ui.storage.view_mode.next();
                    cx.notify();
                })),
            )
            .child(divider(p))
            .child(
                widgets::icon_button(format!("{id_prefix}-tbmode"), L::Columns2, if toolbar_mode == ToolbarMode::Shared { "Switch to per-pane toolbar" } else { "Switch to shared toolbar" }, p)
                    .when(toolbar_mode == ToolbarMode::PerPane, |b| b.bg(p.selection))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.device_sync_ui.storage.toolbar_mode = match v.device_sync_ui.storage.toolbar_mode {
                            ToolbarMode::Shared => ToolbarMode::PerPane,
                            ToolbarMode::PerPane => ToolbarMode::Shared,
                        };
                        cx.notify();
                    })),
            )
            .child(
                widgets::icon_button(format!("{id_prefix}-preview"), L::PanelRight, "Preview pane", p)
                    .when(preview_open, |b| b.bg(p.selection))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.device_sync_ui.storage.preview_open = !v.device_sync_ui.storage.preview_open;
                        cx.notify();
                    })),
            );
    }

    bar.into_any_element()
}

fn bar_text_button(id: String, icon: L, label: &'static str, enabled: bool, p: &Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(26.))
        .px_2()
        .gap_1()
        .items_center()
        .rounded(theme::RADIUS_SM)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .when(!enabled, |b| b.opacity(0.4))
        .hover(|b| b.bg(p.hover))
        .child(Icon::new(icon).size(px(14.)).text_color(p.text_secondary))
        .child(label)
}

fn bar_label_button(id: String, icon: L, label: String, p: &Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(26.))
        .px_2()
        .gap_1()
        .items_center()
        .rounded(theme::RADIUS_SM)
        .text_xs()
        .cursor_pointer()
        .hover(|b| b.bg(p.hover))
        .child(Icon::new(icon).size(px(13.)).text_color(p.text_secondary))
        .child(label)
}

fn divider(p: &Palette) -> Div {
    div().w(px(1.)).h(px(16.)).bg(p.border).mx_0p5()
}

