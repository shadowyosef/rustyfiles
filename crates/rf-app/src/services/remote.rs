//! Browsing one device's Web Share server inside the Services page: its
//! folders (a click goes in), its files (a click downloads into Downloads),
//! with a breadcrumb and a sign-out.

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::t;
use crate::theme::Palette;

use super::view::ServicesView;
use super::widgets;

pub fn render(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let Some(session) = view.remote.as_ref() else { return div().into_any_element() };
    let device = session.device.clone();
    let path = session.path.clone();
    let entries = session.entries.clone();
    let (loading, error) = (session.loading, session.error.clone());
    let base = device.http_base().unwrap_or_default();

    let mut col = v_flex().id("svc-remote").flex_1().min_h_0().overflow_y_scroll().px_4().pb_6().gap_1();
    col = col.child(
        h_flex()
            .pt_3()
            .pb_2()
            .gap_2()
            .items_center()
            .child(widgets::button("svc-remote-back", t!("Back"), false, p).on_click(cx.listener(|v, _, _, cx| v.back_to_devices(cx))))
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).truncate().child(device.name.clone()))
                    .child(div().text_xs().text_color(p.text_secondary).truncate().child(base.trim_start_matches("http://").to_string())),
            )
            .child(widgets::button("svc-remote-signout", t!("Sign out"), false, p).on_click(cx.listener(|v, _, _, cx| v.sign_out(cx)))),
    );
    if !device.read_only {
        col = col.child(
            h_flex().px_1().pb_2().gap_2().items_center().child(
                widgets::button("svc-remote-upload", t!("Upload"), false, p).on_click(cx.listener(|v, _, _, cx| v.upload(cx))),
            ),
        );
    }

    // The breadcrumb: / then one part per click.
    let mut crumbs = h_flex().gap_1().items_center().flex_wrap().px_1().pb_2();
    crumbs = crumbs.child(crumb("svc-crumb-root", "/".to_string(), path.is_empty(), p).on_click(cx.listener(|v, _, _, cx| v.go_remote(String::new(), cx))));
    let mut so_far = String::new();
    for part in path.split('/').filter(|p| !p.is_empty()) {
        if !so_far.is_empty() {
            so_far.push('/');
        }
        so_far.push_str(part);
        let target = so_far.clone();
        let here = target == path;
        crumbs = crumbs.child(
            crumb(format!("svc-crumb-{target}"), part.to_string(), here, p)
                .on_click(cx.listener(move |v, _, _, cx| v.go_remote(target.clone(), cx))),
        );
    }
    col = col.child(crumbs);

    if let Some(error) = error.clone() {
        col = col.child(
            h_flex()
                .gap_2()
                .items_center()
                .px_1()
                .py_2()
                .child(div().text_xs().text_color(p.danger).child(error))
                .child(widgets::button("svc-remote-retry", t!("Sign in again"), false, p).on_click(cx.listener(|v, _, window, cx| {
                    let device = v.remote.as_ref().map(|s| s.device.clone());
                    if let Some(device) = device {
                        v.sessions.remove(&device.id);
                        v.connect(device, window, cx);
                    }
                }))),
        );
    }
    if loading {
        col = col.child(div().px_1().py_3().text_sm().text_color(p.text_secondary).child(t!("Loading...")));
    }
    if !loading && entries.is_empty() && error.is_none() {
        col = col.child(widgets::empty_state(t!("This folder is empty."), p));
    }
    for (i, entry) in entries.into_iter().enumerate() {
        let name = entry.name.clone();
        let end = (!entry.dir)
            .then(|| div().text_xs().text_color(p.text_secondary).child(rf_core::format::size(entry.size)).into_any_element());
        let row = widgets::list_row(("svc-remote-row", i), if entry.dir { L::Folder } else { L::File }, entry.name.clone(), None, end, p);
        if entry.dir {
            let target = join(&path, &name);
            col = col.child(row.on_click(cx.listener(move |v, _, _, cx| v.go_remote(target.clone(), cx))));
        } else {
            col = col.child(row.on_click(cx.listener(move |v, _, _, cx| v.download(name.clone(), cx))));
        }
    }
    col.into_any_element()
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

fn join(base: &str, name: &str) -> String {
    if base.is_empty() { name.to_string() } else { format!("{base}/{name}") }
}

#[cfg(test)]
mod tests {
    use super::join;

    #[test]
    fn remote_paths_join_with_one_slash() {
        assert_eq!(join("", "a"), "a");
        assert_eq!(join("a", "b"), "a/b");
        assert_eq!(join("a/b", "c"), "a/b/c");
    }
}
