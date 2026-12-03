//! The sidebar's filter / folder search, the `find` control verb, and stepping
//! through matches (⌘G / ⌘⇧G, Enter / Shift+Enter in the box) — a port of the
//! Windows "Sidebar filter / folder search" and "Find next / previous" sections
//! of MainWindow.xaml.cs.
//!
//! The filename half is instant. The content half reads files, so it waits for
//! a pause in typing, runs on a worker, and is abandoned the moment the query
//! changes (a generation counter stands in for the CancellationTokenSource).

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::sync_channel;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Listener, Manager};

use crate::scanner;
use crate::search::{self, SearchHit, MIN_QUERY_LENGTH};
use crate::show;
use crate::state::{path_eq, FileEntry, Tabs, TabsState, CODE_EXTENSIONS};

const DEBOUNCE_MS: u64 = 300;

/// Artifacts whose bytes are worth grepping — the copy-as-text set on Windows
/// (TextCopyExtensions = these plus CODE_EXTENSIONS).
const SEARCHABLE_EXTRA: &[&str] = &["md", "markdown", "csv", "tsv", "html", "htm", "svg", "ipynb"];

/// Bumped by every query change; a search that finds it moved on gives up.
static SEARCH_GEN: AtomicU64 = AtomicU64::new(0);

/// Guards against a held-down ⌘G queueing a dozen navigations.
static STEPPING: AtomicBool = AtomicBool::new(false);

fn searchable(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            let e = e.to_ascii_lowercase();
            SEARCHABLE_EXTRA.contains(&e.as_str()) || CODE_EXTENSIONS.contains(&e.as_str())
        })
        .unwrap_or(false)
}

fn chars(s: &str) -> usize {
    s.chars().count()
}

fn name_matches(name: &str, query: &str) -> bool {
    name.to_lowercase().contains(&query.to_lowercase())
}

/// One sidebar row: the artifact, whether its tab is closed, and its content hit.
pub struct Row {
    pub entry: FileEntry,
    pub closed: bool,
    pub hit: Option<SearchHit>,
}

/// The sidebar's rows for the current query — every artifact when there isn't
/// one. Name matches lead, then files that only matched on contents; within
/// each, the list stays chronological, because that's what the sidebar is.
pub fn visible_rows(t: &TabsState) -> Vec<Row> {
    let q = t.query.as_str();
    let row = |f: &FileEntry| {
        let hit = t.hits.iter().find(|h| path_eq(&h.path, &f.path)).cloned();
        Row { entry: f.clone(), closed: t.closed_at(&f.path).is_some(), hit }
    };
    if q.is_empty() {
        return t.scanned.iter().map(row).collect();
    }
    let rows: Vec<Row> = t
        .scanned
        .iter()
        .map(row)
        .filter(|r| name_matches(&r.entry.name, q) || r.hit.is_some())
        .collect();
    let (named, inside): (Vec<Row>, Vec<Row>) =
        rows.into_iter().partition(|r| name_matches(&r.entry.name, q));
    named.into_iter().chain(inside).collect()
}

/// The line under the box. It exists for the empty result: without it, a query
/// that matched nothing and one still being searched look identical.
pub fn status_line(t: &TabsState, shown: usize) -> String {
    if t.query.is_empty() {
        return String::new();
    }
    let files = if shown == 1 { "file" } else { "files" };
    if chars(&t.query) < MIN_QUERY_LENGTH {
        return if shown == 0 {
            format!("no filename match · {MIN_QUERY_LENGTH} letters to search inside")
        } else {
            format!("{shown} {files} by name · {MIN_QUERY_LENGTH} letters to search inside")
        };
    }
    if t.search_running {
        return format!("{shown} by name · looking inside files…");
    }
    if shown == 0 {
        return "nothing found".to_string();
    }
    let inside: usize = t.hits.iter().map(|h| h.count).sum();
    if inside == 0 {
        format!("{shown} {files} by name")
    } else {
        format!("{shown} {files} · {inside} match{} inside", if inside == 1 { "" } else { "es" })
    }
}

