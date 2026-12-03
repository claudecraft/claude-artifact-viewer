// capture and pdf call WebKit/AppKit directly. Elsewhere (a Windows dev box)
// they're stand-ins that refuse politely, so everything else builds and tests.
#[cfg(target_os = "macos")]
mod capture;
#[cfg(not(target_os = "macos"))]
#[path = "capture_other.rs"]
mod capture;
mod commands;
mod folder_search;
mod group_tags;
mod groups;
mod ignore;
mod control;
mod menu;
#[cfg(target_os = "macos")]
mod pdf;
#[cfg(not(target_os = "macos"))]
#[path = "pdf_other.rs"]
mod pdf;
mod protocol;
mod scanner;
mod search;
mod seed;
mod settings;
mod show;
mod state;
mod update;
mod watcher;
mod zoom;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use tauri::{
    webview::{PageLoadEvent, WebviewBuilder},
    window::WindowBuilder,
    DragDropEvent, Listener, LogicalPosition, LogicalSize, Manager, WebviewEvent, WebviewUrl,
    WindowEvent,
};

use state::{Dirs, Tabs, TabsState};

/// Chrome geometry in logical px × 100 (atomic f64 stand-ins), reported by the
/// chrome page via layout_probe: where the content area starts vertically
/// (toolbar + visible tab strips) and horizontally (sidebar width when open).
static CONTENT_TOP: AtomicU64 = AtomicU64::new(7600);
static CONTENT_LEFT: AtomicU64 = AtomicU64::new(0);
/// Titlebar height in logical px × 100, derived by layout_probe.
static TITLEBAR: AtomicU64 = AtomicU64::new(0);

fn stored(cell: &AtomicU64) -> f64 {
    cell.load(Ordering::Relaxed) as f64 / 100.0
}

/// The chrome page reports its real viewport height plus the measured chrome
/// extents on load, resize and every re-render. The delta between the window's
/// inner height and the viewport height is the titlebar height — child
/// webviews are positioned in window-frame space (measured: chrome viewport =
/// inner − 28 on macOS), and this is the only reliable way we've found to
/// observe that offset (outer_size == inner_size on this tauri/macOS combo).
#[tauri::command]
fn layout_probe(window: tauri::Window, chrome_viewport_h: f64, content_top: f64, content_left: f64) {
    let scale = window.scale_factor().unwrap_or(1.0);
    if let Ok(inner) = window.inner_size() {
        let titlebar = (inner.to_logical::<f64>(scale).height - chrome_viewport_h).max(0.0);
        TITLEBAR.store((titlebar * 100.0) as u64, Ordering::Relaxed);
    }
    CONTENT_TOP.store((content_top.max(0.0) * 100.0) as u64, Ordering::Relaxed);
    CONTENT_LEFT.store((content_left.max(0.0) * 100.0) as u64, Ordering::Relaxed);
    layout(&window);
}

fn lib_dir(app: &tauri::App) -> PathBuf {
    // Bundled build: resources/lib beside the binary. Dev build: the repo's assets/lib.
    let bundled = app
        .path()
        .resource_dir()
        .map(|d| d.join("lib"))
        .unwrap_or_default();
    if bundled.join("mermaid.min.js").is_file() {
        bundled
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/lib")
    }
}

/// Position the two child webviews. Idempotent; called after window
/// realization, on focus, and on every resize.
///
/// Measured (2026-08-09, tauri 2.11 / wry): the second child webview's y is
/// interpreted in window-frame space (titlebar included) while the first
/// child's y=0 lands at the content top — so the content webview's y gets the
/// titlebar height added. Recheck after any tauri upgrade.
fn layout(window: &tauri::Window) {
    let scale = window.scale_factor().unwrap_or(1.0);
    let Ok(inner) = window.inner_size() else { return };
    let logical = inner.to_logical::<f64>(scale);
    let titlebar = stored(&TITLEBAR);
    let top = stored(&CONTENT_TOP);
    let left = stored(&CONTENT_LEFT);
    if let Some(chrome) = window.get_webview("chrome") {
        let _ = chrome.set_position(LogicalPosition::new(0.0, 0.0));
        let _ = chrome.set_size(LogicalSize::new(logical.width, logical.height));
    }
    if let Some(content) = window.get_webview("content") {
        let _ = content.set_position(LogicalPosition::new(left, top + titlebar));
        let _ = content.set_size(LogicalSize::new(
            (logical.width - left).max(0.0),
            (logical.height - top).max(0.0),
        ));
    }
}

#[derive(Default)]
struct Cli {
    watch_override: Option<PathBuf>,
    initial_file: Option<String>,
    from_args: bool,
}

