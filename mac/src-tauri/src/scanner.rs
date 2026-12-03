//! The Rescan engine and tab operations — a direct port of the WPF window's
//! Rescan/SelectEntry/ShowEntry/CloseTabs logic (MainWindow.xaml.cs). State
//! lives here in Rust; the chrome webview renders from the `view-model` event
//! this module emits after every change.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::ignore::IgnoreList;
use crate::settings;
use crate::show;
use crate::state::{is_supported, path_eq, Dirs, FileEntry, Origin, Tabs, TabsState};

pub fn scan_folder(dir: &Path, origin: Origin, ignore: &IgnoreList) -> Vec<FileEntry> {
    let mut out: Vec<FileEntry> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if !path.is_file() || !is_supported(&path) {
                return None;
            }
            // Filtered here rather than at display time, so an ignored file is
            // absent from everything downstream: no tab, no sidebar row, not
            // searched, no closed/pinned state accruing against it.
            if ignore.ignores(path.file_name()?.to_str()?) {
                return None;
            }
            let last_write: DateTime<Local> = e.metadata().ok()?.modified().ok()?.into();
            Some(FileEntry {
                name: path.file_name()?.to_str()?.to_string(),
                path: path.to_str()?.to_string(),
                last_write,
                origin,
            })
        })
        .collect();
    out.sort_by_key(|f| f.last_write);
    out
}

pub fn rescan(app: &AppHandle, select_latest: bool) {
    let dirs = app.state::<Dirs>();
    let watch = dirs.watch.read().unwrap().clone();
    let team_dir = dirs.team.read().unwrap().clone();
    let app_data = dirs.app_data.clone();
    let ignore = dirs.ignore.read().unwrap().clone();

    let tabs = app.state::<Tabs>();
    let mut t = tabs.0.lock().unwrap();

    let mut scanned = scan_folder(&watch, Origin::Mine, &ignore);
    // A shared folder can be offline, syncing, or gone; it must never take the
    // main folder down with it. scan_folder already contributes nothing on error.
    if let Some(td) = &team_dir {
        scanned.extend(scan_folder(td, Origin::Team, &ignore));
    }
    scanned.sort_by_key(|f| f.last_write);

    // A closed file that has since been rewritten counts as a new artifact — reopen it
    let mut closed_changed = false;
    for f in &scanned {
        if let Some(at) = t.closed_at(&f.path) {
            if f.last_write > at {
                closed_changed |= t.closed_remove(&f.path);
            }
        }
    }

    // Drop state for files that are gone — but only within a folder being
    // watched. Closed and pinned state is global while a scan only sees one
    // folder pair, so pruning on absence alone would discard state for every
    // other folder's artifacts the moment the app is pointed somewhere else.
    let watch_s = watch.to_string_lossy().trim_end_matches('/').to_string();
    let team_s = team_dir
        .as_ref()
        .map(|d| d.to_string_lossy().trim_end_matches('/').to_string());
    let on_disk: Vec<String> = scanned.iter().map(|f| f.path.to_ascii_lowercase()).collect();
    let gone_from_watched = |path: &str| -> bool {
        if on_disk.contains(&path.to_ascii_lowercase()) {
            return false;
        }
        let dir = Path::new(path)
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        path_eq(&dir, &watch_s) || team_s.as_ref().is_some_and(|ts| path_eq(&dir, ts))
    };

    let before = t.closed.len();
    t.closed.retain(|(p, _)| !gone_from_watched(p));
    closed_changed |= t.closed.len() != before;
    if closed_changed {
        settings::save_closed(&app_data, &t.closed);
    }
    let pins_before = t.pinned_paths.len();
    t.pinned_paths.retain(|p| !gone_from_watched(p));
    if t.pinned_paths.len() != pins_before {
        settings::save_pinned(&app_data, &t.pinned_paths);
    }

    t.scanned = scanned;
    let open: Vec<FileEntry> = t
        .scanned
        .iter()
        .filter(|f| t.closed_at(&f.path).is_none())
        .cloned()
        .collect();

    // Pinned entries keep pin order; the rest stay chronological. Pinning wins
    // over origin: a pinned team artifact sits in the pinned row, badge intact.
    let pinned_row: Vec<FileEntry> = t
        .pinned_paths
        .iter()
        .filter_map(|p| open.iter().find(|f| path_eq(&f.path, p)).cloned())
        .collect();
    let mine: Vec<FileEntry> = open
        .iter()
        .filter(|f| !t.is_pinned(&f.path) && f.origin == Origin::Mine)
        .cloned()
        .collect();
    let team: Vec<FileEntry> = open
        .iter()
        .filter(|f| !t.is_pinned(&f.path) && f.origin == Origin::Team)
        .cloned()
        .collect();

    // A pinned tab shouldn't be yanked away by a newly written artifact — and
    // neither should a team one: a colleague writing a file must never pull the
    // view off what you're reading. The old main row is still in place here, so
    // "was at latest" is judged against what was on screen.
    let selected_path = t.selection.clone();
    let on_pinned = selected_path.as_deref().is_some_and(|p| t.is_pinned(p));
    let on_team = selected_path
        .as_deref()
        .is_some_and(|p| team.iter().any(|f| path_eq(&f.path, p)));
    let was_at_latest = select_latest
        || (!on_pinned
            && !on_team
            && (t.main_row.is_empty()
                || selected_path.as_deref() == t.main_row.last().map(|f| f.path.as_str())));

    t.pinned_row = pinned_row;
    t.team_row = team;
    t.main_row = mine;

    if t.all_tabs().is_empty() {
        t.title = "Waiting for artifacts…".to_string();
        t.status.clear();
        t.selection = None;
        t.rendered_path = None;
        t.rendered_write = None;
        set_window_title(app, "Artifact Viewer");
        show::show_empty(app);
        emit_state(app, &t);
        return;
    }

    // "Latest" means the newest artifact of your own, falling back to the pinned
    // row, and only then to team — so a folder holding nothing but shared files
    // still shows something rather than an empty pane.
    let newest = t
        .main_row
        .last()
        .cloned()
        .or_else(|| t.nav_order().last().cloned())
        .or_else(|| t.all_tabs().last().cloned())
        .unwrap();
    let target = if was_at_latest {
        newest
    } else {
        t.all_tabs()
            .into_iter()
            .find(|f| path_eq(&f.path, selected_path.as_deref().unwrap_or("")))
            .unwrap_or(newest)
    };

    // An active search re-greps the folder it was describing
    crate::folder_search::refresh_after_rescan(app, &mut t);

    // If the selection is unchanged but the file was rewritten, force a re-render.
    if !path_eq(t.selection.as_deref().unwrap_or(""), &target.path) {
        select_entry(app, &mut t, &target.path.clone());
    } else if Some(target.last_write) != t.rendered_write {
        show_entry(app, &mut t, &target);
    }
    emit_state(app, &t);
}