/// The box changed. Filters at once; the content search follows after a pause.
pub fn set_query(app: &AppHandle, query: &str) {
    let query = query.trim().to_string();
    let gen = {
        let tabs = app.state::<Tabs>();
        let mut t = tabs.0.lock().unwrap();
        if t.query == query {
            return;
        }
        // Whatever the last query found is wrong for this one
        let gen = SEARCH_GEN.fetch_add(1, Ordering::SeqCst) + 1;
        t.query = query.clone();
        t.hits.clear();
        t.search_running = chars(&query) >= MIN_QUERY_LENGTH;
        scanner::emit_state(app, &t);
        gen
    };
    // An emptied box shouldn't leave the open document still marked up
    if query.is_empty() {
        clear_highlights(app);
    }
    if chars(&query) >= MIN_QUERY_LENGTH {
        queue_search(app, gen);
    }
}

fn queue_search(app: &AppHandle, gen: u64) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(DEBOUNCE_MS));
        if SEARCH_GEN.load(Ordering::SeqCst) == gen {
            run_search(&app, gen);
        }
    });
}

/// Re-runs the active search after the folder changed underneath it, so an
/// artifact Claude writes while a search is on screen gets searched too.
/// Previous hits stay up meanwhile, marked as being re-checked. Call with the
/// tabs lock held (from the end of a rescan).
pub fn refresh_after_rescan(app: &AppHandle, t: &mut TabsState) {
    if chars(&t.query) < MIN_QUERY_LENGTH {
        return;
    }
    let gen = SEARCH_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    t.search_running = true;
    queue_search(app, gen);
}

