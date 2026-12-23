//! Small pieces the Services page draws with, in the app's own palette: a
//! button, an icon button, a section title, a status dot and a list row.

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::t;
use crate::theme::{self, Palette};

/// The green of a running server (the app has no "success" colour).
pub fn running_green() -> Hsla {
    rgb(0x2f_a8_4f).into()
}

pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, primary: bool, p: &Palette) -> Stateful<Div> {
    let (bg, fg) = if primary { (p.accent, p.accent_text) } else { (p.hover, p.text) };
    div()
        .id(id)
        .h(px(30.))
        .px_3()
        .flex()
        .items_center()
        .justify_center()
        .gap_1p5()
        .rounded(theme::RADIUS_SM)
        .text_sm()
        .cursor_pointer()
        .bg(bg)
        .text_color(fg)
        .when(!primary, |d| d.border_1().border_color(p.border))
        .hover(|s| s.opacity(0.88))
        .active(|s| s.opacity(0.76))
        .child(label.into())
}

pub fn icon_button(id: impl Into<ElementId>, icon: L, tip: &'static str, p: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(30.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::RADIUS_SM)
        .cursor_pointer()
        .text_color(p.text_secondary)
        .hover(|s| s.bg(p.hover).text_color(p.text))
        .active(|s| s.bg(p.pressed))
        .aria_label(tip)
        .child(Icon::new(icon).size(px(16.)))
}

/// The server's state: a coloured dot and its word.
pub fn status(running: bool, p: &Palette) -> impl IntoElement {
    h_flex()
        .gap_1p5()
        .items_center()
        .child(div().size(px(8.)).rounded_full().bg(if running { running_green() } else { p.text_tertiary }))
        .child(div().text_xs().text_color(p.text_secondary).child(if running { t!("Running") } else { t!("Stopped") }))
}

/// A device is connected: the green dot and its name ("Connected · Galaxy A52").
pub fn connected_status(name: &str, p: &Palette) -> impl IntoElement {
    h_flex()
        .gap_1p5()
        .items_center()
        .child(div().size(px(8.)).rounded_full().bg(running_green()))
        .child(div().text_xs().text_color(p.text_secondary).child(format!("{} · {name}", t!("Connected"))))
}

/// A row of a list: an icon, a name, a quieter note, and what the row ends with.
pub fn list_row(id: impl Into<ElementId>, icon: L, name: impl Into<SharedString>, note: Option<String>, end: Option<AnyElement>, p: &Palette) -> Stateful<Div> {
    let name: SharedString = name.into();
    let shown = crate::rtl::display_text(&name);
    h_flex()
        .id(id)
        .h(px(44.))
        .px_3()
        .gap_3()
        .items_center()
        .rounded(theme::RADIUS_SM)
        .cursor_pointer()
        .hover(|s| s.bg(p.hover))
        .active(|s| s.bg(p.pressed))
        .child(div().size(px(26.)).flex_shrink_0().flex().items_center().justify_center().rounded(px(7.)).bg(p.hover).child(Icon::new(icon).size(px(15.)).text_color(p.accent)))
        .child(
            v_flex().flex_1().min_w_0().child(div().text_sm().truncate().child(shown)).children(
                note.filter(|n| !n.is_empty()).map(|n| div().text_xs().text_color(p.text_secondary).truncate().child(n)),
            ),
        )
        .children(end)
}

/// A row with a check box and its text.
pub fn switch_row(id: &'static str, on: bool, label: String, p: &Palette) -> Stateful<Div> {
    h_flex().id(id).gap_2().items_center().cursor_pointer().child(check_mark(on, p)).child(div().text_sm().child(label))
}

/// The check mark of a switch row.
pub fn check_mark(on: bool, p: &Palette) -> Div {
    let d = div().size(px(16.)).flex_shrink_0().rounded(px(4.)).border_1().border_color(if on { p.accent } else { p.border });
    if on {
        d.bg(p.accent)
            .flex()
            .items_center()
            .justify_center()
            .child(Icon::new(gpui_kit::assets::IconName::Check).size(px(12.)).text_color(p.accent_text))
    } else {
        d
    }
}

/// The empty state under a section.
pub fn empty_state(text: impl Into<SharedString>, p: &Palette) -> Div {
    div().px_3().py_6().text_sm().text_color(p.text_secondary).child(text.into()).bg(p.hover).rounded(theme::RADIUS_SM)
}
