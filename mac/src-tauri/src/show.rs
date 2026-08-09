use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Manager};

use renderers::{renderer_for, Hosts, Renderer};

use crate::protocol::{origin, Host};
use crate::state::{Dirs, Origin};

/// Monotonic show-generation counter. Each generated render gets its own file
/// (`render/<gen>-current.html`), which removes the shared-file writer/navigator
/// race the Windows build serialized with a semaphore.
static GENERATION: AtomicU64 = AtomicU64::new(1);

fn hosts() -> Hosts {
    Hosts {
        artifacts: origin(Host::Artifacts).to_string(),
        team: origin(Host::Team).to_string(),
        render: origin(Host::Render).to_string(),
    }
}

pub fn show_path(app: &AppHandle, path: &Path, from: Origin) -> Result<(), String> {
    let dirs = app.state::<Dirs>();
    let hosts = hosts();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let ticks = ticks();

    let url = match renderer_for(&ext) {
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
            let host = match from {
                Origin::Team => Host::Team,
                Origin::Mine => Host::Artifacts,
            };
            let name = file_name(path)?;
            format!("{}/{}?v={}", origin(host), urlencode(name), ticks)
        }
    };

    let webview = app
        .get_webview("content")
        .ok_or("content webview missing")?;
    let parsed = url.parse::<tauri::Url>().map_err(|e| e.to_string())?;
    webview.navigate(parsed).map_err(|e| e.to_string())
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
