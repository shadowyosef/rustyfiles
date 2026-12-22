//! The Windows side of the Azkar reminder display: the hidden always-on-top window, its queue,
//! the place and size, the toast fallback and what the island's buttons do.
//!
//! Kept out of `azkar_island` (which has the queue and place a test can read on any machine)
//! so neither file grows past what is easy to read.

use std::time::Duration;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::*;
use rf_azkar::Settings;
use rf_win::dock::layout::Rect;

use crate::prompt;
use crate::services::azkar_runtime;
use crate::t;
use crate::theme::Palette;

use super::{BASE, Due, Queue, TICK_SECS, place_rect};

/// The island's window while this run has one: kept hidden between reminders and shown for each.
struct IslandWindow {
    window: WindowHandle<AzkarIsland>,
}

impl Global for IslandWindow {}

fn settings() -> Settings {
    azkar_runtime::runtime().settings()
}

fn wanted(s: &Settings) -> bool {
    s.island || s.toast
}

/// Whether due items go to the island: it is on, or the toast is but cannot be shown here.
fn island_wanted(s: &Settings) -> bool {
    s.island || (s.toast && !toast_usable())
}

pub fn started(cx: &App) -> bool {
    cx.has_global::<IslandWindow>()
}

pub fn autostart(cx: &mut App) {
    if cx.has_global::<IslandWindow>() || !wanted(&settings()) {
        return;
    }
    // A task, not this call: at startup this runs while the first window is opening, and the window layer is not re-entered from there.
    cx.spawn(async move |cx| {
        let hwnd = cx.update(|cx| ensure_window(cx, false));
        style_popup(hwnd);
    })
    .detach();
}

pub fn apply(cx: &mut App) {
    if !wanted(&settings()) {
        close(cx);
        return;
    }
    if !cx.has_global::<IslandWindow>() {
        cx.spawn(async move |cx| {
            let hwnd = cx.update(|cx| ensure_window(cx, false));
            style_popup(hwnd);
        })
        .detach();
        return;
    }
    let handle = cx.global::<IslandWindow>().window;
    let _ = handle.update(cx, |v, _, cx| v.reposition(cx));
}

/// Makes the hidden window (once) and gives its handle, unless the settings want neither the island nor the toast.
/// `force` is the Test button: it previews even when the island is switched off.
fn ensure_window(cx: &mut App, force: bool) -> Option<isize> {
    if cx.has_global::<IslandWindow>() || (!force && !wanted(&settings())) {
        return None;
    }
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(BASE.0), px(BASE.1))))),
        titlebar: None,
        focus: false,
        show: false, // shown by the island only while a reminder is due
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    match cx.open_window_sync(options, |window, cx| {
        let hwnd = crate::look::window::hwnd_of(window);
        cx.new(|cx| AzkarIsland::new(hwnd, cx))
    }) {
        Ok(window) => {
            let hwnd = window.update(cx, |v, _, _| v.hwnd).unwrap_or(0);
            cx.set_global(IslandWindow { window });
            (hwnd != 0).then_some(hwnd)
        }
        Err(e) => {
            log::warn!("azkar island: no window: {e:#}");
            None
        }
    }
}

/// An island: no taskbar button, never activated by a click, no system frame or shadow around our own card.
///
/// NOT inside an app update: `make_popup` calls SetWindowPos(SWP_FRAMECHANGED), which sends WM_MOVE / WM_SIZE to this window
/// at once, and the toolkit's window procedure borrows the app for them (the same reason as in `workspace`'s tab drag popup).
fn style_popup(hwnd: Option<isize>) {
    if let Some(hwnd) = hwnd
        && let Err(e) = rf_win::dock::island::make_popup(hwnd)
    {
        log::warn!("azkar island: {e:#}");
    }
}

/// Takes the island away (the settings want neither it nor the toast).
fn close(cx: &mut App) {
    if !cx.has_global::<IslandWindow>() {
        return;
    }
    let island = cx.remove_global::<IslandWindow>();
    let _ = island.window.update(cx, |_, window, _| window.remove_window());
}

/// The Test button: shows the island with a sample reminder, in the current place, scale,
/// seconds and sound. The window is made first when this run has none yet.
pub fn preview(window: &mut Window, cx: &mut App) {
    if cx.has_global::<IslandWindow>() {
        show_sample(cx);
        return;
    }
    let owner = window.window_handle();
    // A window is opened from a task: the click's own update must not re-enter the window layer.
    cx.spawn(async move |cx| {
        let hwnd = cx.update(|cx| ensure_window(cx, true));
        // Outside the app update: make_popup sends messages the toolkit answers by borrowing the app.
        style_popup(hwnd);
        if cx.update(|cx| cx.has_global::<IslandWindow>()) {
            cx.update(show_sample);
            return;
        }
        // No island window could be made: the button still has to say something.
        log::warn!("azkar island: the preview could not open a window");
        let _ = cx.update_window(owner, |_, window, cx| {
            prompt::notice(t!("Azkar"), t!("The reminder island could not be opened").to_string(), window, cx);
        });
    })
    .detach();
}

