//! Content-webview zoom — the Windows ZoomFactor port (MainWindow.xaml.cs
//! StepZoom/SetZoom/ApplyZoom). Webview::set_zoom drives WKWebView's pageZoom
//! on the CONTENT webview only; the chrome stays at 100%. Range 0.5–3.0 in
//! ±0.1 steps, reset 1.0, persisted under the settings key `zoom` as an
//! invariant-culture float string, clamped on load and reapplied on every
//! page load (hooked in lib.rs via on_page_load).

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use tauri::{AppHandle, Manager};

use crate::scanner;
use crate::settings;
use crate::state::Dirs;

const ZOOM_MIN: f64 = 0.5;
const ZOOM_MAX: f64 = 3.0;

/// The current factor, stored as f64 bits (0x3FF0… = 1.0).
static ZOOM: AtomicU64 = AtomicU64::new(0x3FF0_0000_0000_0000);

fn current() -> f64 {
    f64::from_bits(ZOOM.load(Ordering::Relaxed))
}

fn store(zoom: f64) {
    ZOOM.store(zoom.to_bits(), Ordering::Relaxed);
}

/// Loads the persisted factor at startup, clamped like the Windows build.
pub fn init(app_data: &Path) {
    if let Some(saved) = settings::load_setting(app_data, "zoom") {
        if let Ok(zoom) = saved.trim().parse::<f64>() {
            if zoom.is_finite() {
                store(zoom.clamp(ZOOM_MIN, ZOOM_MAX));
            }
        }
    }
}

pub fn step(app: &AppHandle, delta: f64) {
    set(app, current() + delta);
}

pub fn set(app: &AppHandle, zoom: f64) {
    // Round to 2 decimals first (Math.Round(zoom, 2)) so repeated ±0.1 steps
    // don't drift, then clamp.
    let zoom = ((zoom * 100.0).round() / 100.0).clamp(ZOOM_MIN, ZOOM_MAX);
    store(zoom);
    apply(app);
    scanner::set_status(app, status_label());
    let app_data = app.state::<Dirs>().app_data.clone();
    // format!("{}") writes 1.0 as "1" and 1.2 as "1.2" — the same shapes C#'s
    // ToString(InvariantCulture) produced, so settings.json stays compatible.
    settings::save_setting(&app_data, "zoom", &format!("{zoom}"));
}

/// Reapplied after every content navigation, mirroring the Windows
/// NavigationCompleted → ApplyZoom hook (pageZoom persisting across
/// navigations is a WebKit detail not worth relying on).
pub fn apply(app: &AppHandle) {
    if let Some(webview) = app.get_webview("content") {
        let zoom = current();
        if webview.set_zoom(zoom).is_ok() {
            // Verification hook: reapply-on-load is asserted via the dev log.
            eprintln!("[zoom] set_zoom({zoom})");
        }
    }
}

/// The transient status line, e.g. "zoom 120%".
pub fn status_label() -> String {
    format!("zoom {:.0}%", current() * 100.0)
}
