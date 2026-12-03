use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Manager};

use renderers::{renderer_for, Hosts, Renderer};

use crate::group_tags::is_under;
use crate::protocol::{external_id, origin, Host};
use crate::state::{Dirs, FileEntry, Origin};

// ---------- render-done sequencing ----------
//
// Rendering is asynchronous inside the page (highlight.js, mermaid, the
// office/csv renderers), so a PDF export or capture has to wait for it to
// settle. Pages we generate fire 'render-done' exactly once; anything WebKit
// renders natively (images, PDFs, user-authored HTML) only gives us the
// load-finished callback. The Windows counterpart is _renderSignal/_navSignal
// around WaitForRenderAsync (MainWindow.xaml.cs).

/// A one-shot, settable-once condition the control thread can block on.
struct Flag {
    done: Mutex<bool>,
    cv: Condvar,
}

impl Flag {
    fn new() -> Arc<Self> {
        Arc::new(Flag { done: Mutex::new(false), cv: Condvar::new() })
    }

    fn set(&self) {
        *self.done.lock().unwrap() = true;
        self.cv.notify_all();
    }

    /// Waits until set or the budget runs out — printing a partial page beats
    /// hanging on an export (offline mermaid never finishes, for instance).
    fn wait(&self, budget: Duration) {
        let guard = self.done.lock().unwrap();
        let _ = self.cv.wait_timeout_while(guard, budget, |done| !*done);
    }
}

/// The signals armed for the navigation currently on its way. Managed state.
pub struct RenderGate(Mutex<Armed>);

struct Armed {
    /// Whether the destination is a generated page that will fire 'render-done'
    /// (everything but Renderer::Native — the Windows _expectRenderSignal set:
    /// md/markdown/ipynb/docx/xlsx/csv/tsv/svg/sql + code).
    expect_signal: bool,
    render: Arc<Flag>,
    nav: Arc<Flag>,
}

impl RenderGate {
    pub fn new() -> Self {
        Self(Mutex::new(Armed {
            expect_signal: false,
            render: Flag::new(),
            nav: Flag::new(),
        }))
    }

    /// Arm synchronously BEFORE navigating (the documented invariant): a
    /// caller that selects a tab and immediately waits must find fresh
    /// signals, or it would wait on the previous page's already-completed
    /// signal and print the page it replaced.
    fn arm(&self, expect_signal: bool) {
        let mut a = self.0.lock().unwrap();
        a.expect_signal = expect_signal;
        a.render = Flag::new();
        a.nav = Flag::new();
    }

    /// The content page emitted 'render-done' (wired via listen_any in lib.rs).
    pub fn render_done(&self) {
        self.0.lock().unwrap().render.clone().set();
    }

    /// The content webview finished loading (wired via on_page_load in lib.rs).
    pub fn nav_done(&self) {
        self.0.lock().unwrap().nav.clone().set();
    }
}

/// WaitForRenderAsync: 12 s budget for a render-done signal (mermaid and the
/// office renderers can be slow), 5 s for a bare navigation, then 150 ms for
/// layout to settle after the last script mutation. Blocking — call it from
/// the control thread or a worker, never the main thread.
pub fn wait_for_render(app: &AppHandle) {
    let (expect, render, nav) = {
        let gate = app.state::<RenderGate>();
        let a = gate.0.lock().unwrap();
        (a.expect_signal, a.render.clone(), a.nav.clone())
    };
    let (flag, secs) = if expect { (render, 12) } else { (nav, 5) };
    flag.wait(Duration::from_secs(secs));
    std::thread::sleep(Duration::from_millis(150));
}

/// Monotonic show-generation counter. Each generated render gets its own file
/// (`render/<gen>-current.html`), which removes the shared-file writer/navigator
/// race the Windows build serialized with a semaphore.
static GENERATION: AtomicU64 = AtomicU64::new(1);

fn hosts(folder: &str) -> Hosts {
    Hosts {
        artifacts: folder.to_string(),
        team: origin(Host::Team).to_string(),
        render: origin(Host::Render).to_string(),
    }
}

