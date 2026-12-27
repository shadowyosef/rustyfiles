//! The prompt types shared with `rf-app`'s prompt. The dialogs themselves are
//! drawn by `rf-app`; these types let service pages build buttons and bodies
//! and let the host hand the prompt request back to the app.

use std::rc::Rc;

use gpui::*;
use rf_ui::{FluentBuilder as _, IconName};
use rf_ui::input::InputState;

use crate::host;
use crate::theme::Palette;

/// Button handler: gets the text box value (if any). `Err(message)` keeps the dialog open and
/// shows the message under the text box (invalid input); an empty one shows nothing (a [`Body`] shows where the problem is).
pub type OnButton = Rc<dyn Fn(Option<String>, &mut Window, &mut App) -> Result<(), String>>;

pub struct Button {
    pub label: SharedString,
    pub kind: Kind,
    pub run: OnButton,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Primary,
    Normal,
    Danger,
}

impl Button {
    pub fn new(label: impl Into<SharedString>, kind: Kind, run: impl Fn(Option<String>, &mut Window, &mut App) -> Result<(), String> + 'static) -> Self {
        Self { label: label.into(), kind, run: Rc::new(run) }
    }
    /// A button that just closes.
    pub fn cancel() -> Self {
        Self::new(crate::t!("İptal"), Kind::Normal, |_, _, _| Ok(()))
    }
}

/// A labelled row of mutually exclusive options (segmented control). The caller keeps the
/// `selected` cell and reads it in its button handler.
pub struct Choice {
    pub label: SharedString,
    pub options: Vec<SharedString>,
    pub selected: Rc<std::cell::Cell<usize>>,
}

/// A small icon button at the left end of the button row, for a side action that does not close the dialog (a conversion dialog's
/// "reset the defaults", the user's 2026-12-10). `run` says whether the button stays after it ran.
pub struct SideButton {
    pub icon: IconName,
    pub tip: SharedString,
    pub run: Rc<dyn Fn(&mut App) -> bool>,
}

/// A row with a check box (a torrent's files to download): its text, a quieter note at its right (a size) and whether it is ticked.
pub struct Check {
    pub label: SharedString,
    pub note: SharedString,
    pub on: Rc<std::cell::Cell<bool>>,
}

/// A dialog's own controls under its message, in a view of their own. `has_keys` says whether one of its fields has the keyboard
/// (the keys are then that field's); `enter` puts the keyboard on its first (`true`) or last field when Tab comes round.
pub struct Body {
    pub view: AnyView,
    pub has_keys: Rc<dyn Fn(&Window, &App) -> bool>,
    pub enter: Rc<dyn Fn(bool, &mut Window, &mut App)>,
}

/// Makes a [`Body`] in the dialog's window, given what presses the main button (for Enter in its fields).
pub type MakeBody = Box<dyn FnOnce(Rc<dyn Fn(&mut Window, &mut App)>, &mut Window, &mut App) -> Body>;

/// A dialog laid out around a big symbol, as Windows' own "File In Use" is: the symbol on the left; on the right the title, the item
/// it is about (its icon, its name, the folder it is in), the message and a list (the programs that hold it).
pub struct Rich {
    pub symbol: IconName,
    /// The item: its icon, its name, and where it is.
    pub item: (IconName, SharedString, Option<SharedString>),
    /// The list's heading and its rows (an icon, a text, a small text at the end).
    pub list: Option<(SharedString, Vec<(IconName, SharedString, SharedString)>)>,
}

/// Shows a dialog. `input = Some(initial)` adds a text box (Enter = first Primary button).
pub fn show(
    title: impl Into<SharedString>,
    message: Option<String>,
    input: Option<(String, String)>,
    buttons: Vec<Button>,
    window: &mut Window,
    cx: &mut App,
) {
    host::host().prompt_show(title.into(), message, input, buttons, window, cx);
}

/// `show_with` plus check boxes under the option rows and a side button left of the buttons (a conversion dialog's "keep these as
/// the defaults" and "reset the defaults").
#[allow(clippy::too_many_arguments)]
pub fn show_with_checks(
    title: impl Into<SharedString>,
    message: Option<String>,
    choices: Vec<Choice>,
    checks: Vec<Check>,
    buttons: Vec<Button>,
    side: Option<SideButton>,
    window: &mut Window,
    cx: &mut App,
) {
    host::host().prompt_show_with_checks(title.into(), message, choices, checks, buttons, side, window, cx);
}

/// A dialog whose controls under the message are a view of the caller's ([`Body`]); its buttons read what they need from it.
pub fn show_form(title: impl Into<SharedString>, message: Option<String>, body: MakeBody, buttons: Vec<Button>, window: &mut Window, cx: &mut App) {
    host::host().prompt_show_form(title.into(), message, body, buttons, window, cx);
}

/// A plain notice with one button.
pub fn notice(title: impl Into<SharedString>, message: String, window: &mut Window, cx: &mut App) {
    show(title, Some(message), None, vec![Button::new(crate::t!("Tamam"), Kind::Primary, |_, _, _| Ok(()))], window, cx)
}

/// A yes/no question. The receiver gets `true` for "Evet" and `false` for "Hayır"; Escape, or a dialog put away some other way,
/// drops the sender with the dialog, which a waiting side reads as "no" too (`rx.await.unwrap_or(false)`).
///
/// For questions that were Windows message boxes shown from the shell thread: those belonged to that thread's hidden window, so
/// Windows opened them BEHIND the program's own window and without the focus (issue 30: the question about a changed file
/// extension had to be found with Alt+Tab), and they looked like nothing else in the program.
pub fn ask(title: impl Into<SharedString>, message: String, window: &mut Window, cx: &mut App) -> futures::channel::oneshot::Receiver<bool> {
    let (tx, rx) = futures::channel::oneshot::channel::<bool>();
    let tx = Rc::new(std::cell::Cell::new(Some(tx)));
    let answer = |yes: bool| {
        let tx = tx.clone();
        move |_: Option<String>, _: &mut Window, _: &mut App| {
            if let Some(tx) = tx.take() {
                let _ = tx.send(yes);
            }
            Ok(())
        }
    };
    let buttons = vec![Button::new(crate::t!("Evet"), Kind::Primary, answer(true)), Button::new(crate::t!("Hayır"), Kind::Normal, answer(false))];
    show(title, Some(message), None, buttons, window, cx);
    rx
}

/// A dialog whose text box hides what is typed (passwords).
pub fn show_secret(title: impl Into<SharedString>, message: Option<String>, placeholder: String, buttons: Vec<Button>, window: &mut Window, cx: &mut App) {
    host::host().prompt_show_secret(title.into(), message, placeholder, buttons, window, cx);
}

/// A text box as dialogs draw it, with `suffix` at its end. A masked one has the eye button and can't be copied or cut while
/// hidden (issue 204).
pub fn text_box(i: &Entity<InputState>, masked: bool, suffix: Option<AnyElement>, border: Hsla, p: &Palette) -> rf_ui::input::Input {
    crate::text_menu::input(i).dialog(p.content_bg, border)
        .when(masked, |d| d.mask_toggle(crate::t!("Parolayı göster"), crate::t!("Parolayı gizle")))
        .when_some(suffix, |d, s| d.suffix(s))
}
