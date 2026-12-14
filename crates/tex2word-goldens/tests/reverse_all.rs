//! The reverse path on every recorded conversion (`reverse.jsonl`): the
//! `read_docx` IR, `to_latex` with and without reconciliation, and the
//! foreign-document path, against Python's digests.
//! The DOCX digest alone reverses exact reviewed booktabs edits; all reverse
//! operations still exercise the actual repaired document.

#[path = "support/booktabs.rs"]
mod booktabs;

use std::collections::{BTreeMap, BTreeSet};
use tex2word::convert_source;
use tex2word_goldens::fork::Expectations;
use tex2word_goldens::{convert_options, load, materialize, root, sha256_hex, Case};
use tex2word_ir::json::{self, DumpOptions, Value};
use tex2word_ir::ToJson;
use tex2word_ooxml::zip::{write, Archive};

const INSERTED: &[u8] = b"<w:p><w:r><w:t>Inserted paragraph.</w:t></w:r></w:p>";

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    hay.get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|i| i + from)
}

fn replace_all(hay: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(hay.len());
    let mut i = 0;
    while let Some(k) = find(hay, from, i) {
        out.extend_from_slice(&hay[i..k]);
        out.extend_from_slice(to);
        i = k + from.len();
    }
    out.extend_from_slice(&hay[i..]);
    out
}

/// The deterministic Word-side edits of `gen_reverse_goldens.py`.
fn edits(xml: &[u8]) -> Vec<(&'static str, Vec<u8>)> {
    let mut out = vec![("prose", replace_all(xml, b" the ", b" teh "))];
    if let Some(start) = find(xml, b"<w:p>", 0) {
        if let Some(end) = find(xml, b"</w:p>", start) {
            out.push(("delete", [&xml[..start], &xml[end + 6..]].concat()));
            out.push((
                "insert",
                [&xml[..end + 6], INSERTED, &xml[end + 6..]].concat(),
            ));
        }
    }
    out
}

fn digest(s: &str) -> Value {
    Value::Str(sha256_hex(s.as_bytes()))
}

fn error(type_name: &str) -> Value {
    Value::Object(vec![("error".into(), Value::Str(type_name.into()))])
}

#[derive(Default)]
struct Failures {
    entries: Vec<String>,
    cases: BTreeSet<String>,
    stages: BTreeMap<String, usize>,
}

impl Failures {
    fn record(&mut self, case: &Case, stage: &str, detail: impl std::fmt::Display) {
        self.cases.insert(case.id.clone());
        *self.stages.entry(stage.to_string()).or_default() += 1;
        self.entries.push(format!(
            "case={} stage={stage} tests={:?}: {detail}",
            case.id,
            case.tests()
        ));
    }
}

