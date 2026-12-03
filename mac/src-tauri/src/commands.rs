//! Chrome → Rust intents. Anything that can raise a native dialog is async so
//! it runs off the main thread (blocking dialog calls on the main thread
//! deadlock); pure state changes stay sync.

use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use tauri_plugin_opener::OpenerExt;

use crate::folder_search;
use crate::scanner;
use crate::settings;
use crate::state::{path_eq, Dirs, Tabs};
use crate::watcher;

/// The sidebar search box changed.
#[tauri::command]
pub fn set_query(app: AppHandle, query: String) {
    folder_search::set_query(&app, &query);
}

/// Enter / Shift+Enter in the search box.
#[tauri::command]
pub fn search_enter(app: AppHandle, backwards: bool) {
    folder_search::enter(&app, backwards);
}

#[tauri::command]
pub fn step_find(app: AppHandle, delta: i64) {
    folder_search::step(&app, delta);
}

#[tauri::command]
pub fn select(app: AppHandle, path: String) {
    scanner::select_or_reopen(&app, &path);
}

#[tauri::command]
pub fn close_tab(app: AppHandle, path: String) {
    scanner::close_paths(&app, &[path]);
}

#[tauri::command]
pub fn close_others(app: AppHandle, path: String) {
    scanner::close_others(&app, &path);
}

#[tauri::command]
pub fn close_all(app: AppHandle) {
    scanner::close_all(&app);
}

#[tauri::command]
pub fn pin_tab(app: AppHandle, path: String) {
    scanner::set_pinned(&app, &path, true);
}

#[tauri::command]
pub fn unpin_tab(app: AppHandle, path: String) {
    scanner::set_pinned(&app, &path, false);
}

#[tauri::command]
pub fn step_nav(app: AppHandle, delta: i64) {
    scanner::step(&app, delta);
}

/// The chrome asks for the current state once it has loaded — the initial
/// rescan usually ran before the page had any listener.
#[tauri::command]
pub fn request_view_model(app: AppHandle) {
    let tabs = app.state::<Tabs>();
    let t = tabs.0.lock().unwrap();
    scanner::emit_state(&app, &t);
}

// ---------- Keep (promote to a durable folder) ----------