/// The URL of the folder a file really lives in, no trailing slash: under the
/// watch folder's host or the team folder's, or for a file outside both, the
/// external host under its folder's id. Always the real location, never a group
/// it's only tagged into — so relative links and images resolve beside the file.
pub fn folder_url(dirs: &Dirs, entry: &FileEntry) -> String {
    let path = Path::new(&entry.path);
    let dir = path.parent().unwrap_or(Path::new(""));
    let watch = dirs.watch.read().unwrap().clone();
    let team = dirs.team.read().unwrap().clone();
    let (host, root) = match (&team, entry.origin) {
        (Some(td), Origin::Team) if is_under(&entry.path, &td.to_string_lossy()) => (Host::Team, td.clone()),
        _ if is_under(&entry.path, &watch.to_string_lossy()) => (Host::Artifacts, watch),
        _ => return format!("{}/{}", origin(Host::External), external_id(dirs, dir)),
    };
    let rel = dir.strip_prefix(&root).unwrap_or(Path::new(""));
    let mut url = origin(host).to_string();
    for part in rel.components() {
        url.push('/');
        url.push_str(&urlencode(&part.as_os_str().to_string_lossy()));
    }
    url
}

/// Shows an artifact: its render, or for a tagged file that isn't where it
/// was, a page saying so rather than leaving the last document on screen.
pub fn show_entry(app: &AppHandle, entry: &FileEntry, groups: &str) -> Result<(), String> {
    if entry.missing {
        let dirs = app.state::<Dirs>();
        let url = write_page(&dirs, missing_html(&entry.name, &entry.path, groups), ticks())?;
        return navigate(app, &url, false);
    }
    let folder = folder_url(&app.state::<Dirs>(), entry);
    show_path(app, Path::new(&entry.path), &folder)
}

fn missing_html(name: &str, path: &str, groups: &str) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let groups = if groups.is_empty() { String::new() } else { format!(" It's tagged into {}.", esc(groups)) };
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><style>
:root {{ color-scheme: dark; }}
body {{ background: #1e1e1e; color: #b8b8b8; font: 14px/1.6 -apple-system, system-ui, sans-serif;
       display: flex; align-items: center; justify-content: center; height: 100vh; margin: 0; }}
