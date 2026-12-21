//! The System service on the taskbar: a small always-on-top strip above the
//! clock with the chosen metrics, closed by its own X.
//!
//! It is one of the four places the settings name (this, the tray, the Dock and
//! the Services page); the strip is the one drawn here.

use std::time::Duration;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::*;
use rf_sysmon::Snapshot;

use crate::services::system_runtime;
use crate::theme::Palette;

/// The one open strip (a second ask brings it forward).
#[derive(Default)]
struct OpenWidget(Option<AnyWindowHandle>);

impl Global for OpenWidget {}

/// The strip's root view.
pub struct SystemWidget {
    snapshot: Snapshot,
    _tick: Task<()>,
}

impl SystemWidget {
    fn new(cx: &mut Context<Self>) -> Self {
        let snapshot = system_runtime::runtime().snapshot();
        let tick = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let Ok(()) = this.update(cx, |v, cx| {
                let now = system_runtime::runtime().sample();
                if now != v.snapshot {
                    v.snapshot = now;
                    cx.notify();
                }
            }) else {
                break;
            };
        });
        Self { snapshot, _tick: tick }
    }

    /// Opens the strip (or brings the open one forward).
    pub fn open(cx: &mut App) {
        if let Some(handle) = cx.try_global::<OpenWidget>().and_then(|w| w.0)
            && handle.update(cx, |_, window, _| window.activate_window()).is_ok()
        {
            return;
        }
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(widget_bounds())),
            titlebar: None,
            focus: false,
            show: true,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        if let Ok(handle) = cx.open_window_sync(options, |window, cx| {
            let hwnd = crate::look::window::hwnd_of(window);
            let _ = rf_win::window::set_topmost(hwnd, true);
            crate::glass::keep_out_of_capture(hwnd);
            cx.new(SystemWidget::new)
        }) {
            cx.set_global(OpenWidget(Some(handle.into())));
        }
    }

    /// Closes it if it is open.
    pub fn close(cx: &mut App) {
        let Some(handle) = cx.try_global::<OpenWidget>().and_then(|w| w.0) else { return };
        let _ = handle.update(cx, |_, window, _| window.remove_window());
        cx.set_global(OpenWidget(None));
    }
}

/// The bottom right of the work area (above the taskbar), as wide as the strip.
fn widget_bounds() -> Bounds<Pixels> {
    let (width, height) = (px(620.), px(46.));
    let mut left = 100.;
    let mut top = 100.;
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
        let mut area = windows::Win32::Foundation::RECT::default();
        let ok = unsafe {
            SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut area as *mut _ as *mut core::ffi::c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0))
        };
        if ok.is_ok() {
            left = (area.right - f32::from(width) as i32 - 12) as f32;
            top = (area.bottom - f32::from(height) as i32 - 12) as f32;
        }
    }
    Bounds::new(point(px(left), px(top)), size(width, height))
}

impl Render for SystemWidget {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let prefs = system_runtime::runtime().prefs();
        let s = &self.snapshot;
        let mut strip = h_flex().gap_3().items_center().px_3().size_full();
        for id in prefs.visible() {
            let text = match id.as_str() {
                "cpu" => format!("CPU {:.0}%", s.cpu),
                "ram" => format!("RAM {:.0}%", s.ram_percent()),
                "disk" => format!("Disk {:.0}%", s.disk_percent()),
                "net" => {
                    let usage = system_runtime::runtime().usage();
                    format!(
                        "↓{} ↑{} · Σ↓{} Σ↑{}",
                        s.down_text(),
                        s.up_text(),
                        rf_core::format::size(usage.down),
                        rf_core::format::size(usage.up)
                    )
                }
                "temp" => match s.temperature {
                    Some(temp) => format!("{temp:.0}°C"),
                    None => continue,
                },
                "gpu" => match s.gpu {
                    Some(v) => format!("GPU {v:.0}%"),
                    None => continue,
                },
                "quota" => {
                    let used = system_runtime::runtime().usage().used(prefs.quota_down_only);
                    match rf_sysmon::quota::remaining(prefs.quota_bytes, used) {
                        Some(left) => format!("Quota {}", rf_core::format::size(left)),
                        None => continue,
                    }
                }
                _ => continue,
            };
            strip = strip.child(div().text_xs().text_color(p.text_secondary).child(text));
        }
        strip = strip
            .child(div().flex_1())
            .child(
                div()
                    .id("widget-close")
                    .size(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .text_color(p.text_tertiary)
                    .hover(|s| s.bg(p.hover).text_color(p.text))
                    .child(Icon::new(L::X).size(px(12.)))
                    .on_click(cx.listener(|_, _, window, _| {
                        let runtime = system_runtime::runtime();
                        let mut prefs = runtime.prefs();
                        prefs.widget = false;
                        let _ = runtime.save_prefs(prefs);
                        window.remove_window();
                    })),
            );
        v_flex().size_full().p_0p5().child(
            div()
                .size_full()
                .rounded_full()
                .bg(p.card_bg)
                .border_1()
                .border_color(p.border)
                .shadow_md()
                .child(strip),
        )
    }
}
