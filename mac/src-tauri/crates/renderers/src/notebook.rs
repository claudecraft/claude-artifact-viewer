//! Jupyter notebooks: markdown cells through the shared markdown pipeline,
//! code cells highlighted, and outputs (text, images, HTML, errors) below
//! their cell. Read-only — nothing is executed.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::markdown::{build_document_html, markdown_to_html};
use crate::{html_encode, Hosts};

const NOTEBOOK_CSS: &str = include_str!("templates/notebook.css");

// Jupyter tracebacks carry terminal colour codes, which would print as noise
static ANSI_ESCAPE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\x1B\[[0-9;]*[a-zA-Z]").unwrap());

const NOTEBOOK_OUTPUT_CHAR_LIMIT: usize = 20_000;

/// nbformat stores source and text as either a string or an array of lines.
fn text(e: &Value) -> String {
    match e {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(|x| x.as_str().unwrap_or("")).collect(),
        _ => String::new(),
    }
}

fn pre(text: &str, css_class: &str) -> String {
    let mut text = text.to_string();
    if text.chars().count() > NOTEBOOK_OUTPUT_CHAR_LIMIT {
        text = text.chars().take(NOTEBOOK_OUTPUT_CHAR_LIMIT).collect::<String>()
            + "\n… output truncated …";
    }
    let open = if css_class.is_empty() {
        "<pre>".to_string()
    } else {
        format!("<pre class=\"{css_class}\">")
    };
    format!("{open}<code>{}</code></pre>", html_encode(&text))
}

pub fn build_notebook_html(hosts: &Hosts, json: &str) -> String {
    let doc: Value = match serde_json::from_str(json) {
        Ok(v) => v,
        Err(e) => {
            return build_document_html(
                hosts,
                &format!(
                    "<p class='missing-image'>This file isn't valid notebook JSON: {}</p>",
                    html_encode(&e.to_string())
                ),
                NOTEBOOK_CSS,
            )
        }
    };

    let Some(cells) = doc.get("cells").and_then(|c| c.as_array()) else {
        return build_document_html(
            hosts,
            "<p class='missing-image'>No cells in this notebook.</p>",
            NOTEBOOK_CSS,
        );
    };

    // Notebooks are overwhelmingly Python; fall back to it when unspecified
    let language = doc
        .get("metadata")
        .and_then(|m| m.get("language_info"))
        .and_then(|li| li.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("python");

    let mut html = String::new();
    for cell in cells {
        let cell_type = cell.get("cell_type").and_then(|t| t.as_str()).unwrap_or("code");
        let source = cell.get("source").map(text).unwrap_or_default();

        html.push_str("<div class=\"nb-cell\">");

        if cell_type == "markdown" {
            html.push_str(&markdown_to_html(&source));
        } else if cell_type == "raw" {
            html.push_str(&pre(&source, ""));
        } else {
            let n = cell
                .get("execution_count")
                .and_then(|e| e.as_i64())
                .map(|v| v.to_string())
                .unwrap_or_else(|| " ".to_string());
            html.push_str(&format!("<span class=\"nb-in\">In [{n}]</span>"));
            html.push_str(&format!(
                "<pre><code class=\"language-{}\">{}</code></pre>",
                html_encode(language),
                html_encode(&source)
            ));
            append_outputs(cell, &mut html);
        }

        html.push_str("</div>");
    }

    build_document_html(hosts, &html, NOTEBOOK_CSS)
}

fn append_outputs(cell: &Value, html: &mut String) {
    let Some(outputs) = cell.get("outputs").and_then(|o| o.as_array()) else { return };

    for o in outputs {
        let kind = o.get("output_type").and_then(|t| t.as_str()).unwrap_or("");

        if kind == "stream" {
            html.push_str("<div class=\"nb-out\">");
            html.push_str(&pre(&o.get("text").map(text).unwrap_or_default(), ""));
            html.push_str("</div>");
        } else if kind == "execute_result" || kind == "display_data" {
            let Some(data) = o.get("data") else { continue };
            html.push_str("<div class=\"nb-out\">");

            // Richest representation available, preferring images
            if let Some(png) = data.get("image/png") {
                let b64 = text(png).replace('\n', "");
                html.push_str(&format!(
                    "<img alt=\"notebook output\" src=\"data:image/png;base64,{b64}\">"
                ));
            } else if let Some(jpg) = data.get("image/jpeg") {
                html.push_str(&format!(
                    "<img alt=\"notebook output\" src=\"data:image/jpeg;base64,{}\">",
                    text(jpg).replace('\n', "")
                ));
            } else if let Some(h) = data.get("text/html") {
                // Trusted the same way an .html artifact is: local file, local render
                html.push_str(&text(h));
            } else if let Some(p) = data.get("text/plain") {
                html.push_str(&pre(&text(p), ""));
            }
            html.push_str("</div>");
        } else if kind == "error" {
            let name = o.get("ename").and_then(|v| v.as_str()).unwrap_or("Error");
            let value = o.get("evalue").and_then(|v| v.as_str()).unwrap_or("");
            let trace = o
                .get("traceback")
                .map(text)
                .unwrap_or_else(|| format!("{name}: {value}"));
            html.push_str("<div class=\"nb-out nb-err\">");
            html.push_str(&pre(&ANSI_ESCAPE.replace_all(&trace, ""), ""));
            html.push_str("</div>");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hosts() -> Hosts {
        Hosts {
            artifacts: "artifacts://localhost".into(),
            team: "team://localhost".into(),
            render: "render://localhost".into(),
        }
    }

    #[test]
    fn source_as_string_and_array() {
        let nb = json!({
            "cells": [
                { "cell_type": "markdown", "source": ["# Hello\n", "world"] },
                { "cell_type": "code", "execution_count": 3, "source": "print('hi')", "outputs": [] }
            ]
        })
        .to_string();
        let html = build_notebook_html(&hosts(), &nb);
        assert!(html.contains("<h1"));
        assert!(html.contains("world"));
        assert!(html.contains("In [3]"));
        assert!(html.contains("language-python"));
        assert!(html.contains("print(&#39;hi&#39;)"));
    }

    #[test]
    fn missing_execution_count_shows_blank() {
        let nb = json!({ "cells": [{ "cell_type": "code", "source": "x" }] }).to_string();
        assert!(build_notebook_html(&hosts(), &nb).contains("In [ ]"));
    }

    #[test]
    fn language_from_metadata() {
        let nb = json!({
            "metadata": { "language_info": { "name": "julia" } },
            "cells": [{ "cell_type": "code", "source": "1+1" }]
        })
        .to_string();
        assert!(build_notebook_html(&hosts(), &nb).contains("language-julia"));
    }

    #[test]
    fn output_prefers_png_over_html_and_plain() {
        let nb = json!({
            "cells": [{
                "cell_type": "code", "source": "plot()",
                "outputs": [{
                    "output_type": "display_data",
                    "data": {
                        "image/png": "QUJD\n",
                        "text/html": "<table>rich</table>",
                        "text/plain": "Figure"
                    }
                }]
            }]
        })
        .to_string();
        let html = build_notebook_html(&hosts(), &nb);
        assert!(html.contains("data:image/png;base64,QUJD\""));
        assert!(!html.contains("<table>rich</table>"));
        assert!(!html.contains("Figure"));
    }

    #[test]
    fn output_html_is_raw_injected_over_plain() {
        let nb = json!({
            "cells": [{
                "cell_type": "code", "source": "df",
                "outputs": [{
                    "output_type": "execute_result",
                    "data": { "text/html": "<table>rich</table>", "text/plain": "boring" }
                }]
            }]
        })
        .to_string();
        let html = build_notebook_html(&hosts(), &nb);
        assert!(html.contains("<table>rich</table>"));
        assert!(!html.contains("boring"));
    }

    #[test]
    fn error_output_strips_ansi() {
        let nb = json!({
            "cells": [{
                "cell_type": "code", "source": "boom()",
                "outputs": [{
                    "output_type": "error", "ename": "ValueError", "evalue": "bad",
                    "traceback": ["\u{1b}[0;31mValueError\u{1b}[0m: bad"]
                }]
            }]
        })
        .to_string();
        let html = build_notebook_html(&hosts(), &nb);
        assert!(html.contains("nb-err"));
        assert!(html.contains("ValueError: bad"));
        assert!(!html.contains('\u{1b}'));
    }

    #[test]
    fn stream_output_capped_at_20k_chars() {
        let big = "x".repeat(25_000);
        let nb = json!({
            "cells": [{
                "cell_type": "code", "source": "spam()",
                "outputs": [{ "output_type": "stream", "text": big }]
            }]
        })
        .to_string();
        let html = build_notebook_html(&hosts(), &nb);
        assert!(html.contains("… output truncated …"));
        assert!(html.contains(&"x".repeat(20_000)));
        assert!(!html.contains(&"x".repeat(20_001)));
    }

    #[test]
    fn invalid_json_reports_not_panics() {
        let html = build_notebook_html(&hosts(), "{not json");
        assert!(html.contains("isn't valid notebook JSON"));
    }

    #[test]
    fn missing_cells_reports() {
        let html = build_notebook_html(&hosts(), "{\"nbformat\": 4}");
        assert!(html.contains("No cells in this notebook."));
    }
}
