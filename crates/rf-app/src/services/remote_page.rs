//! Browsing another device's Web Share server inside the app: its roots, one
//! folder at a time, and a file downloaded into Downloads. The sign-in (if the
//! device asks for one) is asked once and kept for this app run.

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use share_core::discovery::DiscoveredServer;

use crate::t;
use crate::theme::Palette;

use super::share_client::{Entry, Info, Root, ShareClient};
use super::view::ServicesView;
use super::widgets;

/// One device being browsed and where in it we are.
pub struct RemoteShare {
    pub client: ShareClient,
    pub device: DiscoveredServer,
    pub info: Info,
    pub roots: Vec<Root>,
    pub root: String,
    pub path: String,
    /// The root list is showing: `root` and `path` stay kept for the way back in.
    pub at_roots: bool,
    pub entries: Vec<Entry>,
    pub loading: bool,
    pub error: Option<String>,
}

pub fn render(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let Some(session) = view.remote.as_ref() else { return div().into_any_element() };
    let device = session.device.clone();
    let (roots, root, path) = (session.roots.clone(), session.root.clone(), session.path.clone());
    let at_roots = session.at_roots;
    // At the root list the kept path is not drawn: the roots are what is open.
    let entries = if at_roots { Vec::new() } else { session.entries.clone() };
    let (loading, error) = (session.loading, session.error.clone());
    let signed_in = session.client.signed_in();
    let generic = session.client.is_generic();
    let password_needed = session.info.password;
    let base = session.client.base().to_string();

    let mut col = v_flex().id("svc-remote").flex_1().min_h_0().overflow_y_scroll().px_4().pb_6().gap_1();
    col = col.child(
        h_flex()
            .pt_3()
            .pb_2()
            .gap_2()
            .items_center()
            .child(widgets::button("svc-remote-back", t!("Back"), false, p).on_click(cx.listener(|v, _, _, cx| v.remote_back(cx))))
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).truncate().child(if session.info.name.is_empty() { device.name.clone() } else { session.info.name.clone() }))
                    .child(div().text_xs().text_color(p.text_secondary).truncate().child(base.clone())),
            )
            .children(signed_in.then(|| widgets::button("svc-remote-logout", t!("Sign out"), false, p).on_click(cx.listener(|v, _, _, cx| v.remote_sign_out(cx))))),
    );

    if let Some(error) = error.clone() {        col = col.child(
            h_flex()
                .gap_2()
                .items_center()
                .px_1()
                .py_2()
                .child(div().text_xs().text_color(p.danger).child(error))
                .child(widgets::button("svc-remote-retry", t!("Sign in"), false, p).on_click(cx.listener(|v, _, window, cx| v.ask_share_password(window, cx)))),
        );
    }
    if loading {
        col = col.child(div().px_1().py_3().text_sm().text_color(p.text_secondary).child(t!("Loading...")));
    }
    if password_needed && !signed_in && !loading && error.is_none() {
        col = col.child(
            h_flex()
                .gap_2()
                .items_center()
                .px_1()
                .py_2()
                .child(div().text_xs().text_color(p.text_secondary).child(t!("This device asks for its password.")))
                .child(widgets::button("svc-remote-signin", t!("Sign in"), true, p).on_click(cx.listener(|v, _, window, cx| v.ask_share_password(window, cx)))),
        );
    }
    if signed_in {
        col = col.child(
            h_flex()
                .gap_2()
                .items_center()
                .px_1()
                .pb_2()
                .child(widgets::button("svc-remote-newdir", t!("New folder"), false, p).on_click(cx.listener(|v, _, window, cx| v.remote_new_folder(window, cx))))
                .child(widgets::button("svc-remote-sync", t!("Sync"), false, p).on_click(cx.listener(|v, _, window, cx| v.new_sync_options(window, cx)))),
        );
    }
    // the device's roots as chips
    if !roots.is_empty() {
        let mut chips = h_flex().gap_1().flex_wrap().px_1().pb_2();
        for (i, r) in roots.iter().enumerate() {
            let id = r.id.clone();
            let here = !at_roots && r.id == root;
            chips = chips.child(
                widgets::button(("svc-remote-root", i), r.label.clone(), here, p)
                    .on_click(cx.listener(move |v, _, _, cx| v.remote_enter_root(id.clone(), cx))),
            );
        }
        col = col.child(chips);
    }
    if !root.is_empty() {
        col = col.child(breadcrumb(view, &root, &path, at_roots, p, cx));
    }
    if !loading && entries.is_empty() && error.is_none() && !root.is_empty() && !at_roots {
        col = col.child(widgets::empty_state(t!("This folder is empty."), p));
    }
    for (i, entry) in entries.into_iter().enumerate() {
        let dir = entry.is_dir();
        let (remote_path, name) = (entry.path.clone(), entry.name.clone());
        let size = (!dir).then(|| div().text_xs().text_color(p.text_secondary).child(rf_core::format::size(entry.size)));
        let (del_path, del_name) = (remote_path.clone(), name.clone());
        let (ren_path, ren_name) = (remote_path.clone(), name.clone());
        let delete = (!generic).then(|| {
            widgets::icon_button(("svc-remote-del", i), L::X, "Delete", p).on_click(cx.listener(move |v, _, window, cx| {
                cx.stop_propagation();
                v.remote_delete(del_path.clone(), del_name.clone(), window, cx);
            }))
        });
        let rename = (!generic).then(|| {
            widgets::icon_button(("svc-remote-ren", i), L::Pencil, "Rename", p).on_click(cx.listener(move |v, _, window, cx| {
                cx.stop_propagation();
                v.remote_rename(ren_path.clone(), ren_name.clone(), window, cx);
            }))
        });
        let end = h_flex().gap_2().items_center().children(size).children(rename).children(delete).into_any_element();
        col = col.child(
            widgets::list_row(("svc-remote-row", i), if dir { L::Folder } else { L::File }, name.clone(), None, Some(end), p).on_click(
                cx.listener(move |v, _, _, cx| {
                    if dir {
                        let root = v.remote_root();
                        v.remote_go(root, remote_path.clone(), cx);
                    } else {
                        v.remote_download(remote_path.clone(), name.clone(), cx);
                    }
                }),
            ),
        );
    }
    col.into_any_element()
}

