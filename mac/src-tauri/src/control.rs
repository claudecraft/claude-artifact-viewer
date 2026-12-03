//! The control channel — Claude Code drives the viewer via command.txt. A port
//! of StartCommandWatcher / ProcessCommandFile and the Cmd* verb handlers
//! (MainWindow.xaml.cs). Write "capture [png-path]" | "show <file>" |
//! "scroll-to <heading|#id|line[-line]|text>" | "pdf [pdf-path]" |
//! "copy [file]" | "share [--move] [file]" | "focus [file]" | "find <text>" to
//! ~/Library/Application Support/ArtifactViewer/command.txt; the outcome lands
//! in command-result.txt as indented JSON {command, status, detail, at}.

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel};
use std::sync::Mutex;
use std::time::Duration;

use chrono::Local;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;
use tauri::{AppHandle, Listener, Manager};

use crate::commands;
use crate::scanner;
use crate::settings;
use crate::state::{path_eq, Dirs, Tabs, CODE_EXTENSIONS};
use crate::{capture, pdf};

/// Backstop for a command file that can't be deleted — bounded work per event.
const MAX_COMMANDS_PER_BATCH: usize = 10;

/// Artifacts whose source is worth putting on the clipboard as text (the
/// Windows TextCopyExtensions, minus the CODE_EXTENSIONS half — see
/// `can_copy_text`). Binary and rendered-only formats are excluded; images
/// copy as an image instead, and .pdf/.docx/.xlsx/media copy as nothing.
const TEXT_COPY_EXTENSIONS: &[&str] = &["md", "markdown", "csv", "tsv", "html", "htm", "svg", "ipynb"];

const IMAGE_COPY_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];

/// Keeps the notify watcher alive for the life of the app.
pub struct CmdWatch(#[allow(dead_code)] Mutex<RecommendedWatcher>);

/// The `_processingCommand` re-entrancy latch: a watcher event landing while a
/// batch is mid-flight is swallowed — the batch's own loop-while-the-file-
/// exists picks the new command up instead, and any event queued behind this
/// one finds the file already consumed and does nothing.
static PROCESSING: AtomicBool = AtomicBool::new(false);

/// StartCommandWatcher: delete a stale command from a previous run, then watch
/// the app-data folder for command.txt appearing or changing. Consumption runs
/// on its own thread so a slow verb (scroll-to awaits the page) never stalls
/// the UI or the folder watcher.
pub fn start(app: &AppHandle) {
    let app_data = app.state::<Dirs>().app_data.clone();
    let _ = std::fs::remove_file(app_data.join("command.txt")); // stale command from a previous run

    let (tx, rx) = channel::<()>();
    let Ok(mut watcher) = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        // The app-data folder also holds the files this module writes back
        // (command-result.txt, tabs.json, current.txt) — only command.txt
        // itself may trigger consumption, or every ack would echo forever.
        if let Ok(event) = res {
            if !matches!(event.kind, EventKind::Access(_))
                && event
                    .paths
                    .iter()
                    .any(|p| p.file_name().and_then(|n| n.to_str()) == Some("command.txt"))
            {
                let _ = tx.send(());
            }
        }
    }) else {
        return;
    };
    if watcher.watch(&app_data, RecursiveMode::NonRecursive).is_err() {
        return;
    }
    app.manage(CmdWatch(Mutex::new(watcher)));

    let handle = app.clone();
    std::thread::spawn(move || {
        while rx.recv().is_ok() {
            process_command_file(&handle);
        }
    });
}

