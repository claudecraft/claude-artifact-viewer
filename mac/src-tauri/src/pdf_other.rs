//! Stand-in for pdf.rs off macOS: printing goes through NSPrintOperation,
//! which only exists there. Lets the rest of the app build and test on a
//! Windows development machine.

use tauri::AppHandle;

use crate::scanner;

pub fn cmd_pdf(_app: &AppHandle, _arg: &str) -> Result<String, String> {
    Err("pdf is only available in the macOS build".to_string())
}

pub fn export_with_dialog(app: &AppHandle, _path: Option<String>) {
    scanner::set_status(app, "PDF export is only available in the macOS build".to_string());
}