/// `--watch <dir>` is a per-launch override (no seeding, no watchDir persist);
/// a bare file argument means "show me this": watch its folder and select it
/// once scanned.
fn parse_cli() -> Cli {
    let mut cli = Cli::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--watch" {
            if let Some(d) = args.next() {
                let p = PathBuf::from(&d);
                let _ = std::fs::create_dir_all(&p);
                if p.is_dir() {
                    cli.watch_override = Some(std::fs::canonicalize(&p).unwrap_or(p));
                    cli.from_args = true;
                }
            }
        } else if !a.starts_with('-') {
            let p = PathBuf::from(&a);
            if p.is_file() {
                let abs = std::fs::canonicalize(&p).unwrap_or(p);
                if cli.watch_override.is_none() {
                    if let Some(parent) = abs.parent() {
                        cli.watch_override = Some(parent.to_path_buf());
                        cli.from_args = true;
                    }
                }
                cli.initial_file = Some(abs.to_string_lossy().to_string());
            }
        }
    }
    cli
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE")) // a Windows dev box
        .map(PathBuf::from)
        .expect("HOME not set")
}

/// Where settings, tab state, the render cache and the control channel live:
/// ~/Library/Application Support/ArtifactViewer (the contract with Claude Code,
/// same layout as %LOCALAPPDATA%\ArtifactViewer on Windows), unless
/// ARTIFACTVIEWER_DATA_DIR names another folder. The override gives a second
/// instance a state and control channel of its own (a test copy, or a demo),
/// so it can't read or rewrite the first one's settings, tabs.json or
/// command.txt. An unusable override falls back to the normal place.
fn resolve_app_data_dir(home: &Path) -> PathBuf {
    let default = home.join("Library/Application Support/ArtifactViewer");
    let custom = std::env::var_os("ARTIFACTVIEWER_DATA_DIR")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| if p.is_absolute() { p } else { std::env::current_dir().unwrap_or_default().join(p) });
    if let Some(dir) = custom {
        if std::fs::create_dir_all(&dir).is_ok() {
            return dir;
        }
    }
    let _ = std::fs::create_dir_all(&default);
    default
}

fn resolve_watch_dir(app_data: &Path, home: &Path, cli: &Cli) -> PathBuf {
    if let Some(w) = &cli.watch_override {
        return w.clone();
    }
    if let Some(configured) =
        settings::load_setting(app_data, "watchDir").filter(|s| !s.is_empty())
    {
        let p = PathBuf::from(&configured);
        // Windows raises a folder picker for a configured-but-missing folder;
        // here it's recreated (or fallen back from) without a startup dialog.
        if p.is_dir() || std::fs::create_dir_all(&p).is_ok() {
            return p;
        }
    }
    let fallback = home.join("Documents/claude_artifacts");
    settings::save_setting(app_data, "watchDir", &fallback.to_string_lossy());
    fallback
}