.box {{ max-width: 640px; padding: 24px; }}
h1 {{ font-size: 17px; color: #d4d4d4; font-weight: 600; margin: 0 0 10px; }}
code {{ color: #9cdcfe; word-break: break-all; }}
</style></head><body><div class="box"><h1>{n} isn't there</h1>
<p>Nothing is at <code>{p}</code> — it may be offline, renamed or deleted.{g}</p>
<p>It comes back on its own if the file returns. To drop it, untag it: <code>untag {n} | &lt;group&gt;</code>.</p>
</div></body></html>"#,
        n = esc(name),
        p = esc(path),
        g = groups
    )
}

fn navigate(app: &AppHandle, url: &str, expect_signal: bool) -> Result<(), String> {
    let webview = app.get_webview("content").ok_or("content webview missing")?;
    let parsed = url.parse::<tauri::Url>().map_err(|e| e.to_string())?;
    // Between here and the navigate call nothing may yield: wait_for_render's
    // snapshot must see this navigation's signals, not the previous one's.
    app.state::<RenderGate>().arm(expect_signal);
    webview.navigate(parsed).map_err(|e| e.to_string())
}

/// `folder` is the URL of the file's own folder (folder_url): generated pages
/// take it as their base, native files are served straight off it.
pub fn show_path(app: &AppHandle, path: &Path, folder: &str) -> Result<(), String> {
    let dirs = app.state::<Dirs>();
    let hosts = hosts(folder);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let ticks = ticks();

    let renderer = renderer_for(&ext);
    let expect_signal = !matches!(renderer, Renderer::Native);

    let url = match renderer {
        Renderer::Markdown => {
            let text = read_text(path)?;
            write_page(&dirs, renderers::markdown::build_markdown_html(&hosts, &text), ticks)?
        }
        Renderer::Notebook => {
            let text = read_text(path)?;
            write_page(&dirs, renderers::notebook::build_notebook_html(&hosts, &text), ticks)?
        }
        Renderer::Csv(delimiter) => {
            let text = read_text(path)?;
            write_page(&dirs, renderers::delimited::build_csv_html(&text, delimiter), ticks)?
        }
        Renderer::Sql => {
            // Fewer than two batches renders as any other source file — an
            // ad-hoc query gets no banding chrome.
            let text = read_text(path)?;
            write_page(&dirs, renderers::sql::build_sql_or_code_html(&hosts, &text), ticks)?
        }
        Renderer::Code => {
            let text = read_text(path)?;
            write_page(&dirs, renderers::code::build_code_html(&hosts, &ext, &text), ticks)?
        }
        Renderer::Svg => {
            let name = file_name(path)?;
            write_page(&dirs, renderers::svg::build_svg_html(&hosts, &urlencode(name), ticks), ticks)?
        }
        Renderer::Office => {
            // The shell fetches the document by a same-origin relative name, so
            // the file is copied beside the page; the generation prefix keeps
            // the copy as race-free as the page itself.
            let generation = GENERATION.fetch_add(1, Ordering::SeqCst);
            let copy_name = format!("{generation}-current.{ext}");
            copy_with_retry(path, &dirs.render.join(&copy_name))?;
            let page = renderers::office::build_office_html(&ext, &copy_name, ticks);
            let page_name = format!("{generation}-office.html");
            std::fs::write(dirs.render.join(&page_name), page).map_err(|e| e.to_string())?;
            format!("{}/{}?v={}", origin(Host::Render), page_name, ticks)
        }
        Renderer::Native => {
            // Native WebKit rendering (html, images, pdf, media) straight off
            // the host its folder maps to — a team file resolved against the
            // watch folder would 404.
            let name = file_name(path)?;
            format!("{folder}/{}?v={}", urlencode(name), ticks)
        }
    };
    navigate(app, &url, expect_signal)
}

/// Navigates the content webview to the "No artifacts yet" placeholder.
pub fn show_empty(app: &AppHandle) {
    if let Some(webview) = app.get_webview("content") {
        if let Ok(url) = format!("{}/empty", origin(Host::Render)).parse::<tauri::Url>() {
            let _ = webview.navigate(url);
        }
    }
}

/// Reads with the Windows 4×250 ms retry: the file may still be mid-write by
/// whatever produced it. Failure keeps the prior render (caller's contract).
fn read_text(path: &Path) -> Result<String, String> {
    let mut last = String::new();
    for attempt in 0..4 {
        match std::fs::read_to_string(path) {
            Ok(text) => return Ok(text),
            Err(e) => {
                last = e.to_string();
                if attempt < 3 {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
            }
        }
    }
    Err(last)
}

fn copy_with_retry(src: &Path, dst: &Path) -> Result<(), String> {
    let mut last = String::new();
    for attempt in 0..4 {
        match std::fs::copy(src, dst) {
            Ok(_) => return Ok(()),
            Err(e) => {
                last = e.to_string();
                if attempt < 3 {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
            }
        }
    }
    Err(last)
}

fn file_name(path: &Path) -> Result<&str, String> {
    path.file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "bad file name".to_string())
}

/// Writes a generated page under a generation-unique name and returns the
/// render-origin URL to navigate to.
fn write_page(dirs: &Dirs, page: String, ticks: u128) -> Result<String, String> {
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst);
    let name = format!("{generation}-current.html");
    std::fs::write(dirs.render.join(&name), page).map_err(|e| e.to_string())?;
    Ok(format!("{}/{}?v={}", origin(Host::Render), name, ticks))
}

fn ticks() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn urlencode(name: &str) -> String {
    percent_encoding::utf8_percent_encode(name, percent_encoding::NON_ALPHANUMERIC).to_string()
}
