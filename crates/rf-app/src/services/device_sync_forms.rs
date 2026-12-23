//! Device Sync's settings dialog: the shared folders (added with the folder
//! picker), the port, and what paired devices may do. It is a `Body` view of
//! `prompt::show_form`, like Web Share's and System's settings.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::input::InputState;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::*;
use rf_device_sync::Settings;

use crate::prompt::{self, Body};
use crate::t;
use crate::theme::{self, Palette};

use super::widgets;

pub struct DeviceSyncForm {
    settings: Settings,
    port: Entity<InputState>,
    roots: Vec<PathBuf>,
    /// The folder picker's task, kept so it is not dropped while it waits.
    _pick: Option<Task<()>>,
}

impl DeviceSyncForm {
    pub fn new(settings: &Settings, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let port = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(settings.port.to_string(), window, cx);
            input
        });
        Self { settings: settings.clone(), port, roots: settings.roots.clone(), _pick: None }
    }

    pub fn has_keys(&self, window: &Window, cx: &App) -> bool {
        self.port.read(cx).focus_handle(cx).is_focused(window)
    }

    pub fn enter(&mut self, _first: bool, window: &mut Window, cx: &mut App) {
        let handle = self.port.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// The settings the fields make, or why they make none.
    pub fn values(&self, cx: &App) -> Result<Settings, String> {
        let port: u16 = self
            .port
            .read(cx)
            .value()
            .trim()
            .parse()
            .map_err(|_| t!("The port must be a number between 1 and 65535").to_string())?;
        if port == 0 {
            return Err(t!("The port must be a number between 1 and 65535").to_string());
        }
        let mut settings = self.settings.clone();
        settings.port = port;
        // Only an edited list is the user's: saving the dialog untouched
        // keeps the home-folder default a default.
        if self.roots != self.settings.roots {
            settings.roots = self.roots.clone();
            settings.roots_edited = true;
        }
        Ok(settings)
    }

    /// Adds one folder with the native picker (the same dialog the page uses).
    fn pick_root(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = futures::channel::oneshot::channel::<Option<PathBuf>>();
        rf_win::sta::run(move |owner| {
            let _ = tx.send(rf_win::dialogs::pick(owner, t!("Choose the folder to share"), rf_win::dialogs::Pick::Folder));
        });
        self._pick = Some(cx.spawn(async move |this, cx| {
            let Ok(Some(path)) = rx.await else { return };
            let _ = this.update(cx, |form, cx| {
                if !form.roots.iter().any(|root| root.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy())) {
                    form.roots.push(path);
                }
                cx.notify();
            });
        }));
    }
}

impl Render for DeviceSyncForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let border = |focused: bool| if focused { p.accent } else { p.border };
        let focused = self.port.read(cx).focus_handle(cx).is_focused(window);
        let mut roots = v_flex().gap_1();
        for (i, path) in self.roots.iter().enumerate() {
            roots = roots.child(
                h_flex()
                    .id(("ds-form-root", i))
                    .h(px(30.))
                    .gap_2()
                    .items_center()
                    .px_2()
                    .rounded(theme::RADIUS_SM)
                    .bg(p.hover)
                    .child(Icon::new(L::Folder).size(px(14.)).text_color(p.text_secondary))
                    .child(div().flex_1().min_w_0().text_sm().truncate().child(path.display().to_string()))
                    .child(
                        widgets::icon_button(("ds-form-root-x", i), L::X, "Remove", &p)
                            .on_click(cx.listener(move |form, _, _, cx| {
                                form.roots.remove(i);
                                cx.notify();
                            })),
                    ),
            );
        }
        if self.roots.is_empty() {
            roots = roots.child(div().text_xs().text_color(p.text_secondary).child(t!("No folder shared yet: paired devices see nothing.")));
        }
        let allow_write = self.settings.allow_write;
        let allow_clipboard = self.settings.allow_clipboard;
        let pairing_enabled = self.settings.pairing_enabled;
        let server_auto_start = self.settings.server_auto_start;
        v_flex()
            .gap_3()
            .child(field(
                t!("Shared folders"),
                v_flex()
                    .gap_2()
                    .child(roots)
                    .child(widgets::button("ds-form-root-add", t!("Add folder"), false, &p).on_click(cx.listener(|form, _, _, cx| form.pick_root(cx)))),
                &p,
            ))
            .child(field(t!("Port"), prompt::text_box(&self.port, false, None, border(focused), &p), &p))
            .child(
                check_row("ds-form-write", allow_write, t!("Let paired devices write into the shared folders").to_string(), &p).on_click(cx.listener(
                    |form, _, _, cx| {
                        form.settings.allow_write = !form.settings.allow_write;
                        cx.notify();
                    },
                )),
            )
            .child(
                check_row("ds-form-clip", allow_clipboard, t!("Let paired devices exchange clipboard text with me").to_string(), &p).on_click(
                    cx.listener(|form, _, _, cx| {
                        form.settings.allow_clipboard = !form.settings.allow_clipboard;
                        cx.notify();
                    }),
                ),
            )
            .child(
                check_row("ds-form-pairing", pairing_enabled, t!("Require approval for new devices").to_string(), &p).on_click(
                    cx.listener(|form, _, _, cx| {
                        form.settings.pairing_enabled = !form.settings.pairing_enabled;
                        cx.notify();
                    }),
                ),
            )
            .child(div().text_xs().text_color(p.text_secondary).child(t!("The PIN flow keeps working when this is off.")))
            .child(
                check_row("ds-form-auto-start", server_auto_start, t!("Start the server when the page opens").to_string(), &p).on_click(
                    cx.listener(|form, _, _, cx| {
                        form.settings.server_auto_start = !form.settings.server_auto_start;
                        cx.notify();
                    }),
                ),
            )
            .child(div().text_xs().text_color(p.text_secondary).child(t!("The pairing PIN is made fresh each start and shown on the page.")))
    }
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

/// The [`Body`] `prompt::show_form` takes: the form is made inside the
/// dialog's own window (its text box belongs there) and handed back in `slot`.
pub fn body(settings: Settings, slot: Rc<RefCell<Option<Entity<DeviceSyncForm>>>>) -> crate::prompt::MakeBody {
    Box::new(move |_submit, window, cx| {
        let form = cx.new(|cx| DeviceSyncForm::new(&settings, window, cx));
        *slot.borrow_mut() = Some(form.clone());
        let keys_form = form.clone();
        let enter_form = form.clone();
        let keys: Rc<dyn Fn(&Window, &App) -> bool> = Rc::new(move |window, cx| keys_form.read(cx).has_keys(window, cx));
        let enter: Rc<dyn Fn(bool, &mut Window, &mut App)> = Rc::new(move |first, window, cx| {
            let _ = enter_form.update(cx, |form, cx| form.enter(first, window, cx));
        });
        Body { view: form.into(), has_keys: keys, enter }
    })
}