/// Greps every searchable artifact. Results are dropped unless they still
/// answer what's in the box.
fn run_search(app: &AppHandle, gen: u64) {
    let (query, candidates) = {
        let tabs = app.state::<Tabs>();
        let t = tabs.0.lock().unwrap();
        let c: Vec<String> = t.scanned.iter().map(|f| f.path.clone()).filter(|p| searchable(p)).collect();
        (t.query.clone(), c)
    };
    let cancelled = || SEARCH_GEN.load(Ordering::SeqCst) != gen;
    let mut found = Vec::new();
    for path in candidates {
        if cancelled() {
            return;
        }
        if let Some(hit) = search::in_file(Path::new(&path), &query, &cancelled) {
            found.push(hit);
        }
    }
    let tabs = app.state::<Tabs>();
    let mut t = tabs.0.lock().unwrap();
    if cancelled() || t.query != query {
        return;
    }
    t.hits = found;
    t.search_running = false;
    scanner::emit_state(app, &t);
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ShowSearch {
    query: Option<String>,
    focus: bool,
}

/// Opens the sidebar on the search box. `focus` takes the keyboard (⌘F); the
/// `find` verb doesn't — an assistant putting results on screen shouldn't pull
/// the caret out of whatever the user is typing.
pub fn show_search(app: &AppHandle, query: Option<String>, focus: bool) {
    if focus {
        // The keyboard has to move to the chrome webview, where the box lives
        if let Some(w) = app.get_webview("chrome") {
            let _ = w.set_focus();
        }
    }
    let _ = app.emit("show-search", ShowSearch { query, focus });
}

/// "find <text>": greps every searchable artifact and leaves the results in
/// the sidebar. The caller gets the list back; the user sees on screen what was
/// found and the query that found it.
pub fn cmd_find(app: &AppHandle, arg: &str) -> Result<String, String> {
    if arg.is_empty() {
        return Err("find needs some text to look for".to_string());
    }
    show_search(app, Some(arg.to_string()), false);
    let gen = {
        let tabs = app.state::<Tabs>();
        let mut t = tabs.0.lock().unwrap();
        let gen = SEARCH_GEN.fetch_add(1, Ordering::SeqCst) + 1;
        t.query = arg.trim().to_string();
        t.hits.clear();
        t.search_running = chars(arg) >= MIN_QUERY_LENGTH;
        scanner::emit_state(app, &t);
        gen
    };
    // The caller is already waiting on the result file; no debounce for it.
    if chars(arg) >= MIN_QUERY_LENGTH {
        run_search(app, gen);
    }

    let tabs = app.state::<Tabs>();
    let t = tabs.0.lock().unwrap();
    let rows = visible_rows(&t);
    let short = chars(arg) < MIN_QUERY_LENGTH;
    if rows.is_empty() {
        return Ok(if short {
            format!("no filename contains '{arg}' (under {MIN_QUERY_LENGTH} characters, so file contents weren't searched)")
        } else {
            format!("nothing matching '{arg}'")
        });
    }
    // Your folder and the team folder can each hold a file of the same name,
    // and a bare name is what `show` resolves — so a colliding one is reported
    // by full path instead.
    let ambiguous = |name: &str| rows.iter().filter(|r| r.entry.name.eq_ignore_ascii_case(name)).count() > 1;
    let label = |r: &Row| {
        let id = if ambiguous(&r.entry.name) { r.entry.path.clone() } else { r.entry.name.clone() };
        match &r.hit {
            Some(h) => format!("{id}:{}", h.line),
            None => id,
        }
    };
    const MAX_LISTED: usize = 25;
    let listed: Vec<String> = rows.iter().take(MAX_LISTED).map(label).collect();
    let more = if rows.len() > MAX_LISTED { format!(", +{} more", rows.len() - MAX_LISTED) } else { String::new() };
    let inside: usize = t.hits.iter().map(|h| h.count).sum();
    let scope = if short {
        format!("matched by name only (under {MIN_QUERY_LENGTH} characters, so file contents weren't searched)")
    } else {
        format!("{inside} match{} inside", if inside == 1 { "" } else { "es" })
    };
    Ok(format!(
        "{} file{}, {scope}: {}{more}",
        rows.len(),
        if rows.len() == 1 { "" } else { "s" },
        listed.join(", ")
    ))
}

// ---------- Find next / previous ----------

/// Block boundaries become synthetic newlines so text can't false-match across
/// blocks; #idx (the outline / SQL index) is skipped. Same as Windows TextMapJs.
const FIND_JS: &str = r##"(() => {
  const __avResult = (() => {
    const raw = __AV_QUERY__, mode = __AV_MODE__;
    const q = raw.toLowerCase();
    if (!q) return { i: -1, n: 0, edge: '' };
    if (!document.getElementById('av-find-style')) {
      const st = document.createElement('style');
      st.id = 'av-find-style';
      st.textContent =
        '::highlight(av-find-all) { background-color: rgba(232,179,57,.20); }' +
        '::highlight(av-find-cur) { background-color: rgba(232,179,57,.75); color: #1a1400; }';
      document.head.appendChild(st);
    }
    const clear = () => { if (window.CSS && CSS.highlights) { CSS.highlights.delete('av-find-all'); CSS.highlights.delete('av-find-cur'); } };
    const BLOCK = /^(ADDRESS|ARTICLE|ASIDE|BLOCKQUOTE|BR|DD|DETAILS|DIV|DL|DT|FIGCAPTION|FIGURE|FOOTER|H[1-6]|HEADER|HR|LI|MAIN|NAV|OL|P|PRE|SECTION|SUMMARY|TABLE|TD|TH|TR|UL)$/;
    const t = { nodes: [], full: '' };
    const walk = node => {
      for (const c of node.childNodes) {
        if (c.nodeType === Node.TEXT_NODE) { t.nodes.push({ n: c, start: t.full.length }); t.full += c.nodeValue; }
        else if (c.nodeType === Node.ELEMENT_NODE && c.id !== 'idx' && !/^(SCRIPT|STYLE|NOSCRIPT)$/.test(c.tagName)) {
          walk(c);
          if (BLOCK.test(c.tagName) && !t.full.endsWith('\n')) t.full += '\n';
        }
      }
    };
    walk(document.body);
    const rangeFor = (s, e) => {
      const r = document.createRange(); let set = false;
      for (const { n, start } of t.nodes) {
        const end = start + n.nodeValue.length;
        if (!set) { if (end <= s) continue; r.setStart(n, Math.max(0, s - start)); set = true; }
        if (start >= e) break;
        r.setEnd(n, Math.min(n.nodeValue.length, Math.max(0, e - start)));
      }
      return set ? r : null;
    };
    const hay = t.full.toLowerCase();
    const ranges = [];
    for (let i = hay.indexOf(q); i >= 0; i = hay.indexOf(q, i + q.length)) { const r = rangeFor(i, i + q.length); if (r) ranges.push(r); }
    const n = ranges.length;
    if (!n) { clear(); delete window.__avFind; return { i: -1, n: 0, edge: '' }; }
    // Position lives on the page, so any navigation forgets it.
    const prev = window.__avFind;
    const at = (prev && prev.q === q && prev.n === n) ? prev.i : -1;
    let i;
    if (mode === 'first') i = 0;
    else if (mode === 'last') i = n - 1;
    else if (at < 0) i = mode === 'next' ? 0 : n - 1;
    else {
      i = mode === 'next' ? at + 1 : at - 1;
      if (i >= n) return { i: at, n: n, edge: 'over' };
      if (i < 0) return { i: at, n: n, edge: 'under' };
    }
    if (window.Highlight && window.CSS && CSS.highlights) {
      CSS.highlights.set('av-find-all', new Highlight(...ranges));
      CSS.highlights.set('av-find-cur', new Highlight(ranges[i]));
    }
    const rect = ranges[i].getBoundingClientRect();
    window.scrollTo({ top: window.scrollY + rect.top - Math.max(60, window.innerHeight / 3), behavior: 'smooth' });
    window.__avFind = { q: q, n: n, i: i };
    return { i: i, n: n, edge: '' };
  })();
  if (window.__TAURI__ && window.__TAURI__.event) window.__TAURI__.event.emit('find-result', __avResult);
})()"##;

