use gpui_kit::component::input::InputState;
use gpui_kit::gpui::{
    div, prelude::*, px, AnyElement, Context, InteractiveElement, MouseButton, ParentElement,
    Styled, Window,
};
use rf_i18n::t;

use crate::theme::Palette;

use super::docfetcher_runtime::{
    self, DwgDownloadState, SortColumn, SUPPORTED_EXTENSIONS,
};
use super::view::ServicesView;

/// Renders the DocFetcher service page (single-line top bar + full-height results card).
pub(super) fn render(
    view: &mut ServicesView,
    p: &Palette,
    window: &mut Window,
    cx: &mut Context<ServicesView>,
) -> AnyElement {
    docfetcher_runtime::ensure_watcher_started();
    docfetcher_runtime::ensure_dwg_tool_checked();
    docfetcher_runtime::ensure_auto_indexed();

    if view.df_search.is_none() {
        let e = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("Search inside files (DWG, PDF, DOCX, Text)..."))
        });
        cx.observe(&e, |_, state, cx| {
            let q = state.read(cx).value().to_string();
            docfetcher_runtime::search(&q);
            cx.notify();
        })
        .detach();
        view.df_search = Some(e);
    }
    if view.df_size.is_none() {
        let e = cx.new(|cx| InputState::new(window, cx).placeholder("Size: >1MB, 100KB-5MB"));
        cx.observe(&e, |_, _, cx| cx.notify()).detach();
        view.df_size = Some(e);
    }
    if view.df_path.is_none() {
        let e = cx.new(|cx| InputState::new(window, cx).placeholder("Path filter..."));
        cx.observe(&e, |_, _, cx| cx.notify()).detach();
        view.df_path = Some(e);
    }

    let search_ent = view.df_search.clone().unwrap();
    let size_ent = view.df_size.clone().unwrap();
    let path_ent = view.df_path.clone().unwrap();
    let last_query = search_ent.read(cx).value().to_string();
    let size_text = size_ent.read(cx).value().to_string();
    let path_text = path_ent.read(cx).value().trim().to_ascii_lowercase();

    let (cfg, progress, mut results, _) = docfetcher_runtime::snapshot();
    let (type_filter, type_dropdown_open, sort_col, sort_asc) = docfetcher_runtime::ui_filters();

    results.retain(|r| {
        let type_ok = match &type_filter {
            None => true,
            Some(ext) => r
                .path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case(ext)),
        };
        let size_ok = docfetcher_runtime::matches_size_filter(r.size, &size_text);
        let path_ok = if path_text.is_empty() {
            true
        } else {
            r.path
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains(&path_text)
        };
        type_ok && size_ok && path_ok
    });

    results.sort_by(|a, b| {
        let ord = match sort_col {
            SortColumn::Score => b.score.total_cmp(&a.score),
            SortColumn::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortColumn::Path => a.path.cmp(&b.path),
            SortColumn::Size => a.size.cmp(&b.size),
            SortColumn::Kind => a.kind.label().cmp(b.kind.label()),
        };
        if sort_asc || sort_col == SortColumn::Score {
            ord
        } else {
            ord.reverse()
        }
    });

    let scope_label = if cfg.folders.is_empty() {
        t!("Select Path...").to_string()
    } else {
        format!("{} folder(s)", cfg.folders.len())
    };

    let type_label = match &type_filter {
        None => format!("{} ▾", t!("Type: All")),
        Some(ext) => format!("Type: .{} ▾", ext.to_ascii_uppercase()),
    };

    let status_text = if progress.is_indexing {
        if progress.total_files > 0 {
            let pct = (progress.indexed_files * 100) / progress.total_files.max(1);
            format!("{} {pct}% ({}/{})", t!("Indexing..."), progress.indexed_files, progress.total_files)
        } else {
            format!("{} ({})", t!("Indexing..."), progress.indexed_files)
        }
    } else if let Some(err) = &progress.last_error {
        format!("Error: {err}")
    } else {
        format!("{} ({})", t!("Refresh"), progress.indexed_files)
    };

    let top_bar = div()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .bg(p.card_bg)
        .border_1()
        .border_color(p.border)
        .rounded_md()
        .child(
            div()
                .flex_1()
                .min_w(px(180.))
                .px_2()
                .py_1()
                .bg(p.content_bg)
                .border_1()
                .border_color(p.border)
                .rounded_sm()
                .child(crate::text_menu::input(&search_ent).appearance(false).cleanable(true)),
        )
        .child({
            let q_btn = last_query.clone();
            div()
                .id("df-search-btn")
                .px_3()
                .py_1()
                .bg(p.accent)
                .rounded_sm()
                .text_xs()
                .text_color(p.content_bg)
                .cursor_pointer()
                .on_click(cx.listener(move |_, _, _, cx| {
                    docfetcher_runtime::search(&q_btn);
                    cx.notify();
                }))
                .child(t!("Search").to_string())
        })
        .child(
            div()
                .id("df-pick-btn")
                .px_2()
                .py_1()
                .bg(p.content_bg)
                .border_1()
                .border_color(p.border)
                .rounded_sm()
                .text_xs()
                .text_color(p.text)
                .cursor_pointer()
                .on_click(cx.listener(move |_, _, _, cx| {
                    let (tx, rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
                    rf_win::sta::run(move |owner| {
                        let _ = tx.send(rf_win::dialogs::pick(
                            owner,
                            t!("Choose the folder"),
                            rf_win::dialogs::Pick::Folder,
                        ));
                    });
                    cx.spawn(async move |this, cx| {
                        if let Ok(Some(path)) = rx.await {
                            docfetcher_runtime::set_entire_pc(false);
                            docfetcher_runtime::add_folder(path);
                            docfetcher_runtime::start_indexing();
                            let _ = this.update(cx, |_, cx| cx.notify());
                        }
                    })
                    .detach();
                }))
                .child(scope_label),
        )
        .child(
            div()
                .id("df-scope-btn")
                .px_2()
                .py_1()
                .bg(if cfg.entire_pc { p.accent } else { p.content_bg })
                .border_1()
                .border_color(p.border)
                .rounded_sm()
                .text_xs()
                .text_color(p.text)
                .cursor_pointer()
                .on_click(cx.listener(move |_, _, _, cx| {
                    let (cfg, _, _, _) = docfetcher_runtime::snapshot();
                    let next = !cfg.entire_pc;
                    docfetcher_runtime::set_entire_pc(next);
                    if next {
                        docfetcher_runtime::start_indexing();
                    }
                    cx.notify();
                }))
                .child(t!("Entire PC").to_string()),
        )
        .child(
            div()
                .id("df-dwg-btn")
                .px_2()
                .py_1()
                .bg(if cfg.dwg_converter.is_some() { p.accent } else { p.content_bg })
                .border_1()
                .border_color(p.border)
                .rounded_sm()
                .text_xs()
                .text_color(if cfg.dwg_converter.is_some() { p.content_bg } else { p.text })
                .cursor_pointer()
                .on_click(cx.listener(move |_, _, _, cx| {
                    docfetcher_runtime::set_dwg_modal_open(true);
                    cx.notify();
                }))
                .child(t!("DWG Tool").to_string()),
        )
        .when(!cfg.folders.is_empty(), |el| {
            el.child(
                div()
                    .id("df-clear-folders-btn")
                    .px_2()
                    .py_1()
                    .bg(p.content_bg)
                    .border_1()
                    .border_color(p.border)
                    .rounded_sm()
                    .text_xs()
                    .text_color(p.text)
                    .cursor_pointer()
                    .on_click(cx.listener(|_, _, _, cx| {
                        docfetcher_runtime::clear_folders();
                        cx.notify();
                    }))
                    .child(t!("Clear").to_string()),
            )
        })
        .when(progress.is_indexing, |el| {
            el.child(
                div()
                    .id("df-cancel-btn")
                    .px_2()
                    .py_1()
                    .bg(p.danger)
                    .rounded_sm()
                    .text_xs()
                    .text_color(p.content_bg)
                    .cursor_pointer()
                    .on_click(cx.listener(|_, _, _, cx| {
                        docfetcher_runtime::cancel_indexing();
                        cx.notify();
                    }))
                    .child(t!("Cancel").to_string()),
            )
        })
        .child(
            div()
                .id("df-type-btn")
                .px_2()
                .py_1()
                .bg(p.content_bg)
                .border_1()
                .border_color(p.border)
                .rounded_sm()
                .text_xs()
                .text_color(p.text)
                .cursor_pointer()
                .on_click(cx.listener(|_, _, _, cx| {
                    docfetcher_runtime::toggle_type_dropdown();
                    cx.notify();
                }))
                .child(type_label),
        )
        .child(
            div()
                .w(px(140.))
                .px_2()
                .py_1()
                .bg(p.content_bg)
                .border_1()
                .border_color(p.border)
                .rounded_sm()
                .child(crate::text_menu::input(&size_ent).appearance(false).cleanable(true)),
        )
        .child(
            div()
                .w(px(160.))
                .px_2()
                .py_1()
                .bg(p.content_bg)
                .border_1()
                .border_color(p.border)
                .rounded_sm()
                .child(crate::text_menu::input(&path_ent).appearance(false).cleanable(true)),
        )
        .child(
            div()
                .id("df-index-btn")
                .px_2()
                .py_1()
                .bg(p.accent)
                .rounded_sm()
                .text_xs()
                .text_color(p.content_bg)
                .cursor_pointer()
                .on_click(cx.listener(|_, _, _, cx| {
                    docfetcher_runtime::start_indexing();
                    cx.notify();
                }))
                .child(status_text),
        );

    let header_row = div()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_1()
        .border_b_1()
        .border_color(p.border)
        .text_xs()
        .text_color(p.text_secondary)
        .child(
            div()
                .id("df-sort-name")
                .w_48()
                .cursor_pointer()
                .on_click(cx.listener(|_, _, _, cx| {
                    docfetcher_runtime::toggle_sort(SortColumn::Name);
                    cx.notify();
                }))
                .child("Name"),
        )
        .child(
            div()
                .id("df-sort-path")
                .w_48()
                .cursor_pointer()
                .on_click(cx.listener(|_, _, _, cx| {
                    docfetcher_runtime::toggle_sort(SortColumn::Path);
                    cx.notify();
                }))
                .child("Path"),
        )
        .child(
            div()
                .id("df-sort-size")
                .w_20()
                .cursor_pointer()
                .on_click(cx.listener(|_, _, _, cx| {
                    docfetcher_runtime::toggle_sort(SortColumn::Size);
                    cx.notify();
                }))
                .child("Size"),
        )
        .child(
            div()
                .id("df-sort-kind")
                .w_16()
                .cursor_pointer()
                .on_click(cx.listener(|_, _, _, cx| {
                    docfetcher_runtime::toggle_sort(SortColumn::Kind);
                    cx.notify();
                }))
                .child("Type"),
        )
        .child(div().w_32().child(t!("Match Location")))
        .child(div().flex_1().child(t!("Match Snippet")));

    let mut rows = div()
        .id("df-rows")
        .flex()
        .flex_col()
        .flex_1()
        .overflow_y_scroll();
    if results.is_empty() {
        rows = rows.child(
            div()
                .p_4()
                .text_sm()
                .text_color(p.text_secondary)
                .child("No results yet. Select a path, click Refresh to index, and search."),
        );
    } else {
        let selected_ctx = docfetcher_runtime::context_path();
        for (idx, item) in results.into_iter().take(100).enumerate() {
            let is_selected = selected_ctx.as_ref() == Some(&item.path);
            let path_for_select = item.path.clone();
            let path_for_open = item.path.clone();
            let path_for_ctx = item.path.clone();
            let path_str = item.path.to_string_lossy().to_string();
            let size_str = format!("{} KB", item.size / 1024);
            let kind_str = item.kind.label();
            rows = rows.child(
                div()
                    .id(("df-row", idx))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .when(is_selected, |el| el.bg(p.selection))
                    .border_b_1()
                    .border_color(p.border)
                    .text_xs()
                    .text_color(p.text)
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, ev: &gpui_kit::gpui::ClickEvent, _, cx| {
                        docfetcher_runtime::set_context_path(Some(path_for_select.clone()));
                        if ev.click_count() >= 2 {
                            docfetcher_runtime::open_file(&path_for_open);
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |_, _, _, cx| {
                            docfetcher_runtime::set_context_path(Some(path_for_ctx.clone()));
                            cx.notify();
                        }),
                    )
                    .child(div().w_48().child(item.name))
                    .child(div().w_48().text_color(p.text_secondary).child(path_str))
                    .child(div().w_20().text_color(p.text_secondary).child(size_str))
                    .child(div().w_16().child(kind_str))
                    .child(div().w_32().text_color(p.accent).child(item.match_location))
                    .child(div().flex_1().text_color(p.text_secondary).child(item.match_snippet)),
            );
        }
    }

    let mut results_card = div()
        .flex()
        .flex_col()
        .flex_1()
        .bg(p.card_bg)
        .border_1()
        .border_color(p.border)
        .rounded_md();

        let ctx_opt = docfetcher_runtime::context_path();
        let has_sel = ctx_opt.is_some();
        let p_open = ctx_opt.clone();
        let p_prev = ctx_opt.clone();
        let p_dir = ctx_opt.clone();
        let p_copy = ctx_opt.clone();
        let p_cut = ctx_opt.clone();
        let p_del = ctx_opt.clone();
        let label = ctx_opt
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("No file selected")
            .to_string();
        results_card = results_card.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_1()
                .bg(p.content_bg)
                .border_b_1()
                .border_color(p.border)
                .text_xs()
                .text_color(if has_sel { p.text } else { p.text_secondary })
                .when(!has_sel, |el| el.opacity(0.45))
                .child(div().flex_1().child(label))
                .child(
                    div()
                        .id("df-ctx-open")
                        .px_2()
                        .py_1()
                        .bg(p.card_bg)
                        .border_1()
                        .border_color(p.border)
                        .rounded_sm()
                        .when(has_sel, |el| el.cursor_pointer())
                        .on_click(cx.listener(move |_, _, _, _| {
                            if let Some(ref p) = p_open {
                                docfetcher_runtime::open_file(p);
                            }
                        }))
                        .child(t!("Open").to_string()),
                )
                .child(
                    div()
                        .id("df-ctx-preview")
                        .px_2()
                        .py_1()
                        .bg(p.card_bg)
                        .border_1()
                        .border_color(p.border)
                        .rounded_sm()
                        .when(has_sel, |el| el.cursor_pointer())
                        .on_click(cx.listener(move |_, _, _, cx| {
                            if let Some(ref p) = p_prev {
                                docfetcher_runtime::set_preview_path(Some(p.clone()));
                                cx.notify();
                            }
                        }))
                        .child(t!("Preview").to_string()),
                )
                .child(
                    div()
                        .id("df-ctx-folder")
                        .px_2()
                        .py_1()
                        .bg(p.card_bg)
                        .border_1()
                        .border_color(p.border)
                        .rounded_sm()
                        .when(has_sel, |el| el.cursor_pointer())
                        .on_click(cx.listener(move |_, _, _, _| {
                            if let Some(ref p) = p_dir {
                                docfetcher_runtime::open_parent_folder(p);
                            }
                        }))
                        .child(t!("Open Folder").to_string()),
                )
                .child(
                    div()
                        .id("df-ctx-copy")
                        .px_2()
                        .py_1()
                        .bg(p.card_bg)
                        .border_1()
                        .border_color(p.border)
                        .rounded_sm()
                        .when(has_sel, |el| el.cursor_pointer())
                        .on_click(cx.listener(move |_, _, _, cx| {
                            if let Some(ref p) = p_copy {
                                cx.write_to_clipboard(gpui_kit::gpui::ClipboardItem::new_string(
                                    p.to_string_lossy().to_string(),
                                ));
                                cx.notify();
                            }
                        }))
                        .child(t!("Copy Path").to_string()),
                )
                .child(
                    div()
                        .id("df-ctx-cut")
                        .px_2()
                        .py_1()
                        .bg(p.card_bg)
                        .border_1()
                        .border_color(p.border)
                        .rounded_sm()
                        .when(has_sel, |el| el.cursor_pointer())
                        .on_click(cx.listener(move |_, _, _, cx| {
                            if let Some(ref p) = p_cut {
                                cx.write_to_clipboard(gpui_kit::gpui::ClipboardItem::new_string(
                                    p.to_string_lossy().to_string(),
                                ));
                                cx.notify();
                            }
                        }))
                        .child(t!("Cut").to_string()),
                )
                .child(
                    div()
                        .id("df-ctx-del")
                        .px_2()
                        .py_1()
                        .bg(p.danger)
                        .rounded_sm()
                        .text_color(p.content_bg)
                        .when(has_sel, |el| el.cursor_pointer())
                        .on_click(cx.listener(move |_, _, _, cx| {
                            if let Some(ref p) = p_del {
                                docfetcher_runtime::delete_file(p);
                                docfetcher_runtime::set_context_path(None);
                                cx.notify();
                            }
                        }))
                        .child(t!("Delete").to_string()),
                ),
        );

    let results_card = results_card
        .child(header_row)
        .child(rows);

    let main_body = if let Some(prev_path) = docfetcher_runtime::preview_path() {
        let prev_title = prev_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Preview")
            .to_string();
        let prev_body = docfetcher_runtime::preview_text(&prev_path);
        let q_lower = last_query.trim().to_ascii_lowercase();
        let mut match_count = 0usize;
        let mut prev_lines = div()
            .id("df-prev-body")
            .flex()
            .flex_col()
            .flex_1()
            .overflow_y_scroll()
            .gap_1();
        for (i, line) in prev_body.lines().take(400).enumerate() {
            let is_match = !q_lower.is_empty() && line.to_ascii_lowercase().contains(&q_lower);
            if is_match {
                match_count += 1;
            }
            prev_lines = prev_lines.child(
                div()
                    .flex()
                    .gap_2()
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .when(is_match, |el| el.bg(p.selection))
                    .text_xs()
                    .child(
                        div()
                            .w_8()
                            .text_color(p.text_secondary)
                            .child(format!("{}", i + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_color(if is_match { p.text } else { p.text_secondary })
                            .child(line.to_string()),
                    ),
            );
        }
        let prev_ext = prev_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_uppercase();
        let prev_open = prev_path.clone();
        let prev_copy_text = prev_body.clone();

        div()
            .flex()
            .flex_col()
            .flex_1()
            .bg(p.card_bg)
            .border_1()
            .border_color(p.border)
            .rounded_md()
            .p_3()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pb_2()
                    .border_b_1()
                    .border_color(p.border)
                    .text_xs()
                    .text_color(p.text)
                    .child(
                        div()
                            .id("df-prev-back")
                            .px_2()
                            .py_1()
                            .bg(p.content_bg)
                            .border_1()
                            .border_color(p.border)
                            .rounded_sm()
                            .cursor_pointer()
                            .on_click(cx.listener(|_, _, _, cx| {
                                docfetcher_runtime::set_preview_path(None);
                                cx.notify();
                            }))
                            .child("← Back"),
                    )
                    .child(
                        div()
                            .px_2()
                            .py_0p5()
                            .bg(p.accent)
                            .rounded_sm()
                            .text_color(p.content_bg)
                            .child(prev_ext),
                    )
                    .child(div().flex_1().child(format!("{prev_title} ({match_count} matches)")))
                    .child(
                        div()
                            .id("df-prev-copy-all")
                            .px_2()
                            .py_1()
                            .bg(p.content_bg)
                            .border_1()
                            .border_color(p.border)
                            .rounded_sm()
                            .cursor_pointer()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.write_to_clipboard(gpui_kit::gpui::ClipboardItem::new_string(
                                    prev_copy_text.clone(),
                                ));
                                cx.notify();
                            }))
                            .child(t!("Copy").to_string()),
                    )
                    .child(
                        div()
                            .id("df-prev-open-ext")
                            .px_2()
                            .py_1()
                            .bg(p.content_bg)
                            .border_1()
                            .border_color(p.border)
                            .rounded_sm()
                            .cursor_pointer()
                            .on_click(cx.listener(move |_, _, _, _| {
                                docfetcher_runtime::open_file(&prev_open);
                            }))
                            .child(t!("Open").to_string()),
                    ),
            )
            .child(prev_lines)
    } else {
        div().flex().flex_1().child(results_card)
    };

    let q_for_menu = last_query.clone();

    div()
        .flex()
        .flex_col()
        .size_full()
        .gap_2()
        .p_3()
        .child(top_bar)
        .when(docfetcher_runtime::input_menu_open(), |el| {
            let q_copy = q_for_menu.clone();
            el.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(p.border)
                    .rounded_sm()
                    .text_xs()
                    .text_color(p.text)
                    .child(
                        div()
                            .id("df-in-paste")
                            .px_2()
                            .py_1()
                            .bg(p.content_bg)
                            .border_1()
                            .border_color(p.border)
                            .rounded_sm()
                            .cursor_pointer()
                            .on_click(cx.listener(|_, _, _, cx| {
                                if let Some(item) = cx.read_from_clipboard() {
                                    if let Some(text) = item.text() {
                                        for ch in text.chars() {
                                            if !ch.is_control() {
                                                docfetcher_runtime::append_query_char(&ch.to_string());
                                            }
                                        }
                                    }
                                }
                                docfetcher_runtime::set_input_menu_open(false);
                                cx.notify();
                            }))
                            .child(t!("Paste").to_string()),
                    )
                    .child(
                        div()
                            .id("df-in-copy")
                            .px_2()
                            .py_1()
                            .bg(p.content_bg)
                            .border_1()
                            .border_color(p.border)
                            .rounded_sm()
                            .cursor_pointer()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.write_to_clipboard(gpui_kit::gpui::ClipboardItem::new_string(
                                    q_copy.clone(),
                                ));
                                docfetcher_runtime::set_input_menu_open(false);
                                cx.notify();
                            }))
                            .child(t!("Copy").to_string()),
                    )
                    .child(
                        div()
                            .id("df-in-clear")
                            .px_2()
                            .py_1()
                            .bg(p.content_bg)
                            .border_1()
                            .border_color(p.border)
                            .rounded_sm()
                            .cursor_pointer()
                            .on_click(cx.listener(|_, _, _, cx| {
                                docfetcher_runtime::search("");
                                docfetcher_runtime::set_input_menu_open(false);
                                cx.notify();
                            }))
                            .child(t!("Clear").to_string()),
                    )
                    .child(
                        div()
                            .id("df-in-close")
                            .px_2()
                            .py_1()
                            .cursor_pointer()
                            .on_click(cx.listener(|_, _, _, cx| {
                                docfetcher_runtime::set_input_menu_open(false);
                                cx.notify();
                            }))
                            .child("✕"),
                    ),
            )
        })
        .when(type_dropdown_open, |el| {
            let mut list = div()
                .flex()
                .flex_wrap()
                .gap_1()
                .p_2()
                .bg(p.card_bg)
                .border_1()
                .border_color(p.border)
                .rounded_md()
                .child(
                    div()
                        .id("df-type-all")
                        .px_2()
                        .py_1()
                        .bg(if type_filter.is_none() { p.accent } else { p.content_bg })
                        .border_1()
                        .border_color(p.border)
                        .rounded_sm()
                        .text_xs()
                        .text_color(if type_filter.is_none() { p.content_bg } else { p.text })
                        .cursor_pointer()
                        .on_click(cx.listener(|_, _, _, cx| {
                            docfetcher_runtime::set_type_filter(None);
                            cx.notify();
                        }))
                        .child("All"),
                );
            for ext in SUPPORTED_EXTENSIONS {
                let ext_s = (*ext).to_string();
                let active = type_filter.as_deref() == Some(*ext);
                list = list.child(
                    div()
                        .id(gpui_kit::gpui::SharedString::from(format!("df-type-{ext}")))
                        .px_2()
                        .py_1()
                        .bg(if active { p.accent } else { p.content_bg })
                        .border_1()
                        .border_color(p.border)
                        .rounded_sm()
                        .text_xs()
                        .text_color(if active { p.content_bg } else { p.text })
                        .cursor_pointer()
                        .on_click(cx.listener(move |_, _, _, cx| {
                            docfetcher_runtime::set_type_filter(Some(ext_s.clone()));
                            cx.notify();
                        }))
                        .child(format!(".{}", ext.to_ascii_uppercase())),
                );
            }
            el.child(list)
        })
        .when(docfetcher_runtime::dwg_modal_open(), |el| {
            let dl_state = docfetcher_runtime::dwg_download_state();
            let dwg2dxf_exists = docfetcher_runtime::dwg2dxf_default_path().exists();
            let oda_set = cfg
                .dwg_converter
                .as_ref()
                .is_some_and(|p| p.exists() && !p.to_string_lossy().to_ascii_lowercase().contains("dwg2dxf"));
            let dl_status = match &dl_state {
                DwgDownloadState::Idle => {
                    if dwg2dxf_exists {
                        "Installed".to_string()
                    } else {
                        "Not installed".to_string()
                    }
                }
                DwgDownloadState::Downloading { pct, status } => format!("{status} ({pct}%)"),
                DwgDownloadState::Done(_) => "Installed (100%)".to_string(),
                DwgDownloadState::Error(e) => format!("Error: {e}"),
            };
            el.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(p.accent)
                    .rounded_md()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_sm().text_color(p.text).child("DWG Converter Tools"))
                            .child(
                                div()
                                    .id("df-dwg-modal-close")
                                    .px_2()
                                    .py_1()
                                    .cursor_pointer()
                                    .text_color(p.text)
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        docfetcher_runtime::set_dwg_modal_open(false);
                                        cx.notify();
                                    }))
                                    .child("✕"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .p_2()
                            .bg(p.content_bg)
                            .rounded_sm()
                            .child(div().text_xs().text_color(p.text).child(format!("1. LibreDWG (dwg2dxf): {dl_status}")))
                            .child(
                                div()
                                    .id("df-dwg-auto-dl")
                                    .px_2()
                                    .py_1()
                                    .bg(p.accent)
                                    .rounded_sm()
                                    .text_xs()
                                    .text_color(p.content_bg)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        docfetcher_runtime::start_dwg2dxf_download();
                                        cx.notify();
                                    }))
                                    .child(if dwg2dxf_exists { "Re-download" } else { "Auto Download" }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .p_2()
                            .bg(p.content_bg)
                            .rounded_sm()
                            .child(div().text_xs().text_color(p.text).child(format!(
                                "2. ODA File Converter (Closed-source): {}",
                                if oda_set { "Selected" } else { "Not selected" }
                            )))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("df-oda-dl")
                                            .px_2()
                                            .py_1()
                                            .bg(p.card_bg)
                                            .border_1()
                                            .border_color(p.border)
                                            .rounded_sm()
                                            .text_xs()
                                            .text_color(p.text)
                                            .cursor_pointer()
                                            .on_click(cx.listener(|_, _, _, _| {
                                                let _ = std::process::Command::new("cmd")
                                                    .args(["/C", "start", "", "https://www.opendesign.com/guestfiles/oda_file_converter"])
                                                    .spawn();
                                            }))
                                            .child("Download"),
                                    )
                                    .child(
                                        div()
                                            .id("df-oda-browse")
                                            .px_2()
                                            .py_1()
                                            .bg(p.accent)
                                            .rounded_sm()
                                            .text_xs()
                                            .text_color(p.content_bg)
                                            .cursor_pointer()
                                            .on_click(cx.listener(|_, _, _, cx| {
                                                let (tx, rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
                                                rf_win::sta::run(move |owner| {
                                                    let _ = tx.send(rf_win::dialogs::pick(
                                                        owner,
                                                        t!("Select dwg2dxf / ODAFileConverter"),
                                                        rf_win::dialogs::Pick::File { filters: &[] },
                                                    ));
                                                });
                                                cx.spawn(async move |this, cx| {
                                                    if let Ok(Some(path)) = rx.await {
                                                        docfetcher_runtime::set_dwg_converter(Some(path));
                                                        let _ = this.update(cx, |_, cx| cx.notify());
                                                    }
                                                })
                                                .detach();
                                            }))
                                            .child("Browse..."),
                                    ),
                            ),
                    ),
            )
        })
        .child(main_body)
        .into_any_element()
}
