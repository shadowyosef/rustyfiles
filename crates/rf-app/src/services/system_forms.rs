//! The System service's settings dialog: how often, the quota, the interfaces
//! counted, and which metrics show, in which order. It is a `Body` view of
//! `prompt::show_form`, like Web Share's settings.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::input::InputState;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::*;
use rf_sysmon::{Prefs, metric_label};

use crate::prompt::{self, Body};
use crate::t;
use crate::theme::{self, Palette};

pub struct SystemForm {
    prefs: Prefs,
    interval: Entity<InputState>,
    quota_gb: Entity<InputState>,
    /// Every interface Windows has, and whether it is counted.
    interfaces: Vec<(String, bool)>,
}

impl SystemForm {
    pub fn new(prefs: &Prefs, interfaces: Vec<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut input = |value: String, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut s = InputState::new(window, cx);
                s.set_value(value, window, cx);
                s
            })
        };
        let all = prefs.interfaces.is_empty();
        Self {
            prefs: prefs.clone(),
            interval: input(prefs.update_secs.to_string(), cx),
            quota_gb: input((prefs.quota_bytes / (1 << 30)).to_string(), cx),
            interfaces: interfaces.into_iter().map(|name| {
                let on = all || prefs.interfaces.iter().any(|n| n == &name);
                (name, on)
            }).collect(),
        }
    }

    pub fn has_keys(&self, window: &Window, cx: &App) -> bool {
        [&self.interval, &self.quota_gb].iter().any(|i| i.read(cx).focus_handle(cx).is_focused(window))
    }

    pub fn enter(&mut self, first: bool, window: &mut Window, cx: &mut App) {
        let target = if first { &self.interval } else { &self.quota_gb };
        let handle = target.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// The preferences the fields make, or why they make none.
    pub fn values(&self, cx: &App) -> Result<Prefs, String> {
        let update_secs: u32 = self.interval.read(cx).value().trim().parse().map_err(|_| t!("A number of seconds is needed (1 to 60)").to_string())?;
        if !(1..=60).contains(&update_secs) {
            return Err(t!("A number of seconds is needed (1 to 60)").to_string());
        }
        let gb: u64 = self.quota_gb.read(cx).value().trim().parse().map_err(|_| t!("A number of GB is needed (0 for no quota)").to_string())?;
        let mut prefs = self.prefs.clone();
        prefs.update_secs = update_secs;
        prefs.quota_bytes = gb << 30;
        let chosen: Vec<String> = self.interfaces.iter().filter(|(_, on)| *on).map(|(n, _)| n.clone()).collect();
        // every one chosen is the same as none (all of them, also the next new card)
        prefs.interfaces = if chosen.len() == self.interfaces.len() { Vec::new() } else { chosen };
        Ok(prefs)
    }
}

