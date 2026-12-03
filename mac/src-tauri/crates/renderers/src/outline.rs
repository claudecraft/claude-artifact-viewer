//! The markdown outline: a port of the Windows build's IndexHeadings /
//! BuildOutlineNav (Renderers.cs). A 250px sticky column beside long markdown,
//! the entry for wherever you're scrolled staying lit — the same shape as the
//! SQL jump index, because two differently-behaved navigation panels would be
//! worse than one.

use std::sync::OnceLock;

use regex::Regex;

pub const OUTLINE_CSS: &str = include_str!("templates/outline.css");
pub const OUTLINE_JS: &str = include_str!("templates/outline.js");

/// One entry in a document's outline. Text is plain, not HTML.
#[derive(Debug, Clone, PartialEq)]
pub struct Heading {
    pub level: u8,
    pub id: String,
    pub text: String,
    pub parent_id: String,
}

fn heading_tag() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    // No backreferences in the regex crate: the closing level is captured and
    // checked against the opening one instead.
    R.get_or_init(|| Regex::new(r"(?is)<h([1-6])\b([^>]*)>(.*?)</h([1-6])\s*>").unwrap())
}

fn id_attribute() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r#"(?i)\bid\s*=\s*["']([^"']*)["']"#).unwrap())
}

fn any_tag() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"<[^>]+>").unwrap())
}

/// Pulls the heading structure out of rendered markdown, giving any heading
/// that lacks one an id to be scrolled to. Reads the rendered HTML rather than
/// the source on purpose: `#` inside a fenced block isn't a heading, and the
/// markdown parser has already made that judgement. Headings written as raw
/// HTML get indexed too.
/// comrak already puts its ids on the heading itself (`header_id_prefix`),
/// which is what the outline script matches by.
pub fn index_headings(html: &str) -> (String, Vec<Heading>) {
    let mut found: Vec<Heading> = Vec::new();
    let mut stack: Vec<Heading> = Vec::new(); // open ancestors, shallowest first
    let mut seq = 0usize;

    let rewritten = heading_tag().replace_all(html, |c: &regex::Captures| {
        let whole = c[0].to_string();
        if c[1] != c[4] {
            return whole; // <h2>…</h3>: not a heading pair we understand
        }
        let level: u8 = c[1].parse().unwrap_or(1);
        let mut attrs = c[2].to_string();
        let inner = c[3].to_string();

        let text = decode_entities(&any_tag().replace_all(&inner, "")).trim().to_string();
        if text.is_empty() {
            return whole; // an image-only heading indexes as nothing
        }
        seq += 1;

        let mut id = id_attribute()
            .captures(&attrs)
            .map(|m| m[1].to_string())
            .unwrap_or_default();
        if id.is_empty() {
            id = format!("av-h{seq}");
            attrs.push_str(&format!(" id=\"{id}\""));
        }

        // Nearest open heading shallower than this one. Markdown skips levels
        // freely (h2 straight to h4), so this compares rather than counts.
        while stack.last().is_some_and(|h| h.level >= level) {
            stack.pop();
        }
        let parent_id = stack.last().map(|h| h.id.clone()).unwrap_or_default();

        let heading = Heading { level, id, text, parent_id };
        stack.push(heading.clone());
        found.push(heading);

        format!("<h{level}{attrs}>{inner}</h{level}>")
    });

    (rewritten.into_owned(), found)
}

/// The outline column, or nothing when there isn't enough structure to be
/// worth 250px — a title plus one section is a list you can already see.
pub fn build_outline_nav(headings: &[Heading]) -> String {
    if headings.len() < 3 {
        return String::new();
    }
    // Indent relative to the shallowest heading present, capped at three steps.
    let top = headings.iter().map(|h| h.level).min().unwrap_or(1);

    let mut items = String::new();
    for h in headings {
        let depth = (h.level - top).min(3);
        let text = encode(&h.text);
        // role="link" because these carry no href — see outline.js for why.
        items.push_str(&format!(
            "<li class=\"lv{depth}\"><a role=\"link\" tabindex=\"0\" data-for=\"{}\" data-parent=\"{}\" title=\"{text}\"><span class=\"name\">{text}</span></a></li>",
            encode(&h.id),
            encode(&h.parent_id),
        ));
    }
    format!(
        "<nav id=\"idx\"><div class=\"idxhdr\">{} sections</div><ol>{items}</ol></nav>",
        headings.len()
    )
}

fn encode(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Enough of HtmlDecode for heading text: the named entities markdown emits,
/// and numeric references.
fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp..];
        let Some(semi) = tail[..tail.len().min(12)].find(';') else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let name = &tail[1..semi];
        let decoded = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            n if n.starts_with("#x") || n.starts_with("#X") => {
                u32::from_str_radix(&n[2..], 16).ok().and_then(char::from_u32)
            }
            n if n.starts_with('#') => n[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &tail[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::markdown_to_html;

    #[test]
    fn comrak_ids_are_used_and_headings_nest() {
        let (html, hs) =
            index_headings(&markdown_to_html("# Title\n\n## Sales &amp; costs\n\n#### Deep\n\n## Next\n"));
        assert_eq!(hs.len(), 4);
        assert_eq!(hs[0].id, "title");
        assert!(html.contains("<h1 id=\"title\">"), "{html}");
        assert_eq!(hs[1].text, "Sales & costs");
        assert_eq!(hs[1].parent_id, "title");
        // h4 straight under h2: parent is the h2, not a missing h3
        assert_eq!(hs[2].parent_id, hs[1].id);
        assert_eq!(hs[3].parent_id, "title");
    }

    #[test]
    fn headings_in_code_blocks_are_not_indexed() {
        let (_, hs) = index_headings(&markdown_to_html("# A\n\n```\n# not a heading\n```\n"));
        assert_eq!(hs.len(), 1);
    }

    #[test]
    fn raw_html_headings_get_generated_ids() {
        let (html, hs) = index_headings("<h2>One</h2><h3 class=\"x\">Two</h3><h2><img src=a.png></h2>");
        assert_eq!(hs.len(), 2, "image-only heading skipped");
        assert_eq!(hs[0].id, "av-h1");
        assert!(html.contains("<h3 class=\"x\" id=\"av-h2\">Two</h3>"), "{html}");
    }

    #[test]
    fn nav_needs_three_headings_and_encodes() {
        let two = vec![
            Heading { level: 1, id: "a".into(), text: "A".into(), parent_id: "".into() },
            Heading { level: 2, id: "b".into(), text: "<B>".into(), parent_id: "a".into() },
        ];
        assert_eq!(build_outline_nav(&two), "");
        let mut three = two.clone();
        three.push(Heading { level: 2, id: "c".into(), text: "C".into(), parent_id: "a".into() });
        let nav = build_outline_nav(&three);
        assert!(nav.starts_with("<nav id=\"idx\">"));
        assert!(nav.contains("3 sections"));
        assert!(nav.contains("&lt;B&gt;"));
        assert!(nav.contains("class=\"lv1\""));
    }
}
