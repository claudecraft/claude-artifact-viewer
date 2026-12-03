//! Native macOS menu bar — the Mac replacement for the Windows keyboard hook —
//! plus the native tab context menu (the Windows TabTemplate ContextMenu).
//! Menu events invoke the same functions the toolbar buttons do.

use std::sync::Mutex;

use tauri::menu::{CheckMenuItem, MenuBuilder, MenuItem, Submenu, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Manager, Wry};
use tauri_plugin_opener::OpenerExt;

use crate::commands;
use crate::control;
use crate::pdf;
use crate::folder_search;
use crate::groups;
use crate::scanner;
use crate::state::Tabs;
use crate::zoom;

pub struct MenuHandles {
    pub float: CheckMenuItem<Wry>,
}

/// The artifact the open context menu is about. One menu pops at a time, so a
/// single slot (set on popup, read by the ctx-* menu events) carries the path.
pub struct CtxTarget(pub Mutex<Option<String>>);

/// Builds a menu item, trying accelerators in order — punctuation accelerator
/// spellings vary across muda versions, so fall back to the Code name, then none.
fn item(
    app: &tauri::App,
    id: &str,
    label: &str,
    accels: &[&str],
) -> tauri::Result<MenuItem<Wry>> {
    for acc in accels {
        if let Ok(i) = MenuItem::with_id(app, id, label, true, Some(*acc)) {
            return Ok(i);
        }
    }
    MenuItem::with_id(app, id, label, true, None::<&str>)
}

pub fn install(app: &tauri::App) -> tauri::Result<()> {
    let app_menu = SubmenuBuilder::new(app, "Artifact Viewer")
        .about(None)
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        .quit()
        .build()?;
    let export_pdf = MenuItem::with_id(app, "export-pdf", "Export as PDF…", true, None::<&str>)?;
    let file = SubmenuBuilder::new(app, "File")
        .item(&export_pdf)
        .separator()
        .close_window()
        .build()?;
    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .separator()
        // Folder search: the Mac spelling of Windows' Ctrl+F and F3 / Shift+F3
        .item(&item(app, "find-folder", "Find in Folder…", &["CmdOrCtrl+F", "CmdOrCtrl+KeyF"])?)
        .item(&item(app, "find-next", "Find Next", &["CmdOrCtrl+G", "CmdOrCtrl+KeyG"])?)
        .item(&item(app, "find-prev", "Find Previous", &["CmdOrCtrl+Shift+G", "CmdOrCtrl+Shift+KeyG"])?)
        .build()?;
    let view = SubmenuBuilder::new(app, "View")
        .item(&item(app, "zoom-in", "Zoom In", &["CmdOrCtrl+=", "CmdOrCtrl+Equal"])?)
        .item(&item(app, "zoom-out", "Zoom Out", &["CmdOrCtrl+-", "CmdOrCtrl+Minus"])?)
        .item(&item(app, "zoom-actual", "Actual Size", &["CmdOrCtrl+0", "CmdOrCtrl+Digit0"])?)
        .separator()
        .item(&item(app, "toggle-sidebar", "Toggle Sidebar", &["CmdOrCtrl+B", "CmdOrCtrl+KeyB"])?)
        .build()?;
    let go = SubmenuBuilder::new(app, "Go")
        .item(&item(app, "go-older", "Older", &["CmdOrCtrl+Shift+[", "CmdOrCtrl+Shift+BracketLeft"])?)
        .item(&item(app, "go-newer", "Newer", &["CmdOrCtrl+Shift+]", "CmdOrCtrl+Shift+BracketRight"])?)
        .build()?;
    let float = CheckMenuItem::with_id(app, "float-on-top", "Float on Top", true, false, None::<&str>)?;
    let window = SubmenuBuilder::new(app, "Window")
        .minimize()
        .separator()
        .item(&float)
        .build()?;

    let menu = MenuBuilder::new(app)
        .items(&[&app_menu, &file, &edit, &view, &go, &window])
        .build()?;
    app.set_menu(menu)?;

    app.manage(MenuHandles { float });
    app.manage(CtxTarget(Mutex::new(None)));

    app.on_menu_event(|app: &AppHandle, event| {
        let id = event.id().as_ref();
        match id {
            "zoom-in" => zoom::step(app, 0.1),
            "zoom-out" => zoom::step(app, -0.1),
            "zoom-actual" => zoom::set(app, 1.0),
            "toggle-sidebar" => {
                let _ = app.emit("toggle-sidebar", ());
            }
            "find-folder" => folder_search::show_search(app, None, true),
            "find-next" => folder_search::step(app, 1),
            "find-prev" => folder_search::step(app, -1),
            "go-older" => scanner::step(app, -1),
            "go-newer" => scanner::step(app, 1),
            "float-on-top" => commands::do_toggle_float(app),
            "export-pdf" => {
                // Off the main thread: the save dialog blocks its caller, and
                // the export then blocks on the render settling.
                let app = app.clone();
                std::thread::spawn(move || pdf::export_with_dialog(&app, None));
            }
            _ if id.starts_with("ctx-") => ctx_menu_event(app, id),
            _ => {}
        }
    });
    Ok(())
}

