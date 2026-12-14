//! `parse_document` reproduces the Python reference: the IR and the report,
//! on every recorded `parse_document` call and on the parse step of every
//! recorded `convert_source` call (`parse.jsonl`).
//! Only the exact reviewed booktabs rule paths are reversed for comparison.

#[path = "support/booktabs.rs"]
mod booktabs;

use tex2word_goldens::fork::Expectations;
use tex2word_goldens::{json_diff, load, load_all, materialize, root, Case};
use tex2word_ir::json::{self, Value};
use tex2word_ir::ToJson;

/// Run `parse_document` for a case and diff the IR and report against the
/// expected values; `None` when they match.
fn check(case: &Case, original: &Value, expectations: &Expectations) -> Option<String> {
    let mut expected = original.clone();
    expectations.apply(&case.id, &mut expected);
    let want_ir = expected.get("ir").unwrap();
    let want_report = expected.get("report").unwrap();
    let source = case.arg("source").and_then(Value::as_str).expect("source");
    let m = materialize(case);
    let csl = case.arg("csl_path").and_then(Value::as_str);
    let (doc, report) = match tex2word_frontend::parser::parse_document(source, &m.base_dir, csl) {
        Ok(r) => r,
        Err(e) => return Some(format!("error: {e}")),
    };
    let got_ir =
        json::parse(&m.to_placeholders(&json::dumps(&doc.to_json(), Default::default()))).unwrap();
    let got_ir = if let Some(spec) = booktabs::for_case(&case.id) {
        match booktabs::ir(&spec, original.get("ir").unwrap(), &got_ir) {
            Ok(ir) => ir,
            Err(error) => return Some(format!("booktabs deviation: {error}")),
        }
    } else {
        got_ir
    };
    if let Some(d) = json_diff(want_ir, &got_ir, "ir") {
        return Some(d);
    }
    let got_report =
        json::parse(&m.to_placeholders(&json::dumps(&report.to_value(), Default::default())))
            .unwrap();
    json_diff(want_report, &got_report, "report")
}

#[test]
fn parse_document_matches_baseline() {
    // \today is frozen to the capture date (2026-01-02)
    std::env::set_var("SOURCE_DATE_EPOCH", "1767312000");
    let expectations = Expectations::load("parse");
    let mut failures = Vec::new();
    let mut n = 0;
    let mut reviewed = 0;
    for case in load_all().into_iter().filter(|c| c.api == "parse_document") {
        n += 1;
        reviewed += usize::from(booktabs::for_case(&case.id).is_some());
        if let Some(d) = check(&case, &case.out, &expectations) {
            failures.push(format!("{} {:?}: {d}", case.id, case.tests().first()));
        }
    }
    let text = std::fs::read_to_string(root().join("parse.jsonl")).expect("parse.jsonl");
    for line in text.lines() {
        n += 1;
        let row = json::parse(line).unwrap();
        let case = load(row.get("case").and_then(Value::as_str).unwrap());
        reviewed += usize::from(booktabs::for_case(&case.id).is_some());
        if let Some(d) = check(&case, &row, &expectations) {
            failures.push(format!("{} {:?}: {d}", case.id, case.tests().first()));
        }
    }
    eprintln!(
        "compared {n} parse paths: {} direct, {reviewed} with reviewed booktabs normalization",
        n - reviewed
    );
    assert_eq!(n, 671);
    assert!(
        failures.is_empty(),
        "{} of {n} cases differ:\n{}",
        failures.len(),
        failures
            .iter()
            .take(30)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
