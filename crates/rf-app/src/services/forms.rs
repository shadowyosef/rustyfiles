//! The two dialogs of the Services page, drawn in the app's own prompt:
//! Web Share's settings (folder, port, sign-in, read-only) and the sign-in one
//! device asks for. Each is a [`Body`] view of `prompt::show_form`, so the
//! dialog around them (buttons, focus, Escape, glass) is the app's.

use std::path::PathBuf;

use gpui_kit::component::input::InputState;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::*;
use rf_services::ShareConfig;
use rf_services::auth::hash_password;

use crate::prompt::{self, Body};
use crate::t;
use crate::theme::Palette;

/// The settings dialog's fields.
pub struct SettingsForm {
    root: Option<PathBuf>,
    port: Entity<InputState>,
    username: Entity<InputState>,
    /// Empty: the stored password stays.
    password: Entity<InputState>,
    read_only: bool,
    old_hash: String,
    error: Option<String>,
    _pick: Option<Task<()>>,
}

impl SettingsForm {
    pub fn new(config: &ShareConfig, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut input = |value: String, placeholder: String, masked: bool, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut s = InputState::new(window, cx).placeholder(placeholder).masked(masked);
                s.set_value(value, window, cx);
                s
            })
        };
        Self {
            root: config.root.clone(),
            port: input(config.shown_port().to_string(), String::new(), false, cx),
            username: input(config.username.clone(), String::new(), false, cx),
            password: input(String::new(), t!("Leave empty to keep the current password").to_string(), true, cx),
            read_only: config.read_only,
            old_hash: config.password_hash.clone(),
            error: None,
            _pick: None,
        }
    }

    pub fn has_keys(&self, window: &Window, cx: &App) -> bool {
        [&self.port, &self.username, &self.password].iter().any(|i| i.read(cx).focus_handle(cx).is_focused(window))
    }

    pub fn enter(&mut self, first: bool, window: &mut Window, cx: &mut App) {
        let target = if first { &self.port } else { &self.password };
        let handle = target.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// The settings the fields make, or why they make none.
    pub fn config(&self, cx: &App) -> Result<ShareConfig, String> {
        let port: u16 = self.port.read(cx).value().trim().parse().map_err(|_| t!("The port must be a number between 1 and 65535").to_string())?;
        if port == 0 {
            return Err(t!("The port must be a number between 1 and 65535").to_string());
        }
        let username = self.username.read(cx).value().trim().to_string();
        if username.is_empty() {
            return Err(t!("A user name is needed").to_string());
        }
        let typed = self.password.read(cx).value().to_string();
        let password_hash = if typed.is_empty() {
            if self.old_hash.is_empty() {
                return Err(t!("A password is needed").to_string());
            }
            self.old_hash.clone()
        } else {
            hash_password(&typed).map_err(|e| e.to_string())?
        };
        Ok(ShareConfig { root: self.root.clone(), port, username, password_hash, read_only: self.read_only })
    }

    fn pick_root(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = futures::channel::oneshot::channel::<Option<PathBuf>>();
        rf_win::sta::run(move |owner| {
            let _ = tx.send(rf_win::dialogs::pick(owner, t!("Choose the folder to share"), rf_win::dialogs::Pick::Folder));
        });
        self._pick = Some(cx.spawn(async move |this, cx| {
            let Ok(Some(path)) = rx.await else { return };
            let _ = this.update(cx, |form, cx| {
                form.root = Some(path);
                form.error = None;
                cx.notify();
            });
        }));
    }
}

