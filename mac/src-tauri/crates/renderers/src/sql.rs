//! T-SQL scripts rendered as banded batches: alternating backgrounds so a new
//! definition is visible while scanning, a sticky header naming the object so
//! it stays identified while scrolling, and a jump index with numbered steps.
//!
//! SQL-only on purpose. `GO` makes T-SQL batch boundaries unambiguous; every
//! other code extension would need its own segmentation and would guess.

use std::sync::LazyLock;

use regex::Regex;

use crate::{code::build_code_html, html_encode, Hosts};

const SQL_CSS: &str = include_str!("templates/sql.css");
const SQL_SCROLL_JS: &str = include_str!("templates/sql-scroll.js");

/// A numbered step inside a batch — the `-- 1. validate inputs` convention.
/// `text` is the code from this step up to the next one, so the renderer can
/// give each step its own anchor without re-splitting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlStep {
    pub number: String,
    pub label: String,
    /// 1-based line in the original file.
    pub start_line: usize,
    pub text: String,
}

/// One top-level batch of a SQL script, with whatever object it defines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlBatch {
    /// PROCEDURE, TABLE, VIEW… or empty when the batch defines nothing.
    pub kind: String,
    /// Bare object name, schema and brackets stripped.
    pub name: String,
    /// 1-based line in the original file, for cross-referencing an editor.
    pub start_line: usize,
    /// The batch, or just its preamble when it has numbered steps.
    pub text: String,
    pub steps: Vec<SqlStep>,
}

/// Matched only against lines that are entirely comment, so a numbered item in
/// data or an expression like `@x = 1 . 2` can't masquerade as a step. Tolerates
/// the leading `--`, a block comment's `*` gutter, and a closing `*/`.
static SQL_STEP_COMMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:-{2,}|\*+|/\*)?\s*(\d{1,2}[A-Za-z]?)\s*[\.\)]\s+(\S.{0,110}?)\s*(?:\*/)?\s*$").unwrap()
});

static SQL_BATCH_SEPARATOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*GO\s*;?\s*$").unwrap());

/// Anchored at line start because a definition that opens a batch always is.
/// Deliberately not matched mid-line: `IF NOT EXISTS (…) CREATE TABLE #tmp`
/// inside a procedure body is not a new top-level object.
static SQL_OBJECT_DEFINITION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^\s*(?:CREATE|ALTER|DROP)(?:\s+OR\s+ALTER)?\s+(PROCEDURE|PROC|FUNCTION|VIEW|TABLE|TRIGGER|INDEX|TYPE|SCHEMA|SEQUENCE|SYNONYM)\s+(\[?[\w\.\[\]]+)",
    )
    .unwrap()
});

/// Blanks out comments and string literals, keeping every other character at
/// its original column, so batch separators and object definitions can be
/// matched without tripping over a commented-out `GO` or a `CREATE TABLE` that
/// only exists inside a dynamic-SQL string.
///
/// Public so tests can reach it: the state carried across lines (open block
/// comment, open string) is where quiet breakage lives — one unbalanced quote
/// desyncs everything below it.
pub fn sanitize_sql_lines(sql: &str) -> Vec<String> {
    let normalized = sql.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut result = Vec::with_capacity(lines.len());

    // Carried across lines: T-SQL block comments nest, and both block comments
    // and string literals can span any number of lines.
    let mut comment_depth: u32 = 0;
    let mut in_string = false;
    let mut in_bracket = false;

    for line in lines {
        let chars: Vec<char> = line.chars().collect();
        let mut sb = String::with_capacity(chars.len());
        let mut in_line_comment = false;

        let mut j = 0;
        while j < chars.len() {
            let c = chars[j];
            let next = if j + 1 < chars.len() { chars[j + 1] } else { '\0' };

            if in_line_comment {
                sb.push(' ');
                j += 1;
                continue;
            }

            if comment_depth > 0 {
                if c == '*' && next == '/' {
                    comment_depth -= 1;
                    sb.push_str("  ");
                    j += 1;
                } else if c == '/' && next == '*' {
                    comment_depth += 1;
                    sb.push_str("  ");
                    j += 1;
                } else {
                    sb.push(' ');
                }
                j += 1;
                continue;
            }

            if in_string {
                // '' is a literal quote, not the end of the string
                if c == '\'' && next == '\'' {
                    sb.push_str("  ");
                    j += 1;
                } else if c == '\'' {
                    in_string = false;
                    sb.push('\'');
                } else {
                    sb.push(' ');
                }
                j += 1;
                continue;
            }

            // A bracketed identifier is opaque: quotes and -- inside it are just
            // characters, and missing that desyncs the rest of the file.
            if in_bracket {
                if c == ']' && next == ']' {
                    sb.push_str("  ");
                    j += 1;
                } else if c == ']' {
                    in_bracket = false;
                    sb.push(']');
                } else {
                    sb.push(c);
                }
                j += 1;
                continue;
            }

            if c == '-' && next == '-' {
                in_line_comment = true;
                sb.push_str("  ");
                j += 1;
            } else if c == '/' && next == '*' {
                comment_depth += 1;
                sb.push_str("  ");
                j += 1;
            } else if c == '\'' {
                in_string = true;
                sb.push('\'');
            } else if c == '[' {
                in_bracket = true;
                sb.push('[');
            } else {
                sb.push(c);
            }
            j += 1;
        }

        result.push(sb);
    }

    result
}

