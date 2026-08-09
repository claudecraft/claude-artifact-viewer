//! Flat settings dict + closed/pinned tab state, file-compatible with the
//! Windows build's %LOCALAPPDATA%\ArtifactViewer files. Every failure is
//! swallowed: a setting that won't persist is never worth failing over.

use std::collections::BTreeMap;
use std::path::Path;

use chrono::{DateTime, Local, NaiveDateTime, TimeZone};

fn settings_path(app_data: &Path) -> std::path::PathBuf {
    app_data.join("settings.json")
}

pub fn load_setting(app_data: &Path, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(settings_path(app_data)).ok()?;
    let map: BTreeMap<String, String> = serde_json::from_str(&text).ok()?;
    map.get(key).cloned()
}

pub fn save_setting(app_data: &Path, key: &str, value: &str) {
    let path = settings_path(app_data);
    let mut map: BTreeMap<String, String> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    map.insert(key.to_string(), value.to_string());
    if let Ok(json) = serde_json::to_string_pretty(&map) {
        let _ = std::fs::write(&path, json);
    }
}

/// ISO-8601 local time without offset — the shape System.Text.Json gives a
/// DateTime, which the Windows build wrote into these files.
pub fn iso(dt: &DateTime<Local>) -> String {
    dt.format("%Y-%m-%dT%H:%M:%S%.6f").to_string()
}

fn parse_iso(s: &str) -> Option<DateTime<Local>> {
    let naive: NaiveDateTime = s.parse().ok()?;
    Local.from_local_datetime(&naive).single()
}

pub fn load_closed(app_data: &Path) -> Vec<(String, DateTime<Local>)> {
    let Ok(text) = std::fs::read_to_string(app_data.join("closed-tabs.json")) else {
        return Vec::new();
    };
    let Ok(map) = serde_json::from_str::<BTreeMap<String, String>>(&text) else {
        return Vec::new();
    };
    map.into_iter()
        .filter_map(|(path, at)| parse_iso(&at).map(|at| (path, at)))
        .collect()
}

pub fn save_closed(app_data: &Path, closed: &[(String, DateTime<Local>)]) {
    let map: BTreeMap<&str, String> = closed
        .iter()
        .map(|(p, at)| (p.as_str(), iso(at)))
        .collect();
    if let Ok(json) = serde_json::to_string(&map) {
        let _ = std::fs::write(app_data.join("closed-tabs.json"), json);
    }
}

pub fn load_pinned(app_data: &Path) -> Vec<String> {
    std::fs::read_to_string(app_data.join("pinned-tabs.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_pinned(app_data: &Path, pinned: &[String]) {
    if let Ok(json) = serde_json::to_string(&pinned) {
        let _ = std::fs::write(app_data.join("pinned-tabs.json"), json);
    }
}
