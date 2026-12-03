use std::borrow::Cow;
use std::path::{Path, PathBuf};

use percent_encoding::percent_decode_str;
use tauri::http::{Request, Response};

/// Which of the three folder-serving schemes a request came in on.
#[derive(Clone, Copy, PartialEq)]
pub enum Host {
    Artifacts,
    Team,
    Render,
    /// Folders outside both, each under an id of its own (see external_id).
    External,
}

/// macOS custom-scheme origins (WKWebView can't intercept https, so the
/// Windows `https://artifacts.viewer` hosts become `artifacts://localhost`).
#[cfg(not(windows))]
pub fn origin(host: Host) -> &'static str {
    match host {
        Host::Artifacts => "artifacts://localhost",
        Host::Team => "team://localhost",
        Host::Render => "render://localhost",
        Host::External => "external://localhost",
    }
}

/// WebView2 serves custom schemes as http://<scheme>.localhost — only so the
/// app can be run and tried on a Windows development box.
#[cfg(windows)]
pub fn origin(host: Host) -> &'static str {
    match host {
        Host::Artifacts => "http://artifacts.localhost",
        Host::Team => "http://team.localhost",
        Host::Render => "http://render.localhost",
        Host::External => "http://external.localhost",
    }
}

pub fn serve(dirs: &crate::state::Dirs, host: Host, request: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let raw_path = request.uri().path();
    let decoded = percent_decode_str(raw_path.trim_start_matches('/'))
        .decode_utf8_lossy()
        .to_string();

    // The render scheme also serves the vendored libs (mermaid, highlight.js)
    // from the bundle, under lib/.
    let base: PathBuf = match host {
        Host::Artifacts => dirs.watch.read().unwrap().clone(),
        Host::Team => match dirs.team.read().unwrap().clone() {
            Some(d) => d,
            None => return not_found(),
        },
        Host::External => {
            // An outside file got in by being tagged: it renders as a document
            // only. The watch and team folders are trusted space where HTML runs
            // its scripts; anywhere else, none.
            let Some((id, rest)) = decoded.split_once('/') else { return not_found() };
            let found = dirs.external.read().unwrap().iter().find(|(i, _)| i == id).map(|(_, d)| d.clone());
            let Some(dir) = found else { return not_found() };
            let mut response = file_response(&dir, rest, request);
            if let Ok(v) = "script-src 'none'".parse() {
                response.headers_mut().insert("content-security-policy", v);
            }
            return response;
        }
        Host::Render => {
            if decoded == "blank" {
                return html(BLANK_PAGE.as_bytes().to_vec());
            }
            if decoded == "empty" {
                return html(EMPTY_PAGE.as_bytes().to_vec());
            }
            if let Some(rest) = decoded.strip_prefix("lib/") {
                return file_response(&dirs.lib, rest, request);
            }
            dirs.render.clone()
        }
    };

    file_response(&base, &decoded, request)
}

fn file_response(base: &Path, rel: &str, request: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    // Containment: WebView2's folder mapping enforced this for us; here we must.
    let joined = base.join(rel);
    let canonical = match joined.canonicalize() {
        Ok(p) => p,
        Err(_) => return not_found(),
    };
    let canonical_base = match base.canonicalize() {
        Ok(p) => p,
        Err(_) => return not_found(),
    };
    if !canonical.starts_with(&canonical_base) || !canonical.is_file() {
        return not_found();
    }

    let bytes = match std::fs::read(&canonical) {
        Ok(b) => b,
        Err(_) => return not_found(),
    };
    let mime = mime_guess::from_path(&canonical).first_or_octet_stream();
    // WebKit assumes Latin-1 for text types without a charset; Chromium (the
    // Windows build's engine) assumes UTF-8. Match the Windows behavior.
    let content_type = if mime.type_() == "text" || mime.essence_str() == "application/json" {
        format!("{}; charset=utf-8", mime.essence_str())
    } else {
        mime.essence_str().to_string()
    };

    // WKWebView's media stack (mp4/webm/mp3/wav) requires byte-range support.
    if let Some(range) = request.headers().get("range").and_then(|v| v.to_str().ok()) {
        if let Some((start, end)) = parse_range(range, bytes.len() as u64) {
            let total = bytes.len() as u64;
            let slice = bytes[start as usize..=(end as usize)].to_vec();
            return Response::builder()
                .status(206)
                .header("content-type", content_type.as_str())
                .header("accept-ranges", "bytes")
                .header("content-range", format!("bytes {start}-{end}/{total}"))
                .header("content-length", slice.len().to_string())
                .body(Cow::Owned(slice))
                .unwrap();
        }
    }

    Response::builder()
        .status(200)
        .header("content-type", content_type.as_str())
        .header("accept-ranges", "bytes")
        .header("content-length", bytes.len().to_string())
        .body(Cow::Owned(bytes))
        .unwrap()
}

/// Parse a single `bytes=start-end` range. Returns inclusive (start, end).
fn parse_range(header: &str, len: u64) -> Option<(u64, u64)> {
    if len == 0 {
        return None;
    }
    let spec = header.strip_prefix("bytes=")?.split(',').next()?.trim();
    let (start_s, end_s) = spec.split_once('-')?;
    if start_s.is_empty() {
        // suffix range: last N bytes
        let n: u64 = end_s.parse().ok()?;
        let n = n.min(len);
        return Some((len - n, len - 1));
    }
    let start: u64 = start_s.parse().ok()?;
    if start >= len {
        return None;
    }
    let end: u64 = if end_s.is_empty() {
        len - 1
    } else {
        end_s.parse::<u64>().ok()?.min(len - 1)
    };
    (start <= end).then_some((start, end))
}

fn not_found() -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(404)
        .header("content-type", "text/plain")
        .body(Cow::Borrowed(&b"not found"[..]))
        .unwrap()
}

fn html(bytes: Vec<u8>) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(200)
        .header("content-type", "text/html; charset=utf-8")
        .body(Cow::Owned(bytes))
        .unwrap()
}

const BLANK_PAGE: &str = r#"<!DOCTYPE html>
<html><head><meta charset="utf-8"><style>html,body{margin:0;height:100%;background:#1E1E1E}</style></head>
<body></body></html>"#;

/// The Windows TxtEmpty placeholder, shown whenever no tab is open.
const EMPTY_PAGE: &str = r#"<!DOCTYPE html>
<html><head><meta charset="utf-8"><style>
html,body{margin:0;height:100%;background:#1E1E1E}
body{display:flex;align-items:center;justify-content:center}
p{color:#6A6A6A;font:14px -apple-system,"Helvetica Neue",sans-serif;text-align:center;line-height:1.6;user-select:none}
</style></head>
<body><p>No artifacts yet.<br>Files dropped into the watched folder will appear here.</p></body></html>"#;

/// The id an outside folder is served under, registered on first use. From a
/// hash of the path, so a folder keeps its id for the session.
pub fn external_id(dirs: &crate::state::Dirs, dir: &Path) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    dir.to_string_lossy().to_lowercase().hash(&mut h);
    let id = format!("{:012x}", h.finish() & 0xffff_ffff_ffff);
    let mut list = dirs.external.write().unwrap();
    if !list.iter().any(|(i, _)| i == &id) {
        list.push((id.clone(), dir.to_path_buf()));
    }
    id
}