/// ProcessCommandFile: consume command.txt (read → delete → dispatch → ack),
/// looping while the file exists up to MAX_COMMANDS_PER_BATCH — a command
/// written while an earlier one is still processing must not be dropped, since
/// under the "write a line, wait, read the result" contract a dropped command
/// is indistinguishable from a hang.
fn process_command_file(app: &AppHandle) {
    if PROCESSING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app_data = app.state::<Dirs>().app_data.clone();
    let cmd_file = app_data.join("command.txt");

    let mut n = 0;
    while n < MAX_COMMANDS_PER_BATCH && cmd_file.exists() {
        n += 1;
        let text = read_text_with_retry(&cmd_file)
            .map(|t| t.trim().to_string())
            .unwrap_or_default();
        let _ = std::fs::remove_file(&cmd_file); // re-processing is harmless
        if text.is_empty() {
            continue;
        }

        let space = text.find([' ', '\t']);
        let verb = match space {
            Some(i) => text[..i].to_lowercase(),
            None => text.to_lowercase(),
        };
        let arg = match space {
            Some(i) => text[i + 1..].trim().trim_matches('"').to_string(),
            None => String::new(),
        };

        let outcome = match verb.as_str() {
            "capture" => capture::cmd_capture(app, &arg),
            "pdf" => pdf::cmd_pdf(app, &arg),
            "show" => cmd_show(app, &arg),
            "scroll-to" => cmd_scroll_to(app, &arg),
            "copy" => cmd_copy(app, &arg),
            "share" => cmd_share(app, &arg),
            "focus" => cmd_focus(app, &arg),
            "find" => crate::folder_search::cmd_find(app, &arg),
            // Dev-only test hook, not part of the Windows verb contract:
            // drives the same zoom the View menu drives, so headless tests
            // can assert persistence and reapply-on-load.
            #[cfg(debug_assertions)]
            "zoom" => cmd_zoom(app, &arg),
            _ => Err(format!(
                "unknown command '{verb}' (capture | show | scroll-to | pdf | copy | share | focus | find)"
            )),
        };
        let (status, detail) = match &outcome {
            Ok(d) => ("ok", d.as_str()),
            Err(d) => ("error", d.as_str()),
        };

        #[derive(Serialize)]
        struct Ack<'a> {
            command: &'a str,
            status: &'a str,
            detail: &'a str,
            at: String,
        }
        if let Ok(json) = serde_json::to_string_pretty(&Ack {
            command: &text,
            status,
            detail,
            at: settings::iso(&Local::now()),
        }) {
            // Failure just means the caller won't see the ack
            let _ = std::fs::write(app_data.join("command-result.txt"), json);
        }
    }
    PROCESSING.store(false, Ordering::SeqCst);
}

/// The Windows ReadTextWithRetry: the file may still be mid-write by whatever
/// produced it.
fn read_text_with_retry(path: &Path) -> Option<String> {
    for attempt in 0..4 {
        match std::fs::read_to_string(path) {
            Ok(text) => return Some(text),
            Err(_) if attempt < 3 => std::thread::sleep(Duration::from_millis(250)),
            Err(_) => return None,
        }
    }
    None
}

// ---------- verbs ----------

/// "show <file>" — an arg with a path separator resolves as a path; a bare
/// name resolves against the watch folder, then by name across everything
/// scanned. Reopens a closed tab on the way (the sidebar-click path, which
/// also refreshes current.txt and tabs.json).
fn cmd_show(app: &AppHandle, arg: &str) -> Result<String, String> {
    if arg.is_empty() {
        return Err("show needs a file name".to_string());
    }
    let watch = app.state::<Dirs>().watch.read().unwrap().clone();
    let wanted = if arg.contains('/') || arg.contains('\\') {
        full_path(arg)
    } else {
        watch.join(arg).to_string_lossy().to_string()
    };
    let found = {
        let tabs = app.state::<Tabs>();
        let t = tabs.0.lock().unwrap();
        t.scanned
            .iter()
            .find(|f| path_eq(&f.path, &wanted))
            .or_else(|| t.scanned.iter().find(|f| f.name.eq_ignore_ascii_case(arg)))
            .map(|f| f.path.clone())
    };
    let Some(path) = found else {
        return Err(format!("not found: {arg}"));
    };
    scanner::select_or_reopen(app, &path);
    Ok(path)
}