impl Render for SystemForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let border = |focused: bool| if focused { p.accent } else { p.border };
        let focused = |i: &Entity<InputState>, cx: &App| i.read(cx).focus_handle(cx).is_focused(window);
        let mut metrics = v_flex().gap_1();
        let order = self.prefs.order.clone();
        for (i, id) in order.iter().enumerate() {
            let id2 = id.clone();
            let id3 = id.clone();
            let on = self.prefs.is_shown(id);
            metrics = metrics.child(
                h_flex()
                    .id(("sys-metric", i))
                    .h(px(30.))
                    .gap_2()
                    .items_center()
                    .px_2()
                    .rounded(theme::RADIUS_SM)
                    .hover(|s| s.bg(p.hover))
                    .child(check(on, &p))
                    .child(div().flex_1().text_sm().child(crate::i18n::t(metric_label(id))))
                    .child(
                        widgets_up("sys-up", i, "↑", &p, cx, move |f, cx| {
                            f.prefs.move_metric(&id2, true);
                            cx.notify();
                        }),
                    )
                    .child(
                        widgets_up("sys-down", i, "↓", &p, cx, move |f, cx| {
                            f.prefs.move_metric(&id3, false);
                            cx.notify();
                        }),
                    )
                    .on_click(cx.listener(move |f, _, _, cx| {
                        let id = f.prefs.order.get(i).cloned().unwrap_or_default();
                        let on = f.prefs.is_shown(&id);
                        f.prefs.show(&id, !on);
                        cx.notify();
                    })),
            );
        }
        let quota_down_only = self.prefs.quota_down_only;
        let mut interfaces = v_flex().gap_1();
        for (i, (name, on)) in self.interfaces.clone().into_iter().enumerate() {
            interfaces = interfaces.child(
                h_flex()
                    .id(("sys-if", i))
                    .h(px(28.))
                    .gap_2()
                    .items_center()
                    .px_2()
                    .rounded(theme::RADIUS_SM)
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(check(on, &p))
                    .child(div().text_sm().truncate().child(name.clone()))
                    .on_click(cx.listener(move |f, _, _, cx| {
                        if let Some((_, on)) = f.interfaces.get_mut(i) {
                            *on = !*on;
                        }
                        cx.notify();
                    })),
            );
        }
        v_flex()
            .gap_3()
            .child(field(t!("Update every (seconds, 1 to 60)"), prompt::text_box(&self.interval, false, None, border(focused(&self.interval, cx)), &p), &p))
            .child(field(t!("Quota (GB, 0 = none)"), prompt::text_box(&self.quota_gb, false, None, border(focused(&self.quota_gb, cx)), &p), &p))
            .child(check_row("sys-quota-down", quota_down_only, t!("The quota counts downloads only").to_string(), &p).on_click(cx.listener(|f, _, _, cx| {
                f.prefs.quota_down_only = !f.prefs.quota_down_only;
                cx.notify();
            })))
            .child(div().text_xs().text_color(p.text_secondary).child(t!("Metrics (a click shows or hides, arrows order them)")))
            .child(metrics)
            .child(div().text_xs().text_color(p.text_secondary).child(t!("Network interfaces counted")))
            .child(interfaces)
    }
}

fn widgets_up(
    id: &'static str,
    i: usize,
    label: &'static str,
    p: &Palette,
    cx: &mut Context<SystemForm>,
    run: impl Fn(&mut SystemForm, &mut Context<SystemForm>) + 'static,
) -> impl IntoElement {
    div()
        .id((id, i))
        .size(px(20.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .cursor_pointer()
        .text_xs()
        .text_color(p.text_secondary)
        .hover(|s| s.bg(p.pressed).text_color(p.text))
        .child(label)
        .on_click(cx.listener(move |f, _, _, cx| {
            cx.stop_propagation();
            run(f, cx)
        }))
}

fn field(label: impl Into<SharedString>, control: impl IntoElement, p: &Palette) -> impl IntoElement {
    v_flex().gap_1().child(div().text_xs().text_color(p.text_secondary).child(label.into())).child(control)
}

fn check_row(id: &'static str, on: bool, label: String, p: &Palette) -> Stateful<Div> {
    h_flex().id(id).gap_2().items_center().cursor_pointer().child(check(on, p)).child(div().text_sm().child(label))
}

fn check(on: bool, p: &Palette) -> Div {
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

/// The [`Body`] `prompt::show_form` takes: the form is made inside the dialog's
/// own window (its text boxes belong there) and handed back through `slot`.
pub fn body(prefs: Prefs, interfaces: Vec<String>, slot: Rc<RefCell<Option<Entity<SystemForm>>>>) -> crate::prompt::MakeBody {
    Box::new(move |_submit, window, cx| {
        let form = cx.new(|cx| SystemForm::new(&prefs, interfaces.clone(), window, cx));
        *slot.borrow_mut() = Some(form.clone());
        let keys_form = form.clone();
        let enter_form = form.clone();
        let keys: Rc<dyn Fn(&Window, &App) -> bool> = Rc::new(move |window, cx| keys_form.read(cx).has_keys(window, cx));
        let enter: Rc<dyn Fn(bool, &mut Window, &mut App)> = Rc::new(move |first, window, cx| {
            let _ = enter_form.update(cx, |f, cx| f.enter(first, window, cx));
        });
        Body { view: form.into(), has_keys: keys, enter }
    })
}