/// Selects an artifact in whichever row holds it; ignored if no row does.
/// Re-selecting the current path is a no-op, like re-setting a ListBox's
/// SelectedItem raised no event on Windows.
fn select_entry(app: &AppHandle, t: &mut TabsState, path: &str) {
    let Some(entry) = t.all_tabs().into_iter().find(|f| path_eq(&f.path, path)) else {
        return;
    };
    if t.selection.as_deref().is_some_and(|s| path_eq(s, path)) {
        return;
    }
    t.selection = Some(entry.path.clone());
    show_entry(app, t, &entry);
}

/// Builds the render and commits to it. On an unreadable file nothing
/// user-visible moves: the prior render, title and state files stay describing
/// what is actually on screen (the Windows ShowUnreadable contract).
fn show_entry(app: &AppHandle, t: &mut TabsState, entry: &FileEntry) {
    match show::show_path(app, Path::new(&entry.path), entry.origin) {
        Ok(()) => {
            t.title = entry.name.clone();
            t.status = format_write(&entry.last_write);
            t.rendered_path = Some(entry.path.clone());
            t.rendered_write = Some(entry.last_write);
            set_window_title(app, &format!("{} — Artifact Viewer", entry.name));
            let dirs = app.state::<Dirs>();
            let _ = std::fs::write(dirs.app_data.join("current.txt"), &entry.path);
        }
        Err(_) => t.status = format!("could not read {}", entry.name),
    }
}