/// Path.GetFullPath semantics: resolve against the current directory and
/// normalize `.` and `..` lexically — the target need not exist.
pub fn full_path(arg: &str) -> String {
    let p = Path::new(arg);
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    };
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out.to_string_lossy().to_string()
}

/// "copy [file]" — clipboard the named artifact (showing it on the way, like
/// focus does) or the current one. Source text for text-ish artifacts, image
/// data for images, an error for anything else.
fn cmd_copy(app: &AppHandle, arg: &str) -> Result<String, String> {
    let path = if arg.is_empty() {
        rendered_path(app)?
    } else {
        cmd_show(app, arg)?
    };
    let detail = copy_artifact(app, &path)?;
    scanner::set_status(app, detail.clone());
    Ok(detail)
}

/// "share [--move] [file]" — puts the current artifact, or a named one, into
/// the team folder. Copies by default; --move is opt-in, because an assistant
/// asked to share something shouldn't quietly remove it from your own folder.
/// Deliberately never prompts for a folder: running unattended, it must fail
/// with a message rather than open a dialog nobody is there to see.
fn cmd_share(app: &AppHandle, arg: &str) -> Result<String, String> {
    let mut arg = arg.to_string();
    let mut mv = false;
    if arg.len() >= 6 && arg[..6].eq_ignore_ascii_case("--move") {
        mv = true;
        arg = arg[6..].trim().trim_matches('"').to_string();
    }
    let path = if arg.is_empty() {
        rendered_path(app)?
    } else {
        cmd_show(app, &arg)?
    };
    if app.state::<Dirs>().team.read().unwrap().is_none() {
        return Err("no team folder set — click 👥 in the viewer".to_string());
    }
    let dst = commands::share_to_team(app, &path, mv)?;
    let name = Path::new(&dst)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    scanner::set_status(app, format!("{} → {name}", if mv { "moved" } else { "shared" }));
    // Only a move needs following: it leaves the old path dead
    if mv {
        scanner::rescan(app, false);
        scanner::select_or_reopen(app, &dst);
    }
    Ok(dst)
}

/// "focus [file]" — raises the window. Optional arg shows that artifact first.
/// macOS has no foreground lock, so unlike Windows this always lands.
fn cmd_focus(app: &AppHandle, arg: &str) -> Result<String, String> {
    let shown = if arg.is_empty() {
        None
    } else {
        Some(cmd_show(app, arg)?)
    };
    on_main(app, {
        let app = app.clone();
        move || {
            if let Some(w) = app.get_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
            // set_focus orders the window forward but macOS won't switch apps
            // without the application itself activating
            #[cfg(target_os = "macos")]
            if let Some(mtm) = objc2::MainThreadMarker::new() {
                #[allow(deprecated)]
                objc2_app_kit::NSApplication::sharedApplication(mtm)
                    .activateIgnoringOtherApps(true);
            }
        }
    })?;
    Ok(match shown {
        Some(path) => format!("focused: {path}"),
        None => "focused".to_string(),
    })
}

// ---------- scroll-to ----------

