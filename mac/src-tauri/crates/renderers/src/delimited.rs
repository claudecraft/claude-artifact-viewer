//! Delimited text — CSV/TSV parsed per RFC 4180 and rendered as a table.
//! Parsed here rather than in the page: the Windows build used to pull a whole
//! spreadsheet engine off a CDN just to split commas.

use crate::{html_encode, thousands, RENDER_DONE};

/// Row cap — past this the table stops being readable and starts being slow.
const CSV_ROW_LIMIT: usize = 5000;

/// Splits delimited text per RFC 4180: quoted fields may contain the delimiter
/// and newlines, and `""` is a literal quote.
///
/// Public rather than private so tests can reach it directly — it is pure and
/// the edge cases are where quiet regressions live.
pub fn parse_delimited(text: &str, delimiter: char) -> Vec<Vec<String>> {
    let chars: Vec<char> = text.chars().collect();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;

    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if in_quotes {
            if c != '"' {
                field.push(c);
            } else if i + 1 < chars.len() && chars[i + 1] == '"' {
                field.push('"');
                i += 1;
            } else {
                in_quotes = false;
            }
        } else if c == '"' && field.is_empty() {
            in_quotes = true;
        } else if c == delimiter {
            row.push(std::mem::take(&mut field));
        } else if c == '\r' {
            // handled by the \n that follows
        } else if c == '\n' {
            row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut row));
        } else {
            field.push(c);
        }
        i += 1;
    }
    // Trailing row when the file doesn't end in a newline
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

const CSV_CSS: &str = r#"  body { margin: 0; background: #1E1E1E; color: #d4d4d4; font: 13px system-ui, sans-serif; }
  #sheet { padding: 12px; overflow: auto; }
  table { border-collapse: collapse; }
  /* pre, not nowrap: keeps the table compact but honours newlines
     inside quoted fields instead of flattening them */
  td, th { border: 1px solid #3d3d3d; padding: 4px 10px; white-space: pre; text-align: left; }
  th { background: #2d2d2d; font-weight: 600; position: sticky; top: 0; }
  tbody tr:nth-child(even) { background: #242424; }
  .err, .note { padding: 12px; color: #9a9a9a; }
  @media print {
    * { -webkit-print-color-adjust: exact; print-color-adjust: exact; }
    body { background: #fff; color: #1a1a1a; }
    td, th { border-color: #b4b4b4; white-space: pre-wrap; }
    th { background: #ececec; color: #1a1a1a; }
    thead { display: table-header-group; }
    tr { break-inside: avoid; }
    tbody tr:nth-child(even) { background: #f6f6f6; }
  }"#;

/// Renders delimited text as a table with a sticky header row.
pub fn build_csv_html(text: &str, delimiter: char) -> String {
    let rows = parse_delimited(text, delimiter);
    let truncated = rows.len() > CSV_ROW_LIMIT;
    let shown = if truncated { &rows[..CSV_ROW_LIMIT] } else { &rows[..] };

    let mut table = String::new();
    if shown.is_empty() {
        table.push_str("<div class=\"err\">This file has no rows.</div>");
    } else {
        table.push_str("<table><thead><tr>");
        for cell in &shown[0] {
            table.push_str("<th>");
            table.push_str(&html_encode(cell));
            table.push_str("</th>");
        }
        table.push_str("</tr></thead><tbody>");
        for r in &shown[1..] {
            table.push_str("<tr>");
            for cell in r {
                table.push_str("<td>");
                table.push_str(&html_encode(cell));
                table.push_str("</td>");
            }
            table.push_str("</tr>");
        }
        table.push_str("</tbody></table>");
    }

    let notice = if truncated {
        format!(
            "<div class=\"note\">Showing the first {} of {} rows.</div>",
            thousands(CSV_ROW_LIMIT),
            thousands(rows.len())
        )
    } else {
        String::new()
    };

    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><style>\n{css}\n</style></head><body>\n<div id=\"sheet\">{notice}{table}</div>\n<script>{done}</script>\n</body></html>\n",
        css = CSV_CSS,
        notice = notice,
        table = table,
        done = RENDER_DONE,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(v: &[&[&str]]) -> Vec<Vec<String>> {
        v.iter().map(|r| r.iter().map(|s| s.to_string()).collect()).collect()
    }

    #[test]
    fn plain_rows() {
        assert_eq!(parse_delimited("a,b\nc,d\n", ','), rows(&[&["a", "b"], &["c", "d"]]));
    }

    #[test]
    fn quoted_delimiter() {
        assert_eq!(parse_delimited("a,\"b,c\",d", ','), rows(&[&["a", "b,c", "d"]]));
    }

    #[test]
    fn doubled_quote_escape() {
        assert_eq!(parse_delimited("\"a\"\"b\",c", ','), rows(&[&["a\"b", "c"]]));
    }

    #[test]
    fn embedded_newline_in_quotes() {
        assert_eq!(
            parse_delimited("\"line1\nline2\",x\ny,z", ','),
            rows(&[&["line1\nline2", "x"], &["y", "z"]])
        );
    }

    #[test]
    fn crlf_line_endings() {
        assert_eq!(parse_delimited("a,b\r\nc,d\r\n", ','), rows(&[&["a", "b"], &["c", "d"]]));
    }

    #[test]
    fn trailing_empty_fields() {
        assert_eq!(parse_delimited("a,b,\n", ','), rows(&[&["a", "b", ""]]));
        // No trailing newline: last row still lands
        assert_eq!(parse_delimited("a,b,", ','), rows(&[&["a", "b", ""]]));
    }

    #[test]
    fn no_trailing_newline() {
        assert_eq!(parse_delimited("a,b", ','), rows(&[&["a", "b"]]));
    }

    #[test]
    fn quote_mid_field_is_literal() {
        // A quote that doesn't open the field never starts quoted mode
        assert_eq!(parse_delimited("ab\"c,d", ','), rows(&[&["ab\"c", "d"]]));
    }

    #[test]
    fn tsv_delimiter() {
        assert_eq!(parse_delimited("a\tb\nc\td", '\t'), rows(&[&["a", "b"], &["c", "d"]]));
    }

    #[test]
    fn empty_input_renders_notice() {
        let html = build_csv_html("", ',');
        assert!(html.contains("This file has no rows."));
    }

    #[test]
    fn row_cap_and_notice() {
        let mut text = String::from("h1,h2\n");
        for i in 0..5100 {
            text.push_str(&format!("{i},{i}\n"));
        }
        let html = build_csv_html(&text, ',');
        assert!(html.contains("Showing the first 5,000 of 5,101 rows."));
        // Header plus 4,999 body rows survive the cap
        assert_eq!(html.matches("<tr>").count(), 5000);
    }

    #[test]
    fn cells_are_encoded() {
        let html = build_csv_html("a,<b>\n", ',');
        assert!(html.contains("<th>&lt;b&gt;</th>"));
    }
}