/// "MMM d, h:mm:ss tt" — the Windows toolbar/date format.
pub fn format_write(dt: &DateTime<Local>) -> String {
    dt.format("%b %-d, %-I:%M:%S %p").to_string()
}

/// Sidebar click / `show` verb semantics: reopening a closed tab inserts it
/// back into the row its origin belongs to, at its chronological position.
pub fn select_or_reopen(app: &AppHandle, path: &str) {
    let app_data = app.state::<Dirs>().app_data.clone();
    let tabs = app.state::<Tabs>();
    let mut t = tabs.0.lock().unwrap();

    let Some(entry) = t
        .scanned
        .iter()
        .find(|f| path_eq(&f.path, path))
        .cloned()
    else {
        return;
    };
    if t.closed_remove(&entry.path) {
        settings::save_closed(&app_data, &t.closed);
        let row = match entry.origin {
            Origin::Team => &mut t.team_row,
            Origin::Mine => &mut t.main_row,
        };
        let i = row
            .iter()
            .take_while(|f| f.last_write <= entry.last_write)
            .count();
        row.insert(i, entry.clone());
    }
    select_entry(app, &mut t, &entry.path);
    emit_state(app, &t);
}

/// Hides tabs until their files are rewritten. Non-destructive: everything
/// stays on disk and in the sidebar, greyed, one click from coming back.
pub fn close_paths(app: &AppHandle, paths: &[String]) {
    let app_data = app.state::<Dirs>().app_data.clone();
    let tabs = app.state::<Tabs>();
    let mut t = tabs.0.lock().unwrap();

    let entries: Vec<FileEntry> = paths
        .iter()
        .filter_map(|p| t.all_tabs().into_iter().find(|f| path_eq(&f.path, p)))
        .collect();
    if entries.is_empty() {
        return;
    }

    let order = t.nav_order();
    let fallback_index = t
        .current()
        .and_then(|c| order.iter().position(|f| path_eq(&f.path, &c.path)))
        .map(|i| i as i64)
        .unwrap_or(-1);

    let mut pins_changed = false;
    for e in &entries {
        t.closed_set(e.path.clone(), e.last_write);
        // Closing a pinned tab unpins it, rather than leaving a pin pointing at
        // a hidden tab
        let before = t.pinned_paths.len();
        t.pinned_paths.retain(|p| !path_eq(p, &e.path));
        pins_changed |= t.pinned_paths.len() != before;
    }
    settings::save_closed(&app_data, &t.closed);
    if pins_changed {
        settings::save_pinned(&app_data, &t.pinned_paths);
    }

    for e in &entries {
        t.main_row.retain(|f| !path_eq(&f.path, &e.path));
        t.pinned_row.retain(|f| !path_eq(&f.path, &e.path));
        t.team_row.retain(|f| !path_eq(&f.path, &e.path));
    }

    let remaining = t.all_tabs();
    if remaining.is_empty() {
        t.title = "Waiting for artifacts…".to_string();
        t.status.clear();
        t.selection = None;
        t.rendered_path = None;
        t.rendered_write = None;
        set_window_title(app, "Artifact Viewer");
        show::show_empty(app);
    } else if t.current().is_none() {
        // Selection went with a closed tab — land on its nearest surviving neighbour
        t.selection = None;
        let idx = (fallback_index.max(0) as usize).min(remaining.len() - 1);
        select_entry(app, &mut t, &remaining[idx].path.clone());
    }
    emit_state(app, &t);
}

/// Closes other tabs in the main row, keeping pinned ones — pinning means "this stays".
pub fn close_others(app: &AppHandle, keep: &str) {
    let paths: Vec<String> = {
        let tabs = app.state::<Tabs>();
        let t = tabs.0.lock().unwrap();
        t.main_row
            .iter()
            .filter(|f| !path_eq(&f.path, keep))
            .map(|f| f.path.clone())
            .collect()
    };
    close_paths(app, &paths);
}

pub fn close_all(app: &AppHandle) {
    let paths: Vec<String> = {
        let tabs = app.state::<Tabs>();
        let t = tabs.0.lock().unwrap();
        t.main_row.iter().map(|f| f.path.clone()).collect()
    };
    close_paths(app, &paths);
}