/// The injected scroll script, ported character-for-character from CmdScrollTo
/// (MainWindow.xaml.cs). Resolution tiers: anchor id → heading substring →
/// source line range (only on a single body > pre > code) → first text match;
/// whatever is found gets the amber flash (2600 ms + 1300 ms fade), painted by
/// the CSS Custom Highlight API for ranges (WebKit has it since Safari 17.2)
/// with an element-outline fallback. One Tauri delta: webview.eval() has no
/// return channel, so the result travels back over the event bus instead of a
/// return value.
const SCROLL_JS: &str = r##"(() => {
  const __avResult = (() => {
    const raw = __AV_QUERY__;
    const q = raw.toLowerCase();
    const FLASH_MS = 2600, FADE_MS = 1300;

    if (!document.getElementById('av-scroll-style')) {
      const st = document.createElement('style');
      st.id = 'av-scroll-style';
      st.textContent =
        '::highlight(av-scroll) { background-color: rgba(232,179,57,.32); }' +
        '.av-flash { outline: 2px solid rgba(232,179,57,.9); outline-offset: 3px; border-radius: 3px; transition: outline-color 1.2s ease; }' +
        '.av-flash-fade { outline-color: transparent; }';
      document.head.appendChild(st);
    }
    const flashEl = el => {
      el.classList.add('av-flash');
      setTimeout(() => el.classList.add('av-flash-fade'), FLASH_MS);
      setTimeout(() => el.classList.remove('av-flash', 'av-flash-fade'), FLASH_MS + FADE_MS);
    };
    const flashRange = r => {
      // Custom Highlight API paints the range without touching the DOM;
      // if this WebKit somehow lacks it, flash the containing element instead.
      if (window.Highlight && CSS.highlights) {
        CSS.highlights.set('av-scroll', new Highlight(r));
        setTimeout(() => CSS.highlights.delete('av-scroll'), FLASH_MS + FADE_MS);
      } else if (r.startContainer.parentElement) {
        flashEl(r.startContainer.parentElement);
      }
    };

    // 1+2: anchor id, then heading substring — the original contract
    const all = [...document.querySelectorAll('h1,h2,h3,h4,h5,h6,[id]')];
    let el = all.find(e => (e.id || '').toLowerCase() === q);
    let kind = el ? 'anchor' : '';
    if (!el) {
      el = all.find(e => /^H[1-6]$/.test(e.tagName) && e.textContent.trim().toLowerCase().includes(q));
      kind = el ? 'heading' : '';
    }
    if (el) {
      el.scrollIntoView({ behavior: 'smooth', block: 'start' });
      flashEl(el);
      return kind;
    }

    // Flatten rendered text, remembering which node covers which span.
    // Block boundaries become synthetic newlines so text can't false-match
    // across blocks and "the line containing the match" means the block.
    const BLOCK = /^(ADDRESS|ARTICLE|ASIDE|BLOCKQUOTE|BR|DD|DETAILS|DIV|DL|DT|FIGCAPTION|FIGURE|FOOTER|H[1-6]|HEADER|HR|LI|MAIN|NAV|OL|P|PRE|SECTION|SUMMARY|TABLE|TD|TH|TR|UL)$/;
    const mapText = root => {
      const t = { nodes: [], full: '' };
      const walk = node => {
        for (const c of node.childNodes) {
          if (c.nodeType === Node.TEXT_NODE) {
            t.nodes.push({ n: c, start: t.full.length });
            t.full += c.nodeValue;
          // #idx is the SQL jump index and the markdown outline: navigation
          // chrome repeating every heading, so a text hit must not land there.
          } else if (c.nodeType === Node.ELEMENT_NODE && c.id !== 'idx' &&
                     !/^(SCRIPT|STYLE|NOSCRIPT)$/.test(c.tagName)) {
            walk(c);
            if (BLOCK.test(c.tagName) && !t.full.endsWith('\n')) t.full += '\n';
          }
        }
      };
      walk(root);
      return t;
    };

    const rangeFor = (t, s, e) => {
      const r = document.createRange();
      let startSet = false;
      for (const { n, start } of t.nodes) {
        const end = start + n.nodeValue.length;
        if (!startSet) {
          if (end <= s) continue;
          r.setStart(n, Math.max(0, s - start));
          startSet = true;
        }
        if (start >= e) break;
        r.setEnd(n, Math.min(n.nodeValue.length, Math.max(0, e - start)));
      }
      return startSet ? r : null;
    };
    const goTo = r => {
      // Not scrollIntoView: the range's parent element can be the whole
      // <code> block, which would scroll to the top of the file.
      const rect = r.getBoundingClientRect();
      window.scrollTo({ top: window.scrollY + rect.top - Math.max(60, window.innerHeight / 3), behavior: 'smooth' });
      flashRange(r);
    };

    // 3: "355" or "355-367" on a code/log artifact = source line numbers.
    // Line offsets come from the code element's own subtree — the body has
    // stray whitespace nodes around <pre> that would shift every line by one.
    const m = raw.trim().match(/^(\d+)(?:\s*-\s*(\d+))?$/);
    const codes = document.querySelectorAll('body > pre > code');
    if (m && codes.length === 1) {
      let a = +m[1], b = m[2] ? +m[2] : a;
      if (a > b) { const sw = a; a = b; b = sw; }
      const ct = mapText(codes[0]);
      const starts = [0];
      for (let i = 0; i < ct.full.length; i++) if (ct.full.charCodeAt(i) === 10) starts.push(i + 1);
      if (a <= starts.length) {
        const s = starts[a - 1];
        const e = b < starts.length ? starts[b] - 1 : ct.full.length;
        const r = rangeFor(ct, s, Math.max(e, s + 1));
        if (r) { goTo(r); return 'lines'; }
      }
    }

    // 4: plain text — first case-insensitive match, highlight its whole line/block
    const bt = mapText(document.body);
    const idx = bt.full.toLowerCase().indexOf(q);
    if (idx >= 0) {
      const ls = bt.full.lastIndexOf('\n', idx) + 1;
      let le = bt.full.indexOf('\n', idx + q.length);
      if (le < 0) le = bt.full.length;
      const r = rangeFor(bt, ls, le);
      if (r) { goTo(r); return 'text'; }
    }
    return 'not-found';
  })();
  if (window.__TAURI__ && window.__TAURI__.event) window.__TAURI__.event.emit('scroll-result', __avResult);
})();"##;