// ---------- tab context menu ----------

/// Builds and pops the native tab menu. Invoked from the chrome's
/// `tab_context`; the popup lands at the cursor, which is where the
/// right-click just happened, sidestepping the child-webview coordinate
/// quirks documented in lib.rs.
pub fn popup_tab_menu(app: &AppHandle, path: String) {
    *app.state::<CtxTarget>().0.lock().unwrap() = Some(path.clone());
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let (pinned, group_menus) = {
            let tabs = handle.state::<Tabs>();
            let t = tabs.0.lock().unwrap();
            let watch = handle.state::<crate::state::Dirs>().watch.read().unwrap().clone();
            (t.is_pinned(&path), group_menu_model(&t, &watch, &path))
        };
        let copy_image = control::can_copy_image(&path);
        let copy_enabled = copy_image || control::can_copy_text(&path);

        let built = (|| -> tauri::Result<tauri::menu::Menu<Wry>> {
            let pin = MenuItem::with_id(
                &handle,
                "ctx-pin",
                if pinned { "Unpin tab" } else { "Pin tab" },
                true,
                None::<&str>,
            )?;
            let close = MenuItem::with_id(&handle, "ctx-close", "Close tab", true, None::<&str>)?;
            let close_others =
                MenuItem::with_id(&handle, "ctx-close-others", "Close other tabs", true, None::<&str>)?;
            let close_all =
                MenuItem::with_id(&handle, "ctx-close-all", "Close all tabs", true, None::<&str>)?;
            // Copy says what it will actually put on the clipboard, and greys
            // out where there is nothing sensible to copy (.pdf, Office, media)
            let copy = MenuItem::with_id(
                &handle,
                "ctx-copy",
                if copy_image { "Copy image" } else { "Copy contents" },
                copy_enabled,
                None::<&str>,
            )?;
            let export =
                MenuItem::with_id(&handle, "ctx-pdf", "Export as PDF…", true, None::<&str>)?;
            let reveal =
                MenuItem::with_id(&handle, "ctx-reveal", "Reveal in Finder", true, None::<&str>)?;
            let subs = build_group_submenus(&handle, &group_menus)?;
            let mut b = MenuBuilder::new(&handle).items(&[&pin]).separator();
            if !subs.is_empty() {
                for s in &subs {
                    b = b.item(s);
                }
                b = b.separator();
            }
            b.items(&[&close, &close_others, &close_all])
                .separator()
                .items(&[&copy, &export, &reveal])
                .build()
        })();

        if let (Ok(menu), Some(window)) = (built, handle.get_window("main")) {
            let _ = window.popup_menu(&menu);
        }
    });
}

/// Routes a context-menu click to the same commands the chrome invokes.
/// Runs on the main thread (menu events land there): anything that blocks —
/// clipboard round-trip, save dialog, render wait — moves to a worker.
fn ctx_menu_event(app: &AppHandle, id: &str) {
    let Some(path) = app.state::<CtxTarget>().0.lock().unwrap().clone() else {
        return;
    };
    match id {
        "ctx-pin" => {
            let pinned = app.state::<Tabs>().0.lock().unwrap().is_pinned(&path);
            scanner::set_pinned(app, &path, !pinned);
        }
        "ctx-close" => scanner::close_paths(app, &[path]),
        "ctx-close-others" => scanner::close_others(app, &path),
        "ctx-close-all" => scanner::close_all(app),
        "ctx-copy" => {
            let app = app.clone();
            std::thread::spawn(move || match control::copy_artifact(&app, &path) {
                Ok(detail) => scanner::set_status(&app, detail),
                Err(e) => scanner::set_status(&app, format!("copy failed: {e}")),
            });
        }
        "ctx-pdf" => {
            let app = app.clone();
            std::thread::spawn(move || pdf::export_with_dialog(&app, Some(path)));
        }
        "ctx-reveal" => {
            let _ = app.opener().reveal_item_in_dir(&path);
        }
        _ => {
            // ctx-g:<action>:<group>, or ctx-g:<action>:+ to name a new group
            let Some(rest) = id.strip_prefix("ctx-g:") else { return };
            let Some((action, group)) = rest.split_once(':') else { return };
            if group == "+" {
                let _ = app.emit(
                    "ask-group-name",
                    serde_json::json!({ "action": action, "path": path }),
                );
            } else {
                run_group_action(app, action, &path, group);
            }
        }
    }
}

