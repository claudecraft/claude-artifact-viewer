//! Plain source files: one dark `<pre><code>` shell, highlighted by the
//! vendored highlight.js when the file is small enough to afford it.

use crate::{hljs_language, html_encode, Hosts, RENDER_DONE};

const CODE_CSS: &str = r#"  body { margin: 0; background: #1E1E1E; }
  pre { margin: 0; padding: 16px 20px; font: 13px/1.5 Consolas, 'Cascadia Mono', monospace;
        color: #d4d4d4; white-space: pre-wrap; word-break: break-all; }"#;

const CODE_HIGHLIGHT: &str = r#"<script src="{{RENDER}}/lib/highlight.min.js"></script>
<!-- Not in the "common" bundle; must follow it, since they register onto hljs -->
<script src="{{RENDER}}/lib/powershell.min.js"></script>
<script src="{{RENDER}}/lib/dos.min.js"></script>
<script>try { hljs.highlightAll(); } catch (e) { /* plain text is fine */ }</script>
"#;

pub fn build_code_html(hosts: &Hosts, ext: &str, text: &str) -> String {
    let lang = hljs_language(ext);
    // Highlighting very large files (big logs) hangs the page — plain text is fine there
    let highlight = text.len() < 500_000;
    let hl = if highlight {
        CODE_HIGHLIGHT.replace("{{RENDER}}", &hosts.render)
    } else {
        String::new()
    };
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\n<link rel=\"stylesheet\" href=\"{render}/lib/highlight-dark.min.css\">\n<style>\n{css}\n</style></head><body>\n<pre><code class=\"language-{lang}\">{text}</code></pre>\n{hl}<script>{done}</script>\n</body></html>\n",
        render = hosts.render,
        css = CODE_CSS,
        lang = lang,
        text = html_encode(text),
        hl = hl,
        done = RENDER_DONE,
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
    fn maps_extension_and_encodes() {
        let page = build_code_html(&hosts(), ".py", "if a < b: pass");
        assert!(page.contains("class=\"language-python\""));
        assert!(page.contains("if a &lt; b: pass"));
        assert!(page.contains("render://localhost/lib/highlight.min.js"));
        assert!(page.contains("window.__TAURI__"));
    }

    #[test]
    fn large_file_skips_highlighting() {
        let big = "x".repeat(500_000);
        let page = build_code_html(&hosts(), ".log", &big);
        assert!(!page.contains("highlight.min.js\"></script>"));
        assert!(page.contains("class=\"language-plaintext\""));
        // The render-done handshake still fires
        assert!(page.contains("window.__TAURI__"));
    }
}
