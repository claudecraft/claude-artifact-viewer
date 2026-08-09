//! Office documents rendered by CDN libraries in the page: docx-preview for
//! Word, SheetJS for Excel. The shell fetches its payload by a relative name
//! from the render origin, so the caller must copy the document beside the
//! generated page under the same name it passes here.

use crate::RENDER_DONE;

const DOCX_SHELL: &str = r#"<!doctype html><html><head><meta charset="utf-8"><style>
  body { margin: 0; background: #1E1E1E; }
  #doc { padding: 24px 0; }
  #doc .docx-wrapper { background: transparent; padding: 0; }
  #doc .docx-wrapper > section.docx { margin: 0 auto 16px; box-shadow: 0 2px 12px rgba(0,0,0,.5); }
  .err { color: #d4d4d4; font: 14px system-ui; padding: 40px; text-align: center; }
</style></head><body>
<div id="doc"></div>
<script src="https://cdnjs.cloudflare.com/ajax/libs/jszip/3.10.1/jszip.min.js"></script>
<script src="https://cdn.jsdelivr.net/npm/docx-preview@0.3.5/dist/docx-preview.min.js"></script>
<script>
  fetch('{{FILE}}?v={{TICKS}}').then(r => r.arrayBuffer())
    .then(buf => docx.renderAsync(buf, document.getElementById('doc')))
    .catch(e => document.getElementById('doc').innerHTML =
      '<div class="err">Could not render document: ' + e + '<br>(docx rendering needs internet for CDN libraries)</div>')
    .finally(() => { {{DONE}} });
</script></body></html>
"#;

const XLSX_SHELL: &str = r#"<!doctype html><html><head><meta charset="utf-8"><style>
  body { margin: 0; background: #1E1E1E; color: #d4d4d4; font: 13px system-ui, sans-serif; }
  #tabs { display: flex; gap: 2px; padding: 8px 8px 0; position: sticky; top: 0; background: #1E1E1E; }
  #tabs button { background: #2d2d2d; color: #d4d4d4; border: 0; padding: 6px 14px;
                 cursor: pointer; border-radius: 4px 4px 0 0; font: inherit; }
  #tabs button.active { background: #3d3d3d; color: #fff; }
  #sheet { padding: 12px; overflow: auto; }
  table { border-collapse: collapse; }
  td, th { border: 1px solid #3d3d3d; padding: 4px 10px; white-space: nowrap; }
  tr:first-child td { background: #2d2d2d; font-weight: 600; }
  .err { padding: 40px; text-align: center; }
</style></head><body>
<div id="tabs"></div><div id="sheet"></div>
<script src="https://cdn.jsdelivr.net/npm/xlsx@0.18.5/dist/xlsx.full.min.js"></script>
<script>
  fetch('{{FILE}}?v={{TICKS}}').then(r => r.arrayBuffer()).then(buf => {
    const wb = XLSX.read(buf);
    const tabs = document.getElementById('tabs');
    const show = name => {
      document.getElementById('sheet').innerHTML = XLSX.utils.sheet_to_html(wb.Sheets[name]);
      [...tabs.children].forEach(b => b.classList.toggle('active', b.textContent === name));
    };
    wb.SheetNames.forEach(name => {
      const b = document.createElement('button');
      b.textContent = name; b.onclick = () => show(name);
      tabs.appendChild(b);
    });
    show(wb.SheetNames[0]);
  }).catch(e => document.getElementById('sheet').innerHTML =
    '<div class="err">Could not render spreadsheet: ' + e + '<br>(xlsx rendering needs internet for CDN libraries)</div>')
    .finally(() => { {{DONE}} });
</script></body></html>
"#;

/// `file_name` is the same-origin relative name the shell fetches — the
/// Windows build used the fixed `current.docx`; the caller may pass a
/// generation-unique name as long as it copies the document under it.
pub fn build_office_html(ext: &str, file_name: &str, ticks: u128) -> String {
    let shell = if ext.trim_start_matches('.').eq_ignore_ascii_case("docx") {
        DOCX_SHELL
    } else {
        XLSX_SHELL
    };
    shell
        .replace("{{DONE}}", RENDER_DONE)
        .replace("{{FILE}}", file_name)
        .replace("{{TICKS}}", &ticks.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docx_shell() {
        let page = build_office_html(".docx", "7-current.docx", 42);
        assert!(page.contains("jszip/3.10.1/jszip.min.js"));
        assert!(page.contains("docx-preview@0.3.5"));
        assert!(page.contains("fetch('7-current.docx?v=42')"));
        assert!(page.contains("window.__TAURI__"));
        assert!(!page.contains("{{"));
    }

    #[test]
    fn xlsx_shell() {
        let page = build_office_html("xlsx", "current.xlsx", 7);
        assert!(page.contains("xlsx@0.18.5/dist/xlsx.full.min.js"));
        assert!(page.contains("fetch('current.xlsx?v=7')"));
        assert!(page.contains("sheet_to_html"));
        assert!(!page.contains("{{"));
    }
}