fn breadcrumb(view: &ServicesView, root: &str, path: &str, at_roots: bool, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let label = view.remote.as_ref().and_then(|s| s.roots.iter().find(|r| r.id == root)).map(|r| r.label.clone()).unwrap_or_else(|| root.to_string());
    let mut row = h_flex().gap_1().items_center().flex_wrap().px_1().pb_2();
    row = row.child(crumb("svc-remote-crumb-all", t!("All").to_string(), at_roots, p).on_click(cx.listener(|v, _, _, cx| v.remote_roots(cx))));
    row = row.child(div().text_xs().text_color(p.text_tertiary).child("/"));
    let at_root = !at_roots && path.is_empty();
    row = row.child(crumb("svc-remote-crumb-root", label, at_root, p).on_click(cx.listener(|v, _, _, cx| {
        let root = v.remote_root();
        v.remote_go(root, String::new(), cx);
    })));
    let mut so_far = String::new();
    for part in path.split('/').filter(|p| !p.is_empty()) {
        if !so_far.is_empty() {
            so_far.push('/');
        }
        so_far.push_str(part);
        let target = so_far.clone();
        let here = target == path;
        row = row.child(
            crumb(format!("svc-remote-crumb-{target}"), part.to_string(), here, p)
                .on_click(cx.listener(move |v, _, _, cx| v.remote_go(v.remote_root(), target.clone(), cx))),
        );
    }
    row.into_any_element()
}

fn crumb(id: impl Into<ElementId>, label: String, here: bool, p: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded(px(4.))
        .text_xs()
        .cursor_pointer()
        .when(here, |d| d.text_color(p.text).font_weight(FontWeight::MEDIUM))
        .when(!here, |d| d.text_color(p.text_secondary).hover(|s| s.bg(p.hover)))
        .child(crate::rtl::display_text(&label))
}