#[tauri::command]
pub async fn keep(app: AppHandle) {
    let (rendered, app_data) = {
        let dirs = app.state::<Dirs>();
        let tabs = app.state::<Tabs>();
        let t = tabs.0.lock().unwrap();
        (t.rendered_path.clone(), dirs.app_data.clone())
    };
    let Some(src) = rendered else { return };
    if !Path::new(&src).is_file() {
        return;
    }

    let mut keep_dir =
        settings::load_setting(&app_data, "keepDir").filter(|d| Path::new(d).is_dir());
    if keep_dir.is_none() {
        let Some(picked) = pick_folder(
            &app,
            "Choose your keep folder (where kept artifacts are copied)",
        ) else {
            return;
        };
        settings::save_setting(&app_data, "keepDir", &picked);
        keep_dir = Some(picked);
    }

    // Never overwrite in the keep folder — it's a store, not a scratchpad
    let source = Path::new(&src);
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("artifact")
        .to_string();
    let ext = source
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let keep_dir = PathBuf::from(keep_dir.unwrap());
    let mut dst = keep_dir.join(format!("{stem}{ext}"));
    let mut n = 2;
    while dst.exists() {
        dst = keep_dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    match std::fs::copy(source, &dst) {
        Ok(_) => scanner::set_status(
            &app,
            format!(
                "kept → {}",
                dst.file_name().unwrap_or_default().to_string_lossy()
            ),
        ),
        Err(e) => scanner::set_status(&app, format!("keep failed: {e}")),
    }
}

#[tauri::command]
pub async fn pick_keep_dir(app: AppHandle) {
    let app_data = app.state::<Dirs>().app_data.clone();
    if let Some(picked) = pick_folder(
        &app,
        "Choose your keep folder (where kept artifacts are copied)",
    ) {
        settings::save_setting(&app_data, "keepDir", &picked);
    }
}

// ---------- Team folder + share ----------

#[tauri::command]
pub async fn share_copy(app: AppHandle) {
    share(&app, false);
}

#[tauri::command]
pub async fn share_move(app: AppHandle) {
    share(&app, true);
}

/// Copy is the default because the watch folder is where your own history
/// lives; move is for the handoff case, where the artifact was only ever for them.
fn share(app: &AppHandle, mv: bool) {
    let rendered = { app.state::<Tabs>().0.lock().unwrap().rendered_path.clone() };
    let Some(src) = rendered else { return };
    if !Path::new(&src).is_file() {
        return;
    }
    let team_set = app.state::<Dirs>().team.read().unwrap().is_some();
    if !team_set && !pick_team_dir(app) {
        return;
    }
    match share_to_team(app, &src, mv) {
        Ok(dst) => {
            let name = Path::new(&dst)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            scanner::set_status(app, format!("{} → {name}", if mv { "moved" } else { "shared" }));
            // Only a move needs following: it leaves the old path dead. A copy
            // leaves you on your own artifact, which is where you were working.
            if mv {
                scanner::rescan(app, false);
                scanner::select_or_reopen(app, &dst);
            }
        }
        Err(e) => scanner::set_status(app, format!("share failed: {e}")),
    }
}

/// The outbound half of sharing. Overwrites by name, matching drag & drop:
/// sharing a revised version of the same deliverable is the common case.
/// Shared with the control channel's `share` verb so both behave identically.
pub fn share_to_team(app: &AppHandle, src: &str, mv: bool) -> Result<String, String> {
    let team = app.state::<Dirs>().team.read().unwrap().clone();
    let Some(team) = team else {
        return Err(
            "no team folder set — click the team folder button in the toolbar to choose one"
                .to_string(),
        );
    };
    if !team.is_dir() {
        return Err(format!("team folder is unreachable: {}", team.display()));
    }
    let team_s = team.to_string_lossy().trim_end_matches('/').to_string();
    let src_dir = Path::new(src)
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    if path_eq(&src_dir, &team_s) {
        return Err("that artifact is already in the team folder".to_string());
    }
    let name = Path::new(src)
        .file_name()
        .ok_or_else(|| "bad file name".to_string())?;
    let dst = team.join(name);
    if mv {
        // rename overwrites on unix; fall back to copy+delete across filesystems
        if std::fs::rename(src, &dst).is_err() {
            std::fs::copy(src, &dst).map_err(|e| e.to_string())?;
            std::fs::remove_file(src).map_err(|e| e.to_string())?;
        }
    } else {
        std::fs::copy(src, &dst).map_err(|e| e.to_string())?;
    }
    Ok(dst.to_string_lossy().to_string())
}

/// 👥 click: choose a team folder if none is set, otherwise open it in Finder.
#[tauri::command]
pub async fn team_click(app: AppHandle) {
    let team = app.state::<Dirs>().team.read().unwrap().clone();
    match team {
        Some(dir) if dir.is_dir() => {
            let _ = app.opener().open_path(dir.to_string_lossy(), None::<&str>);
        }
        _ => {
            pick_team_dir(&app);
        }
    }
}

/// 👥 right-click: change or stop watching. The Windows build offers a 3-way
/// message box; native dialogs here are two-button, so it's two questions.
#[tauri::command]
pub async fn team_context(app: AppHandle) {
    let team = app.state::<Dirs>().team.read().unwrap().clone();
    let Some(dir) = team else {
        pick_team_dir(&app);
        return;
    };
    let change = app
        .dialog()
        .message(format!(
            "Team folder is:\n{}\n\nChoose a different folder?",
            dir.display()
        ))
        .title("Team folder")
        .buttons(MessageDialogButtons::YesNo)
        .blocking_show();
    if change {
        pick_team_dir(&app);
        return;
    }
    let clear = app
        .dialog()
        .message(
            "Stop watching the team folder?\n\nNothing on disk is touched, and the closed and \
             pinned state of its artifacts survives for if it's set again.",
        )
        .title("Team folder")
        .buttons(MessageDialogButtons::YesNo)
        .blocking_show();
    if clear {
        set_team_dir(&app, None);
    }
}

fn pick_team_dir(app: &AppHandle) -> bool {
    let Some(folder) = pick_folder(app, "Choose a shared team folder to watch alongside your own")
    else {
        return false;
    };
    let watch = app.state::<Dirs>().watch.read().unwrap().clone();
    // Watching your own folder twice would double every tab
    if path_eq(
        folder.trim_end_matches('/'),
        watch.to_string_lossy().trim_end_matches('/'),
    ) {
        app.dialog()
            .message(
                "That's the folder already being watched. Pick a different one to share with \
                 your team.",
            )
            .title("Team folder")
            .blocking_show();
        return false;
    }
    set_team_dir(app, Some(folder));
    true
}

/// Clearing only stops watching. Nothing on disk is touched.
fn set_team_dir(app: &AppHandle, dir: Option<String>) {
    let app_data = app.state::<Dirs>().app_data.clone();
    *app.state::<Dirs>().team.write().unwrap() = dir.clone().map(PathBuf::from);
    settings::save_setting(&app_data, "teamDir", dir.as_deref().unwrap_or(""));
    watcher::rewatch(app);
    scanner::rescan(app, false);
}

// ---------- Watch folder ----------

#[tauri::command]
pub fn open_watch_dir(app: AppHandle) {
    let watch = app.state::<Dirs>().watch.read().unwrap().clone();
    let _ = app.opener().open_path(watch.to_string_lossy(), None::<&str>);
}

#[tauri::command]
pub async fn change_watch_dir(app: AppHandle) {
    let current = app.state::<Dirs>().watch.read().unwrap().clone();
    let Some(folder) = pick_folder(&app, "Choose folder to watch") else {
        return;
    };
    if path_eq(&folder, &current.to_string_lossy()) {
        return;
    }
    let p = PathBuf::from(&folder);
    let _ = std::fs::create_dir_all(&p);
    let app_data = app.state::<Dirs>().app_data.clone();
    *app.state::<Dirs>().watch.write().unwrap() = p.clone();
    settings::save_setting(&app_data, "watchDir", &folder);
    {
        // Its own .groups.json applies, and its own groups: start from All
        let tabs = app.state::<crate::state::Tabs>();
        let mut t = tabs.0.lock().unwrap();
        t.tags.rebase(&p);
        t.group = crate::groups::ALL.to_string();
        settings::save_setting(&app_data, "group", crate::groups::ALL);
    }
    watcher::rewatch(&app);
    // Selecting latest drops the old folder's stale selection
    scanner::rescan(&app, true);
}

// ---------- Delete / window ----------

#[tauri::command]
pub fn trash_file(app: AppHandle, path: String) {
    match trash::delete(&path) {
        // The watcher's delete event triggers the rescan that removes it
        Ok(()) => {}
        Err(e) => scanner::set_status(&app, format!("delete failed: {e}")),
    }
}

#[tauri::command]
pub fn toggle_always_on_top(app: AppHandle) {
    do_toggle_float(&app);
}

/// Right-click on a tab: pop the native context menu. x/y arrive from the
/// chrome but the popup lands at the cursor (same place, no coordinate-space
/// translation between the child webview and the window).
#[tauri::command]
pub fn tab_context(app: AppHandle, path: String, x: f64, y: f64) {
    let _ = (x, y);
    crate::menu::popup_tab_menu(&app, path);
}

/// Shared by the 📌 button and the Window > Float on Top menu item.
pub fn do_toggle_float(app: &AppHandle) {
    let tabs = app.state::<Tabs>();
    let on = {
        let mut t = tabs.0.lock().unwrap();
        t.always_on_top = !t.always_on_top;
        t.always_on_top
    };
    if let Some(w) = app.get_window("main") {
        let _ = w.set_always_on_top(on);
    }
    if let Some(m) = app.try_state::<crate::menu::MenuHandles>() {
        let _ = m.float.set_checked(on);
    }
    let t = tabs.0.lock().unwrap();
    scanner::emit_state(app, &t);
}

fn pick_folder(app: &AppHandle, title: &str) -> Option<String> {
    app.dialog()
        .file()
        .set_title(title)
        .blocking_pick_folder()
        .and_then(|f| f.into_path().ok())
        .map(|p| p.to_string_lossy().to_string())
}

/// A group chip was clicked.
#[tauri::command]
pub fn set_group(app: AppHandle, key: String) {
    crate::groups::show_group(&app, &key);
}

/// The answer to the chrome's "name the new group" box, for a tab-menu action.
#[tauri::command]
pub fn group_action(app: AppHandle, action: String, path: String, group: String) {
    crate::menu::run_group_action(&app, &action, &path, &group);
}