impl Render for SettingsForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let border = |focused: bool| if focused { p.accent } else { p.border };
        let focused = |i: &Entity<InputState>, cx: &App| i.read(cx).focus_handle(cx).is_focused(window);
        let root_text = self.root.as_ref().map(|r| r.display().to_string()).unwrap_or_else(|| t!("No folder chosen").to_string());
        let read_only = self.read_only;
        v_flex()
            .gap_3()
            .child(field(
                t!("Shared folder"),
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().text_sm().truncate().child(root_text))
                    .child(crate::services::widgets::button("svc-root-pick", t!("Choose..."), false, &p).on_click(cx.listener(|this, _, _, cx| this.pick_root(cx)))),
                &p,
            ))
            .child(field(t!("Port"), prompt::text_box(&self.port, false, None, border(focused(&self.port, cx)), &p), &p))
            .child(field(t!("User name"), prompt::text_box(&self.username, false, None, border(focused(&self.username, cx)), &p), &p))
            .child(field(t!("Password"), prompt::text_box(&self.password, true, None, border(focused(&self.password, cx)), &p), &p))
            .child(
                h_flex()
                    .id("svc-read-only")
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.read_only = !this.read_only;
                        cx.notify();
                    }))
                    .child(check(read_only, &p))
                    .child(div().text_sm().child(t!("Read-only (no uploads or changes)"))),
            )
            .children(self.error.clone().map(|e| div().text_xs().text_color(p.danger).child(e)))
    }
}

/// The sign-in a device asks for.
pub struct AuthForm {
    username: Entity<InputState>,
    password: Entity<InputState>,
}

impl AuthForm {
    pub fn new(device: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut input = |placeholder: String, masked: bool, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).masked(masked))
        };
        Self {
            username: input(t!("User name").to_string(), false, cx),
            password: input(format!("{} — {device}", t!("Password")), true, cx),
        }
    }

    pub fn values(&self, cx: &App) -> (String, String) {
        (self.username.read(cx).value().trim().to_string(), self.password.read(cx).value().to_string())
    }

    pub fn has_keys(&self, window: &Window, cx: &App) -> bool {
        [&self.username, &self.password].iter().any(|i| i.read(cx).focus_handle(cx).is_focused(window))
    }

    pub fn enter(&mut self, first: bool, window: &mut Window, cx: &mut App) {
        let target = if first { &self.username } else { &self.password };
        let handle = target.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }
}

impl Render for AuthForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let border = |focused: bool| if focused { p.accent } else { p.border };
        let focused = |i: &Entity<InputState>, cx: &App| i.read(cx).focus_handle(cx).is_focused(window);
        v_flex()
            .gap_3()
            .child(field(t!("User name"), prompt::text_box(&self.username, false, None, border(focused(&self.username, cx)), &p), &p))
            .child(field(t!("Password"), prompt::text_box(&self.password, true, None, border(focused(&self.password, cx)), &p), &p))
    }
}

/// A labelled control.
fn field(label: impl Into<SharedString>, control: impl IntoElement, p: &Palette) -> impl IntoElement {
    v_flex().gap_1().child(div().text_xs().text_color(p.text_secondary).child(label.into())).child(control)
}

/// The check mark of a switch row.
fn check(on: bool, p: &Palette) -> Div {
    let d = div().size(px(16.)).flex_shrink_0().rounded(px(4.)).border_1().border_color(if on { p.accent } else { p.border });
    if on {
        d.bg(p.accent).flex().items_center().justify_center().child(Icon::new(gpui_kit::assets::IconName::Check).size(px(12.)).text_color(p.accent_text))
    } else {
        d
    }
}

/// Builds the [`Body`] `prompt::show_form` takes from a view of ours (the box
/// is what `show_form` wants: it makes the body inside the dialog's window).
pub fn body<V: Render + 'static>(
    form: Entity<V>,
    has_keys: impl Fn(&V, &Window, &App) -> bool + 'static,
    enter: impl Fn(&mut V, bool, &mut Window, &mut App) + 'static,
) -> crate::prompt::MakeBody {
    Box::new(move |_submit, _window, _cx| {
        let keys_form = form.clone();
        let enter_form = form.clone();
        let keys: std::rc::Rc<dyn Fn(&Window, &App) -> bool> = std::rc::Rc::new(move |window, cx| has_keys(keys_form.read(cx), window, cx));
        let enter: std::rc::Rc<dyn Fn(bool, &mut Window, &mut App)> = std::rc::Rc::new(move |first, window, cx| {
            let _ = enter_form.update(cx, |v, cx| enter(v, first, window, cx));
        });
        Body { view: form.clone().into(), has_keys: keys, enter }
    })
}
