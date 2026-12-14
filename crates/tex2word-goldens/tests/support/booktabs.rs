//! Reviewed deviations from the captured table-rule behavior. These helpers
//! reverse only the exact listed edits before the original strict comparison;
//! the maintained baseline and every unrelated byte remain authoritative.

use tex2word_ir::json::{self, DumpOptions, Value};

pub fn for_case(id: &str) -> Option<Value> {
    json::parse(include_str!("../booktabs_deviations.json"))
        .expect("reviewed booktabs deviations")
        .get(id)
        .cloned()
}

fn at_mut<'a>(value: &'a mut Value, path: &[&str]) -> Result<&'a mut Value, String> {
    let Some((head, tail)) = path.split_first() else {
        return Ok(value);
    };
    let child = match value {
        Value::Object(pairs) => pairs.iter_mut().find(|(k, _)| k == head).map(|(_, v)| v),
        Value::Array(values) => head.parse::<usize>().ok().and_then(|i| values.get_mut(i)),
        _ => None,
    }
    .ok_or_else(|| format!("missing approved path component {head}"))?;
    at_mut(child, tail)
}

pub fn ir(spec: &Value, want: &Value, got: &Value) -> Result<Value, String> {
    let mut normalized = got.clone();
    let mut original = want.clone();
    for path in spec.get("ir_paths").and_then(Value::as_array).unwrap() {
        let path = path.as_str().unwrap();
        let parts: Vec<_> = path.split('/').collect();
        if parts.len() != 5
            || parts[0] != "blocks"
            || parts[2] != "rows"
            || !matches!(parts[4], "rule_above" | "rule_below")
        {
            return Err(format!("unapproved rule-path shape: {path}"));
        }
        // Three fixtures now have a leading, body-owned abstract. Keep the
        // capture path and the shifted table path separately constrained.
        let mut actual = parts.clone();
        if spec.get("leading_abstract").and_then(Value::as_bool) == Some(true) {
            if parts[1] != "10"
                || at_mut(&mut normalized, &["blocks", "0", "@type"])?.as_str()
                    != Some("AbstractSection")
            {
                return Err(format!("{path}: expected a leading body abstract"));
            }
            actual[1] = "11";
        }
        for (value, location) in [(&mut original, &parts), (&mut normalized, &actual)] {
            let table = at_mut(value, &location[..2])?;
            if table.get("@type").and_then(Value::as_str) != Some("Table")
                || table.get("booktabs").and_then(Value::as_bool) != Some(true)
            {
                return Err(format!("{path}: expected a booktabs Table"));
            }
        }
        if at_mut(&mut original, &parts)?.as_bool() != Some(false)
            || at_mut(&mut normalized, &actual)?.as_bool() != Some(true)
        {
            return Err(format!("{path}: only reviewed false -> true is permitted"));
        }
        *at_mut(&mut normalized, &actual)? = Value::Bool(false);
    }
    Ok(normalized)
}

