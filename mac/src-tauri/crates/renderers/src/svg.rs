//! Frames an SVG in a page of our own so it lands centred on the document
//! background and scaled to the window, instead of pinned to the top-left
//! corner of a white page at whatever size the file happens to declare.
//! Loaded as an image (cross-origin from the artifacts host, which is fine
//! for display), so script inside a dropped SVG stays inert.

use crate::{Hosts, RENDER_DONE};

const SVG_SHELL: &str = r#"<!doctype html><html><head><meta charset="utf-8"><style>
  :root { color-scheme: dark; }
  html, body { height: 100%; margin: 0; }
  body { background: #1e1e1e; display: flex; align-items: center; justify-content: center;
         padding: 24px; box-sizing: border-box; }
  #art { width: 100%; height: 100%; object-fit: contain; }
  .err { color: #d4d4d4; font: 14px system-ui, sans-serif; text-align: center; }
</style></head><body>
<img id="art" alt="">
<script>
  const art = document.getElementById('art');
  const done = () => { {{DONE}} };
  art.addEventListener('load', done);
  art.addEventListener('error', () => {
    document.body.innerHTML = '<div class="err">Could not render this SVG.</div>';
    done();
  });
  art.src = '{{ARTIFACTS}}/{{NAME}}?v={{TICKS}}';
</script></body></html>
"#;

/// `escaped_name` must already be URL-escaped by the caller.
pub fn build_svg_html(hosts: &Hosts, escaped_name: &str, ticks: u128) -> String {
    SVG_SHELL
        .replace("{{DONE}}", RENDER_DONE)
        .replace("{{ARTIFACTS}}", &hosts.artifacts)
        .replace("{{NAME}}", escaped_name)
        .replace("{{TICKS}}", &ticks.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svg_frame_points_at_artifacts_origin() {
        let hosts = Hosts {
            artifacts: "artifacts://localhost".into(),
            team: "team://localhost".into(),
            render: "render://localhost".into(),
        };
        let page = build_svg_html(&hosts, "my%20chart.svg", 99);
        assert!(page.contains("art.src = 'artifacts://localhost/my%20chart.svg?v=99';"));
        assert!(page.contains("window.__TAURI__"));
        assert!(!page.contains("{{"));
    }
}
