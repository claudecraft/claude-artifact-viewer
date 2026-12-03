//! Markdown through comrak, and the shared document shell the markdown and
//! notebook renderers both wrap their bodies in. Kept in one place so the two
//! can't drift apart.

use crate::outline;
use crate::Hosts;

const DOCUMENT_CSS: &str = include_str!("templates/document.css");
const MERMAID_INIT_JS: &str = include_str!("templates/mermaid-init.js");

/// The one markdown pipeline, shared with notebook markdown cells.
pub fn markdown_to_html(text: &str) -> String {
    let mut options = comrak::Options::default();
    options.extension.table = true;
    options.extension.strikethrough = true;
    options.extension.autolink = true;
    options.extension.tasklist = true;
    options.extension.footnotes = true;
    // Markdig's auto-identifiers put ids on headings; scroll-to <#id> relies on them.
    options.extension.header_id_prefix = Some(String::new());
    // Raw HTML passes through — parity with Markdig; the watch folder is trusted space.
    options.render.r#unsafe = true;
    comrak::markdown_to_html(text, &options)
}

/// Long markdown gets an outline column beside it (three headings or more);
/// shorter documents render exactly as before.
pub fn build_markdown_html(hosts: &Hosts, markdown: &str) -> String {
    let (html, headings) = outline::index_headings(&markdown_to_html(markdown));
    let nav = outline::build_outline_nav(&headings);
    if nav.is_empty() {
        build_document_html(hosts, &html, "")
    } else {
        build_document_html_with(
            hosts,
            &format!("{nav}<main>{html}</main>"),
            outline::OUTLINE_CSS,
            outline::OUTLINE_JS,
        )
    }
}

/// Wraps already-rendered document HTML in the shared page shell: styles,
/// vendored highlight.js and mermaid, and the render-done signal.
pub fn build_document_html(hosts: &Hosts, body: &str, extra_css: &str) -> String {
    build_document_html_with(hosts, body, extra_css, "")
}

/// The shell with a page-specific script too (the outline's), run after
/// mermaid so a diagram's height is settled before headings are measured.
pub fn build_document_html_with(hosts: &Hosts, body: &str, extra_css: &str, extra_js: &str) -> String {
    format!(
        r#"<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<base href="{artifacts}/">
<!-- Absolute render-host URLs: the base tag above points relative paths at the
     watch folder so markdown images resolve, which would otherwise misdirect these. -->
<link rel="stylesheet" href="{render}/lib/highlight-dark.min.css">
<style>
{document_css}
{extra_css}
</style>
</head>
<body>
{body}
<script src="{render}/lib/highlight.min.js"></script>
<!-- Not in the "common" bundle; must follow it, since they register onto hljs.
     A ```powershell fence in a markdown artifact is common enough. -->
<script src="{render}/lib/powershell.min.js"></script>
<script src="{render}/lib/dos.min.js"></script>
<script src="{render}/lib/mermaid.min.js"></script>
<script>
{mermaid_init}</script>
<script>
{extra_js}
</script>
</body>
</html>
"#,
        artifacts = hosts.artifacts,
        render = hosts.render,
        document_css = DOCUMENT_CSS,
        extra_css = extra_css,
        body = body,
        mermaid_init = MERMAID_INIT_JS,
        extra_js = extra_js,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hosts() -> Hosts {
        Hosts {
            artifacts: "artifacts://localhost".into(),
            team: "team://localhost".into(),
            render: "render://localhost".into(),
        }
    }

    #[test]
    fn markdown_pipeline_basics() {
        let html = markdown_to_html("# Title\n\n- [x] done\n\n~~gone~~\n");
        assert!(html.contains("<h1"));
        assert!(html.contains("id=\"title\""), "auto heading ids: {html}");
        assert!(html.contains("checked"));
        assert!(html.contains("<del>"));
    }

    #[test]
    fn raw_html_passes_through() {
        assert!(markdown_to_html("<div class=\"x\">hi</div>\n").contains("<div class=\"x\">"));
    }

    #[test]
    fn document_shell_wiring() {
        let page = build_markdown_html(&hosts(), "hello *world*");
        assert!(page.contains("<base href=\"artifacts://localhost/\">"));
        assert!(page.contains("render://localhost/lib/highlight-dark.min.css"));
        // Grammar/diagram script order is a contract: core, powershell, dos, mermaid
        let order = ["lib/highlight.min.js", "lib/powershell.min.js", "lib/dos.min.js", "lib/mermaid.min.js"];
        let mut last = 0;
        for lib in order {
            let at = page.find(lib).unwrap_or_else(|| panic!("missing {lib}"));
            assert!(at > last, "{lib} out of order");
            last = at;
        }
        assert!(page.contains("window.__TAURI__"));
        assert!(page.contains("chrome.webview.postMessage('render-done')"));
        assert!(page.contains("pre > code.language-mermaid"));
        assert!(page.contains("theme: 'dark'"));
        assert!(!page.contains("id=\"idx\""), "short doc has no outline");
    }

    #[test]
    fn long_markdown_gets_an_outline() {
        let page = build_markdown_html(&hosts(), "# T

## A

text

## B

more
");
        assert!(page.contains("<nav id=\"idx\">"));
        assert!(page.contains("<main>"));
        assert!(page.contains("av-outline-target"), "outline css");
        assert!(page.contains("querySelectorAll('#idx a')"), "outline js");
    }
}
