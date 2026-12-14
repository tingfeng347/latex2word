//! Construct expected values from frozen inputs only. No actual conversion
//! output is passed to this module. See the crate README for provenance.
use crate::root;
use std::collections::BTreeMap;
use tex2word_ir::json::{self, Value};

pub struct Expectations(BTreeMap<String, Value>);

impl Expectations {
    pub fn load(stage: &str) -> Self {
        if std::env::var_os("T2W_GOLDEN_REFERENCE").is_some() {
            return Self(BTreeMap::new());
        }
        assert!(
            std::env::var_os("T2W_GOLDEN_UPDATE").is_none(),
            "refusing to write fork expectations into reference captures"
        );
        let path = root()
            .parent()
            .unwrap()
            .join("tests/fork")
            .join(format!("{stage}.json"));
        let Value::Object(entries) = json::parse(&std::fs::read_to_string(path).unwrap()).unwrap()
        else {
            panic!("expected case records")
        };
        eprintln!("{stage}: {} pinned fork records", entries.len());
        Self(entries.into_iter().collect())
    }

    /// Apply sparse, typed paths to the capture. Unlisted values stay intact.
    pub fn apply(&self, id: &str, expected: &mut Value) {
        if let Some(edits) = self.0.get(id) {
            for edit in edits.as_array().unwrap() {
                let fields = edit.as_array().unwrap();
                let path = fields[0].as_array().unwrap();
                apply(expected, path, &fields[1..]);
            }
        }
    }

    pub fn function(&self, number: usize, row: &mut Value) {
        let Some(change) = self.0.get(&number.to_string()) else {
            return;
        };
        let original = row.get("out").unwrap().as_str().unwrap();
        let expected = match change {
            Value::Array(indices) => remove_normal_text(original, indices),
            Value::Object(_) => json::dumps(change, Default::default()),
            Value::Str(action) if action == "verbatim" => {
                assert_eq!(row.get("f").unwrap().as_str(), Some("expand_macros"));
                row.get("in").unwrap().as_str().unwrap().to_owned()
            }
            _ => panic!("unknown function change {number}"),
        };
        apply(row, &[Value::Str("out".into())], &[Value::Str(expected)]);
    }
}

fn index(value: &Value) -> usize {
    usize::try_from(value.as_i64().unwrap()).unwrap()
}

fn apply(target: &mut Value, path: &[Value], args: &[Value]) {
    match (path.split_first(), target) {
        (Some((Value::Str(key), rest)), Value::Object(pairs)) => {
            let pos = pairs.iter().position(|(name, _)| name == key);
            match (rest, args, pos) {
                ([], [], Some(i)) => {
                    pairs.remove(i);
                }
                ([], [v], None) => pairs.push((key.clone(), v.clone())),
                (_, _, Some(i)) => apply(&mut pairs[i].1, rest, args),
                _ => panic!("missing object key {key}"),
            }
        }
        (Some((i, rest)), Value::Array(items)) => apply(&mut items[index(i)], rest, args),
        (None, value) => match args {
            [new] => *value = new.clone(),
            [start, end, Value::Array(replacement)] => {
                let Value::Array(items) = value else {
                    panic!("expected list at {path:?}")
                };
                items.splice(index(start)..index(end), replacement.clone());
            }
            _ => panic!("invalid change {args:?}"),
        },
        _ => panic!("invalid path {path:?}"),
    }
}

fn remove_normal_text(original: &str, indices: &[Value]) -> String {
    const NOR: &str = "<m:rPr><m:nor/></m:rPr>";
    let mut parts = original.split(NOR);
    let mut result = parts.next().unwrap().to_owned();
    let mut selected = indices.iter().map(index).peekable();
    for (n, part) in parts.enumerate() {
        if selected.next_if_eq(&n).is_none() {
            result.push_str(NOR);
        }
        result.push_str(part);
    }
    assert!(
        selected.next().is_none(),
        "relation run index out of bounds"
    );
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{json_diff, sha256_hex};

    #[test]
    fn input_and_reference_files_are_pinned() {
        let mut names: Vec<_> = ["fn.jsonl", "parse.jsonl", "reverse.jsonl"]
            .map(str::to_owned)
            .into();
        let mut cases = Vec::new();
        for dir in std::fs::read_dir(root().join("cases")).unwrap() {
            let id = dir.unwrap().file_name().into_string().unwrap();
            for name in ["case.json", "out.json"] {
                cases.push(format!("cases/{id}/{name}"));
            }
        }
        cases.sort();
        names.extend(cases);
        let mut manifest = Vec::new();
        for name in names {
            let hash = sha256_hex(&std::fs::read(root().join(&name)).unwrap());
            manifest.extend(name.as_bytes());
            manifest.push(0);
            manifest.extend(hash.as_bytes());
        }
        assert_eq!(
            sha256_hex(&manifest),
            include_str!("../tests/fork/capture.sha256").trim()
        );
    }

    #[test]
    fn nonselected_runs_and_unlisted_content_still_matter() {
        let nor = "<m:rPr><m:nor/></m:rPr>";
        assert_eq!(
            remove_normal_text(&format!("{nor}a{nor}="), &[Value::Int(1)]),
            format!("{nor}a=")
        );
        let mut expected = json::parse(r#"{"blocks":[{"text":"keep","align":"top"}]}"#).unwrap();
        let path = json::parse(r#"["blocks",0,"align"]"#).unwrap();
        apply(
            &mut expected,
            path.as_array().unwrap(),
            &[Value::Str("center".into())],
        );
        let damaged = json::parse(r#"{"blocks":[{"text":"gone","align":"center"}]}"#).unwrap();
        assert!(json_diff(&expected, &damaged, "ir")
            .unwrap()
            .contains("/text"));
    }
}
