//! First-run welcome.md seeding — strictly once: deleting it must not bring it
//! back, and a folder the user pointed at via --watch is never written into.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::settings;

pub fn seed_welcome(app_data: &Path, watch_dir: &Path, watch_from_args: bool, welcome_src: &Path) {
    if watch_from_args {
        return; // don't write into a folder the user just pointed at
    }
    if settings::load_setting(app_data, "seeded").as_deref() == Some("true") {
        return;
    }
    // Flagged before writing: if this fails, it shouldn't retry on every launch
    settings::save_setting(app_data, "seeded", "true");

    let Ok(bytes) = std::fs::read(welcome_src) else {
        return;
    };
    // create_new: never clobber a file already there
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(watch_dir.join("welcome.md"))
    {
        let _ = f.write_all(&bytes);
    }
}

/// Bundled build: resources/welcome.md beside the binary. Dev build: the repo's
/// assets/welcome.md (single-sourced with the Windows build).
pub fn welcome_source(app: &tauri::App) -> PathBuf {
    use tauri::Manager;
    let bundled = app
        .path()
        .resource_dir()
        .map(|d| d.join("welcome.md"))
        .unwrap_or_default();
    if bundled.is_file() {
        bundled
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/welcome.md")
    }
}