/// Splits a T-SQL script into its top-level batches and labels each with the
/// object it defines. Batches split *after* each `GO`, so a block reads the
/// way it was written: definition first, terminator last.
///
/// Returns a single unlabelled batch when the script has no `GO` and no
/// top-level definitions — an ad-hoc query gets no banding rather than
/// misleading banding.
pub fn split_sql_batches(sql: &str) -> Vec<SqlBatch> {
    let normalized = sql.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let clean = sanitize_sql_lines(sql);

    // GO is the real batch separator; a script that uses it is unambiguous. Only
    // when there is none do we fall back to splitting at definitions themselves,
    // which is the shape of a DDL script written as one batch.
    let has_go = clean.iter().any(|l| SQL_BATCH_SEPARATOR.is_match(l));

    let mut starts: Vec<usize> = vec![0];
    for i in 0..clean.len() {
        if has_go {
            // Split after the separator, not before it
            if SQL_BATCH_SEPARATOR.is_match(&clean[i]) && i + 1 < clean.len() {
                starts.push(i + 1);
            }
        } else if i > 0 && SQL_OBJECT_DEFINITION.is_match(&clean[i]) {
            starts.push(i);
        }
    }

    let mut batches = Vec::new();
    for b in 0..starts.len() {
        let mut from = starts[b];
        let to = if b + 1 < starts.len() { starts[b + 1] } else { lines.len() };

        // Skip the blank lines that follow a GO: they'd render as a gap under the
        // batch header, and skipping them makes start_line land on the definition
        // itself rather than on the whitespace above it.
        while from < to && lines[from].trim().is_empty() {
            from += 1;
        }
        if from >= to {
            continue;
        }

        let mut text = lines[from..to].join("\n").trim_end().to_string();
        // A trailing GO leaves an empty tail batch; nothing to show for it
        if text.is_empty() {
            continue;
        }

        let mut kind = String::new();
        let mut name = String::new();
        for i in from..to {
            let Some(m) = SQL_OBJECT_DEFINITION.captures(&clean[i]) else { continue };
            kind = m[1].to_uppercase();
            if kind == "PROC" {
                kind = "PROCEDURE".to_string();
            }
            // dbo.[spX] / [dbo].[spX] / spX all reduce to spX
            name = m[2]
                .split('.')
                .next_back()
                .unwrap_or("")
                .trim_matches(|c| c == '[' || c == ']')
                .to_string();
            break;
        }

        // Numbered comment steps within the batch. A line is comment-only when the
        // sanitizer blanked it but the raw line had content — no comment parsing
        // needed here beyond that.
        let mut step_lines: Vec<(usize, String, String)> = Vec::new();
        for i in from..to {
            if !clean[i].trim().is_empty() || lines[i].trim().is_empty() {
                continue;
            }
            if let Some(m) = SQL_STEP_COMMENT.captures(lines[i]) {
                step_lines.push((i, m[1].to_string(), m[2].trim().to_string()));
            }
        }

        let mut steps = Vec::new();
        // One lone "1." is a numbered sentence, not a step list
        if step_lines.len() >= 2 {
            for s in 0..step_lines.len() {
                let s_from = step_lines[s].0;
                let s_to = if s + 1 < step_lines.len() { step_lines[s + 1].0 } else { to };
                steps.push(SqlStep {
                    number: step_lines[s].1.clone(),
                    label: step_lines[s].2.clone(),
                    start_line: s_from + 1,
                    text: lines[s_from..s_to].join("\n").trim_end().to_string(),
                });
            }
            // The batch keeps only what precedes its first step
            text = lines[from..step_lines[0].0].join("\n").trim_end().to_string();
        }

        batches.push(SqlBatch { kind, name, start_line: from + 1, text, steps });
    }

    batches
}

