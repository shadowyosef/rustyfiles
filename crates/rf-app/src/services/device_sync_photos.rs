//! TwinDesk-style Photos gallery page for Device Sync.
//! Displays phone albums on the left (received via ModuleSync `"photos"/"albums"`)
//! and a media grid on the right (received via `"photos"/"list"` and `"thumb"`).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use base64::Engine as _;
use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::t;
use crate::theme::{self, Palette};

use super::device_sync_page::card;
use super::view::ServicesView;
use super::widgets;

/// One album entry in the left sidebar.
#[derive(Clone, Debug, serde::Deserialize)]
pub struct PhotoAlbum {
    pub name: String,
    #[serde(default)]
    pub count: usize,
}

/// One photo/video item from the phone's MediaStore.
#[derive(Clone, Debug, serde::Deserialize)]
pub struct PhotoItem {
    pub id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub album: String,
    #[serde(default, rename = "isVideo")]
    pub is_video: bool,
    #[serde(default)]
    pub size: u64,
    #[serde(default, rename = "dateSec")]
    pub date_sec: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PhotoViewMode {
    #[default]
    Grid,
    Large,
    List,
}

#[derive(Default)]
struct PhotosState {
    albums: Vec<PhotoAlbum>,
    selected_album: String,
    items: Vec<PhotoItem>,
    /// Live in-memory decoded thumbnails streamed from the phone (no disk cache).
    thumbs: HashMap<i64, Arc<RenderImage>>,
    /// Item ids for which a `thumb_req` has already been sent (prevents duplicate spam).
    requested_thumbs: HashSet<i64>,
    selected_item: Option<i64>,
    selected_items: HashSet<i64>,
    view_mode: PhotoViewMode,
    ctx_item: Option<i64>,
    limit: usize,
    loading_more: bool,
    has_more: bool,
}

thread_local! {
    static SCROLL: ScrollHandle = ScrollHandle::new();
}

fn decode_thumb(b64: &str) -> Option<Arc<RenderImage>> {
    let raw = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let mut rgba = image::load_from_memory(&raw).ok()?.into_rgba8();
    // GPUI RenderImage expects BGRA pixel order.
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let frame = image::Frame::new(rgba);
    Some(Arc::new(RenderImage::new(vec![frame])))
}

fn state() -> &'static Mutex<PhotosState> {
    static STATE: OnceLock<Mutex<PhotosState>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(PhotosState {
            selected_album: "All".into(),
            limit: 120,
            has_more: true,
            ..Default::default()
        })
    })
}

/// Receives a `ModuleSync` message for the `"photos"` module from the phone.
pub fn handle_module_sync(kind: &str, payload: serde_json::Value) {
    let Ok(mut s) = state().lock() else { return };
    match kind {
        "albums" => {
            if let Ok(albums) = serde_json::from_value::<Vec<PhotoAlbum>>(payload) {
                s.albums = albums;
            }
        }
        "list" => {
            if let Ok(items) = serde_json::from_value::<Vec<PhotoItem>>(payload) {
                let cached: HashSet<i64> = s.thumbs.keys().copied().collect();
                s.requested_thumbs.retain(|id| cached.contains(id));
                s.has_more = if s.loading_more {
                    items.len() > s.items.len()
                } else {
                    !items.is_empty()
                };
                s.items = items;
                s.selected_item = None;
                s.loading_more = false;
            }
        }
        "thumb" => {
            if let (Some(id), Some(data)) = (payload["id"].as_i64(), payload["data"].as_str()) {
                if !data.is_empty() {
                    if let Some(decoded) = decode_thumb(data) {
                        s.thumbs.insert(id, decoded);
                    }
                }
            }
        }
        _ => {}
    }
}