/// Puts the sample reminder on the island and shows it.
fn show_sample(cx: &mut App) {
    let Some(handle) = cx.try_global::<IslandWindow>().map(|w| w.window) else { return };
    let _ = handle.update(cx, |island, _, cx| {
        island.queue.push(Due { target: String::new(), name: t!("This is how a reminder looks").to_string() });
        if island.queue.current.is_none() {
            island.show_next(cx);
        }
        cx.notify();
    });
}

struct AzkarIsland {
    hwnd: isize,
    queue: Queue,
    /// The timer that puts this item away (dropped when the user dismisses it first).
    hide: Option<Task<()>>,
    /// The timer that brings a snoozed item back (dropped when another snooze replaces it).
    snoozed: Option<Task<()>>,
    _tick: Task<()>,
}

impl AzkarIsland {
    fn new(hwnd: isize, cx: &mut Context<Self>) -> Self {
        let tick = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(TICK_SECS)).await;
            let Ok(()) = this.update(cx, |v, cx| v.tick(cx)) else { break };
        });
        Self { hwnd, queue: Queue::default(), hide: None, snoozed: None, _tick: tick }
    }

    /// Looks for due reminders: each goes to the toast and/or the island, exactly once.
    fn tick(&mut self, cx: &mut Context<Self>) {
        let settings = settings();
        if !wanted(&settings) {
            self.clear(cx);
            return;
        }
        let now = azkar_runtime::now_minutes();
        let due = azkar_runtime::runtime().due(now);
        if due.is_empty() {
            return;
        }
        let toast = settings.toast && toast_usable();
        for (target, name) in due {
            if toast {
                post_toast(&target, &name);
                azkar_runtime::runtime().mark_fired(&target, now);
            }
            // A toast that cannot show (a source build has no Start menu shortcut) falls back to the island.
            if island_wanted(&settings) {
                self.queue.push(Due { target, name });
            }
        }
        if self.queue.current.is_none() {
            self.show_next(cx);
        }
    }

    fn show_next(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.queue.next() else {
            self.hide_now(cx);
            return;
        };
        let settings = settings();
        azkar_runtime::runtime().mark_fired(&item.target, azkar_runtime::now_minutes());
        if settings.sound {
            beep();
        }
        let (hwnd, rect) = (self.hwnd, island_rect(self.hwnd, &settings));
        // Window calls from the message loop, never inside an update of the app: they send messages the toolkit handles.
        cx.spawn(async move |_, _| {
            rf_win::dock::island::place(hwnd, rect);
            rf_win::dock::island::set_visible(hwnd, true);
        })
        .detach();
        self.arm_hide(settings.seconds, cx);
        cx.notify();
    }

    /// Starts the seconds this item stays (again with a new length when the settings changed under it).
    fn arm_hide(&mut self, seconds: u32, cx: &mut Context<Self>) {
        let wait = Duration::from_secs(seconds.clamp(1, 600) as u64);
        self.hide = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |v, cx| v.timeout(cx));
        }));
    }

    /// The seconds are over: the next due item takes the island, or it goes away.
    fn timeout(&mut self, cx: &mut Context<Self>) {
        self.hide = None;
        self.queue.dismiss();
        if self.queue.pending.is_empty() {
            self.hide_now(cx);
        } else {
            self.show_next(cx);
        }
    }

    fn hide_now(&mut self, cx: &mut Context<Self>) {
        self.hide = None;
        self.queue.dismiss();
        let hwnd = self.hwnd;
        cx.spawn(async move |_, _| rf_win::dock::island::set_visible(hwnd, false)).detach();
        cx.notify();
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.queue.pending.clear();
        self.hide_now(cx);
    }

    /// The shown item comes back after `minutes`: its reminder already fired, so it is put back by hand.
    fn snooze(&mut self, minutes: u64, cx: &mut Context<Self>) {
        let Some(item) = self.queue.current.clone() else { return };
        self.hide_now(cx);
        self.snoozed = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(minutes * 60)).await;
            let _ = this.update(cx, |v, cx| {
                v.snoozed = None;
                v.queue.push(item);
                if v.queue.current.is_none() {
                    v.show_next(cx);
                }
                cx.notify();
            });
        }));
    }

    /// The settings changed while the window exists: a shown island moves and resizes now, a hidden one at its next show.
    fn reposition(&mut self, cx: &mut Context<Self>) {
        let settings = settings();
        if !island_wanted(&settings) {
            self.clear(cx);
            return;
        }
        if self.queue.current.is_some() {
            let (hwnd, rect) = (self.hwnd, island_rect(self.hwnd, &settings));
            cx.spawn(async move |_, _| rf_win::dock::island::place(hwnd, rect)).detach();
            self.arm_hide(settings.seconds, cx);
            cx.notify();
        }
    }
}