const CLEAR_JS: &str = "(() => { if (window.CSS && CSS.highlights) { CSS.highlights.delete('av-find-all'); CSS.highlights.delete('av-find-cur'); } delete window.__avFind; })()";

#[derive(serde::Deserialize, Default)]
struct FindStep {
    i: i64,
    n: i64,
    #[serde(default)]
    edge: String,
}

fn clear_highlights(app: &AppHandle) {
    if let Some(w) = app.get_webview("content") {
        let _ = w.eval(CLEAR_JS);
    }
}

/// Paints every match in the rendered page and moves to one. None when the
/// page can't answer (an image, a PDF, a native render).
fn run_find_step(app: &AppHandle, query: &str, mode: &str) -> Option<FindStep> {
    let webview = app.get_webview("content")?;
    let js = FIND_JS
        .replace("__AV_QUERY__", &serde_json::to_string(query).ok()?)
        .replace("__AV_MODE__", &serde_json::to_string(mode).ok()?);
    let (tx, rx) = sync_channel::<String>(1);
    let listener = app.listen_any("find-result", move |e| {
        let _ = tx.try_send(e.payload().to_string());
    });
    let payload = webview.eval(&js).ok().and_then(|_| rx.recv_timeout(Duration::from_secs(2)).ok());
    app.unlisten(listener);
    serde_json::from_str(&payload?).ok()
}

/// Result rows that actually contain the query — a filename-only match has
/// nothing in it to step to.
fn find_order(t: &TabsState) -> Vec<String> {
    visible_rows(t).into_iter().filter(|r| r.hit.is_some()).map(|r| r.entry.path).collect()
}

/// Enter in the search box: on a result already, step; otherwise open the top row.
pub fn enter(app: &AppHandle, backwards: bool) {
    let (rows_first, on_result) = {
        let tabs = app.state::<Tabs>();
        let t = tabs.0.lock().unwrap();
        let first = visible_rows(&t).first().map(|r| r.entry.path.clone());
        let on = t.rendered_path.as_deref().is_some_and(|r| find_order(&t).iter().any(|p| path_eq(p, r)));
        (first, on)
    };
    if on_result {
        step(app, if backwards { -1 } else { 1 });
    } else if let Some(p) = rows_first {
        scanner::select_or_reopen(app, &p);
    }
}

/// ⌘G / ⌘⇧G. Moves one match forward or back, crossing into the next result
/// file when this one runs out and wrapping at the end of the list. Runs on a
/// worker: it waits on the page.
pub fn step(app: &AppHandle, delta: i64) {
    if STEPPING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        step_inner(&app, delta);
        STEPPING.store(false, Ordering::SeqCst);
    });
}

