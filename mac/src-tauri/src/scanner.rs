//! The Rescan engine and tab operations — a direct port of the WPF window's
//! Rescan/SelectEntry/ShowEntry/CloseTabs logic (MainWindow.xaml.cs). State
//! lives here in Rust; the chrome webview renders from the `view-model` event
//! this module emits after every change.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::groups;
use crate::ignore::IgnoreList;
use crate::settings;
use crate::show;
use crate::state::{is_supported, path_eq, Dirs, FileEntry, Origin, Tabs, TabsState};

/// One folder's supported files, oldest first. `group` is the folder group
/// they belong to ("" for the watch folder itself and the team folder).
pub fn scan_folder(dir: &Path, origin: Origin, ignore: &IgnoreList, group: &str) -> Vec<FileEntry> {
    let mut out: Vec<FileEntry> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if !path.is_file() || !is_supported(&path) {
                return None;
            }
            let name = path.file_name()?.to_str()?;
            // The tag store is the viewer's own bookkeeping, skipped whatever the
            // ignore settings say. Ignored files are filtered here rather than at
            // display time, so they're absent from everything downstream: no tab,
            // no sidebar row, not searched, no closed/pinned state accruing.
            if groups::is_tag_store(name) || ignore.ignores(name) {
                return None;
            }
            let last_write: DateTime<Local> = e.metadata().ok()?.modified().ok()?.into();
            Some(FileEntry {
                name: name.to_string(),
                path: path.to_str()?.to_string(),
                last_write,
                origin,
                group: group.to_string(),
                missing: false,
            })
        })
        .collect();
    out.sort_by_key(|f| f.last_write);
    out
}

/// The watch folder plus one level of subfolders, each subfolder a group.
/// Dot-folders are skipped, and the ignore list applies to folder names too —
/// so a folder of images belonging to an HTML artifact can be kept from opening
/// as tabs by adding its name to "ignore".
pub fn scan_watch_folder(watch: &Path, ignore: &IgnoreList) -> Vec<FileEntry> {
    let mut scanned = scan_folder(watch, Origin::Mine, ignore, "");
    for e in std::fs::read_dir(watch).into_iter().flatten().flatten() {
        let path = e.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue };
        if !path.is_dir() || name.starts_with('.') || ignore.ignores(&name) {
            continue;
        }
        scanned.extend(scan_folder(&path, Origin::Mine, ignore, &name));
    }
    scanned
}

pub fn rescan(app: &AppHandle, select_latest: bool) {
    let tabs = app.state::<Tabs>();
    let mut t = tabs.0.lock().unwrap();
    rescan_locked(app, &mut t, select_latest);
}

/// Rebuilds the three rows from `scanned` for the current group. Pinned entries
/// keep pin order; the rest stay chronological. Pinning wins over origin: a
/// pinned team artifact sits in the pinned row, badge intact.
pub fn rebuild_rows(t: &mut TabsState) {
    let open: Vec<FileEntry> =
        t.scanned.iter().filter(|f| t.closed_at(&f.path).is_none()).cloned().collect();
    t.pinned_row = t
        .pinned_paths
        .iter()
        .filter_map(|p| open.iter().find(|f| path_eq(&f.path, p)).cloned())
        .collect();
    let unpinned: Vec<FileEntry> = open.into_iter().filter(|f| !t.is_pinned(&f.path)).collect();
    t.main_row = unpinned.iter().filter(|f| groups::in_main_row(t, f)).cloned().collect();
    t.team_row = unpinned.iter().filter(|f| groups::in_team_row(t, f)).cloned().collect();
}