pub fn part(spec: &Value, want_ir: &Value, name: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    match name {
        "word/tex2word/manifest.json" => {
            let mut payload = json::parse(std::str::from_utf8(data).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            let options = DumpOptions {
                ensure_ascii: false,
                indent: Some(2),
                sort_keys: true,
                compact: false,
            };
            if json::dumps(&payload, options).as_bytes() != data {
                return Err("unexpected manifest serialization".into());
            }
            let normalized = ir(
                spec,
                want_ir,
                payload.get("ir").ok_or("manifest has no IR")?,
            )?;
            *at_mut(&mut payload, &["ir"])? = normalized;
            Ok(json::dumps(&payload, options).into_bytes())
        }
        "word/document.xml" => {
            // Raw spans are intentional: parsing/reserializing changes explicit
            // empty text tags in code listings and weakens the byte comparison.
            let mut xml = std::str::from_utf8(data)
                .map_err(|e| e.to_string())?
                .to_string();
            for table in spec
                .get("xml_tables")
                .and_then(Value::as_array)
                .unwrap()
                .iter()
                .rev()
            {
                xml = patch_element(&xml, "w:tbl", index(table, "index")?, |t| {
                    undo_table(t, table)
                })?;
            }
            Ok(xml.into_bytes())
        }
        _ => Ok(data.to_vec()),
    }
}

fn index(value: &Value, key: &str) -> Result<usize, String> {
    value
        .get(key)
        .and_then(Value::as_i64)
        .and_then(|v| usize::try_from(v).ok())
        .ok_or_else(|| format!("missing nonnegative index {key}"))
}

fn cells(rule: &Value, side: &str) -> Vec<usize> {
    rule.get(&format!("{side}_cells"))
        .and_then(Value::as_array)
        .unwrap_or(&[])
        .iter()
        .map(|v| usize::try_from(v.as_i64().unwrap()).unwrap())
        .collect()
}

fn undo_table(xml: &str, spec: &Value) -> Result<String, String> {
    let mut xml = xml.to_string();
    for rule in spec
        .get("row_rules")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .rev()
    {
        xml = patch_element(&xml, "w:tr", index(rule, "row")?, |r| {
            let mut row = r.to_string();
            let mut indices = cells(rule, "top");
            indices.extend(cells(rule, "bottom"));
            indices.sort_unstable();
            indices.dedup();
            for ci in indices.into_iter().rev() {
                row = patch_element(&row, "w:tc", ci, |cell| {
                    patch_element(cell, "w:tcPr", 0, |properties| {
                        let properties = patch_element(properties, "w:tcBorders", 0, |borders| {
                            let mut borders = borders.to_string();
                            for (side, size) in [("top", "8"), ("bottom", "6")] {
                                if cells(rule, side).contains(&ci) {
                                    let expected = format!(
                                        "<w:{side} w:val=\"single\" w:sz=\"{size}\" w:space=\"0\" w:color=\"auto\"/>"
                                    );
                                    borders = replace_once(&borders, &expected, "")?;
                                }
                            }
                            Ok(if borders == "<w:tcBorders></w:tcBorders>" {
                                String::new()
                            } else {
                                borders
                            })
                        })?;
                        Ok(if properties == "<w:tcPr></w:tcPr>" {
                            "<w:tcPr/>".into()
                        } else {
                            properties
                        })
                    })
                })?;
            }
            Ok(row)
        })?;
    }
    patch_element(&xml, "w:tblPr", 0, |properties| {
        let nil = table_borders(r#"w:val="nil""#);
        let grid = table_borders(r#"w:val="single" w:sz="4" w:color="auto""#);
        replace_once(properties, &nil, &grid)
    })
}

fn table_borders(attributes: &str) -> String {
    use std::fmt::Write;
    let mut xml = String::from("<w:tblBorders>");
    for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        write!(xml, "<w:{side} {attributes}/>").expect("writing to String is infallible");
    }
    xml.push_str("</w:tblBorders>");
    xml
}

fn replace_once(text: &str, old: &str, new: &str) -> Result<String, String> {
    if text.matches(old).count() != 1 {
        return Err(format!("expected exactly one approved XML fragment: {old}"));
    }
    Ok(text.replacen(old, new, 1))
}

// The captured writer emits these container tags without attributes. Other
// spellings fail closed; this is not a general XML normalizer.
fn patch_element(
    text: &str,
    tag: &str,
    index: usize,
    f: impl FnOnce(&str) -> Result<String, String>,
) -> Result<String, String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut stack = Vec::new();
    let mut spans = Vec::new();
    let mut pos = 0;
    loop {
        let a = text[pos..].find(&open).map(|n| n + pos);
        let b = text[pos..].find(&close).map(|n| n + pos);
        match (a, b) {
            (None, None) => break,
            (Some(a), b) if b.is_none_or(|b| a < b) => {
                stack.push(a);
                pos = a + open.len();
            }
            (_, Some(b)) => {
                spans.push((
                    stack.pop().ok_or("unbalanced approved XML container")?,
                    b + close.len(),
                ));
                pos = b + close.len();
            }
            _ => unreachable!(),
        }
    }
    if !stack.is_empty() {
        return Err(format!("unclosed {tag}"));
    }
    spans.sort_unstable();
    let &(a, b) = spans
        .get(index)
        .ok_or_else(|| format!("missing {tag}[{index}]"))?;
    Ok(format!("{}{}{}", &text[..a], f(&text[a..b])?, &text[b..]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tex2word_goldens::{json_diff, load};

    #[test]
    fn only_listed_true_rules_are_normalized() {
        let case = load("3af375bc26387a44");
        let spec = for_case(&case.id).unwrap();
        let want = case.out.get("ir").unwrap();
        let mut got = want.clone();
        for p in spec.get("ir_paths").unwrap().as_array().unwrap() {
            *at_mut(
                &mut got,
                &p.as_str().unwrap().split('/').collect::<Vec<_>>(),
            )
            .unwrap() = Value::Bool(true);
        }
        assert!(json_diff(want, &ir(&spec, want, &got).unwrap(), "ir").is_none());
        let mut changed_text = got.clone();
        *at_mut(
            &mut changed_text,
            &[
                "blocks", "1", "rows", "1", "cells", "0", "blocks", "0", "inlines", "0", "value",
            ],
        )
        .unwrap() = Value::Str("unrelated content change".into());
        assert!(json_diff(want, &ir(&spec, want, &changed_text).unwrap(), "ir").is_some());
        assert!(
            ir(&spec, want, want).is_err(),
            "a reverted repair must fail"
        );
        *at_mut(&mut got, &["blocks", "1", "rows", "1", "rule_above"]).unwrap() = Value::Bool(true);
        assert!(json_diff(want, &ir(&spec, want, &got).unwrap(), "ir").is_some());
        *at_mut(&mut got, &["blocks", "1", "booktabs"]).unwrap() = Value::Bool(false);
        assert!(ir(&spec, want, &got).is_err());
        assert!(for_case("unreviewed").is_none());
    }

    #[test]
    fn xml_normalization_preserves_other_bytes_and_rejects_other_border_values() {
        let spec = json::parse(r#"{"row_rules":[{"row":0,"top_cells":[0]}]}"#).unwrap();
        let sides = ["top", "left", "bottom", "right", "insideH", "insideV"];
        let nil = sides.map(|s| format!(r#"<w:{s} w:val="nil"/>"#)).concat();
        let grid = sides
            .map(|s| format!(r#"<w:{s} w:val="single" w:sz="4" w:color="auto"/>"#))
            .concat();
        let body = "<w:p><w:r><w:t></w:t><w:t>keep</w:t></w:r></w:p>";
        let got = format!(
            "<w:tbl><w:tblPr><w:tblBorders>{nil}</w:tblBorders></w:tblPr><w:tr><w:tc><w:tcPr><w:tcBorders><w:top w:val=\"single\" w:sz=\"8\" w:space=\"0\" w:color=\"auto\"/></w:tcBorders></w:tcPr>{body}</w:tc></w:tr></w:tbl>"
        );
        let want = format!(
            "<w:tbl><w:tblPr><w:tblBorders>{grid}</w:tblBorders></w:tblPr><w:tr><w:tc><w:tcPr/>{body}</w:tc></w:tr></w:tbl>"
        );
        assert_eq!(undo_table(&got, &spec).unwrap(), want);
        assert!(undo_table(&got.replace("w:sz=\"8\"", "w:sz=\"9\""), &spec).is_err());
        assert_ne!(
            undo_table(&got.replace(">keep<", ">changed<"), &spec).unwrap(),
            want
        );
    }

    #[test]
    fn manifest_normalization_rejects_unreviewed_formatting() {
        let case = load("3af375bc26387a44");
        let spec = for_case(&case.id).unwrap();
        let want = case.out.get("ir").unwrap();
        let mut got = want.clone();
        for path in spec.get("ir_paths").unwrap().as_array().unwrap() {
            *at_mut(
                &mut got,
                &path.as_str().unwrap().split('/').collect::<Vec<_>>(),
            )
            .unwrap() = Value::Bool(true);
        }
        let payload = Value::Object(vec![("ir".into(), got)]);
        let canonical = json::dumps(
            &payload,
            DumpOptions {
                ensure_ascii: false,
                indent: Some(2),
                sort_keys: true,
                compact: false,
            },
        );
        let normalized = part(
            &spec,
            want,
            "word/tex2word/manifest.json",
            canonical.as_bytes(),
        )
        .unwrap();
        let normalized = json::parse(std::str::from_utf8(&normalized).unwrap()).unwrap();
        assert!(json_diff(want, normalized.get("ir").unwrap(), "ir").is_none());
        assert!(part(
            &spec,
            want,
            "word/tex2word/manifest.json",
            format!("{canonical} ").as_bytes(),
        )
        .is_err());
    }
}