/// What the tab menu offers for one artifact: Move to (its one tagged group),
/// Add to group, Remove from (its tags), Move file to (the physical move).
struct GroupMenus {
    move_to: Vec<String>,
    add_to: Vec<String>,
    remove_from: Vec<String>,
    move_file: Option<Vec<String>>,
    in_any: bool,
}

fn group_menu_model(t: &crate::state::TabsState, watch: &std::path::Path, path: &str) -> GroupMenus {
    let Some(entry) = t.scanned.iter().find(|f| crate::state::path_eq(&f.path, path)) else {
        return GroupMenus { move_to: vec![], add_to: vec![], remove_from: vec![], move_file: None, in_any: false };
    };
    let all = groups::known_groups(t);
    let mine = groups::groups_of(t, entry);
    let has = |g: &String| mine.iter().any(|m| groups::same(m, g));
    GroupMenus {
        move_to: all.iter().filter(|g| !has(g)).cloned().collect(),
        add_to: all.iter().filter(|g| !has(g)).cloned().collect(),
        remove_from: t.tags.tags_of(&entry.path),
        move_file: groups::can_move_file(watch, entry)
            .then(|| all.iter().filter(|g| !groups::same(g, &entry.group)).cloned().collect()),
        in_any: !mine.is_empty(),
    }
}

fn build_group_submenus(handle: &AppHandle, m: &GroupMenus) -> tauri::Result<Vec<Submenu<Wry>>> {
    let item = |id: String, label: &str| MenuItem::with_id(handle, id, label, true, None::<&str>);
    let sub = |label: &str, action: &str, names: &[String], ungrouped: bool| -> tauri::Result<Submenu<Wry>> {
        let mut b = SubmenuBuilder::new(handle, label);
        for g in names {
            b = b.item(&item(format!("ctx-g:{action}:{g}"), g)?);
        }
        if ungrouped {
            b = b.item(&item(format!("ctx-g:{action}:ungrouped"), "Ungrouped")?);
        }
        b = b.separator().item(&item(format!("ctx-g:{action}:+"), "New group…")?);
        b.build()
    };
    let mut out = vec![sub("Move to", "move", &m.move_to, m.in_any)?, sub("Add to group", "tag", &m.add_to, false)?];
    if !m.remove_from.is_empty() {
        let mut b = SubmenuBuilder::new(handle, "Remove from");
        for g in &m.remove_from {
            b = b.item(&item(format!("ctx-g:untag:{g}"), g)?);
        }
        out.push(b.build()?);
    }
    if let Some(names) = &m.move_file {
        out.push(sub("Move file to", "movefile", names, true)?);
    }
    Ok(out)
}

/// Runs a tab-menu group action; the outcome lands in the status line.
pub fn run_group_action(app: &AppHandle, action: &str, path: &str, group: &str) {
    let entry = {
        let tabs = app.state::<Tabs>();
        let t = tabs.0.lock().unwrap();
        t.scanned.iter().find(|f| crate::state::path_eq(&f.path, path)).cloned()
    };
    let Some(entry) = entry else { return };
    let outcome = match action {
        "move" => groups::tag_move(app, &entry, group),
        "tag" => groups::add_tag(app, &entry, group),
        "untag" => groups::remove_tag(app, &entry, group),
        "movefile" => groups::move_to_group(app, &entry, group).map(|p| format!("moved → {p}")),
        _ => return,
    };
    match outcome {
        Ok(_) if action == "movefile" => scanner::set_status(app, format!("moved to {}", groups::label(group))),
        Ok(_) => {}
        Err(e) => scanner::set_status(app, e),
    }
}