impl Render for AzkarIsland {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let Some(item) = self.queue.current.clone() else {
            return div().size_full().into_any_element();
        };
        let store = azkar_runtime::runtime().store();
        let counter = store.dhikr(&item.target).map(|d| format!("{} / {}", store.counters.of(&item.target), d.count));
        v_flex()
            .size_full()
            .p_2()
            .child(
                h_flex()
                    .size_full()
                    .gap_3()
                    .items_center()
                    .px_4()
                    .rounded(px(24.))
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(p.border)
                    .shadow_lg()
                    .child(Icon::new(L::Bell).size(px(20.)).flex_shrink_0().text_color(p.accent))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).truncate().child(crate::rtl::display_text(&item.name)))
                            .children(counter.map(|c| div().text_xs().text_color(p.text_secondary).child(c))),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .flex_shrink_0()
                            .child(small_button("azkar-island-5", t!("5 min"), &p).on_click(cx.listener(|v, _, _, cx| v.snooze(5, cx))))
                            .child(small_button("azkar-island-60", t!("1 hour"), &p).on_click(cx.listener(|v, _, _, cx| v.snooze(60, cx))))
                            .child(
                                crate::services::widgets::button("azkar-island-done", t!("Done"), true, &p)
                                    .on_click(cx.listener(|v, _, _, cx| v.timeout(cx))),
                            ),
                    ),
            )
            .into_any_element()
    }
}

/// A small button of the island's own (the snoozes): the card has little room beside the text.
fn small_button(id: &'static str, label: &'static str, p: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(24.))
        .px_2()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .text_xs()
        .cursor_pointer()
        .bg(p.hover)
        .text_color(p.text)
        .hover(|s| s.opacity(0.85))
        .child(label)
}

/// The island's place on the primary monitor's work area, in device px.
fn island_rect(hwnd: isize, settings: &Settings) -> Rect {
    let (left, top, width, height) = work_area();
    let (x, y, w, h) = place_rect((left, top, width, height), settings.place, dpi(hwnd), settings.scale);
    Rect::from_xywh(x, y, w, h)
}

fn work_area() -> (i32, i32, i32, i32) {
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let mut area = windows::Win32::Foundation::RECT::default();
    let ok = unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut area as *mut _ as *mut core::ffi::c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0))
    };
    if ok.is_ok() {
        return (area.left, area.top, area.right - area.left, area.bottom - area.top);
    }
    // No work area (a locked or odd session): the whole primary screen, so the island still has a place.
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    (0, 0, w.max(1), h.max(1))
}

fn dpi(hwnd: isize) -> f32 {
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    let dpi = if hwnd == 0 {
        96
    } else {
        unsafe { GetDpiForWindow(windows::Win32::Foundation::HWND(hwnd as *mut _)) }
    };
    (dpi.max(48) as f32) / 96.
}

/// One Windows beep when the island appears (the settings' Sound switch), and its test.
pub(super) fn beep() {
    use windows::Win32::System::Diagnostics::Debug::MessageBeep;
    use windows::Win32::UI::WindowsAndMessaging::MB_ICONASTERISK;
    let _ = unsafe { MessageBeep(MB_ICONASTERISK) };
}

/// Windows shows a toast only for an AppUserModelID that a Start menu shortcut carries: the installed app has one, a build
/// from the source tree has none. (Ferry asks the same of the same shortcut before it uses a toast.)
fn toast_usable() -> bool {
    dirs::data_dir().is_some_and(|d| d.join(r"Microsoft\Windows\Start Menu\Programs\rustyfiles.lnk").exists())
}

/// One toast, posted on a thread of its own: the notification calls can wait on Windows' service, and the interface must not.
fn post_toast(target: &str, name: &str) {
    let target = target.to_string();
    let title = name.to_string();
    let tag = format!("azkar-{target}");
    let spawned = std::thread::Builder::new().name("rf-azkar-toast".into()).spawn(move || {
        let store = azkar_runtime::runtime().store();
        let counter = store.dhikr(&target).map(|d| format!("{} / {}", store.counters.of(&target), d.count));
        let lines: Vec<String> = counter.into_iter().collect();
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let toast = rf_win::toast_post::Toast { tag: &tag, title: &title, lines: &refs, launch: "azkar:", buttons: &[], stays: false };
        if let Err(e) = rf_win::toast_post::show(crate::installer::APP_ID, &toast, |_| {}) {
            log::info!("azkar: no toast ({e})");
        }
    });
    if let Err(e) = spawned {
        log::warn!("azkar: no toast thread: {e}");
    }
}