pub fn rescan_locked(app: &AppHandle, t: &mut TabsState, select_latest: bool) {
    let dirs = app.state::<Dirs>();
    let watch = dirs.watch.read().unwrap().clone();
    let team_dir = dirs.team.read().unwrap().clone();
    let app_data = dirs.app_data.clone();
    let ignore = dirs.ignore.read().unwrap().clone();

    // Tags first: a hand edit of .groups.json arrives as just another file
    // event. One that doesn't parse leaves the previous tags in force, and says so.
    let had_error = t.tags.load_error.clone();
    t.tags.reload_if_changed();
    let tag_error = t.tags.load_error.clone().filter(|e| Some(e) != had_error.as_ref());

    let mut scanned = scan_watch_folder(&watch, &ignore);
    // A shared folder can be offline, syncing, or gone; it must never take the
    // main folder down with it. scan_folder already contributes nothing on error.
    if let Some(td) = &team_dir {
        scanned.extend(scan_folder(td, Origin::Team, &ignore, ""));
    }
    t.folder_group_names.clear();
    for f in scanned.iter().filter(|f| f.origin == Origin::Mine && !f.group.is_empty()) {
        if !t.folder_group_names.iter().any(|g| groups::same(g, &f.group)) {
            t.folder_group_names.push(f.group.clone());
        }
    }

    // A tagged file gone from the watch folder takes its tags with it — here,
    // debounced, not on the delete event: an editor that saves by replacing
    // the file would otherwise lose them.
    if t.tags.prune_missing_inside() {
        let _ = t.tags.save();
    }
    // Tagged files the folder scan didn't produce: outside both folders, deeper
    // than one level, or in a folder the scan skips.
    for path in t.tags.paths() {
        if scanned.iter().any(|f| path_eq(&f.path, &path)) {
            continue;
        }
        if let Some(extra) = groups::tagged_entry(&watch, team_dir.as_deref(), &ignore, &path) {
            scanned.push(extra);
        }
    }
    scanned.sort_by_key(|f| f.last_write);
    t.unwatched_externals = crate::watcher::sync_external(app, &t.tags.paths(), &watch, team_dir.as_deref());

    // A closed file that has since been rewritten counts as a new artifact —
    // reopen it. Not an outside one: that's a note edited elsewhere, not Claude
    // delivering something, and closing it should stick.
    let mut closed_changed = false;
    for f in &scanned {
        if f.origin == Origin::External {
            continue;
        }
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
    let watch_s = watch.to_string_lossy().trim_end_matches(['/', '\\']).to_string();
    let team_s = team_dir
        .as_ref()
        .map(|d| d.to_string_lossy().trim_end_matches(['/', '\\']).to_string());
    let on_disk: Vec<String> = scanned.iter().map(|f| f.path.to_lowercase()).collect();
    let gone_from_watched = |path: &str| -> bool {
        if on_disk.contains(&path.to_lowercase()) {
            return false;
        }
        let dir = Path::new(path).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
        let grand = Path::new(&dir).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
        path_eq(&dir, &watch_s)
            || path_eq(&grand, &watch_s) // one level down: a file in a group
            || team_s.as_ref().is_some_and(|ts| path_eq(&dir, ts))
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

    // A pinned tab shouldn't be yanked away by a newly written artifact — and
    // neither should a team or outside one: you went to it on purpose. "Was at
    // latest" is judged against the row that was on screen.
    let selected_path = t.selection.clone();
    let current_origin = t.current().map(|c| c.origin);
    let on_pinned = selected_path.as_deref().is_some_and(|p| t.is_pinned(p));
    let on_others = current_origin.is_some_and(|o| o != Origin::Mine);
    let last_own = t.main_row.iter().rev().find(|f| f.origin == Origin::Mine).map(|f| f.path.clone());
    let was_at_latest = select_latest
        || (!on_pinned && !on_others && (last_own.is_none() || selected_path == last_own));

    // Something new or rewritten since the last scan, as opposed to a rescan
    // that merely ran — only that may pull the view into another group.
    let mine: Vec<FileEntry> = groups::main_pool(t).into_iter().filter(|f| f.origin == Origin::Mine).collect();
    let arrived = mine.last().filter(|f| t.latest_write.is_none_or(|lw| f.last_write > lw)).cloned();
    if let Some(a) = &arrived {
        t.latest_write = Some(a.last_write);
    }

    // A group view lasts only while it has tabs to show: fall back to everything
    // rather than an empty row.
    if t.group != groups::ALL && !groups::main_pool(t).iter().any(|f| groups::in_main_row(t, f)) {
        t.group = groups::ALL.to_string();
    }
    rebuild_rows(t);

    if t.all_tabs().is_empty() {
        t.title = "Waiting for artifacts…".to_string();
        t.status.clear();
        t.selection = None;
        t.rendered_path = None;
        t.rendered_write = None;
        set_window_title(app, "Artifact Viewer");
        show::show_empty(app);
        emit_state(app, t);
        return;
    }

    // "Latest" means the newest artifact of your own, falling back to the pinned
    // row, and only then to team — so a folder holding nothing but shared files
    // still shows something rather than an empty pane.
    let mut newest = t
        .main_row
        .iter()
        .rev()
        .find(|f| f.origin == Origin::Mine)
        .or(t.main_row.last())
        .cloned()
        .or_else(|| t.nav_order().last().cloned())
        .or_else(|| t.all_tabs().last().cloned())
        .unwrap();
    // A new artifact comes on screen whichever group it was written into —
    // select_entry switches the view to its group. Not at startup, which
    // reopens the group you were last in.
    if let (Some(a), false) = (&arrived, select_latest) {
        newest = a.clone();
    }
    let target = if was_at_latest {
        newest
    } else {
        t.all_tabs()
            .into_iter()
            .find(|f| path_eq(&f.path, selected_path.as_deref().unwrap_or("")))
            .unwrap_or(newest)
    };

    // An active search re-greps the folder it was describing
    crate::folder_search::refresh_after_rescan(app, t);

    // If the selection is unchanged but the file was rewritten, force a re-render.
    if !path_eq(t.selection.as_deref().unwrap_or(""), &target.path) {
        select_entry(app, t, &target.path.clone());
    } else if Some(target.last_write) != t.rendered_write {
        show_entry(app, t, &target);
    }
    if tag_error.is_some() {
        t.status = format!("{} doesn't parse — the tags from before are still in use", crate::group_tags::FILE_NAME);
    }
    emit_state(app, t);
}

/// Selects an artifact in whichever row holds it. One in a group that isn't
/// showing switches the view to that group rather than staying hidden.
/// Re-selecting the current path is a no-op.
pub fn select_entry(app: &AppHandle, t: &mut TabsState, path: &str) {
    if !t.all_tabs().iter().any(|f| path_eq(&f.path, path)) {
        let Some(hidden) = groups::main_pool(t).into_iter().find(|f| path_eq(&f.path, path)) else {
            return;
        };
        let g = groups::preferred_group(t, &hidden);
        groups::set_group(app, t, &g);
    }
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
    match show::show_entry(app, entry, &groups::groups_of(t, entry).join(", ")) {
        Ok(()) => {
            t.title = entry.name.clone();
            t.status = if entry.missing { "missing".to_string() } else { format_write(&entry.last_write) };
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

/// Sidebar click / `show` verb semantics: reopening a closed tab puts it back
/// in its row at its chronological position (the rows are rebuilt from the
/// chronological scan), switching group if it's in another one.
pub fn select_or_reopen(app: &AppHandle, path: &str) {
    let app_data = app.state::<Dirs>().app_data.clone();
    let tabs = app.state::<Tabs>();
    let mut t = tabs.0.lock().unwrap();

    let Some(entry) = t.scanned.iter().find(|f| path_eq(&f.path, path)).cloned() else {
        return;
    };
    if t.closed_remove(&entry.path) {
        settings::save_closed(&app_data, &t.closed);
        rebuild_rows(&mut t);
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
    missing: bool,
    /// Every group it's in, folder first, for the tooltip.
    groups: Vec<String>,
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
    chips: Vec<groups::Chip>,
    group_bar: bool,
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
    /// The folder group, when it lives in one.
    #[serde(skip_serializing_if = "Option::is_none")]
    group: Option<String>,
    /// Every group it's in, folder first.
    groups: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    missing: bool,
}

fn origin_str(origin: Origin) -> &'static str {
    match origin {
        Origin::Team => "team",
        Origin::Mine => "mine",
        Origin::External => "external",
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
        missing: f.missing,
        groups: groups::groups_of(t, f),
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
    let chips = groups::chips(t);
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
        group_bar: groups::bar_visible(&chips),
        chips,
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
            group: (!f.group.is_empty()).then(|| f.group.clone()),
            groups: groups::groups_of(t, f),
            missing: f.missing,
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
