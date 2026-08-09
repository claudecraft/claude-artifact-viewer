//! Splits and renders the two repo fixtures the Windows build's SQL view was
//! screenshotted from. Expected values are derived from the fixture files
//! themselves (docs/examples/fixtures/), not from the screenshots.

use std::path::PathBuf;

use renderers::sql::{build_sql_html, split_sql_batches};
use renderers::Hosts;

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../docs/examples/fixtures")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn hosts() -> Hosts {
    Hosts {
        artifacts: "artifacts://localhost".into(),
        team: "team://localhost".into(),
        render: "render://localhost".into(),
    }
}

#[test]
fn warehouse_procs_batches() {
    let sql = fixture("warehouse-procs.sql");
    let batches = split_sql_batches(&sql);

    let named: Vec<(&str, &str, usize)> = batches
        .iter()
        .map(|b| (b.kind.as_str(), b.name.as_str(), b.start_line))
        .collect();
    assert_eq!(
        named,
        vec![
            ("TABLE", "tWAREHOUSE_ITEMS", 1),
            ("TABLE", "tWAREHOUSE_STOCK_MOVEMENTS", 29),
            ("VIEW", "vWAREHOUSE_STOCK_ON_HAND", 40),
            ("PROCEDURE", "spWAREHOUSE_RECORD_MOVEMENT", 55),
            ("PROCEDURE", "spWAREHOUSE_GET_STOCK_ON_HAND", 124),
            ("PROCEDURE", "spWAREHOUSE_GET_MOVEMENT_HISTORY", 146),
            ("PROCEDURE", "spWAREHOUSE_RECONCILE_NIGHTLY", 172),
            ("TRIGGER", "trWAREHOUSE_ITEMS_AUDIT", 234),
        ]
    );

    // 8 objects, 9 steps: 4 in RECORD_MOVEMENT, 5 in RECONCILE_NIGHTLY
    let step_counts: Vec<usize> = batches.iter().map(|b| b.steps.len()).collect();
    assert_eq!(step_counts, vec![0, 0, 0, 4, 0, 0, 5, 0]);

    let record = &batches[3];
    assert_eq!(
        record.steps.iter().map(|s| (s.number.as_str(), s.label.as_str())).collect::<Vec<_>>(),
        vec![
            ("1", "Validate the inputs"),
            ("2", "Check the resulting balance"),
            ("3", "Write the movement"),
            ("4", "Flag anything that has fallen below its reorder level"),
        ]
    );
    assert_eq!(record.steps[0].start_line, 70);
    // A step's text runs up to the next step, so each carries its own anchor
    assert!(record.steps[0].text.contains("Quantity must be non-zero."));
    assert!(!record.steps[0].text.contains("Check the resulting balance"));
    // The batch keeps only what precedes its first step
    assert!(record.text.contains("CREATE PROCEDURE"));
    assert!(!record.text.contains("Validate the inputs"));

    let reconcile = &batches[6];
    assert_eq!(
        reconcile.steps.iter().map(|s| s.number.as_str()).collect::<Vec<_>>(),
        vec!["1", "2", "3", "4", "5"]
    );
    assert_eq!(reconcile.steps[0].start_line, 186);
    // The dynamic-SQL CREATE TABLE must not become a definition of its own,
    // and neither the GO inside the string nor the commented-out GO may split
    // the batch — all three land inside step 3's / the batch's text.
    assert!(reconcile.steps[2].text.contains("CREATE TABLE #corrections"));
    assert!(reconcile.steps[4].text.contains("-- GO"));
}

#[test]
fn warehouse_reports_batches_and_prefix() {
    let sql = fixture("warehouse-reports.sql");
    let batches = split_sql_batches(&sql);

    let named: Vec<(&str, &str, usize)> = batches
        .iter()
        .map(|b| (b.kind.as_str(), b.name.as_str(), b.start_line))
        .collect();
    assert_eq!(
        named,
        vec![
            ("PROCEDURE", "spWHREPORTS_GET_DAILY_THROUGHPUT", 1),
            ("PROCEDURE", "spWHREPORTS_GET_REORDER_CANDIDATES", 30),
            ("PROCEDURE", "spWHREPORTS_GET_SLOW_MOVING_STOCK", 50),
            ("PROCEDURE", "spWHREPORTS_BUILD_MONTH_END_PACK", 71),
            ("PROCEDURE", "spWHREPORTS_GET_LOCATION_UTILISATION", 118),
        ]
    );

    // 5 objects, 4 steps — all in BUILD_MONTH_END_PACK
    let step_counts: Vec<usize> = batches.iter().map(|b| b.steps.len()).collect();
    assert_eq!(step_counts, vec![0, 0, 0, 4, 0]);
    assert_eq!(
        batches[3].steps.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(),
        vec![
            "Resolve the period",
            "Movement totals for the period",
            "Valuation at current unit cost",
            "Clean up",
        ]
    );

    // The shared spWHREPORTS_ prefix is stripped in index entries and named
    // once in the index header instead.
    let html = build_sql_html(&hosts(), &sql).expect("multi-batch script renders banded");
    assert!(html.contains("5 objects · 4 steps"));
    assert!(html.contains("<span class=\"prefix\">spWHREPORTS_…</span>"));
    assert!(html.contains("<span class=\"name\">GET_DAILY_THROUGHPUT</span>"));
    assert!(html.contains("<span class=\"name\">BUILD_MONTH_END_PACK</span>"));
    // Full name survives in the body header and the entry's title attribute
    assert!(html.contains("title=\"spWHREPORTS_GET_DAILY_THROUGHPUT\""));
    assert!(html.contains("<span class=\"name\">spWHREPORTS_GET_DAILY_THROUGHPUT</span>"));
}

#[test]
fn warehouse_procs_golden_smoke() {
    let sql = fixture("warehouse-procs.sql");
    let html = build_sql_html(&hosts(), &sql).expect("multi-batch script renders banded");

    // Index with the object/step tally; no prefix chip — the t/v/sp/tr kind
    // letters cut the common prefix to nothing.
    assert!(html.contains("<nav id=\"idx\">"));
    assert!(html.contains("8 objects · 9 steps"));
    assert!(!html.contains("class=\"prefix\""));

    // Sticky batch header markup, one per named object
    assert!(html.contains(
        "<header><span class=\"kind\">PROCEDURE</span><span class=\"name\">spWAREHOUSE_RECORD_MOVEMENT</span><span class=\"line\">line 55</span></header>"
    ));
    assert!(html.contains(
        "<header><span class=\"kind\">TRIGGER</span><span class=\"name\">trWAREHOUSE_ITEMS_AUDIT</span><span class=\"line\">line 234</span></header>"
    ));
    assert_eq!(html.matches("<header>").count(), 8);

    // Step anchors: batch 4 carries s1..s4, batch 7 carries s1..s5, and the
    // index links to each.
    for id in ["b4s1", "b4s4", "b7s1", "b7s5"] {
        assert!(html.contains(&format!("<div class=\"step\" id=\"{id}\">")), "{id} anchor");
        assert!(html.contains(&format!("<a href=\"#{id}\" data-for=\"{id}\">")), "{id} index link");
    }
    assert!(!html.contains("id=\"b4s5\""));
    assert!(!html.contains("id=\"b7s6\""));
    assert!(html.contains("<span class=\"num\">1.</span><span class=\"steplabel\">Validate the inputs</span>"));

    // Scroll tracking and the render-done handshake ride along
    assert!(html.contains("section.batch, .step"));
    assert!(html.contains("window.__TAURI__"));
    assert!(html.contains("render://localhost/lib/highlight-dark.min.css"));
}