/// ToUpperInvariant on a single char: chars without a one-char uppercase
/// mapping stay as they are, matching .NET's char.ToUpperInvariant.
fn upper_invariant(c: char) -> char {
    let mut u = c.to_uppercase();
    match (u.next(), u.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

/// The naming prefix every object in a script shares, cut back to an
/// underscore — `spMISCREPORTS_` across fourteen procedures. Returns empty
/// unless hiding it is clearly worthwhile: in a 250px index the prefix is the
/// part that forces mid-identifier wrapping, and it's the part that carries no
/// information.
pub fn common_name_prefix(names: &[String]) -> String {
    if names.len() < 3 {
        return String::new();
    }

    let first: Vec<char> = names[0].chars().collect();
    let mut shared = first.len();
    for other in &names[1..] {
        let other: Vec<char> = other.chars().collect();
        let max = shared.min(other.len());
        let mut i = 0;
        while i < max && upper_invariant(first[i]) == upper_invariant(other[i]) {
            i += 1;
        }
        shared = i;
        if shared == 0 {
            return String::new();
        }
    }

    // Only cut at a name-part boundary, or the remainder reads as a fragment
    let cut = match first[..shared].iter().rposition(|&c| c == '_') {
        Some(p) => p,
        None => return String::new(),
    };
    if cut < 4 {
        return String::new();
    }

    let prefix_len = cut + 1;
    let prefix: String = first[..prefix_len].iter().collect();
    // Never leave an entry with nothing to show
    if names.iter().all(|n| n.chars().count() > prefix_len + 1) {
        prefix
    } else {
        String::new()
    }
}

fn starts_with_ignore_case(name: &str, prefix: &str) -> bool {
    let mut n = name.chars();
    for p in prefix.chars() {
        match n.next() {
            Some(c) if upper_invariant(c) == upper_invariant(p) => {}
            _ => return false,
        }
    }
    true
}

const SQL_HIGHLIGHT: &str = r#"<script src="{{RENDER}}/lib/highlight.min.js"></script>
<script>try { document.querySelectorAll('pre code').forEach(el => hljs.highlightElement(el)); } catch (e) { /* plain text is still readable */ }</script>
"#;

/// Renders a SQL script as banded batches with a jump index. Returns `None`
/// when there is nothing to delimit (fewer than two batches) — the caller
/// renders it exactly as any other source file, so an ad-hoc query doesn't get
/// chrome it has no use for.
pub fn build_sql_html(hosts: &Hosts, text: &str) -> Option<String> {
    let batches = split_sql_batches(text);
    if batches.len() < 2 {
        return None;
    }

    let named_names: Vec<String> =
        batches.iter().filter(|b| !b.name.is_empty()).map(|b| b.name.clone()).collect();
    let prefix = common_name_prefix(&named_names);
    let highlight = text.len() < 500_000;
    let mut body = String::new();
    let mut index = String::new();

    for (i, batch) in batches.iter().enumerate() {
        let id = format!("b{}", i + 1);
        let name = html_encode(&batch.name);
        let kind = html_encode(&batch.kind);

        body.push_str(&format!("<section class=\"batch\" id=\"{id}\">"));
        if !batch.name.is_empty() {
            body.push_str(&format!(
                "<header><span class=\"kind\">{kind}</span><span class=\"name\">{name}</span><span class=\"line\">line {line}</span></header>",
                line = batch.start_line,
            ));

            // Full name in the body header, short name in the index: the kind is
            // dropped there too, since a script of fourteen procedures says
            // PROCEDURE fourteen times and never distinguishes anything.
            let short_name = if !prefix.is_empty() && starts_with_ignore_case(&batch.name, &prefix)
            {
                let rest: String = batch.name.chars().skip(prefix.chars().count()).collect();
                html_encode(&rest)
            } else {
                name.clone()
            };

            index.push_str(&format!(
                "<li><a href=\"#{id}\" data-for=\"{id}\" title=\"{name}\"><span class=\"name\">{short_name}</span><span class=\"line\">{line}</span></a></li>",
                line = batch.start_line,
            ));
        }

        if !batch.text.is_empty() {
            body.push_str(&format!(
                "<pre><code class=\"language-sql\">{}</code></pre>",
                html_encode(&batch.text)
            ));
        }

        // Each step is its own chunk so it can carry an anchor. Chunks are seamless:
        // one <pre> per step with no margin reads as a single listing.
        if !batch.steps.is_empty() {
            let mut steps = String::new();
            for (s, step) in batch.steps.iter().enumerate() {
                let step_id = format!("{id}s{}", s + 1);

                body.push_str(&format!(
                    "<div class=\"step\" id=\"{step_id}\"><pre><code class=\"language-sql\">{}</code></pre></div>",
                    html_encode(&step.text)
                ));

                steps.push_str(&format!(
                    "<li><a href=\"#{step_id}\" data-for=\"{step_id}\"><span class=\"num\">{}.</span><span class=\"steplabel\">{}</span></a></li>",
                    html_encode(&step.number),
                    html_encode(&step.label),
                ));
            }

            // Steps of an unnamed batch (a script header, typically) still deserve an
            // index entry, so the list opens rather than being attached to nothing.
            if batch.name.is_empty() {
                index.push_str(&format!(
                    "<li class=\"anon\"><a href=\"#{id}\" data-for=\"{id}\"><span class=\"name\">(header)</span><span class=\"line\">{}</span></a></li>",
                    batch.start_line,
                ));
            }

            index.push_str(&format!("<li class=\"steps\"><ol>{steps}</ol></li>"));
        }

        body.push_str("</section>");
    }

    // One entry is a list of one; the index earns its width from about two up —
    // and a single object with a step list is worth indexing on the steps alone.
    let named = batches.iter().filter(|b| !b.name.is_empty()).count();
    let step_count: usize = batches.iter().map(|b| b.steps.len()).sum();
    let mut label = match (named, step_count) {
        (n, s) if n > 0 && s > 0 => format!("{n} objects · {s} steps"),
        (n, _) if n > 0 => format!("{n} objects"),
        (_, s) => format!("{s} steps"),
    };
    // Say what was hidden, so a stripped name is never a mystery
    if !prefix.is_empty() {
        label.push_str(&format!("<span class=\"prefix\">{}…</span>", html_encode(&prefix)));
    }
    let nav = if named >= 2 || step_count >= 2 {
        format!("<nav id=\"idx\"><div class=\"idxhdr\">{label}</div><ol>{index}</ol></nav>")
    } else {
        String::new()
    };

    let hl = if highlight {
        SQL_HIGHLIGHT.replace("{{RENDER}}", &hosts.render)
    } else {
        String::new()
    };

    Some(format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\n<link rel=\"stylesheet\" href=\"{render}/lib/highlight-dark.min.css\">\n<style>\n{css}\n</style></head><body>\n{nav}\n<main>{body}</main>\n{hl}<script>\n{scroll}</script>\n</body></html>\n",
        render = hosts.render,
        css = SQL_CSS,
        nav = nav,
        body = body,
        hl = hl,
        scroll = SQL_SCROLL_JS,
    ))
}

/// Kept beside `build_sql_html` so the fallback the C# build did inline stays
/// one obvious call for the shell: fewer than two batches renders as code.
pub fn build_sql_or_code_html(hosts: &Hosts, text: &str) -> String {
    build_sql_html(hosts, text).unwrap_or_else(|| build_code_html(hosts, ".sql", text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_blanks_line_comments() {
        let out = sanitize_sql_lines("SELECT 1 -- GO\nGO");
        assert_eq!(out[0], "SELECT 1      ");
        assert_eq!(out[1], "GO");
    }

    #[test]
    fn sanitize_commented_out_go() {
        let out = sanitize_sql_lines("-- GO");
        assert!(out[0].trim().is_empty());
        assert!(!SQL_BATCH_SEPARATOR.is_match(&out[0]));
    }

    #[test]
    fn sanitize_nested_block_comment_across_lines() {
        let out = sanitize_sql_lines("/* one\n/* two */ still out\n*/ SELECT 1");
        assert!(out[0].trim().is_empty());
        assert!(out[1].trim().is_empty(), "depth 2→1 stays inside: {:?}", out[1]);
        assert_eq!(out[2], "   SELECT 1");
    }

    #[test]
    fn sanitize_string_with_escaped_quote_and_go() {
        let out = sanitize_sql_lines("PRINT 'it''s GO time'; SELECT 2");
        // Contents blanked at their columns, delimiting quotes kept
        assert_eq!(out[0], "PRINT '             '; SELECT 2");
    }

    #[test]
    fn sanitize_string_spanning_lines_hides_go() {
        let out = sanitize_sql_lines("SET @s = N'abc\nGO\ndef';\nGO");
        assert!(out[1].trim().is_empty(), "GO inside a string must vanish: {:?}", out[1]);
        assert_eq!(out[2], "   ';");
        assert_eq!(out[3], "GO");
    }

    #[test]
    fn sanitize_bracketed_identifier_is_opaque() {
        let out = sanitize_sql_lines("SELECT [weird -- 'name] FROM t -- real comment");
        assert_eq!(out[0], "SELECT [weird -- 'name] FROM t                ");
    }

    #[test]
    fn sanitize_doubled_bracket_escape() {
        let out = sanitize_sql_lines("SELECT [a]]b] FROM t");
        assert_eq!(out[0], "SELECT [a  b] FROM t");
    }

    #[test]
    fn split_without_go_falls_back_to_definitions() {
        let sql = "CREATE TABLE dbo.tA (x INT);\nCREATE VIEW dbo.vB AS SELECT 1 AS one;";
        let batches = split_sql_batches(sql);
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].kind, "TABLE");
        assert_eq!(batches[0].name, "tA");
        assert_eq!(batches[1].kind, "VIEW");
        assert_eq!(batches[1].name, "vB");
        assert_eq!(batches[1].start_line, 2);
    }

    #[test]
    fn split_adhoc_query_is_one_unlabelled_batch() {
        let batches = split_sql_batches("SELECT *\nFROM t\nWHERE x = 1;");
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].kind, "");
        assert_eq!(batches[0].name, "");
    }

    #[test]
    fn split_proc_kind_normalized() {
        let batches = split_sql_batches("CREATE PROC dbo.spX AS SELECT 1;\nGO\nCREATE PROC dbo.spY AS SELECT 2;\nGO");
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].kind, "PROCEDURE");
        assert_eq!(batches[0].name, "spX");
    }

    #[test]
    fn single_numbered_comment_is_not_a_step_list() {
        let sql = "CREATE PROC dbo.spX AS\nBEGIN\n-- 1. the only one\nSELECT 1;\nEND\nGO\nSELECT 2;";
        let batches = split_sql_batches(sql);
        assert!(batches[0].steps.is_empty());
    }

    #[test]
    fn common_prefix_requires_three_names() {
        let names: Vec<String> = vec!["spFOO_A".into(), "spFOO_B".into()];
        assert_eq!(common_name_prefix(&names), "");
    }

    #[test]
    fn common_prefix_happy_path_case_insensitive() {
        let names: Vec<String> = vec!["spFOO_ALPHA".into(), "spfoo_BETA".into(), "SPFOO_GAMMA".into()];
        assert_eq!(common_name_prefix(&names), "spFOO_");
    }

    #[test]
    fn common_prefix_mixed_kinds_cut_to_nothing() {
        let names: Vec<String> =
            vec!["tWAREHOUSE_ITEMS".into(), "vWAREHOUSE_STOCK".into(), "spWAREHOUSE_GET".into()];
        assert_eq!(common_name_prefix(&names), "");
    }

    #[test]
    fn common_prefix_short_cut_rejected() {
        // Shared prefix "ab_…" cuts at index 2, below the ≥4 floor
        let names: Vec<String> = vec!["ab_x1".into(), "ab_y2".into(), "ab_z3".into()];
        assert_eq!(common_name_prefix(&names), "");
    }

    #[test]
    fn common_prefix_would_empty_rejected() {
        // "longpre_" would leave the third name with a single character
        let names: Vec<String> = vec!["longpre_aa".into(), "longpre_bb".into(), "longpre_c".into()];
        assert_eq!(common_name_prefix(&names), "");
    }

    #[test]
    fn common_prefix_no_underscore_rejected() {
        let names: Vec<String> = vec!["alphaone".into(), "alphatwo".into(), "alphasix".into()];
        assert_eq!(common_name_prefix(&names), "");
    }

    #[test]
    fn build_sql_html_single_batch_falls_back() {
        let hosts = Hosts {
            artifacts: "artifacts://localhost".into(),
            team: "team://localhost".into(),
            render: "render://localhost".into(),
        };
        assert!(build_sql_html(&hosts, "SELECT 1;").is_none());
        let page = build_sql_or_code_html(&hosts, "SELECT 1;");
        assert!(page.contains("language-sql"));
        assert!(!page.contains("id=\"idx\""));
    }
}