pub fn set_pinned(app: &AppHandle, path: &str, pinned: bool) {
    {
        let app_data = app.state::<Dirs>().app_data.clone();
        let tabs = app.state::<Tabs>();
        let mut t = tabs.0.lock().unwrap();
        if pinned {
            if !t.is_pinned(path) {
                t.pinned_paths.push(path.to_string());
            }
        } else {
            t.pinned_paths.retain(|p| !path_eq(p, path));
        }
        settings::save_pinned(&app_data, &t.pinned_paths);
    }
    // Rescan rebuilds the rows from the pinned list; keep the same artifact showing
    rescan(app, false);
    let tabs = app.state::<Tabs>();
    let mut t = tabs.0.lock().unwrap();
    select_entry(app, &mut t, path);
    emit_state(app, &t);
}

pub fn step(app: &AppHandle, delta: i64) {
    let tabs = app.state::<Tabs>();
    let mut t = tabs.0.lock().unwrap();
    let order = t.nav_order();
    if order.is_empty() {
        return;
    }
    let at = t
        .current()
        .and_then(|c| order.iter().position(|f| path_eq(&f.path, &c.path)))
        .map(|i| i as i64)
        .unwrap_or(-1);
    let idx = (at.max(0) + delta).clamp(0, order.len() as i64 - 1) as usize;
    select_entry(app, &mut t, &order[idx].path.clone());
    emit_state(app, &t);
}

/// Drag & drop import — the Windows ImportFiles port. Copies supported files
/// into the watch folder (overwriting: dropping a revised version of the same
/// deliverable is the common case), bumps their mtime so they sort newest,
/// and selects the last one imported. Files already in the watch folder just
/// get selected. Directories and unsupported extensions are skipped silently.
pub fn import_files(app: &AppHandle, dropped: &[PathBuf]) {
    let watch = app.state::<Dirs>().watch.read().unwrap().clone();
    let mut last_added: Option<String> = None;
    let mut imported = 0usize;

    for src in dropped {
        if !src.is_file() || !is_supported(src) {
            continue; // skips directories too
        }
        let Some(name) = src.file_name() else { continue };
        let dst = watch.join(name);
        let dst_s = dst.to_string_lossy().to_string();
        if path_eq(&src.to_string_lossy(), &dst_s) {
            last_added = Some(dst_s); // already in the watch folder — just show it
            continue;
        }
        if std::fs::copy(src, &dst).is_err() {
            continue; // locked/unreadable source — skip it
        }
        // Copy preserves the source timestamp; bump it so the file sorts newest
        if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&dst) {
            let _ = f.set_modified(std::time::SystemTime::now());
        }
        imported += 1;
        last_added = Some(dst_s);
    }

    let Some(last) = last_added else { return };
    rescan(app, false);
    select_or_reopen(app, &last);
    if imported > 0 {
        set_status(app, format!("imported {imported} file(s)"));
    }
}

/// Transient status message ("kept → …", errors) — replaces the timestamp
/// until the next render overwrites it, like TxtDate on Windows.
pub fn set_status(app: &AppHandle, message: String) {
    let tabs = app.state::<Tabs>();
    let mut t = tabs.0.lock().unwrap();
    t.status = message;
    emit_state(app, &t);
}

fn set_window_title(app: &AppHandle, title: &str) {
    if let Some(w) = app.get_window("main") {
        let _ = w.set_title(title);
    }
}