pub fn render(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let target = view.device_sync_ui.selected.clone().unwrap_or_default();
    let device_name = view.device_sync_ui.target_name(&target);
    let connected = view.device_sync.is_connected(&target);

    let scroll_handle = SCROLL.with(|s| s.clone());
    let (albums, selected_album, items, selected_item, selected_items, view_mode, thumbs, missing_thumbs, load_more_req) = {
        let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
        let albums = if s.albums.is_empty() {
            vec![PhotoAlbum { name: "All".into(), count: 0 }]
        } else {
            s.albums.clone()
        };
        let missing: Vec<i64> = if connected && !target.is_empty() {
            s.items
                .iter()
                .filter(|item| !s.thumbs.contains_key(&item.id) && !s.requested_thumbs.contains(&item.id))
                .take(24)
                .map(|item| item.id)
                .collect()
        } else {
            Vec::new()
        };
        for id in &missing {
            s.requested_thumbs.insert(*id);
        }
        let max_off = scroll_handle.max_offset();
        let off = scroll_handle.offset();
        let near_bottom = max_off.y > px(0.) && -off.y >= (max_off.y - px(350.)).max(px(0.));
        let load_more_req = if connected && !target.is_empty() && near_bottom && !s.loading_more && s.has_more && !s.items.is_empty() {
            s.loading_more = true;
            s.limit = s.items.len() + 120;
            Some((s.selected_album.clone(), s.limit))
        } else {
            None
        };
        (albums, s.selected_album.clone(), s.items.clone(), s.selected_item, s.selected_items.clone(), s.view_mode, s.thumbs.clone(), missing, load_more_req)
    };
    if let Some((album, limit)) = load_more_req {
        let runtime = view.device_sync.clone();
        let t = target.clone();
        cx.spawn(async move |_this, cx| {
            cx.background_executor()
                .spawn(async move {
                    let _ = runtime.send_module_sync(
                        &t,
                        "photos",
                        "list_req",
                        serde_json::json!({ "album": album, "limit": limit }),
                    );
                })
                .await;
        })
        .detach();
    }
    if !missing_thumbs.is_empty() {
        let runtime = view.device_sync.clone();
        let t = target.clone();
        cx.spawn(async move |_this, cx| {
            cx.background_executor()
                .spawn(async move {
                    for id in missing_thumbs {
                        let _ = runtime.send_module_sync(
                            &t,
                            "photos",
                            "thumb_req",
                            serde_json::json!({ "id": id }),
                        );
                    }
                })
                .await;
        })
        .detach();
    }

    let mut album_col = v_flex()
        .id("ph-albums-scroll")
        .w(px(170.))
        .h_full()
        .min_h_0()
        .flex_shrink_0()
        .overflow_y_scroll()
        .gap_1()
        .p_2()
        .rounded(theme::RADIUS_SM)
        .border_1()
        .border_color(p.border)
        .bg(p.content_bg);

    for (i, a) in albums.iter().enumerate() {
        let active = a.name == selected_album;
        let album_name = a.name.clone();
        let target_for_click = target.clone();
        album_col = album_col.child(
            h_flex()
                .id(("ph-album", i))
                .h(px(30.))
                .px_2()
                .gap_2()
                .items_center()
                .rounded(theme::RADIUS_SM)
                .cursor_pointer()
                .when(active, |r| r.bg(p.accent).text_color(p.accent_text))
                .when(!active, |r| r.hover(|s| s.bg(p.hover)))
                .on_click(cx.listener(move |v, _, _, cx| {
                    if let Ok(mut s) = state().lock() {
                        s.selected_album = album_name.clone();
                        s.limit = 120;
                        s.loading_more = false;
                    }
                    if !target_for_click.is_empty() {
                        let runtime = v.device_sync.clone();
                        let t = target_for_click.clone();
                        let album = album_name.clone();
                        v.run_ds(
                            cx,
                            move || {
                                runtime.send_module_sync(
                                    &t,
                                    "photos",
                                    "list_req",
                                    serde_json::json!({ "album": album, "limit": 120 }),
                                )
                            },
                            |_, _, _| {},
                        );
                    } else {
                        cx.notify();
                    }
                }))
                .child(Icon::new(L::Image).size(px(13.)).flex_shrink_0())
                .child(div().flex_1().min_w_0().text_xs().truncate().child(a.name.clone()))
                .child(div().text_xs().opacity(0.7).child(format!("{}", a.count))),
        );
    }

    let grid: AnyElement = if items.is_empty() {
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p_3()
            .gap_2()
            .items_center()
            .justify_center()
            .rounded(theme::RADIUS_SM)
            .border_1()
            .border_color(p.border)
            .bg(p.content_bg)
            .child(Icon::new(L::Image).size(px(28.)).text_color(p.text_tertiary))
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(format!("Photos · {device_name}")))
            .child(div().text_xs().text_color(p.text_secondary).child(if connected {
                "Select an album to stream media live.".to_string()
            } else {
                t!("Connect to the device first").to_string()
            }))
            .into_any_element()
    } else {
        let mut tiles = h_flex().flex_wrap().gap_2().items_start();
        for (idx, item) in items.iter().enumerate() {
            let icon = if item.is_video { L::Film } else { L::Image };
            let is_selected = selected_item == Some(item.id) || selected_items.contains(&item.id);
        let tile_w = match view_mode {
            PhotoViewMode::Grid => px(116.),
            PhotoViewMode::Large => px(180.),
            PhotoViewMode::List => px(420.),
        };
            let thumb = thumbs.get(&item.id).cloned();
            let has_thumb = thumb.is_some();
            let item_id = item.id;
            let target_click = target.clone();
            tiles = tiles.child(
                v_flex()
                    .id(("ph-tile", idx))
                    .w(tile_w)
                    .p_1p5()
                    .gap_1()
                    .rounded(theme::RADIUS_SM)
                    .border_1()
                    .border_color(if is_selected { p.accent } else { p.border })
                    .bg(if is_selected { p.accent.opacity(0.12) } else { p.tile_bg })
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |_, _, _, cx| {
                        if let Ok(mut s) = state().lock() {
                            s.selected_item = Some(item_id);
                            s.selected_items.insert(item_id);
                            s.ctx_item = Some(item_id);
                        }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |v, ev: &ClickEvent, _, cx| {
                        if let Ok(mut s) = state().lock() {
                            s.ctx_item = None;
                            if ev.modifiers().control {
                                if !s.selected_items.remove(&item_id) {
                                    s.selected_items.insert(item_id);
                                }
                                s.selected_item = Some(item_id);
                            } else {
                                s.selected_items.clear();
                                s.selected_items.insert(item_id);
                                s.selected_item = Some(item_id);
                            }
                        }
                        if !has_thumb && !target_click.is_empty() {
                            let runtime = v.device_sync.clone();
                            let t = target_click.clone();
                            v.run_ds(
                                cx,
                                move || {
                                    runtime.send_module_sync(
                                        &t,
                                        "photos",
                                        "thumb_req",
                                        serde_json::json!({ "id": item_id }),
                                    )
                                },
                                |_, _, _| {},
                            );
                        } else {
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .h(px(74.))
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .rounded(theme::RADIUS_SM)
                            .bg(p.content_bg)
                            .child(match thumb {
                                Some(image) => img(image)
                                    .size_full()
                                    .object_fit(ObjectFit::Cover)
                                    .into_any_element(),
                                None => Icon::new(icon)
                                    .size(px(24.))
                                    .text_color(p.text_tertiary)
                                    .into_any_element(),
                            }),
                    )
                    .child(div().text_xs().truncate().child(item.name.clone()))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_xs().text_color(p.text_tertiary).truncate().child(item.album.clone()))
                            .when(item.is_video, |r| {
                                r.child(div().text_xs().text_color(p.accent).child("VID"))
                            }),
                    ),
            );
        }
        let target_key = target.clone();
        let album_key = selected_album.clone();
        v_flex()
            .id("ph-items-scroll")
            .track_scroll(&scroll_handle)
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p_2()
            .overflow_y_scroll()
            .on_key_down(cx.listener(move |v, ev: &KeyDownEvent, _, cx| {
                let key = ev.keystroke.key.as_str();
                if ev.keystroke.modifiers.control && key.eq_ignore_ascii_case("a") {
                    if let Ok(mut s) = state().lock() {
                        s.selected_items = s.items.iter().map(|it| it.id).collect();
                        s.selected_item = s.items.first().map(|it| it.id);
                    }
                    cx.notify();
                } else if key == "f5" && !target_key.is_empty() {
                    let runtime = v.device_sync.clone();
                    let t = target_key.clone();
                    let album = album_key.clone();
                    v.run_ds(cx, move || runtime.send_module_sync(&t, "photos", "list_req", serde_json::json!({ "album": album, "limit": 120 })), |_, _, _| {});
                } else if (key == "delete" || key == "f2") && !target_key.is_empty() {
                    let sel = state().lock().ok().and_then(|s| s.selected_item);
                    if let Some(id) = sel {
                        let cmd = if key == "delete" { "delete_req" } else { "rename_req" };
                        let runtime = v.device_sync.clone();
                        let t = target_key.clone();
                        v.run_ds(cx, move || runtime.send_module_sync(&t, "photos", cmd, serde_json::json!({ "id": id })), |_, _, _| {});
                    }
                }
            }))
            .rounded(theme::RADIUS_SM)
            .border_1()
            .border_color(p.border)
            .bg(p.content_bg)
            .child(tiles)
            .into_any_element()
    };

    let body = h_flex()
        .flex_1()
        .min_h_0()
        .gap_2()
        .items_stretch()
        .child(album_col)
        .child(grid);

    let target_refresh = target.clone();
    let album_refresh = selected_album.clone();
    let end = h_flex()
        .gap_1()
        .items_center()
        .child(
            widgets::button("ph-view-grid", "Grid", view_mode == PhotoViewMode::Grid, p).on_click(cx.listener(|_, _, _, cx| {
                if let Ok(mut s) = state().lock() { s.view_mode = PhotoViewMode::Grid; }
                cx.notify();
            })),
        )
        .child(
            widgets::button("ph-view-large", "Large", view_mode == PhotoViewMode::Large, p).on_click(cx.listener(|_, _, _, cx| {
                if let Ok(mut s) = state().lock() { s.view_mode = PhotoViewMode::Large; }
                cx.notify();
            })),
        )
        .child(
            widgets::button("ph-view-list", "List", view_mode == PhotoViewMode::List, p).on_click(cx.listener(|_, _, _, cx| {
                if let Ok(mut s) = state().lock() { s.view_mode = PhotoViewMode::List; }
                cx.notify();
            })),
        )
        .when(!items.is_empty(), |r| {
            r.child(
                widgets::button("ph-sel-all", "All", !selected_items.is_empty() && selected_items.len() == items.len(), p).on_click(cx.listener(|_, _, _, cx| {
                    if let Ok(mut s) = state().lock() {
                        if s.selected_items.len() == s.items.len() {
                            s.selected_items.clear();
                            s.selected_item = None;
                        } else {
                            s.selected_items = s.items.iter().map(|it| it.id).collect();
                            s.selected_item = s.items.first().map(|it| it.id);
                        }
                    }
                    cx.notify();
                })),
            )
        })
        .when(selected_item.is_some() && connected, |row| {
            let sel_id = selected_item.unwrap_or_default();
            let t_dl = target.clone();
            let t_mv = target.clone();
            let t_rn = target.clone();
            let t_del = target.clone();
            let t_sh = target.clone();
            row.child(
                widgets::icon_button("ph-shelf", L::Share2, "Send to Shelf", p).on_click(cx.listener(move |v, _, _, cx| {
                    let runtime = v.device_sync.clone();
                    let t = t_sh.clone();
                    v.run_ds(
                        cx,
                        move || {
                            runtime.send_module_sync(
                                &t,
                                "shelf",
                                "add",
                                serde_json::json!({ "id": sel_id }),
                            )
                        },
                        |_, _, _| {},
                    );
                })),
            )
            .child(
                widgets::icon_button("ph-download", L::Download, "Download", p).on_click(cx.listener(move |v, _, _, cx| {
                    let runtime = v.device_sync.clone();
                    let t = t_dl.clone();
                    let tr_id = super::device_sync_transfers::start_transfer(format!("Photo {sel_id}"), 0, None);
                    v.run_ds(
                        cx,
                        move || {
                            let res = runtime.send_module_sync(
                                &t,
                                "photos",
                                "download_req",
                                serde_json::json!({ "id": sel_id }),
                            );
                            let status = if res.is_ok() {
                                super::device_sync_transfers::TransferStatus::Done
                            } else {
                                super::device_sync_transfers::TransferStatus::Error
                            };
                            super::device_sync_transfers::update_transfer(tr_id, 0, 0, status);
                            res
                        },
                        |_, _, _| {},
                    );
                })),
            )
            .child(
                widgets::icon_button("ph-move", L::FolderInput, "Move", p).on_click(cx.listener(move |v, _, _, cx| {
                    let runtime = v.device_sync.clone();
                    let t = t_mv.clone();
                    v.run_ds(
                        cx,
                        move || {
                            runtime.send_module_sync(
                                &t,
                                "photos",
                                "move_req",
                                serde_json::json!({ "id": sel_id }),
                            )
                        },
                        |_, _, _| {},
                    );
                })),
            )
            .child(
                widgets::icon_button("ph-rename", L::Pencil, "Rename", p).on_click(cx.listener(move |v, _, _, cx| {
                    let runtime = v.device_sync.clone();
                    let t = t_rn.clone();
                    v.run_ds(
                        cx,
                        move || {
                            runtime.send_module_sync(
                                &t,
                                "photos",
                                "rename_req",
                                serde_json::json!({ "id": sel_id }),
                            )
                        },
                        |_, _, _| {},
                    );
                })),
            )
            .child(
                widgets::icon_button("ph-delete", L::Trash, "Delete", p).on_click(cx.listener(move |v, _, _, cx| {
                    let runtime = v.device_sync.clone();
                    let t = t_del.clone();
                    v.run_ds(
                        cx,
                        move || {
                            runtime.send_module_sync(
                                &t,
                                "photos",
                                "delete_req",
                                serde_json::json!({ "id": sel_id }),
                            )
                        },
                        |_, _, _| {},
                    );
                })),
            )
        })
        .child(
            widgets::icon_button(
                "ph-mount",
                L::HardDrive,
                if view
                    .device_sync_ui
                    .selected
                    .as_deref()
                    .and_then(super::device_sync_mount::is_mounted)
                    .is_some()
                {
                    "Unmount"
                } else {
                    "Mount"
                },
                p,
            )
            .on_click(cx.listener(|v, _, _, cx| v.device_sync_toggle_mount(cx))),
        )
        .child(widgets::icon_button("ph-refresh", L::RefreshCw, "Refresh", p).on_click(cx.listener(move |v, _, _, cx| {
            if let Ok(mut s) = state().lock() {
                s.limit = 120;
                s.loading_more = false;
            }
            if !target_refresh.is_empty() {
                let runtime = v.device_sync.clone();
                let t = target_refresh.clone();
                let album = album_refresh.clone();
                v.run_ds(
                    cx,
                    move || {
                        runtime.send_module_sync(
                            &t,
                            "photos",
                            "list_req",
                            serde_json::json!({ "album": album, "limit": 120 }),
                        )
                    },
                    |_, _, _| {},
                );
            }
        })))
        .child(
            widgets::icon_button(
                "ph-full",
                if view.device_sync_ui.storage_full { L::Minimize2 } else { L::Maximize2 },
                if view.device_sync_ui.storage_full { "Exit fullscreen" } else { "Fullscreen" },
                p,
            )
            .on_click(cx.listener(|v, _, _, cx| {
                v.device_sync_ui.storage_full = !v.device_sync_ui.storage_full;
                cx.notify();
            })),
        )
        .child(widgets::icon_button("ph-close", L::X, "Close", p).on_click(cx.listener(|v, _, _, cx| v.device_sync_close(cx))))
        .into_any_element();

    card(L::Image, "Photos".to_string(), Some(end), body.into_any_element(), p)
        .flex_1()
        .min_h_0()
        .into_any_element()
}