#[test]
fn reverse_path_matches_baseline() {
    // goldens recorded with the Python core install (no TeX / rasteriser)
    std::env::set_var("TEX2WORD_NO_EXTERNAL_TOOLS", "1");
    std::env::set_var("SOURCE_DATE_EPOCH", "1767312000");
    let update = std::env::var_os("T2W_GOLDEN_UPDATE").is_some();
    let text = std::fs::read_to_string(root().join("reverse.jsonl")).unwrap();
    let expectations = Expectations::load("reverse_all");
    let mut failures = Failures::default();
    let mut out_lines = Vec::new();
    let mut n = 0;
    let mut converted = 0;
    let mut compared = 0;
    let mut stage_checks = 0;
    let mut reviewed = 0;
    let mut n_updated = 0;
    for line in text.lines() {
        n += 1;
        let mut row = json::parse(line).unwrap();
        let case = load(row.get("case").and_then(Value::as_str).unwrap());
        if case
            .tests()
            .iter()
            .any(|t| t.starts_with("tests/test_reproducible.py"))
        {
            std::env::set_var("SOURCE_DATE_EPOCH", "1700000000");
        } else {
            std::env::set_var("SOURCE_DATE_EPOCH", "1767312000");
        }
        expectations.apply(&case.id, &mut row);
        let source = case.arg("source").and_then(Value::as_str).unwrap();
        let m = materialize(&case);
        let docx = match convert_source(source, &m.base_dir, &convert_options(&case, &m)) {
            Ok(result) => result.docx,
            Err(error) => {
                failures.record(&case, "convert", error);
                out_lines.push(line.to_string());
                continue;
            }
        };
        converted += 1;
        let archive = match Archive::new(&docx) {
            Ok(archive) => archive,
            Err(error) => {
                failures.record(&case, "archive", error);
                out_lines.push(line.to_string());
                continue;
            }
        };
        let parts = archive
            .names()
            .iter()
            .map(|name| {
                archive
                    .read(name)
                    .map(|data| (name.to_string(), data))
                    .map_err(|error| format!("{name}: {error}"))
            })
            .collect::<Result<Vec<_>, _>>();
        let parts = match parts {
            Ok(parts) => parts,
            Err(error) => {
                failures.record(&case, "archive_part", error);
                out_lines.push(line.to_string());
                continue;
            }
        };
        let comparable_docx = if let Some(spec) = booktabs::for_case(&case.id) {
            reviewed += 1;
            let normalized = parts
                .iter()
                .map(|(name, data)| {
                    booktabs::part(&spec, case.out.get("ir").unwrap(), name, data)
                        .map(|data| (name.clone(), data))
                })
                .collect::<Result<Vec<_>, _>>();
            match normalized {
                Ok(parts) => Some(write(&parts)),
                Err(error) => {
                    failures.record(&case, "booktabs", error);
                    None
                }
            }
        } else {
            Some(docx.clone())
        };

        let canon = DumpOptions {
            ensure_ascii: false,
            indent: None,
            sort_keys: true,
            compact: false,
        };
        let read = tex2word_frontend::docx_reader::read_docx(&docx, None);
        let got_read = match &read {
            Ok(d) => digest(&json::dumps(&d.to_json(), canon)),
            Err(e) => error(&e.type_name),
        };
        let got_foreign = match &read {
            Ok(d) => match tex2word_latex::write_latex(d) {
                Ok(t) => digest(&t),
                Err(_) => error("KeyError"),
            },
            Err(e) => error(&e.type_name),
        };
        let latex = |reconcile: bool| match tex2word::roundtrip::to_latex(&docx, reconcile) {
            Ok(Some(t)) => digest(&t),
            Ok(None) => Value::Null,
            Err(e) => error(&e.0),
        };
        let mut checks = vec![
            ("read", got_read),
            ("foreign", got_foreign),
            ("latex", latex(true)),
            ("latex_raw", latex(false)),
        ];
        if let Some(docx) = comparable_docx {
            checks.insert(0, ("docx", Value::Str(sha256_hex(&docx))));
        }
        let xml = parts
            .iter()
            .find(|(n, _)| n == "word/document.xml")
            .map(|(_, xml)| xml);
        let mut edited_checks = Vec::new();
        if xml.is_none() {
            failures.record(&case, "edit_xml", "word/document.xml is missing");
        }
        for (kind, new_xml) in xml.map(|xml| edits(xml)).unwrap_or_default() {
            let members: Vec<(String, Vec<u8>)> = parts
                .iter()
                .map(|(n, b)| {
                    (
                        n.clone(),
                        if n == "word/document.xml" {
                            new_xml.clone()
                        } else {
                            b.clone()
                        },
                    )
                })
                .collect();
            let edited = write(&members);
            let got = match tex2word::roundtrip::to_latex(&edited, true) {
                Ok(Some(t)) => digest(&t),
                Ok(None) => Value::Null,
                Err(e) => error(&e.0),
            };
            edited_checks.push((format!("edit_{kind}"), got));
        }
        let checks: Vec<(String, Value)> = checks
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .chain(edited_checks)
            .collect();
        for (stage, _) in row.as_object().unwrap() {
            if stage != "case" && !checks.iter().any(|(key, _)| key == stage) {
                failures.record(&case, stage, "expected stage did not run");
            }
        }
        let mut row_updated = false;
        for (key, got) in checks {
            stage_checks += 1;
            let Some(want) = row.get(&key) else {
                failures.record(&case, &key, "missing expected stage value");
                continue;
            };
            if &got != want {
                if update {
                    if let Value::Object(pairs) = &mut row {
                        for (k, v) in pairs.iter_mut() {
                            if *k == key {
                                *v = got.clone();
                            }
                        }
                    }
                    row_updated = true;
                } else {
                    let read_error = if matches!(key.as_str(), "read" | "foreign") {
                        read.as_ref()
                            .err()
                            .map(|error| format!("; read error: {error}"))
                            .unwrap_or_default()
                    } else {
                        String::new()
                    };
                    failures.record(
                        &case,
                        &key,
                        format!("want {want:?}, got {got:?}{read_error}"),
                    );
                }
            }
        }
        if row_updated {
            n_updated += 1;
        }
        out_lines.push(json::dumps(&row, Default::default()));
        compared += 1;
    }
    std::env::set_var("SOURCE_DATE_EPOCH", "1767312000");
    eprintln!(
        "visited {n} reverse cases: {converted} converted, {compared} reached reverse comparisons, {stage_checks} stage checks; {} direct DOCX digest candidates, {reviewed} with reviewed booktabs normalization",
        converted - reviewed
    );
    eprintln!(
        "reverse failures: {} of {n} cases; {} failing stages/errors; by stage {:?}",
        failures.cases.len(),
        failures.entries.len(),
        failures.stages
    );
    assert_eq!(n, 496);
    assert!(
        failures.entries.is_empty(),
        "{} cases have {} failing stages/errors:\n{}",
        failures.cases.len(),
        failures.entries.len(),
        failures.entries.join("\n")
    );
    if update && n_updated > 0 {
        std::fs::write(root().join("reverse.jsonl"), out_lines.join("\n") + "\n").unwrap();
        eprintln!("updated {n_updated} reverse.jsonl rows");
    }
}
