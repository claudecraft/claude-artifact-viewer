//! Stand-in for capture.rs off macOS: the snapshot goes through WKWebView,
//! which only exists there. Lets the rest of the app build and test on a
//! Windows development machine.

use tauri::AppHandle;

pub fn cmd_capture(_app: &AppHandle, _arg: &str) -> Result<String, String> {
    Err("capture is only available in the macOS build".to_string())
}