// ---------- view-model + state files ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TabVm {
    name: String,
    path: String,
    origin: &'static str,
    pinned: bool,
    current: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SidebarVm {
    name: String,
    path: String,
    origin: &'static str,
    is_closed: bool,
    last_write_ms: i64,
    current: bool,
    /// The matching line, when this row is a content hit.
    snippet: Option<String>,
    /// "line 12 · 3 matches", alongside the snippet.
    hit_label: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ViewModel {
    pinned: Vec<TabVm>,
    team: Vec<TabVm>,
    main: Vec<TabVm>,
    sidebar: Vec<SidebarVm>,
    title: String,
    status: String,
    counter: String,
    team_set: bool,
    team_dir: Option<String>,
    prev_enabled: bool,
    next_enabled: bool,
    always_on_top: bool,
    empty: bool,
    query: String,
    search_status: String,
}

/// tabs.json rows — exact field names are a contract with Claude Code.
#[derive(Serialize)]
struct TabStateRow {
    name: String,
    path: String,
    #[serde(rename = "lastWrite")]
    last_write: String,
    open: bool,
    pinned: bool,
    origin: &'static str,
    current: bool,
}

fn origin_str(origin: Origin) -> &'static str {
    match origin {
        Origin::Team => "team",
        Origin::Mine => "mine",
    }
}

/// Pushes the full UI state to the chrome webview and mirrors it into
/// tabs.json. Called after every state change, mirroring RebuildSidebar +
/// UpdateNavButtons + WriteTabsState on Windows.
pub fn emit_state(app: &AppHandle, t: &TabsState) {
    let dirs = app.state::<Dirs>();
    let team_dir = dirs.team.read().unwrap().clone();

    let tab_vm = |f: &FileEntry| TabVm {
        name: f.name.clone(),
        path: f.path.clone(),
        origin: origin_str(f.origin),
        pinned: t.is_pinned(&f.path),
        current: t.selection.as_deref().is_some_and(|s| path_eq(s, &f.path)),
    };

    let order = t.nav_order();
    let at = t
        .current()
        .and_then(|c| order.iter().position(|f| path_eq(&f.path, &c.path)))
        .map(|i| i as i64)
        .unwrap_or(-1);
    // A team artifact isn't in the navigable order (`at` is -1 while one is
    // showing). Leave the arrows live anyway — they're the way back into your
    // own stream.
    let off_order = at < 0 && t.current().is_some() && !order.is_empty();
    let counter = if order.is_empty() || at < 0 {
        String::new()
    } else {
        format!("{} / {}", at + 1, order.len())
    };

    let rows = crate::folder_search::visible_rows(t);
    let vm = ViewModel {
        pinned: t.pinned_row.iter().map(tab_vm).collect(),
        team: t.team_row.iter().map(tab_vm).collect(),
        main: t.main_row.iter().map(tab_vm).collect(),
        sidebar: rows
            .iter()
            .map(|r| SidebarVm {
                name: r.entry.name.clone(),
                path: r.entry.path.clone(),
                origin: origin_str(r.entry.origin),
                is_closed: r.closed,
                last_write_ms: r.entry.last_write.timestamp_millis(),
                current: t.selection.as_deref().is_some_and(|s| path_eq(s, &r.entry.path)),
                snippet: r.hit.as_ref().map(|h| h.snippet.clone()),
                hit_label: r.hit.as_ref().map(|h| {
                    if h.count > 1 { format!("line {} · {} matches", h.line, h.count) } else { format!("line {}", h.line) }
                }),
            })
            .collect(),
        title: t.title.clone(),
        status: t.status.clone(),
        counter,
        team_set: team_dir.is_some(),
        team_dir: team_dir.map(|d| d.to_string_lossy().to_string()),
        prev_enabled: at > 0 || off_order,
        next_enabled: (at >= 0 && at < order.len() as i64 - 1) || off_order,
        always_on_top: t.always_on_top,
        empty: t.all_tabs().is_empty(),
        query: t.query.clone(),
        search_status: crate::folder_search::status_line(t, rows.len()),
    };
    let _ = app.emit("view-model", &vm);

    let rows: Vec<TabStateRow> = t
        .scanned
        .iter()
        .map(|f| TabStateRow {
            name: f.name.clone(),
            path: f.path.clone(),
            last_write: settings::iso(&f.last_write),
            open: t.closed_at(&f.path).is_none(),
            pinned: t.is_pinned(&f.path),
            origin: origin_str(f.origin),
            current: t
                .rendered_path
                .as_deref()
                .is_some_and(|r| path_eq(r, &f.path)),
        })
        .collect();
    if let Ok(json) = serde_json::to_string_pretty(&rows) {
        let _ = std::fs::write(dirs.app_data.join("tabs.json"), json);
    }
}