/// "scroll-to <heading|#id|line[-line]|text>" — injects the scroll script into
/// the content webview and awaits its verdict on the event bus.
fn cmd_scroll_to(app: &AppHandle, arg: &str) -> Result<String, String> {
    if arg.is_empty() {
        return Err("scroll-to needs a heading, #anchor, line number, or text to find".to_string());
    }
    if app.state::<Tabs>().0.lock().unwrap().rendered_path.is_none() {
        return Err("nothing rendered yet".to_string());
    }
    let query = serde_json::to_string(arg.trim_start_matches('#')).map_err(|e| e.to_string())?;
    let js = SCROLL_JS.replace("__AV_QUERY__", &query);

    let webview = app
        .get_webview("content")
        .ok_or_else(|| "no render to scroll".to_string())?;
    let (tx, rx) = sync_channel::<String>(1);
    let listener = app.listen_any("scroll-result", move |event| {
        let _ = tx.try_send(event.payload().to_string());
    });
    let evaled = webview.eval(&js);
    let payload = match evaled {
        Ok(()) => rx.recv_timeout(Duration::from_secs(2)).map_err(|_| ()),
        Err(_) => Err(()),
    };
    app.unlisten(listener);
    // A page without the event bridge (or no page at all) answers with silence
    let payload = payload.map_err(|_| "no render to scroll".to_string())?;
    let kind: String =
        serde_json::from_str(&payload).unwrap_or_else(|_| payload.trim_matches('"').to_string());
    match kind.as_str() {
        "anchor" => Ok(format!("scrolled to anchor '{arg}'")),
        "heading" => Ok(format!("scrolled to heading '{arg}'")),
        "lines" => Ok(format!("scrolled to line(s) {arg}")),
        "text" => Ok(format!("scrolled to first match of '{arg}'")),
        _ => Err(format!(
            "nothing matching '{arg}' — no heading, anchor, line number, or text hit"
        )),
    }
}

