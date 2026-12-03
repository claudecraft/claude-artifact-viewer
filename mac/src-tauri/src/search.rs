//! Plain substring search across artifact files: a port of Search.cs. Pure and
//! UI-free, so it runs on a worker thread and is cheap to test.
//!
//! Deliberately not an index: the watch folder holds tens to low hundreds of
//! small text files and a cold grep over that is milliseconds. The guards (size
//! cap, binary sniff, cancellation) are what stop a stray big file hurting.

use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

/// One file's result: where the first match is, what it looks like, and how
/// many there are. Only the first is located — the sidebar shows one line per
/// file, and landing on the file is the job.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub path: String,
    pub line: usize,
    pub snippet: String,
    pub count: usize,
}

/// Past this a file is a data dump, not an artifact someone remembers a phrase from.
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Shortest query worth reading every file for.
pub const MIN_QUERY_LENGTH: usize = 3;
const SNIPPET_MAX: usize = 110;
const SNIPPET_LEAD: usize = 28;
const BINARY_SNIFF_BYTES: usize = 8000;

/// Finds `query` in one file, case-insensitively. None for no match and for
/// every unreadable case — a file being rewritten mid-search is normal here.
/// `cancelled` is polled every 64 lines; when it reports true the search gives up.
pub fn in_file(path: &Path, query: &str, cancelled: &dyn Fn() -> bool) -> Option<SearchHit> {
    if query.is_empty() {
        return None;
    }
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    if looks_binary(&mut file)? {
        return None;
    }
    file.seek(SeekFrom::Start(0)).ok()?;

    let needle = query.to_lowercase();
    let mut reader = BufReader::new(file);
    let mut raw = Vec::new();
    let (mut line_no, mut total, mut first): (usize, usize, Option<(usize, String)>) = (0, 0, None);
    loop {
        raw.clear();
        match reader.read_until(b'\n', &mut raw) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => return None,
        }
        line_no += 1;
        if line_no & 0x3F == 0 && cancelled() {
            return None;
        }
        let mut text = String::from_utf8_lossy(&raw).into_owned();
        if line_no == 1 {
            text = text.trim_start_matches('\u{feff}').to_string();
        }
        let text = text.trim_end_matches(['\n', '\r']);
        let lower = text.to_lowercase();
        let Some(at) = lower.find(&needle) else { continue };
        total += lower.matches(&needle).count();
        if first.is_none() {
            // Byte offset in the lowercased line → char offset, then into the original
            let at_chars = lower[..at].chars().count();
            first = Some((line_no, snippet(text, at_chars)));
        }
    }
    first.map(|(line, snippet)| SearchHit {
        path: path.to_string_lossy().into_owned(),
        line,
        snippet,
        count: total,
    })
}

/// The matching line trimmed to fit a sidebar row, with the match kept visible.
pub fn snippet(line: &str, at_chars: usize) -> String {
    let flat: Vec<char> = line.replace('\t', " ").chars().collect();
    let lead = flat.iter().take_while(|c| c.is_whitespace()).count();
    let trail = flat.iter().rev().take_while(|c| c.is_whitespace()).count();
    let flat: Vec<char> = if lead + trail >= flat.len() {
        Vec::new()
    } else {
        flat[lead..flat.len() - trail].to_vec()
    };
    if flat.len() <= SNIPPET_MAX {
        return flat.into_iter().collect();
    }
    let at = at_chars.saturating_sub(lead).min(flat.len().saturating_sub(1));
    let start = at.saturating_sub(SNIPPET_LEAD);
    let len = SNIPPET_MAX.min(flat.len() - start);
    let window: String = flat[start..start + len].iter().collect();
    format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        window,
        if start + len < flat.len() { "…" } else { "" }
    )
}

/// A NUL in the first few KB means not text, whatever the extension says.
/// UTF-16 is full of NULs and genuinely is text, so a BOM overrides the sniff.
/// None when the file can't be read at all.
fn looks_binary(file: &mut std::fs::File) -> Option<bool> {
    let mut buf = vec![0u8; BINARY_SNIFF_BYTES];
    let n = file.read(&mut buf).ok()?;
    if n == 0 {
        return Some(true);
    }
    if n >= 2 && ((buf[0] == 0xFF && buf[1] == 0xFE) || (buf[0] == 0xFE && buf[1] == 0xFF)) {
        // UTF-16: text, but the line reader above reads UTF-8; skip rather than garble.
        return Some(true);
    }
    Some(buf[..n].contains(&0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("av-search-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }
    const NEVER: &dyn Fn() -> bool = &|| false;

    #[test]
    fn finds_first_line_and_counts_all() {
        let p = tmp("a.md", "# Title\nno\nFlour and flour\n\nmore FLOUR\n".as_bytes());
        let hit = in_file(&p, "flour", NEVER).unwrap();
        assert_eq!(hit.line, 3);
        assert_eq!(hit.count, 3);
        assert_eq!(hit.snippet, "Flour and flour");
        assert!(in_file(&p, "rye", NEVER).is_none());
    }

    #[test]
    fn skips_binary_empty_and_cancelled() {
        assert!(in_file(&tmp("b.csv", b"abc\0flour"), "flour", NEVER).is_none());
        assert!(in_file(&tmp("e.md", b""), "flour", NEVER).is_none());
        let long: String = (0..200).map(|i| format!("line {i} flour\n")).collect();
        assert!(in_file(&tmp("c.md", long.as_bytes()), "flour", &|| true).is_none());
    }

    #[test]
    fn bom_and_crlf_are_clean() {
        let hit = in_file(&tmp("d.md", "\u{feff}flour\r\n".as_bytes()), "flour", NEVER).unwrap();
        assert_eq!(hit.snippet, "flour");
    }

    #[test]
    fn long_lines_keep_the_match_visible() {
        let line = format!("{}needle{}", "x".repeat(300), "y".repeat(300));
        let s = snippet(&line, 300);
        assert!(s.starts_with('…') && s.ends_with('…'));
        assert!(s.contains("needle"));
        assert_eq!(snippet("\t  short  ", 3), "short");
    }
}
