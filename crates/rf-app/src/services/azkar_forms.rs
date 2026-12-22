//! The Azkar settings dialog: where a reminder shows, its island and toast,
//! how long it stays, its scale and its sound. It is a `Body` view of
//! `prompt::show_form`, made inside the dialog's own window (see
//! `system_forms`: an `InputState` made in the page's window hangs the dialog).

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::*;
use rf_azkar::{Place, Settings};

use crate::prompt::{self, Body};
use crate::t;
use crate::theme::{self, Palette};

use super::widgets;

pub struct AzkarForm {
    settings: Settings,
}

impl AzkarForm {
    pub fn new(settings: Settings) -> Self {
        Self { settings }
    }

    /// The settings the rows make.
    pub fn values(&self) -> Settings {
        self.settings.clone()
    }
}

/// The seconds and scales a cycle row goes through.
const SECONDS: [u32; 5] = [5, 10, 15, 20, 30];
const SCALES: [f32; 5] = [0.75, 1.0, 1.25, 1.5, 2.0];

impl Render for AzkarForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        v_flex()
            .gap_2()
            .child(cycle_row("azkar-place", t!("Place").to_string(), place_label(self.settings.place), &p, cx, |f| {
                f.settings.place = next(&Place::ALL, f.settings.place)
            }))
            .child(switch("azkar-island", self.settings.island, t!("Island").to_string(), &p, cx, |f| f.settings.island = !f.settings.island))
            .child(switch("azkar-toast", self.settings.toast, t!("Toast").to_string(), &p, cx, |f| f.settings.toast = !f.settings.toast))
            .child(cycle_row("azkar-seconds", t!("Seconds").to_string(), self.settings.seconds.to_string(), &p, cx, |f| {
                f.settings.seconds = next(&SECONDS, f.settings.seconds)
            }))
            .child(cycle_row("azkar-scale", t!("Scale").to_string(), format!("{:.2}", self.settings.scale), &p, cx, |f| {
                f.settings.scale = next(&SCALES, f.settings.scale)
            }))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(switch("azkar-sound", self.settings.sound, t!("Sound").to_string(), &p, cx, |f| f.settings.sound = !f.settings.sound))
                    .child(div().flex_1())
                    .child(widgets::button("azkar-sound-test", t!("Test"), false, &p).on_click(|_, _, _| super::azkar_island::sound())),
            )
            .child(switch("azkar-past-target", self.settings.past_target, t!("Count past the target").to_string(), &p, cx, |f| {
                f.settings.past_target = !f.settings.past_target
            }))
            .child(switch("azkar-next-when-done", self.settings.next_when_done, t!("Next when done").to_string(), &p, cx, |f| {
                f.settings.next_when_done = !f.settings.next_when_done
            }))
    }
}

/// One value of a fixed list after another (round).
fn next<T: PartialEq + Copy>(all: &[T], value: T) -> T {
    let i = all.iter().position(|v| *v == value).unwrap_or(0);
    all[(i + 1) % all.len()]
}

fn place_label(place: Place) -> String {
    match place {
        Place::TopRight => t!("Top right"),
        Place::TopLeft => t!("Top left"),
        Place::TopCenter => t!("Top center"),
        Place::BottomRight => t!("Bottom right"),
        Place::BottomLeft => t!("Bottom left"),
        Place::BottomCenter => t!("Bottom center"),
    }
    .to_string()
}

/// A row whose value a click changes (the place, the seconds, the scale).
fn cycle_row(
    id: &'static str,
    label: String,
    value: String,
    p: &Palette,
    cx: &mut Context<AzkarForm>,
    run: impl Fn(&mut AzkarForm) + 'static,
) -> impl IntoElement {
    h_flex()
        .id(id)
        .h(px(30.))
        .gap_2()
        .items_center()
        .px_2()
        .rounded(theme::RADIUS_SM)
        .cursor_pointer()
        .hover(|s| s.bg(p.hover))
        .child(div().flex_1().text_sm().child(label))
        .child(div().text_sm().text_color(p.text_secondary).child(value))
        .child(Icon::new(L::ChevronRight).size(px(14.)).text_color(p.text_tertiary))
        .on_click(cx.listener(move |f, _, _, cx| {
            run(f);
            cx.notify();
        }))
}

/// A check row for an on/off setting.
fn switch(
    id: &'static str,
    on: bool,
    label: String,
    p: &Palette,
    cx: &mut Context<AzkarForm>,
    run: impl Fn(&mut AzkarForm) + 'static,
) -> Stateful<Div> {
    widgets::switch_row(id, on, label, p).on_click(cx.listener(move |f, _, _, cx| {
        run(f);
        cx.notify();
    }))
}

/// The [`Body`] `prompt::show_form` takes: the form is made inside the dialog's
/// own window and handed back through `slot`.
pub fn body(settings: Settings, slot: Rc<RefCell<Option<Entity<AzkarForm>>>>) -> prompt::MakeBody {
    Box::new(move |_submit, _window, cx| {
        log::info!("services: the Azkar settings form is made");
        let form = cx.new(|_| AzkarForm::new(settings.clone()));
        *slot.borrow_mut() = Some(form.clone());
        let keys: Rc<dyn Fn(&Window, &App) -> bool> = Rc::new(|_, _| false);
        let enter: Rc<dyn Fn(bool, &mut Window, &mut App)> = Rc::new(|_, _, _| {});
        Body { view: form.into(), has_keys: keys, enter }
    })
}

#[cfg(test)]
mod tests {
    use super::{Place, SCALES, SECONDS, next};

    #[test]
    fn a_cycle_row_goes_round_the_list() {
        assert_eq!(next(&SECONDS, 5), 10);
        assert_eq!(next(&SECONDS, 30), 5);
        assert_eq!(next(&Place::ALL, Place::BottomCenter), Place::TopRight);
        assert_eq!(next(&SCALES, 1.0), 1.25);
    }
}
