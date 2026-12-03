//! The HTML pages the viewer renders artifacts into, ported from the Windows
//! build's Renderers.cs. Pure functions with no UI coupling — nothing here
//! touches tauri, the webview, or the file system — so it is the part of the
//! app that survives a change of shell unchanged, and the part that is cheap
//! to put under test.
//!
//! The dependency runs one way: the app → this crate, never the reverse.
//! Which files count as artifacts (SUPPORTED_EXTENSIONS) is *policy* and
//! stays in the app; how one is turned into a page lives here.

pub mod code;
pub mod delimited;
pub mod markdown;
pub mod notebook;
pub mod office;
pub mod outline;
pub mod sql;
pub mod svg;

/// The three serving origins, passed in by the caller. The Windows build baked
/// `https://artifacts.viewer` hosts into the pages; on macOS they are custom
/// schemes (`artifacts://localhost`), so the crate hardcodes neither.
pub struct Hosts {
    /// Serves the watch folder — markdown images and relative asset paths resolve here.
    pub artifacts: String,
    /// Serves the team folder, when one is set.
    pub team: String,
    /// Serves the render cache folder and, under `lib/`, the vendored mermaid/highlight.js.
    pub render: String,
}

/// Which builder handles a file, by extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renderer {
    Markdown,
    Notebook,
    /// Delimited text; carries its delimiter.
    Csv(char),
    Sql,
    Code,
    Office,
    Svg,
    /// The engine renders it directly off the artifacts origin (html, images, pdf, media).
    Native,
}

/// Routes an extension (with or without its dot, any case) to its builder.
pub fn renderer_for(ext: &str) -> Renderer {
    let e = ext.trim_start_matches('.').to_ascii_lowercase();
    match e.as_str() {
        "md" | "markdown" => Renderer::Markdown,
        "ipynb" => Renderer::Notebook,
        "csv" => Renderer::Csv(','),
        "tsv" => Renderer::Csv('\t'),
        "sql" => Renderer::Sql,
        "docx" | "xlsx" => Renderer::Office,
        "svg" => Renderer::Svg,
        // CodeExtensions, minus sql which gets its own view above
        "py" | "js" | "ts" | "jsx" | "tsx" | "cs" | "yaml" | "yml" | "toml" | "xml" | "log"
        | "txt" | "json" | "ps1" | "sh" | "bat" | "cmd" | "c" | "cpp" | "h" | "java" | "rb"
        | "go" | "rs" | "php" | "css" | "ini" | "cfg" | "conf" => Renderer::Code,
        _ => Renderer::Native,
    }
}

/// The highlight.js grammar name for a file extension (with or without its
/// dot). Extensions with no mapping pass through bare, which matches hljs
/// grammar names for the common cases (js, css, json, xml, …).
pub fn hljs_language(ext: &str) -> String {
    let e = ext.trim_start_matches('.').to_ascii_lowercase();
    match e.as_str() {
        "py" => "python",
        "ps1" => "powershell",
        "yml" => "yaml",
        "cs" => "csharp",
        "rs" => "rust",
        "sh" => "bash",
        "bat" | "cmd" => "dos",
        "h" => "cpp",
        "rb" => "ruby",
        "jsx" => "javascript",
        "ts" | "tsx" => "typescript",
        "toml" | "cfg" | "conf" => "ini",
        // Nothing to tokenize, but the shell's dark page and wrapping still apply
        "log" | "txt" => "plaintext",
        _ => return e,
    }
    .to_string()
}

/// The render-done handshake, host-agnostic: the Tauri shell listens for the
/// event; a WebView2 shell still gets its postMessage. Every generated page
/// must fire this exactly once or a PDF export sits waiting on it.
pub(crate) const RENDER_DONE: &str = "if (window.__TAURI__) window.__TAURI__.event.emit('render-done'); else if (window.chrome && chrome.webview) chrome.webview.postMessage('render-done');";

/// Port of .NET's `WebUtility.HtmlEncode`: the five specials become named/numeric
/// entities, Latin-1 supplement chars (U+00A0–U+00FF) and astral chars become
/// decimal references, everything else passes through.
pub fn html_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => {
                let n = c as u32;
                if (0xA0..=0xFF).contains(&n) || n > 0xFFFF {
                    out.push_str(&format!("&#{n};"));
                } else {
                    out.push(c);
                }
            }
        }
    }
    out
}

/// .NET's `{n:N0}` — thousands separators, no decimals.
pub(crate) fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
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
    fn hljs_language_maps_exactly() {
        for (ext, lang) in [
            ("py", "python"),
            ("ps1", "powershell"),
            ("yml", "yaml"),
            ("cs", "csharp"),
            ("rs", "rust"),
            ("sh", "bash"),
            ("bat", "dos"),
            ("cmd", "dos"),
            ("h", "cpp"),
            ("rb", "ruby"),
            ("jsx", "javascript"),
            ("ts", "typescript"),
            ("tsx", "typescript"),
            ("toml", "ini"),
            ("cfg", "ini"),
            ("conf", "ini"),
            ("log", "plaintext"),
            ("txt", "plaintext"),
        ] {
            assert_eq!(hljs_language(ext), lang, "{ext}");
            assert_eq!(hljs_language(&format!(".{ext}")), lang, ".{ext}");
        }
        // Unmapped: the bare extension, dot stripped
        assert_eq!(hljs_language(".sql"), "sql");
        assert_eq!(hljs_language("json"), "json");
    }

    #[test]
    fn renderer_routing() {
        assert_eq!(renderer_for("md"), Renderer::Markdown);
        assert_eq!(renderer_for("markdown"), Renderer::Markdown);
        assert_eq!(renderer_for("ipynb"), Renderer::Notebook);
        assert_eq!(renderer_for("csv"), Renderer::Csv(','));
        assert_eq!(renderer_for("tsv"), Renderer::Csv('\t'));
        assert_eq!(renderer_for("sql"), Renderer::Sql);
        assert_eq!(renderer_for("docx"), Renderer::Office);
        assert_eq!(renderer_for("xlsx"), Renderer::Office);
        assert_eq!(renderer_for("svg"), Renderer::Svg);
        assert_eq!(renderer_for("py"), Renderer::Code);
        assert_eq!(renderer_for("html"), Renderer::Native);
        assert_eq!(renderer_for("pdf"), Renderer::Native);
        assert_eq!(renderer_for(".MD"), Renderer::Markdown);
    }

    #[test]
    fn html_encode_matches_webutility() {
        assert_eq!(html_encode("<a href=\"x\">&'</a>"), "&lt;a href=&quot;x&quot;&gt;&amp;&#39;&lt;/a&gt;");
        assert_eq!(html_encode("café"), "caf&#233;");
        assert_eq!(html_encode("ok"), "ok");
    }

    #[test]
    fn thousands_grouping() {
        assert_eq!(thousands(5), "5");
        assert_eq!(thousands(5000), "5,000");
        assert_eq!(thousands(1234567), "1,234,567");
    }
}