/// Dev-only companion to the menu items: "zoom in | out | reset | <factor>".
#[cfg(debug_assertions)]
fn cmd_zoom(app: &AppHandle, arg: &str) -> Result<String, String> {
    match arg {
        "in" => crate::zoom::step(app, 0.1),
        "out" => crate::zoom::step(app, -0.1),
        "reset" | "" => crate::zoom::set(app, 1.0),
        other => crate::zoom::set(app, other.parse::<f64>().map_err(|e| e.to_string())?),
    }
    Ok(crate::zoom::status_label())
}

// ---------- clipboard ----------

/// Whether `copy` would put the file's source text on the clipboard —
/// shared with the tab context menu's label/enabled logic.
pub fn can_copy_text(path: &str) -> bool {
    let ext = ext_of(path);
    TEXT_COPY_EXTENSIONS.contains(&ext.as_str()) || CODE_EXTENSIONS.contains(&ext.as_str())
}

pub fn can_copy_image(path: &str) -> bool {
    IMAGE_COPY_EXTENSIONS.contains(&ext_of(path).as_str())
}

fn ext_of(path: &str) -> String {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default()
}

/// Puts an artifact on the clipboard and describes what landed there
/// (the Windows CopyArtifact). Blocking (hops to the main thread inside) —
/// call from the control thread or a worker.
pub fn copy_artifact(app: &AppHandle, path: &str) -> Result<String, String> {
    if !Path::new(path).is_file() {
        return Err("the artifact is no longer on disk".to_string());
    }

    if can_copy_text(path) {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let lines = if text.is_empty() {
            0
        } else {
            text.matches('\n').count() + 1
        };
        on_main(app, move || {
            arboard::Clipboard::new()
                .and_then(|mut c| c.set_text(text))
                .map_err(|e| e.to_string())
        })??;
        return Ok(format!("copied {} lines → clipboard", group_thousands(lines)));
    }

    if can_copy_image(path) {
        let img = image::open(path).map_err(|e| e.to_string())?.to_rgba8();
        let (width, height) = img.dimensions();
        let bytes = img.into_raw();
        on_main(app, move || {
            arboard::Clipboard::new()
                .and_then(|mut c| {
                    c.set_image(arboard::ImageData {
                        width: width as usize,
                        height: height as usize,
                        bytes: bytes.into(),
                    })
                })
                .map_err(|e| e.to_string())
        })??;
        return Ok("copied image → clipboard".to_string());
    }

    Err(format!("can't copy .{} files", ext_of(path)))
}

// ---------- plumbing ----------

pub fn rendered_path(app: &AppHandle) -> Result<String, String> {
    app.state::<Tabs>()
        .0
        .lock()
        .unwrap()
        .rendered_path
        .clone()
        .ok_or_else(|| "nothing rendered yet".to_string())
}

/// Runs a closure on the main thread and waits for its result — clipboard and
/// AppKit calls belong there, while this module runs on its own thread.
fn on_main<T: Send + 'static>(
    app: &AppHandle,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = sync_channel::<T>(1);
    app.run_on_main_thread(move || {
        let _ = tx.send(work());
    })
    .map_err(|e| e.to_string())?;
    rx.recv_timeout(Duration::from_secs(10))
        .map_err(|_| "main thread did not respond".to_string())
}

/// "{lines:N0}" — the C# ack counts lines with a thousands separator.
fn group_thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thousands_grouping_matches_n0() {
        assert_eq!(group_thousands(0), "0");
        assert_eq!(group_thousands(42), "42");
        assert_eq!(group_thousands(1234), "1,234");
        assert_eq!(group_thousands(1234567), "1,234,567");
    }

    // Unix path shapes; on a Windows dev box "/a" isn't absolute.
    #[cfg(unix)]
    #[test]
    fn full_path_normalizes_lexically() {
        assert_eq!(full_path("/a/b/../c/./d.md"), "/a/c/d.md");
        assert!(Path::new(&full_path("rel/x.md")).is_absolute());
    }
}