fn step_inner(app: &AppHandle, delta: i64) {
    let (query, paths, rendered, running) = {
        let tabs = app.state::<Tabs>();
        let t = tabs.0.lock().unwrap();
        (t.query.clone(), find_order(&t), t.rendered_path.clone(), t.search_running)
    };
    if chars(&query) < MIN_QUERY_LENGTH {
        scanner::set_status(app, "nothing to step through — ⌘F to search".to_string());
        return;
    }
    if paths.is_empty() {
        scanner::set_status(
            app,
            if running { "still searching…".to_string() } else { format!("no matches for '{query}'") },
        );
        return;
    }
    let count = paths.len() as i64;
    let at = rendered
        .as_deref()
        .and_then(|r| paths.iter().position(|p| path_eq(p, r)))
        .map(|i| i as i64);

    // On a result already: move within it before changing files
    if let Some(at) = at {
        if let Some(s) = run_find_step(app, &query, if delta > 0 { "next" } else { "prev" }) {
            if s.edge.is_empty() && s.n > 0 {
                report(app, &s, at, count, false);
                return;
            }
        }
    }
    // Ran off the end, or wasn't in the results: try each remaining file. A
    // file can hold a match in its source that the render doesn't show.
    let from = at.unwrap_or(if delta > 0 { -1 } else { 0 });
    for hop in 1..=count {
        let raw = from + delta * hop;
        let idx = raw.rem_euclid(count);
        let wrapped = raw >= count || raw < 0;
        // A no-op when it's already showing; the wait then returns at once
        scanner::select_or_reopen(app, &paths[idx as usize]);
        show::wait_for_render(app);
        if let Some(s) = run_find_step(app, &query, if delta > 0 { "first" } else { "last" }) {
            if s.n > 0 {
                report(app, &s, idx, count, wrapped);
                return;
            }
        }
    }
    scanner::set_status(app, format!("'{query}' isn't visible in any rendered artifact"));
}

fn report(app: &AppHandle, s: &FindStep, file_index: i64, file_count: i64, wrapped: bool) {
    let across = if file_count > 1 { format!(" · file {} of {file_count}", file_index + 1) } else { String::new() };
    scanner::set_status(
        app,
        format!("match {} of {}{across}{}", s.i + 1, s.n, if wrapped { " · wrapped" } else { "" }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Origin;
    use chrono::Local;

    fn entry(name: &str) -> FileEntry {
        FileEntry { path: format!("/w/{name}"), name: name.into(), last_write: Local::now(), origin: Origin::Mine, group: String::new(), missing: false }
    }

    #[test]
    fn rows_put_name_matches_first_then_content_hits() {
        let mut t = TabsState::default();
        t.scanned = vec![entry("a-notes.md"), entry("flour-costs.md"), entry("b.md"), entry("c.png")];
        t.query = "flour".into();
        t.hits = vec![
            SearchHit { path: "/w/a-notes.md".into(), line: 3, snippet: "flour".into(), count: 2 },
            SearchHit { path: "/w/flour-costs.md".into(), line: 1, snippet: "Flour".into(), count: 1 },
        ];
        let names: Vec<String> = visible_rows(&t).into_iter().map(|r| r.entry.name).collect();
        assert_eq!(names, vec!["flour-costs.md", "a-notes.md"]);
        assert_eq!(status_line(&t, 2), "2 files · 3 matches inside");
        assert_eq!(find_order(&t).len(), 2);
    }

    #[test]
    fn short_queries_filter_names_only() {
        let mut t = TabsState::default();
        t.scanned = vec![entry("ab.md"), entry("cd.md")];
        t.query = "ab".into();
        assert_eq!(visible_rows(&t).len(), 1);
        assert_eq!(status_line(&t, 1), "1 file by name · 3 letters to search inside");
        t.query.clear();
        assert_eq!(visible_rows(&t).len(), 2);
        assert_eq!(status_line(&t, 2), "");
    }

    #[test]
    fn searchable_is_text_formats_only() {
        assert!(searchable("/w/x.md"));
        assert!(searchable("/w/x.SQL"));
        assert!(!searchable("/w/x.png"));
        assert!(!searchable("/w/x.docx"));
    }
}
