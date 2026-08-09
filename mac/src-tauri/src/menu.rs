//! Native macOS menu bar — the Mac replacement for the Windows keyboard hook.
//! Menu events invoke the same functions the toolbar buttons do.

use tauri::menu::{CheckMenuItem, MenuBuilder, MenuItem, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Wry};

use crate::commands;
use crate::scanner;

pub struct MenuHandles {
    pub float: CheckMenuItem<Wry>,
}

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
    let file = SubmenuBuilder::new(app, "File").close_window().build()?;
    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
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

    use tauri::Manager;
    app.manage(MenuHandles { float });

    app.on_menu_event(|app: &AppHandle, event| match event.id().as_ref() {
        // Zoom is stubbed until M5 lands set_zoom on the content webview.
        "zoom-in" | "zoom-out" | "zoom-actual" => {}
        "toggle-sidebar" => {
            let _ = app.emit("toggle-sidebar", ());
        }
        "go-older" => scanner::step(app, -1),
        "go-newer" => scanner::step(app, 1),
        "float-on-top" => commands::do_toggle_float(app),
        _ => {}
    });
    Ok(())
}