/// Generated renders are per-launch scratch; drop the previous run's.
fn clear_render_dir(render: &Path) {
    for entry in std::fs::read_dir(render).into_iter().flatten().flatten() {
        if entry.path().is_file() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .register_uri_scheme_protocol("artifacts", |ctx, request| {
            let dirs = ctx.app_handle().state::<Dirs>();
            protocol::serve(&dirs, protocol::Host::Artifacts, &request)
        })
        .register_uri_scheme_protocol("team", |ctx, request| {
            let dirs = ctx.app_handle().state::<Dirs>();
            protocol::serve(&dirs, protocol::Host::Team, &request)
        })
        .register_uri_scheme_protocol("external", |ctx, request| {
            let dirs = ctx.app_handle().state::<Dirs>();
            protocol::serve(&dirs, protocol::Host::External, &request)
        })
        .register_uri_scheme_protocol("render", |ctx, request| {
            let dirs = ctx.app_handle().state::<Dirs>();
            protocol::serve(&dirs, protocol::Host::Render, &request)
        })
        .invoke_handler(tauri::generate_handler![
            layout_probe,
            update::install_update,
            update::open_releases,
            commands::select,
            commands::close_tab,
            commands::close_others,
            commands::close_all,
            commands::pin_tab,
            commands::unpin_tab,
            commands::step_nav,
            commands::request_view_model,
            commands::keep,
            commands::pick_keep_dir,
            commands::share_copy,
            commands::share_move,
            commands::team_click,
            commands::team_context,
            commands::open_watch_dir,
            commands::change_watch_dir,
            commands::trash_file,
            commands::toggle_always_on_top,
            commands::tab_context,
            commands::set_query,
            commands::search_enter,
            commands::step_find,
            commands::set_group,
            commands::group_action,
        ])
        // Drops over either webview import into the watch folder — wry's
        // native drag-drop interception replaces both Windows paths (the WPF
        // Window_Drop and the injected files-dropped page script).
        .on_webview_event(|webview, event| {
            let WebviewEvent::DragDrop(DragDropEvent::Drop { paths, .. }) = event else {
                return;
            };
            scanner::import_files(webview.app_handle(), paths);
        })
        .setup(|app| {
            let home = home_dir();
            let app_data = resolve_app_data_dir(&home);

            let cli = parse_cli();
            let watch = resolve_watch_dir(&app_data, &home, &cli);
            let dirs = Dirs::init(app_data.clone(), watch.clone(), lib_dir(app))?;
            clear_render_dir(&dirs.render);

            // Opt-in second watch folder; while unset nothing about the app changes.
            if let Some(team) = settings::load_setting(&app_data, "teamDir") {
                if !team.is_empty() && Path::new(&team).is_dir() {
                    *dirs.team.write().unwrap() = Some(PathBuf::from(team));
                }
            }
            app.manage(dirs);

            app.manage(Tabs(Mutex::new(TabsState {
                closed: settings::load_closed(&app_data),
                pinned_paths: settings::load_pinned(&app_data),
                title: "Waiting for artifacts…".to_string(),
                tags: group_tags::GroupTags::new(&watch),
                // The group you were last in; All if none was saved
                group: settings::load_setting(&app_data, "group").unwrap_or_else(|| groups::ALL.to_string()),
                ..Default::default()
            })));
            {
                let ignore = app.state::<Dirs>().ignore.read().unwrap().clone();
                let tabs = app.state::<Tabs>();
                let mut t = tabs.0.lock().unwrap();
                groups::close_existing_group_files(&app_data, &watch, &ignore, &mut t, cli.from_args);
            }

            // capture/pdf sequencing: generated pages emit 'render-done' on the
            // event bus; the gate pairs it with the arm-before-navigate in show.rs.
            app.manage(show::RenderGate::new());
            {
                let handle = app.handle().clone();
                app.listen_any("render-done", move |_| {
                    handle.state::<show::RenderGate>().render_done();
                });
            }
            zoom::init(&app_data);

            // Before the first rescan, so it's simply there as the newest artifact
            seed::seed_welcome(&app_data, &watch, cli.from_args, &seed::welcome_source(app));

            let window = WindowBuilder::new(app, "main")
                .title("Artifact Viewer")
                .inner_size(1100.0, 780.0)
                .min_inner_size(560.0, 320.0)
                .build()?;

            let scale = window.scale_factor()?;
            let size = window.inner_size()?.to_logical::<f64>(scale);

            // Chrome spans the full window; the content webview sits on top of it,
            // below the toolbar/tab-strip region. Bounds are managed manually on
            // every resize (works around multiwebview auto-resize drift).
            let _chrome = window.add_child(
                WebviewBuilder::new("chrome", WebviewUrl::App(Default::default())),
                LogicalPosition::new(0.0, 0.0),
                LogicalSize::new(size.width, size.height),
            )?;
            let _content = window.add_child(
                WebviewBuilder::new(
                    "content",
                    WebviewUrl::External(format!("{}/empty", protocol::origin(protocol::Host::Render)).parse().unwrap()),
                )
                // Load-finished doubles as the nav signal for native renders
                // (images, PDFs, raw HTML) and as the zoom-reapply hook.
                .on_page_load(|webview, payload| {
                    if matches!(payload.event(), PageLoadEvent::Finished) {
                        let app = webview.app_handle();
                        app.state::<show::RenderGate>().nav_done();
                        zoom::apply(app);
                    }
                }),
                LogicalPosition::new(0.0, stored(&CONTENT_TOP)),
                LogicalSize::new(size.width, size.height - stored(&CONTENT_TOP)),
            )?;

            let win = window.clone();
            window.on_window_event(move |event| match event {
                WindowEvent::Resized(_) | WindowEvent::Focused(_) | WindowEvent::ScaleFactorChanged { .. } => {
                    layout(&win);
                }
                _ => {}
            });

            menu::install(app)?;
            watcher::start(app.handle());
            scanner::rescan(app.handle(), true);
            if let Some(initial) = cli.initial_file {
                scanner::select_or_reopen(app.handle(), &initial);
            }
            // After the first rescan, so `show` has a populated scan to resolve against
            control::start(app.handle());
            app.manage(update::PendingUpdate(std::sync::Mutex::new(None)));
            update::check_on_launch(app.handle());

            // Chrome layout arrives when the page loads and calls layout_probe
            // with its real measurements; no timer needed.

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
