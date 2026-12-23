//! The Web Share settings dialog, drawn in the app's own prompt: the shared
//! folders, the port, the password (empty: open on the network), read-only and
//! hidden files. It is a [`Body`] view of `prompt::show_form`, so the dialog
//! around it (buttons, focus, Escape, glass) is the app's.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::input::InputState;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::*;

use crate::prompt::{self, Body};
use crate::t;
use crate::theme::{self, Palette};

use super::runtime::{Allow, Prefs};

/// The settings dialog's fields.
pub struct SettingsForm {
    roots: Vec<PathBuf>,
    port: Entity<InputState>,
    /// Empty: the share is open (no password).
    password: Entity<InputState>,
    read_only: bool,
    allow: Allow,
    show_hidden: bool,
    https: bool,
    approval: bool,
    expires: Entity<InputState>,
    bandwidth: Entity<InputState>,
    max_upload: Entity<InputState>,
    thumbnails: bool,
    search: bool,
    /// Start the server with the app, and the app with Windows (the Run entry the Settings page shows too).
    auto_start: bool,
    start_with_windows: bool,
    _pick: Option<Task<()>>,
}

impl SettingsForm {
    pub fn new(prefs: &Prefs, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut input = |value: String, placeholder: String, masked: bool, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut s = InputState::new(window, cx).placeholder(placeholder).masked(masked);
                s.set_value(value, window, cx);
                s
            })
        };
        Self {
            roots: prefs.roots.clone(),
            port: input(prefs.port.to_string(), String::new(), false, cx),
            password: input(prefs.password.clone(), t!("Leave empty for an open share").to_string(), true, cx),
            read_only: prefs.read_only,
            allow: prefs.allow.clone(),
            show_hidden: prefs.show_hidden,
            https: prefs.https,
            approval: prefs.approval,
            expires: input(prefs.expires_minutes.to_string(), "0".into(), false, cx),
            bandwidth: input(prefs.bandwidth_kbps.to_string(), "0".into(), false, cx),
            max_upload: input(prefs.max_upload_mb.to_string(), "0".into(), false, cx),
            thumbnails: prefs.thumbnails,
            search: prefs.search,
            auto_start: prefs.auto_start,
            start_with_windows: rf_win::dialogs::starts_with_windows(),
            _pick: None,
        }
    }

    pub fn has_keys(&self, window: &Window, cx: &App) -> bool {
        [&self.port, &self.password, &self.expires, &self.bandwidth, &self.max_upload].iter().any(|i| i.read(cx).focus_handle(cx).is_focused(window))
    }

    pub fn enter(&mut self, first: bool, window: &mut Window, cx: &mut App) {
        let target = if first { &self.port } else { &self.max_upload };
        let handle = target.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// The preferences the fields make, or why they make none.
    pub fn values(&self, cx: &App) -> Result<Prefs, String> {
        let port: u16 = self.port.read(cx).value().trim().parse().map_err(|_| t!("The port must be a number between 1 and 65535").to_string())?;
        if port == 0 {
            return Err(t!("The port must be a number between 1 and 65535").to_string());
        }
        let number = |input: &Entity<InputState>, what: &str| -> Result<u32, String> {
            let text = input.read(cx).value().trim().to_string();
            if text.is_empty() {
                return Ok(0);
            }
            text.parse().map_err(|_| format!("{what}: {}", t!("a number is needed")))
        };
        Ok(Prefs {
            port,
            roots: self.roots.clone(),
            password: self.password.read(cx).value().to_string(),
            read_only: self.read_only,
            allow: self.allow.clone(),
            show_hidden: self.show_hidden,
            https: self.https,
            approval: self.approval,
            expires_minutes: number(&self.expires, t!("Expires after"))?,
            bandwidth_kbps: number(&self.bandwidth, t!("Bandwidth limit"))?,
            max_upload_mb: number(&self.max_upload, t!("Largest upload"))?,
            thumbnails: self.thumbnails,
            search: self.search,
            auto_start: self.auto_start,
        })
    }

    /// The "start rustyfiles with Windows" switch, applied when the dialog is saved.
    pub fn start_with_windows(&self) -> bool {
        self.start_with_windows
    }

    fn pick_root(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = futures::channel::oneshot::channel::<Option<PathBuf>>();
        rf_win::sta::run(move |owner| {
            let _ = tx.send(rf_win::dialogs::pick(owner, t!("Choose the folder to share"), rf_win::dialogs::Pick::Folder));
        });
        self._pick = Some(cx.spawn(async move |this, cx| {
            let Ok(Some(path)) = rx.await else { return };
            let _ = this.update(cx, |form, cx| {
                if !form.roots.iter().any(|r| r.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy())) {
                    form.roots.push(path);
                }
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
        let mut roots = v_flex().gap_1();
        for (i, path) in self.roots.iter().enumerate() {
            roots = roots.child(
                h_flex()
                    .id(("form-root", i))
                    .h(px(30.))
                    .gap_2()
                    .items_center()
                    .px_2()
                    .rounded(theme::RADIUS_SM)
                    .bg(p.hover)
                    .child(Icon::new(L::Folder).size(px(14.)).text_color(p.text_secondary))
                    .child(div().flex_1().min_w_0().text_sm().truncate().child(path.display().to_string()))
                    .child(remove_button(i, &p)),
            );
        }
        if self.roots.is_empty() {
            roots = roots.child(div().text_xs().text_color(p.text_secondary).child(t!("Whole computer: every drive.")));
        }
        let read_only = self.read_only;
        let allow = self.allow.clone();
        let show_hidden = self.show_hidden;
        let https = self.https;
        let approval = self.approval;
        let thumbnails = self.thumbnails;
        let search = self.search;
        let auto_start = self.auto_start;
        let start_with_windows = self.start_with_windows;
        v_flex()
            .gap_3()
            .child(field(
                t!("Shared folders"),
                v_flex()
                    .gap_2()
                    .child(roots)
                    .child(
                        h_flex()
                            .gap_2()
                            .child(crate::services::widgets::button("form-root-add", t!("Add folder"), false, &p).on_click(cx.listener(|this, _, _, cx| this.pick_root(cx))))
                            .child(
                                crate::services::widgets::button("form-root-reset", t!("Reset"), false, &p).on_click(cx.listener(|this, _, _, cx| {
                                    this.roots.clear();
                                    cx.notify();
                                })),
                            ),
                    ),
                &p,
            ))
            .child(field(t!("Port"), prompt::text_box(&self.port, false, None, border(focused(&self.port, cx)), &p), &p))
            .child(field(t!("Password"), prompt::text_box(&self.password, true, None, border(focused(&self.password, cx)), &p), &p))
            .child(
                check_row("form-read-only", read_only, t!("Read-only (no uploads or changes)").to_string(), &p).on_click(cx.listener(|this, _, _, cx| {
                    this.read_only = !this.read_only;
                    cx.notify();
                })),
            )
            .child(div().text_xs().text_color(p.text_secondary).child(t!("When it is not read-only:")))
            .child(check_row("form-allow-upload", allow.upload, t!("Allow uploads").to_string(), &p).on_click(cx.listener(|this, _, _, cx| { this.allow.upload = !this.allow.upload; cx.notify(); })))
            .child(check_row("form-allow-delete", allow.delete, t!("Allow deleting").to_string(), &p).on_click(cx.listener(|this, _, _, cx| { this.allow.delete = !this.allow.delete; cx.notify(); })))
            .child(check_row("form-allow-rename", allow.rename, t!("Allow renaming").to_string(), &p).on_click(cx.listener(|this, _, _, cx| { this.allow.rename = !this.allow.rename; cx.notify(); })))
            .child(check_row("form-allow-mkdir", allow.mkdir, t!("Allow new folders").to_string(), &p).on_click(cx.listener(|this, _, _, cx| { this.allow.mkdir = !this.allow.mkdir; cx.notify(); })))
            .child(check_row("form-allow-webdav", allow.webdav, t!("Allow WebDAV (a mapped drive)").to_string(), &p).on_click(cx.listener(|this, _, _, cx| { this.allow.webdav = !this.allow.webdav; cx.notify(); })))
            .child(
                check_row("form-hidden", show_hidden, t!("Show hidden files").to_string(), &p).on_click(cx.listener(|this, _, _, cx| {
                    this.show_hidden = !this.show_hidden;
                    cx.notify();
                })),
            )
            .child(
                check_row("form-https", https, t!("HTTPS (the browser warns once about the certificate)").to_string(), &p).on_click(cx.listener(|this, _, _, cx| {
                    this.https = !this.https;
                    cx.notify();
                })),
            )
            .child(
                check_row("form-approval", approval, t!("Ask before a new device connects (instead of a password)").to_string(), &p).on_click(cx.listener(|this, _, _, cx| {
                    this.approval = !this.approval;
                    cx.notify();
                })),
            )
            .child(field(t!("Expires after (minutes, 0 = never)"), prompt::text_box(&self.expires, false, None, border(focused(&self.expires, cx)), &p), &p))
            .child(field(t!("Bandwidth limit (KB/s, 0 = none)"), prompt::text_box(&self.bandwidth, false, None, border(focused(&self.bandwidth, cx)), &p), &p))
            .child(field(t!("Largest upload (MB, 0 = default)"), prompt::text_box(&self.max_upload, false, None, border(focused(&self.max_upload, cx)), &p), &p))
            .child(
                check_row("form-thumbs", thumbnails, t!("Thumbnails").to_string(), &p).on_click(cx.listener(|this, _, _, cx| {
                    this.thumbnails = !this.thumbnails;
                    cx.notify();
                })),
            )
            .child(
                check_row("form-search", search, t!("Search").to_string(), &p).on_click(cx.listener(|this, _, _, cx| {
                    this.search = !this.search;
                    cx.notify();
                })),
            )
            .child(div().pt_1().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(p.text_secondary).child(t!("Açılışta")))
            .child(
                check_row("form-auto-start", auto_start, t!("rustyfiles açıldığında paylaşımı başlat").to_string(), &p).on_click(cx.listener(|this, _, _, cx| {
                    this.auto_start = !this.auto_start;
                    cx.notify();
                })),
            )
            .child(
                check_row("form-start-windows", start_with_windows, t!("Windows başladığında rustyfiles'ı aç").to_string(), &p).on_click(cx.listener(|this, _, _, cx| {
                    this.start_with_windows = !this.start_with_windows;
                    cx.notify();
                })),
            )
    }
}

/// The remove button of one row of the form's folder list.
fn remove_button(i: usize, p: &Palette) -> Stateful<Div> {
    div()
        .id(("form-root-x", i))
        .size(px(20.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .cursor_pointer()
        .text_color(p.text_secondary)
        .hover(|s| s.bg(p.pressed).text_color(p.text))
        .child(Icon::new(L::X).size(px(12.)))
}

/// A labelled control.
fn field(label: impl Into<SharedString>, control: impl IntoElement, p: &Palette) -> impl IntoElement {
    v_flex().gap_1().child(div().text_xs().text_color(p.text_secondary).child(label.into())).child(control)
}

/// A row with a check box and its text.
fn check_row(id: &'static str, on: bool, label: String, p: &Palette) -> Stateful<Div> {
    let mark = div().size(px(16.)).flex_shrink_0().rounded(px(4.)).border_1().border_color(if on { p.accent } else { p.border });
    let mark = if on {
        mark.bg(p.accent)
            .flex()
            .items_center()
            .justify_center()
            .child(Icon::new(gpui_kit::assets::IconName::Check).size(px(12.)).text_color(p.accent_text))
    } else {
        mark
    };
    h_flex().id(id).gap_2().items_center().cursor_pointer().child(mark).child(div().text_sm().child(label))
}

/// Builds the [`Body`] `prompt::show_form` takes: the form is made inside the
/// dialog's own window (its text boxes belong there, not to the page's window)
/// and handed back through `slot` for the dialog's buttons.
pub fn body(prefs: Prefs, slot: Rc<RefCell<Option<Entity<SettingsForm>>>>) -> crate::prompt::MakeBody {
    Box::new(move |_submit, window, cx| {
        log::info!("services: the Web Share settings form is made");
        let form = cx.new(|cx| SettingsForm::new(&prefs, window, cx));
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
