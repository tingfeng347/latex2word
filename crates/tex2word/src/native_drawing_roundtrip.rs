//! Generation-bound readback of native TikZ path/text groups.
//!
//! The SDT owner is assigned while the actual writer output and IR are both
//! present. The manifest stores that owner's original drawing, not a guess
//! based on captions or visible labels. Shape IDs may be rewritten by Word.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use tex2word_ir::json::{self, DumpOptions, Value};
use tex2word_ir::{Document, FromJson, Inline, ToJson};
use tex2word_ooxml::native_controls::NATIVE_FIGURE_PREFIX as OWNER;
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::{el, qn, serialize, Element};
use tex2word_ooxml::zip::Archive;

const WPG: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingGroup";
const WPS: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";
const FIELD: &str = "native_drawings";
const EMU_BP: f64 = 12700.0;

fn err(message: impl AsRef<str>) -> String {
    format!(
        "native drawing content could not be reconciled: {}",
        message.as_ref()
    )
}

fn figure_tag(node: &Element) -> bool {
    node.is(&qn("w:sdt"))
        && node
            .find(&qn("w:sdtPr"))
            .and_then(|p| p.find(&qn("w:tag")))
            .and_then(|t| t.get(&qn("w:val")))
            .is_some_and(|tag| matches!(tag, "tex2word:figure" | "tex2word:figure:1:spanning"))
}

fn native_drawings(node: &Element) -> Vec<&Element> {
    node.iter(Some(&qn("w:drawing")))
        .into_iter()
        .filter(|drawing| !drawing.iter(Some(&format!("{{{WPG}}}wgp"))).is_empty())
        .collect()
}

// Nested Figures own their drawings, separately from the outer Figure.
fn owned_drawings(node: &Element) -> Vec<&Element> {
    fn visit<'a>(node: &'a Element, root: bool, out: &mut Vec<&'a Element>) {
        if !root && figure_tag(node) {
            return;
        }
        if node.is(&qn("w:drawing")) {
            if !native_drawings(node).is_empty() {
                out.push(node);
            }
            return;
        }
        for child in &node.children {
            visit(child, false, out);
        }
    }
    let mut result = Vec::new();
    visit(node, true, &mut result);
    result
}

fn walk_json(value: &mut Value, path: &str, f: &mut impl FnMut(&mut Value, &str)) {
    f(value, path);
    match value {
        Value::Object(fields) => {
            for (key, child) in fields {
                let key = key.replace('~', "~0").replace('/', "~1");
                walk_json(child, &format!("{path}/{key}"), f);
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter_mut().enumerate() {
                walk_json(child, &format!("{path}/{index}"), f);
            }
        }
        _ => {}
    }
}

/// Assign source paths before writer scheduling, including nested containers.
/// A later table/float reorder carries this owner with the actual Figure.
pub(crate) fn assign_source_owners(document: &mut Document) -> Result<(), String> {
    let equation_bare = crate::roundtrip::equation_bare_ref_indices(document);
    let mut value = document.to_json();
    walk_json(&mut value, "", &mut |node, path| {
        if node.get("@type").and_then(Value::as_str) != Some("Figure") {
            return;
        }
        let source = node.get("source").and_then(Value::as_str).unwrap_or("");
        let owner = (!source.is_empty()).then(|| format!("{OWNER}{path}"));
        if let Value::Object(fields) = node {
            fields.retain(|(key, _)| key != "roundtrip_owner");
            if let Some(owner) = owner {
                fields.push(("roundtrip_owner".into(), Value::Str(owner)));
            }
        }
    });
    *document = Document::from_json(&value).map_err(|e| err(e.to_string()))?;
    crate::roundtrip::restore_equation_bare_refs(document, &equation_bare)?;
    Ok(())
}

fn source_inventory(document: &Document) -> Result<BTreeMap<String, String>, String> {
    let mut result = BTreeMap::new();
    let mut invalid = false;
    walk_json(&mut document.to_json(), "", &mut |node, path| {
        if node.get("@type").and_then(Value::as_str) != Some("Figure") {
            return;
        }
        if let Some(owner) = node.get("roundtrip_owner").and_then(Value::as_str) {
            let source = node.get("source").and_then(Value::as_str).unwrap_or("");
            if owner != format!("{OWNER}{path}")
                || source.is_empty()
                || result
                    .insert(owner.to_string(), source.to_string())
                    .is_some()
            {
                invalid = true;
            }
        }
    });
    if invalid {
        return Err(err(
            "source owners are duplicated or do not match their assigned paths",
        ));
    }
    Ok(result)
}

/// Bind each actual writer-owned drawing to its exact source and source body.
pub(crate) fn bind_manifest(
    document: &mut Document,
    document_xml: &mut Vec<u8>,
) -> Result<Vec<u8>, String> {
    let equation_bare = crate::roundtrip::equation_bare_ref_indices(document);
    let mut root = fromstring(document_xml).map_err(|e| err(e.to_string()))?;
    let had_assigned_owners = root
        .iter(Some(&qn("w:sdt")))
        .iter()
        .any(|node| alias(node).is_some_and(|owner| owner.starts_with(OWNER)));
    let sources = source_inventory(document)?;
    let mut bindings = Vec::new();
    let mut seen = BTreeSet::new();
    fn visit(
        node: &mut Element,
        sources: &BTreeMap<String, String>,
        seen: &mut BTreeSet<String>,
        bindings: &mut Vec<Value>,
    ) -> Result<(), String> {
        if figure_tag(node) {
            let drawings = owned_drawings(node);
            if !drawings.is_empty() {
                let owner = alias(node)
                    .ok_or_else(|| {
                        err("writer emitted a native drawing without its assigned source owner")
                    })?
                    .to_string();
                let source = sources.get(&owner).ok_or_else(|| {
                    err("writer source owner is not in the assigned source inventory")
                })?;
                if !seen.insert(owner.clone()) {
                    return Err(err("writer duplicated a source owner"));
                }
                let baseline: Result<Vec<_>, _> = drawings
                    .iter()
                    .map(|drawing| {
                        serialize(drawing)
                            .map(|xml| Value::Str(String::from_utf8(xml).unwrap()))
                            .map_err(|e| err(e.to_string()))
                    })
                    .collect();
                let body = source_body_ranges(source)?;
                bindings.push(Value::Object(vec![
                    ("owner".into(), Value::Str(owner)),
                    ("source".into(), Value::Str(source.clone())),
                    (
                        "body_ranges".into(),
                        Value::Array(
                            body.into_iter()
                                .map(|range| {
                                    Value::Array(vec![
                                        Value::Int(range.start as i64),
                                        Value::Int(range.end as i64),
                                    ])
                                })
                                .collect(),
                        ),
                    ),
                    ("drawings".into(), Value::Array(baseline?)),
                ]));
            } else if alias(node).is_some_and(|owner| owner.starts_with(OWNER)) {
                node.find_mut(&qn("w:sdtPr"))
                    .unwrap()
                    .children
                    .retain(|child| !child.is(&qn("w:alias")));
            }
        }
        for child in &mut node.children {
            visit(child, sources, seen, bindings)?;
        }
        Ok(())
    }
    visit(&mut root, &sources, &mut seen, &mut bindings)?;
    let count: usize = bindings
        .iter()
        .map(|binding| binding.get("drawings").unwrap().as_array().unwrap().len())
        .sum();
    if count != native_drawings(&root).len() {
        return Err(err(
            "a generated native drawing lies outside a uniquely assigned source owner",
        ));
    }
    let mut cleaned = document.to_json();
    walk_json(&mut cleaned, "", &mut |node, _| {
        if node.get("@type").and_then(Value::as_str) != Some("Figure") {
            return;
        }
        let keep = node
            .get("roundtrip_owner")
            .and_then(Value::as_str)
            .is_some_and(|owner| seen.contains(owner));
        if !keep {
            if let Value::Object(fields) = node {
                fields.retain(|(key, _)| key != "roundtrip_owner");
            }
        }
    });
    *document = Document::from_json(&cleaned).map_err(|e| err(e.to_string()))?;
    crate::roundtrip::restore_equation_bare_refs(document, &equation_bare)?;
    let original = crate::roundtrip::build_manifest(document);
    if bindings.is_empty() {
        if had_assigned_owners {
            *document_xml = serialize(&root).map_err(|e| err(e.to_string()))?;
        }
        return Ok(original);
    }
    let mut payload = json::parse(std::str::from_utf8(&original).map_err(|e| err(e.to_string()))?)
        .map_err(|e| err(e.to_string()))?;
    if let Value::Object(fields) = &mut payload {
        fields.push((
            FIELD.into(),
            Value::Object(vec![
                ("version".into(), Value::Int(2)),
                ("figures".into(), Value::Array(bindings)),
            ]),
        ));
    }
    *document_xml = serialize(&root).map_err(|e| err(e.to_string()))?;
    Ok(json::dumps(
        &payload,
        DumpOptions {
            ensure_ascii: false,
            indent: Some(2),
            sort_keys: true,
            compact: false,
        },
    )
    .into_bytes())
}

fn source_body_ranges(source: &str) -> Result<Vec<Range<usize>>, String> {
    fn trivia(s: &str, mut at: usize) -> usize {
        loop {
            while at < s.len() && s.as_bytes()[at].is_ascii_whitespace() {
                at += 1;
            }
            if s.as_bytes().get(at) == Some(&b'%') {
                at = s[at..].find('\n').map_or(s.len(), |n| at + n + 1);
            } else {
                return at;
            }
        }
    }
    fn group(s: &str, start: usize, open: u8, close: u8) -> Result<usize, String> {
        if s.as_bytes().get(start) != Some(&open) {
            return Err("native source body: missing native figure argument".into());
        }
        let mut at = start + 1;
        let mut depth = 1;
        while at < s.len() {
            match s.as_bytes()[at] {
                b'\\' => {
                    at += 1;
                    if at < s.len() {
                        at += s[at..].chars().next().unwrap().len_utf8();
                    }
                }
                b'%' => at = s[at..].find('\n').map_or(s.len(), |n| at + n + 1),
                c if c == open => {
                    depth += 1;
                    at += 1;
                }
                c if c == close => {
                    depth -= 1;
                    at += 1;
                    if depth == 0 {
                        return Ok(at);
                    }
                }
                _ => at += s[at..].chars().next().unwrap().len_utf8(),
            }
        }
        Err("native source body: unbalanced native figure argument".into())
    }
    let mut at = trivia(source, 0);
    let mut outer = None;
    for name in ["figure", "figure*"] {
        let begin = format!("\\begin{{{name}}}");
        if source[at..].starts_with(&begin) {
            outer = Some(name);
            at = trivia(source, at + begin.len());
            if source.as_bytes().get(at) == Some(&b'[') {
                at = group(source, at, b'[', b']')?;
            }
            break;
        }
    }
    let mut ranges = Vec::new();
    let mut segment_start = at;
    let mut braces = 0usize;
    let mut envs: Vec<(String, usize)> = Vec::new();
    while at < source.len() {
        let start = at;
        let c = source[at..].chars().next().unwrap();
        if c == '%' {
            at = source[at..].find('\n').map_or(source.len(), |n| at + n + 1);
        } else if c == '\\' {
            at += 1;
            let name_start = at;
            while at < source.len() && source.as_bytes()[at].is_ascii_alphabetic() {
                at += 1;
            }
            if at == name_start {
                if at < source.len() {
                    at += source[at..].chars().next().unwrap().len_utf8();
                }
            } else {
                let name = &source[name_start..at];
                if matches!(name, "verb" | "Verb" | "catcode") {
                    return Err("native source body: native figure composition cannot prove literal or catcode syntax".into());
                }
                if matches!(name, "begin" | "end") {
                    let arg = trivia(source, at);
                    let end = group(source, arg, b'{', b'}')?;
                    let env = &source[arg + 1..end - 1];
                    if env.contains(['{', '}', '\\', '%']) {
                        return Err("native source body: dynamic native figure environment".into());
                    }
                    if name == "end" && envs.is_empty() && braces == 0 && outer == Some(env) {
                        if trivia(source, end) != source.len() {
                            return Err(
                                "native source body: content after outer native figure".into()
                            );
                        }
                        ranges.push(segment_start..start);
                        return Ok(ranges);
                    }
                    if name == "begin" {
                        if matches!(
                            env,
                            "verbatim"
                                | "Verbatim"
                                | "lstlisting"
                                | "minted"
                                | "comment"
                                | "document"
                        ) {
                            return Err(
                                "native source body: unsupported native figure environment".into(),
                            );
                        }
                        envs.push((env.to_string(), braces));
                    } else if envs.pop().as_ref().map(|(n, b)| (n.as_str(), *b))
                        != Some((env, braces))
                    {
                        return Err(
                            "native source body: unbalanced native figure environment".into()
                        );
                    }
                    at = end;
                } else if braces == 0 && envs.is_empty() && matches!(name, "caption" | "label") {
                    if source.as_bytes().get(at) == Some(&b'*') {
                        at += 1;
                    }
                    at = trivia(source, at);
                    if source.as_bytes().get(at) == Some(&b'[') {
                        at = trivia(source, group(source, at, b'[', b']')?);
                    }
                    at = group(source, at, b'{', b'}')?;
                    ranges.push(segment_start..start);
                    segment_start = at;
                    continue;
                }
            }
        } else {
            if c == '{' {
                braces += 1;
            }
            if c == '}' {
                braces = braces
                    .checked_sub(1)
                    .ok_or("native source body: unbalanced native figure braces")?;
            }
            at += c.len_utf8();
        }
    }
    if outer.is_some() || braces != 0 || !envs.is_empty() {
        return Err("native source body: incomplete native figure body".into());
    }
    ranges.push(segment_start..source.len());
    Ok(ranges)
}

fn replace_body(source: &str, ranges: &[Range<usize>], picture: &str) -> Result<String, String> {
    fn has_program(source: &str) -> bool {
        source
            .lines()
            .any(|line| !line.split('%').next().unwrap_or("").trim().is_empty())
    }
    let significant: Vec<_> = ranges
        .iter()
        .filter(|range| has_program(&source[(*range).clone()]))
        .collect();
    if significant.len() != 1 {
        return Err(err("native source has interleaved float metadata; a unique drawing-body replacement cannot be proved"));
    }
    let range = significant[0];
    Ok(format!(
        "{}\n{picture}\n{}",
        &source[..range.start],
        &source[range.end..]
    ))
}

fn alias(node: &Element) -> Option<&str> {
    node.find(&qn("w:sdtPr"))?
        .find(&qn("w:alias"))?
        .get(&qn("w:val"))
}

/// Recover only drawings still bound to their generated owner. A missing,
/// duplicated, reordered, or unsupported edited owner is an explicit error.
pub(crate) fn reconcile(docx: &[u8], document: &mut Document) -> Result<(), String> {
    let all_parts = Archive::new(docx).map_err(err)?;
    for part in all_parts.names() {
        if part == "word/document.xml" || !part.starts_with("word/") || !part.ends_with(".xml") {
            continue;
        }
        let bytes = all_parts.read(part).map_err(err)?;
        if let Ok(root) = fromstring(&bytes) {
            if !native_drawings(&root).is_empty() {
                return Err(err(format!(
                    "native drawing in {part} has no supported main-document source owner"
                )));
            }
        }
    }
    let Some(payload) = crate::roundtrip::read_manifest(docx)? else {
        return Ok(());
    };
    let Some(metadata) = payload.get(FIELD) else {
        let archive = Archive::new(docx).map_err(err)?;
        let root = fromstring(&archive.read("word/document.xml").map_err(err)?)
            .map_err(|e| err(e.to_string()))?;
        if !native_drawings(&root).is_empty() {
            return Err(err("legacy native drawings have no generation-bound baseline; reconvert the source before reconciling edits"));
        }
        return Ok(());
    };
    if metadata.get("version").and_then(Value::as_i64) != Some(2) {
        return Err(err("unknown binding version; reconvert the source"));
    }
    let bindings = metadata
        .get("figures")
        .and_then(Value::as_array)
        .ok_or_else(|| err("missing figure bindings"))?;
    let archive = Archive::new(docx).map_err(err)?;
    let root = fromstring(&archive.read("word/document.xml").map_err(err)?)
        .map_err(|e| err(e.to_string()))?;
    let owners: Vec<_> = root
        .iter(Some(&qn("w:sdt")))
        .into_iter()
        .filter(|node| alias(node).is_some_and(|value| value.starts_with(OWNER)))
        .collect();
    if owners.len() != bindings.len() {
        return Err(err("generated owner was removed or duplicated"));
    }
    let total_drawings = bindings
        .iter()
        .map(|binding| {
            binding
                .get("drawings")
                .and_then(Value::as_array)
                .map_or(0, <[_]>::len)
        })
        .sum::<usize>();
    if native_drawings(&root).len() != total_drawings {
        return Err(err("native drawing inventory changed outside its owner"));
    }
    let mut replacements = Vec::new();
    let mut owner_keys = BTreeSet::new();
    for (binding, owner) in bindings.iter().zip(owners) {
        let key = binding
            .get("owner")
            .and_then(Value::as_str)
            .ok_or_else(|| err("missing source owner"))?;
        if alias(owner) != Some(key) || !owner_keys.insert(key) || !figure_tag(owner) {
            return Err(err("native owners were changed, duplicated, or reordered"));
        }
        let source = binding
            .get("source")
            .and_then(Value::as_str)
            .ok_or_else(|| err("missing bound source"))?;
        let baseline = binding
            .get("drawings")
            .and_then(Value::as_array)
            .ok_or_else(|| err("missing original native drawing"))?;
        let current = owned_drawings(owner);
        if current.len() != baseline.len() {
            return Err(err("an owned drawing was added or deleted"));
        }
        let mut changed = false;
        let mut pictures = Vec::new();
        for (old, new) in baseline.iter().zip(current) {
            let old = fromstring(
                old.as_str()
                    .ok_or_else(|| err("invalid original native drawing"))?
                    .as_bytes(),
            )
            .map_err(|e| err(e.to_string()))?;
            let old_tikz = match drawing_to_tikz(&old) {
                Ok(picture) => picture,
                Err(error) => {
                    if canonical(&old) == canonical(new) {
                        pictures.push(String::new());
                        continue;
                    }
                    return Err(error);
                }
            };
            if unsupported_signature(&old) != unsupported_signature(new) {
                return Err(err(
                    "a drawing property without a lossless LaTeX mapping changed",
                ));
            }
            let new_tikz = drawing_to_tikz(new)?;
            changed |= old_tikz != new_tikz;
            pictures.push(new_tikz);
        }
        if changed {
            if pictures.iter().any(String::is_empty) {
                return Err(err(
                    "edited composite contains a drawing without a supported LaTeX mapping",
                ));
            }
            let ranges = source_body_ranges(source)?;
            let stored_ranges = Value::Array(
                ranges
                    .iter()
                    .map(|range| {
                        Value::Array(vec![
                            Value::Int(range.start as i64),
                            Value::Int(range.end as i64),
                        ])
                    })
                    .collect(),
            );
            if binding.get("body_ranges") != Some(&stored_ranges) {
                return Err(err("bound source body ranges changed"));
            }
            let updated = replace_body(source, &ranges, &pictures.join("\n"))?;
            replacements.push((key.to_string(), source.to_string(), updated));
        }
    }
    if replacements.is_empty() {
        return Ok(());
    }
    let equation_bare = crate::roundtrip::equation_bare_ref_indices(document);
    let mut value = document.to_json();
    let mut applied = BTreeSet::new();
    let mut mismatch = false;
    walk_json(&mut value, "", &mut |node, _| {
        if node.get("@type").and_then(Value::as_str) != Some("Figure") {
            return;
        }
        let Some(owner) = node.get("roundtrip_owner").and_then(Value::as_str) else {
            return;
        };
        if let Some((owner, old, new)) = replacements.iter().find(|(key, _, _)| key == owner) {
            if node.get("source").and_then(Value::as_str) != Some(old)
                || !applied.insert(owner.clone())
            {
                mismatch = true;
                return;
            }
            if let Value::Object(fields) = node {
                fields
                    .iter_mut()
                    .find(|(key, _)| key == "source")
                    .unwrap()
                    .1 = Value::Str(new.clone());
            }
        }
    });
    if mismatch || applied.len() != replacements.len() {
        return Err(err(
            "bound figure source no longer matches its manifest owner",
        ));
    }
    *document = Document::from_json(&value).map_err(|e| err(e.to_string()))?;
    crate::roundtrip::restore_equation_bare_refs(document, &equation_bare)?;
    Ok(())
}

/// Recover owner-bound native figures when the original IR manifest is absent.
/// Unlike manifest reconciliation this has no source body to preserve, so the
/// current WPS geometry and text become a new TikZ-backed figure source.
pub(crate) fn recover_unbound_figures(docx: &[u8], document: &mut Document) -> Result<(), String> {
    let archive = Archive::new(docx).map_err(err)?;
    for part in archive.names() {
        if part == "word/document.xml" || !part.starts_with("word/") || !part.ends_with(".xml") {
            continue;
        }
        let bytes = archive.read(part).map_err(err)?;
        if let Ok(root) = fromstring(&bytes) {
            if !native_drawings(&root).is_empty() {
                return Err(err(format!(
                    "native drawing in {part} has no supported main-document source owner"
                )));
            }
        }
    }
    let root = fromstring(&archive.read("word/document.xml").map_err(err)?)
        .map_err(|e| err(e.to_string()))?;
    let total_drawings = native_drawings(&root).len();
    if total_drawings == 0 {
        return Ok(());
    }
    let mut recovered = BTreeMap::new();
    let mut recovered_drawings = 0;
    for owner in root
        .iter(Some(&qn("w:sdt")))
        .into_iter()
        .filter(|node| figure_tag(node))
    {
        let Some(key) = alias(owner).filter(|key| key.starts_with(OWNER)) else {
            continue;
        };
        let drawings = owned_drawings(owner);
        if drawings.is_empty() {
            return Err(err("native figure owner has no editable drawing"));
        }
        recovered_drawings += drawings.len();
        let tikz = drawings
            .into_iter()
            .map(drawing_to_tikz)
            .collect::<Result<Vec<_>, _>>()?
            .join("\n");
        if recovered.insert(key.to_string(), tikz).is_some() {
            return Err(err("native figure owner was duplicated"));
        }
    }
    if recovered_drawings != total_drawings {
        return Err(err(
            "native drawing inventory changed outside its figure owner",
        ));
    }

    fn caption_latex(value: &Value) -> Result<String, String> {
        fn validate(inline: &Inline) -> Result<(), String> {
            match inline {
                Inline::Text(_) | Inline::Math(_) | Inline::LineBreak(_) => {}
                Inline::Emphasis(node) => {
                    for child in &node.inlines {
                        validate(child)?;
                    }
                }
                Inline::Link(node) => {
                    for child in &node.inlines {
                        validate(child)?;
                    }
                }
                Inline::Colored(node) => {
                    for child in &node.inlines {
                        validate(child)?;
                    }
                }
                Inline::FontSize(node) => {
                    for child in &node.inlines {
                        validate(child)?;
                    }
                }
                _ => {
                    return Err(err(
                        "native figure caption contains unsupported inline content",
                    ))
                }
            }
            Ok(())
        }
        let inlines = Vec::<Inline>::from_json(value).map_err(|e| err(e.to_string()))?;
        for inline in &inlines {
            validate(inline)?;
        }
        tex2word_latex::write_inline_fragment(&inlines).map_err(|error| err(error.to_string()))
    }

    let equation_bare = crate::roundtrip::equation_bare_ref_indices(document);
    let mut value = document.to_json();
    let mut seen = BTreeSet::new();
    let mut mismatch = false;
    walk_json(&mut value, "", &mut |node, _| {
        if node.get("@type").and_then(Value::as_str) != Some("Figure") {
            return;
        }
        let Some(owner) = node.get("roundtrip_owner").and_then(Value::as_str) else {
            return;
        };
        let Some(tikz) = recovered.get(owner) else {
            return;
        };
        if !seen.insert(owner.to_string()) {
            mismatch = true;
            return;
        }
        if node
            .get("image")
            .is_some_and(|image| !matches!(image, Value::Null))
            || node
                .get("subfigures")
                .and_then(Value::as_array)
                .is_some_and(|subfigures| !subfigures.is_empty())
            || node
                .get("blocks")
                .and_then(Value::as_array)
                .is_some_and(|blocks| !blocks.is_empty())
        {
            mismatch = true;
            return;
        }
        let caption_value = node
            .get("caption")
            .filter(|caption| !matches!(caption, Value::Null));
        let caption = match caption_value {
            Some(value) => match caption_latex(value) {
                Ok(caption) => Some(caption),
                Err(_) => {
                    mismatch = true;
                    return;
                }
            },
            None => None,
        };
        let label = node
            .get("label")
            .and_then(Value::as_str)
            .filter(|label| !label.is_empty());
        let spanning = node
            .get("spanning")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let environment = if spanning { "figure*" } else { "figure" };
        let mut source = format!("\\begin{{{environment}}}\n\\centering\n{tikz}");
        if let Some(caption) = caption {
            let star = if node.get("caption_numbered").and_then(Value::as_bool) == Some(false) {
                "*"
            } else {
                ""
            };
            source.push_str(&format!("\n\\caption{star}{{{caption}}}"));
        }
        if let Some(label) = label {
            source.push_str(&format!("\n\\label{{{label}}}"));
        }
        source.push_str(&format!("\n\\end{{{environment}}}"));
        if let Value::Object(fields) = node {
            if let Some((_, source_value)) = fields.iter_mut().find(|(key, _)| key == "source") {
                *source_value = Value::Str(source);
            } else {
                mismatch = true;
            }
        }
    });
    if mismatch || seen.len() != recovered.len() {
        return Err(err(
            "native figure owner could not be matched to exactly one recovered figure",
        ));
    }
    *document = Document::from_json(&value).map_err(|e| err(e.to_string()))?;
    crate::roundtrip::restore_equation_bare_refs(document, &equation_bare)?;
    Ok(())
}

// Namespace-aware comparison, without prefix/declaration/attribute order
// differences. Only the established original can justify an unchanged
// unsupported drawing; this is never used to normalize an edited result.
fn canonical(node: &Element) -> Value {
    let mut attributes: Vec<_> = node
        .attrs
        .iter()
        .map(|attribute| {
            (
                format!(
                    "{{{}}}{}",
                    attribute.ns.as_deref().unwrap_or(""),
                    attribute.local
                ),
                Value::Str(attribute.value.clone()),
            )
        })
        .collect();
    attributes.sort_by(|left, right| left.0.cmp(&right.0));
    Value::Array(vec![
        Value::Str(format!(
            "{{{}}}{}",
            node.ns.as_deref().unwrap_or(""),
            node.local
        )),
        Value::Str(format!("{:?}", node.kind)),
        Value::Object(attributes),
        Value::Str(node.text.clone().unwrap_or_default()),
        Value::Str(node.tail.clone().unwrap_or_default()),
        Value::Array(node.children.iter().map(canonical).collect()),
    ])
}

// Leave every unimplemented field in this signature. A supported edit may only
// change the fields that the decoder actually consumes. This catches, among
// others, text-box extents, line caps/miter limits and unknown visual attrs.
fn unsupported_signature(drawing: &Element) -> Value {
    fn strip(node: &mut Element, text_shape: bool, group_transform: bool) {
        let text_shape = if node.ns.as_deref() == Some(WPS) && node.local == "wsp" {
            node.find(&format!("{{{WPS}}}txbx")).is_some()
        } else {
            text_shape
        };
        let group_transform = if node.is(&qn("a:xfrm")) {
            node.find(&qn("a:chExt")).is_some()
        } else {
            group_transform
        };
        let numeric = if node.is(&qn("a:off")) || node.is(&qn("a:chOff")) || node.is(&qn("a:pt")) {
            &["x", "y"][..]
        } else if node.is(&qn("a:ext")) && !text_shape && !group_transform {
            &["cx", "cy"][..]
        } else if node.is(&qn("a:srgbClr")) || node.is(&qn("a:prstDash")) {
            &["val"][..]
        } else if node.is(&qn("a:ln")) {
            &["w"][..]
        } else if node.is(&qn("wp:docPr"))
            || (node.ns.as_deref() == Some(WPS) && node.local == "cNvPr")
        {
            &["id", "name"][..]
        } else {
            &[][..]
        };
        node.attrs
            .retain(|attr| !(attr.ns.is_none() && numeric.contains(&attr.local.as_str())));
        if node.is(&qn("w:t")) {
            node.text = None;
            node.attrs.retain(|attr| {
                !(attr.ns.as_deref() == Some(tex2word_ooxml::xml::XML_NS) && attr.local == "space")
            });
        }
        if node.is(&qn("w:sz")) || node.is(&qn("w:color")) {
            node.remove_attr(&qn("w:val"));
        }
        if node.is(&qn("w:rFonts")) {
            node.remove_attr(&qn("w:ascii"));
        }
        node.children.retain(|child| {
            let flag = child.is(&qn("w:b")) || child.is(&qn("w:i"));
            let join = child.is(&qn("a:round")) || child.is(&qn("a:bevel"));
            !((flag
                && child.children.is_empty()
                && child.attrs.iter().all(|attr| {
                    attr.ns.as_deref()
                        == Some("http://schemas.openxmlformats.org/wordprocessingml/2006/main")
                        && attr.local == "val"
                }))
                || (join && child.children.is_empty() && child.attrs.is_empty()))
        });
        for child in &mut node.children {
            strip(child, text_shape, group_transform);
        }
    }
    let mut residual = drawing.clone();
    strip(&mut residual, false, false);
    canonical(&residual)
}

fn required<'a>(parent: &'a Element, name: &str) -> Result<&'a Element, String> {
    parent
        .find(&qn(name))
        .ok_or_else(|| err(format!("missing {name}")))
}
fn custom<'a>(parent: &'a Element, ns: &str, name: &str) -> Result<&'a Element, String> {
    parent
        .find(&format!("{{{ns}}}{name}"))
        .ok_or_else(|| err(format!("missing {name}")))
}
fn number(node: &Element, key: &str) -> Result<f64, String> {
    let value = node
        .get(key)
        .ok_or_else(|| err(format!("missing {} attribute {key}", node.local)))?
        .parse::<f64>()
        .map_err(|_| err("invalid drawing coordinate"))?;
    if !value.is_finite() || value.abs() > 1e12 {
        return Err(err("nonfinite or unbounded drawing coordinate"));
    }
    Ok(value)
}
fn positive(node: &Element, key: &str) -> Result<f64, String> {
    let value = number(node, key)?;
    if value <= 0.0 {
        return Err(err("drawing extent must be positive"));
    }
    Ok(value)
}
fn check_transform(node: &Element) -> Result<(), String> {
    for attr in &node.attrs {
        if attr.ns.is_some()
            || !matches!(attr.local.as_str(), "rot" | "flipH" | "flipV")
            || !matches!(attr.value.as_str(), "0" | "false")
        {
            return Err(err("rotated, flipped, or unknown drawing transform"));
        }
    }
    Ok(())
}
fn known_children(node: &Element, names: &[&str]) -> Result<(), String> {
    for child in &node.children {
        if !child.is_element() {
            continue;
        }
        if !names.iter().any(|name| child.is(&qn(name))) {
            return Err(err(format!("unsupported visual element {}", child.local)));
        }
    }
    Ok(())
}
fn fmt(value: f64) -> String {
    let value = if value.abs() < 0.0000005 { 0.0 } else { value };
    let value = format!("{value:.6}");
    value
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}
fn color(fill: &Element) -> Result<String, String> {
    known_children(fill, &["a:srgbClr"])?;
    let rgb = required(fill, "a:srgbClr")?;
    if !rgb.children.is_empty() {
        return Err(err("color effects and transparency are not supported"));
    }
    let value = rgb.get("val").ok_or_else(|| err("missing RGB value"))?;
    if value.len() != 6 || !value.bytes().all(|ch| ch.is_ascii_hexdigit()) {
        return Err(err("invalid RGB value"));
    }
    let byte = |range| u8::from_str_radix(&value[range], 16).unwrap();
    Ok(format!(
        "{{rgb,255:red,{};green,{};blue,{}}}",
        byte(0..2),
        byte(2..4),
        byte(4..6)
    ))
}
fn paint(props: &Element) -> Result<Vec<String>, String> {
    let mut options = Vec::new();
    if let Some(fill) = props.find(&qn("a:solidFill")) {
        options.push(format!("fill={}", color(fill)?));
    } else {
        options.push("fill=none".into());
    }
    if let Some(line) = props.find(&qn("a:ln")) {
        known_children(
            line,
            &[
                "a:solidFill",
                "a:noFill",
                "a:prstDash",
                "a:round",
                "a:bevel",
                "a:miter",
                "a:headEnd",
                "a:tailEnd",
            ],
        )?;
        for attr in &line.attrs {
            if attr.ns.is_some() {
                return Err(err("unsupported namespaced line property"));
            }
            match (attr.local.as_str(), attr.value.as_str()) {
                ("w", _) | ("cap", "flat") | ("cmpd", "sng") | ("algn", "ctr") => {}
                ("cap", "rnd") => options.push("line cap=round".into()),
                ("cap", "sq") => options.push("line cap=rect".into()),
                _ => return Err(err("unsupported line cap, compound style or alignment")),
            }
        }
        if let Some(miter) = line.find(&qn("a:miter")) {
            options.push(format!(
                "miter limit={}",
                fmt(positive(miter, "lim")? / 100000.0)
            ));
        }
        for end in ["a:headEnd", "a:tailEnd"] {
            if line
                .find(&qn(end))
                .is_some_and(|node| node.get("type").is_some_and(|kind| kind != "none"))
            {
                return Err(err("line arrowheads are not supported for readback"));
            }
        }
        if let Some(fill) = line.find(&qn("a:solidFill")) {
            options.push(format!("draw={}", color(fill)?));
            options.push(format!("line width={}bp", fmt(number(line, "w")? / EMU_BP)));
            if let Some(dash) = line.find(&qn("a:prstDash")) {
                match dash.get("val") {
                    Some("dash") => options.push("dashed".into()),
                    Some("solid") => {}
                    _ => return Err(err("unsupported line dash pattern")),
                }
            }
            if line.find(&qn("a:round")).is_some() {
                options.push("line join=round".into());
            }
            if line.find(&qn("a:bevel")).is_some() {
                options.push("line join=bevel".into());
            }
        } else {
            options.push("draw=none".into());
        }
    } else {
        options.push("draw=none".into());
    }
    Ok(options)
}

#[derive(Clone, Copy)]
struct Transform {
    sx: f64,
    sy: f64,
    x: f64,
    y: f64,
}
impl Transform {
    fn point(self, x: f64, y: f64) -> String {
        format!(
            "({},{})",
            fmt((self.x + x * self.sx) / EMU_BP),
            fmt((self.y + y * self.sy) / EMU_BP)
        )
    }
}

fn escape_text(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\textbackslash{}"),
            '{' | '}' | '$' | '&' | '#' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            '^' => out.push_str("\\textasciicircum{}"),
            '~' => out.push_str("\\textasciitilde{}"),
            _ => out.push(ch),
        }
    }
    out
}

fn text_shape(shape: &Element, transform: Transform, props: &Element) -> Result<String, String> {
    if props.find(&qn("a:noFill")).is_none() || props.find(&qn("a:solidFill")).is_some() {
        return Err(err("text-box background changes are not supported"));
    }
    let line = required(props, "a:ln")?;
    if line.find(&qn("a:noFill")).is_none() {
        return Err(err("text-box outline changes are not supported"));
    }
    let body = custom(shape, WPS, "bodyPr")?;
    for key in ["lIns", "tIns", "rIns", "bIns"] {
        if body.get(key).is_some_and(|value| value != "0") {
            return Err(err("text-box insets changed"));
        }
    }
    if body.get("wrap").is_some_and(|value| value != "none")
        || body.get("anchor").is_some_and(|value| value != "t")
    {
        return Err(err("text wrapping or vertical anchoring changed"));
    }
    let content = required(custom(shape, WPS, "txbx")?, "w:txbxContent")?;
    let paragraphs = content.findall(&qn("w:p"));
    if paragraphs.len() != 1 || content.children.len() != 1 {
        return Err(err("multiline native labels are not supported"));
    }
    let paragraph = paragraphs[0];
    if let Some(properties) = paragraph.find(&qn("w:pPr")) {
        known_children(properties, &["w:spacing", "w:jc", "w:rPr"])?;
        if properties
            .find(&qn("w:jc"))
            .is_some_and(|jc| !matches!(jc.get(&qn("w:val")), Some("left" | "start")))
        {
            return Err(err("native label paragraph alignment changed"));
        }
        if let Some(spacing) = properties.find(&qn("w:spacing")) {
            for key in ["w:before", "w:after"] {
                if spacing.get(&qn(key)).is_some_and(|value| value != "0") {
                    return Err(err("native label paragraph spacing changed"));
                }
            }
            if spacing
                .get(&qn("w:lineRule"))
                .is_some_and(|value| value != "exact")
            {
                return Err(err("native label line spacing changed"));
            }
        }
    }
    known_children(paragraph, &["w:pPr", "w:r", "w:proofErr"])?;
    let mut chunks: Vec<(String, String)> = Vec::new();
    let mut first_size = None;
    for run in paragraph.findall(&qn("w:r")) {
        known_children(run, &["w:rPr", "w:t"])?;
        let rpr = required(run, "w:rPr")?;
        known_children(
            rpr,
            &[
                "w:rFonts",
                "w:b",
                "w:i",
                "w:color",
                "w:sz",
                "w:szCs",
                "w:bCs",
                "w:iCs",
                "w:lang",
                "w:noProof",
            ],
        )?;
        let font = required(rpr, "w:rFonts")?
            .get(&qn("w:ascii"))
            .ok_or_else(|| err("native text font is missing"))?;
        let family = match font {
            "Times New Roman" => "\\rmfamily",
            "Arial" => "\\sffamily",
            "Courier New" => "\\ttfamily",
            _ => {
                return Err(err(format!(
                    "native text font {font:?} has no LaTeX mapping"
                )))
            }
        };
        let size = positive(required(rpr, "w:sz")?, &qn("w:val"))? / 2.0;
        first_size.get_or_insert(size);
        let text_color = required(rpr, "w:color")?
            .get(&qn("w:val"))
            .ok_or_else(|| err("missing text RGB"))?;
        let mut fake = el("a:solidFill", &[]);
        fake.append(el("a:srgbClr", &[("val", text_color)]));
        color(&fake)?;
        let enabled = |name: &str| {
            rpr.find(&qn(name))
                .is_some_and(|value| !matches!(value.get(&qn("w:val")), Some("0" | "false")))
        };
        let style = format!(
            "{family}{}{}\\fontsize{{{}bp}}{{{}bp}}\\selectfont\\color[HTML]{{{text_color}}}",
            if enabled("w:b") { "\\bfseries" } else { "" },
            if enabled("w:i") { "\\itshape" } else { "" },
            fmt(size),
            fmt(size * 1.2)
        );
        let text: String = run
            .findall(&qn("w:t"))
            .into_iter()
            .map(Element::itertext)
            .collect();
        if let Some((_, old_text)) = chunks
            .last_mut()
            .filter(|(old_style, _)| old_style == &style)
        {
            old_text.push_str(&text);
        } else {
            chunks.push((style, text));
        }
    }
    let size = first_size.ok_or_else(|| err("empty native label"))?;
    use std::fmt::Write;
    let mut text = String::new();
    for (style, raw) in chunks {
        write!(text, "{{{style} {}}}", escape_text(&raw)).expect("writing to String is infallible");
    }
    Ok(format!(
        "\\node[anchor=base west,inner sep=0pt,outer sep=0pt] at {} {{{text}}};",
        transform.point(0.0, size * 0.82 * EMU_BP)
    ))
}

// A baseline containing an unknown visual field may be retained byte-for-byte,
// but may never be regenerated through a decoder that would discard it.
fn validate_decoded_tree(node: &Element) -> Result<(), String> {
    const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
    const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    const W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";
    let no_attrs: &[&str] = &[];
    let (attributes, children): (&[&str], &[&str]) = match (node.ns.as_deref(), node.local.as_str())
    {
        (Some(W), "drawing") => (no_attrs, &["wp:inline"]),
        (Some(WP), "inline") => (
            &["distT", "distB", "distL", "distR"],
            &[
                "wp:extent",
                "wp:effectExtent",
                "wp:docPr",
                "wp:cNvGraphicFramePr",
                "a:graphic",
            ],
        ),
        (Some(WP), "extent") => (&["cx", "cy"], &[]),
        (Some(WP), "effectExtent") => (&["l", "t", "r", "b"], &[]),
        (Some(WP), "docPr") => (&["id", "name", "descr", "title"], &[]),
        (Some(WP), "cNvGraphicFramePr") => (no_attrs, &["a:graphicFrameLocks"]),
        (Some(A), "graphicFrameLocks") => (&["noChangeAspect"], &[]),
        (Some(A), "graphic") => (no_attrs, &["a:graphicData"]),
        (Some(A), "graphicData") => (&["uri"], &[]), // WPG children checked below.
        (Some(WPG), "wgp") => (no_attrs, &[]),
        (Some(WPG), "cNvGrpSpPr") => (no_attrs, &["a:grpSpLocks"]),
        (Some(A), "grpSpLocks") => (&["noChangeAspect"], &[]),
        (Some(WPG), "grpSpPr") => (no_attrs, &["a:xfrm"]),
        (Some(WPS), "wsp") => (no_attrs, &[]),
        (Some(WPS), "cNvPr") => (&["id", "name", "descr", "title"], &[]),
        (Some(WPS), "cNvSpPr") => (&["txBox"], &[]),
        (Some(WPS), "spPr") => (
            no_attrs,
            &[
                "a:xfrm",
                "a:custGeom",
                "a:prstGeom",
                "a:solidFill",
                "a:noFill",
                "a:ln",
                "a:effectLst",
            ],
        ),
        (Some(WPS), "txbx") => (no_attrs, &["w:txbxContent"]),
        (Some(WPS), "bodyPr") => (&["wrap", "lIns", "tIns", "rIns", "bIns", "anchor"], &[]),
        (Some(A), "noAutofit") => (no_attrs, &[]),
        (Some(A), "xfrm") => (
            &["rot", "flipH", "flipV"],
            &["a:off", "a:ext", "a:chOff", "a:chExt"],
        ),
        (Some(A), "off" | "chOff" | "pt") => (&["x", "y"], &[]),
        (Some(A), "ext" | "chExt") => (&["cx", "cy"], &[]),
        (Some(A), "custGeom") => (
            no_attrs,
            &[
                "a:avLst",
                "a:gdLst",
                "a:ahLst",
                "a:cxnLst",
                "a:rect",
                "a:pathLst",
            ],
        ),
        (Some(A), "prstGeom") => (&["prst"], &["a:avLst"]),
        (
            Some(A),
            "avLst" | "gdLst" | "ahLst" | "cxnLst" | "noFill" | "solidFill" | "effectLst"
            | "pathLst" | "round" | "bevel" | "close",
        ) => (
            no_attrs,
            if node.local == "solidFill" {
                &["a:srgbClr"]
            } else if node.local == "pathLst" {
                &["a:path"]
            } else {
                &[]
            },
        ),
        (Some(A), "rect") => (&["l", "t", "r", "b"], &[]),
        (Some(A), "path") => (
            &["w", "h", "fill", "stroke", "extrusionOk"],
            &["a:moveTo", "a:lnTo", "a:cubicBezTo", "a:close"],
        ),
        (Some(A), "moveTo" | "lnTo" | "cubicBezTo") => (no_attrs, &["a:pt"]),
        (Some(A), "srgbClr") => (&["val"], &[]),
        (Some(A), "ln") => (
            &["w", "cap", "cmpd", "algn"],
            &[
                "a:solidFill",
                "a:noFill",
                "a:prstDash",
                "a:round",
                "a:bevel",
                "a:miter",
                "a:headEnd",
                "a:tailEnd",
            ],
        ),
        (Some(A), "prstDash") => (&["val"], &[]),
        (Some(A), "miter") => (&["lim"], &[]),
        (Some(A), "headEnd" | "tailEnd") => (&["type", "w", "len"], &[]),
        (Some(W), "txbxContent") => (no_attrs, &["w:p"]),
        (Some(W), "p") => (no_attrs, &["w:pPr", "w:r", "w:proofErr"]),
        (Some(W), "pPr") => (no_attrs, &["w:spacing", "w:jc", "w:rPr"]),
        (Some(W), "r") => (no_attrs, &["w:rPr", "w:t"]),
        (Some(W), "rPr") => (
            no_attrs,
            &[
                "w:rFonts",
                "w:b",
                "w:i",
                "w:color",
                "w:sz",
                "w:szCs",
                "w:bCs",
                "w:iCs",
                "w:lang",
                "w:noProof",
            ],
        ),
        (Some(W), "rFonts") => (&["w:hint", "w:ascii", "w:hAnsi", "w:eastAsia", "w:cs"], &[]),
        (Some(W), "spacing") => (&["w:before", "w:after", "w:line", "w:lineRule"], &[]),
        (Some(W), "jc" | "sz" | "szCs" | "b" | "i" | "bCs" | "iCs" | "noProof" | "color") => {
            (&["w:val"], &[])
        }
        (Some(W), "lang") => (&["w:val", "w:eastAsia", "w:bidi"], &[]),
        (Some(W), "proofErr") => (&["w:type"], &[]),
        (Some(W), "t") => (&["xml:space"], &[]),
        _ => return Err(err(format!("unsupported visual element {}", node.local))),
    };
    for attr in &node.attrs {
        let key = attr.ns.as_ref().map_or_else(
            || attr.local.clone(),
            |ns| format!("{{{ns}}}{}", attr.local),
        );
        let known_attribute = attributes.iter().any(|known| {
            if *known == "xml:space" {
                key == format!("{{{}}}space", tex2word_ooxml::xml::XML_NS)
            } else if known.contains(':') {
                qn(known) == key
            } else {
                *known == key
            }
        });
        let paragraph_id = node.ns.as_deref() == Some(W)
            && node.local == "p"
            && attr.ns.as_deref() == Some(W14)
            && matches!(attr.local.as_str(), "paraId" | "textId");
        if !known_attribute && !paragraph_id {
            return Err(err(format!(
                "unsupported {} attribute {}",
                node.local, attr.local
            )));
        }
    }
    let custom_container = (node.ns.as_deref() == Some(A) && node.local == "graphicData")
        || (node.ns.as_deref() == Some(WPG) && node.local == "wgp")
        || (node.ns.as_deref() == Some(WPS) && matches!(node.local.as_str(), "wsp" | "bodyPr"));
    if !custom_container {
        known_children(node, children)?;
    }
    let mut seen = BTreeSet::new();
    for child in &node.children {
        if !child.is_element() {
            return Err(err("drawing contains non-element data"));
        }
        let repeated = matches!(
            node.local.as_str(),
            "wgp" | "pathLst" | "path" | "cubicBezTo" | "p" | "r" | "txbxContent"
        );
        if !repeated && !seen.insert((child.ns.clone(), child.local.clone())) {
            return Err(err("duplicate drawing property"));
        }
        validate_decoded_tree(child)?;
    }
    if node.ns.as_deref() == Some(WP)
        && node.local == "inline"
        && node.attrs.iter().any(|attr| attr.value != "0")
    {
        return Err(err("drawing inline distances changed"));
    }
    // WPS commonly adds a non-zero effectExtent while saving an otherwise
    // unchanged native group. It reserves visual overflow around the inline
    // drawing but does not change any path, transform, or text geometry that
    // we translate to TikZ. Keep validating its schema above, then ignore the
    // layout-only padding during semantic recovery.
    if node.ns.as_deref() == Some(A)
        && node.local == "graphicData"
        && (node.get("uri") != Some(WPG)
            || node.children.len() != 1
            || node.children[0].ns.as_deref() != Some(WPG)
            || node.children[0].local != "wgp")
    {
        return Err(err("unknown drawing graphic type"));
    }
    if node.ns.as_deref() == Some(WPS)
        && node.local == "bodyPr"
        && node
            .children
            .iter()
            .any(|child| !child.is(&qn("a:noAutofit")))
    {
        return Err(err("native text autofit is unsupported"));
    }
    if node.ns.as_deref() == Some(A)
        && node.local == "path"
        && node
            .get("extrusionOk")
            .is_some_and(|value| !matches!(value, "0" | "false"))
    {
        return Err(err("path extrusion is unsupported"));
    }
    Ok(())
}

fn drawing_to_tikz(drawing: &Element) -> Result<String, String> {
    validate_decoded_tree(drawing)?;
    let inline = required(drawing, "wp:inline")?;
    let extent = required(inline, "wp:extent")?;
    let width = positive(extent, "cx")?;
    let height = positive(extent, "cy")?;
    let data = required(required(inline, "a:graphic")?, "a:graphicData")?;
    let group = custom(data, WPG, "wgp")?;
    if group.children.iter().any(|child| {
        !((child.ns.as_deref() == Some(WPG)
            && matches!(child.local.as_str(), "cNvGrpSpPr" | "grpSpPr"))
            || (child.ns.as_deref() == Some(WPS) && child.local == "wsp"))
    }) {
        return Err(err("unsupported group child"));
    }
    let group_xf = required(custom(group, WPG, "grpSpPr")?, "a:xfrm")?;
    check_transform(group_xf)?;
    let off = required(group_xf, "a:off")?;
    let ext = required(group_xf, "a:ext")?;
    let ch_off = required(group_xf, "a:chOff")?;
    let ch_ext = required(group_xf, "a:chExt")?;
    let sx = width / positive(ch_ext, "cx")?;
    let sy = height / positive(ch_ext, "cy")?;
    let group_transform = Transform {
        sx,
        sy,
        x: number(off, "x")? * width / positive(ext, "cx")? - number(ch_off, "x")? * sx,
        y: number(off, "y")? * height / positive(ext, "cy")? - number(ch_off, "y")? * sy,
    };
    let mut lines = vec![
        "\\begin{tikzpicture}[x=1bp,y=-1bp]".to_string(),
        format!(
            "\\path[use as bounding box] (0,0) rectangle ({},{});",
            fmt(width / EMU_BP),
            fmt(height / EMU_BP)
        ),
    ];
    let shapes = group.findall(&format!("{{{WPS}}}wsp"));
    if shapes.is_empty() {
        return Err(err("native group contains no supported shapes"));
    }
    let mut ids = BTreeSet::new();
    for child in &group.children {
        if child.ns.as_deref() == Some(WPG)
            && !matches!(child.local.as_str(), "cNvGrpSpPr" | "grpSpPr")
        {
            return Err(err("nested or unknown native group"));
        }
    }
    for shape in shapes {
        let allowed = ["cNvPr", "cNvSpPr", "spPr", "txbx", "bodyPr"];
        if shape.children.iter().any(|child| {
            child.ns.as_deref() != Some(WPS) || !allowed.contains(&child.local.as_str())
        }) {
            return Err(err("unknown native shape content"));
        }
        if let Ok(nonvisual) = custom(shape, WPS, "cNvPr") {
            if let Some(id) = nonvisual.get("id") {
                if !ids.insert(id) {
                    return Err(err("duplicate shape identity"));
                }
            }
        }
        let props = custom(shape, WPS, "spPr")?;
        known_children(
            props,
            &[
                "a:xfrm",
                "a:custGeom",
                "a:prstGeom",
                "a:solidFill",
                "a:noFill",
                "a:ln",
                "a:effectLst",
            ],
        )?;
        if props
            .find(&qn("a:effectLst"))
            .is_some_and(|effects| !effects.children.is_empty())
        {
            return Err(err("shape effects are not supported"));
        }
        let xf = required(props, "a:xfrm")?;
        check_transform(xf)?;
        let off = required(xf, "a:off")?;
        let ext = required(xf, "a:ext")?;
        let cx = positive(ext, "cx")?;
        let cy = positive(ext, "cy")?;
        let transform = Transform {
            sx: group_transform.sx,
            sy: group_transform.sy,
            x: group_transform.x + number(off, "x")? * group_transform.sx,
            y: group_transform.y + number(off, "y")? * group_transform.sy,
        };
        if shape.find(&format!("{{{WPS}}}txbx")).is_some() {
            lines.push(text_shape(shape, transform, props)?);
            continue;
        }
        let options = paint(props)?;
        if let Some(geometry) = props.find(&qn("a:custGeom")) {
            for path in required(geometry, "a:pathLst")?.findall(&qn("a:path")) {
                let mut options = options.clone();
                match path.get("fill") {
                    None | Some("norm") => {}
                    Some("none") => {
                        options.retain(|option| !option.starts_with("fill="));
                        options.push("fill=none".into());
                    }
                    _ => return Err(err("unsupported path fill mode")),
                }
                match path.get("stroke") {
                    None | Some("1" | "true") => {}
                    Some("0" | "false") => {
                        options.retain(|option| !option.starts_with("draw="));
                        options.push("draw=none".into());
                    }
                    _ => return Err(err("unsupported path stroke mode")),
                }
                let path_transform = Transform {
                    sx: transform.sx * cx / positive(path, "w")?,
                    sy: transform.sy * cy / positive(path, "h")?,
                    ..transform
                };
                let mut commands = String::new();
                for command in &path.children {
                    let points: Result<Vec<_>, String> = command
                        .findall(&qn("a:pt"))
                        .iter()
                        .map(|point| {
                            Ok(path_transform.point(number(point, "x")?, number(point, "y")?))
                        })
                        .collect();
                    let points = points?;
                    match (command.local.as_str(), points.as_slice()) {
                        ("moveTo", [point]) => {
                            if !commands.is_empty() {
                                commands.push(' ');
                            }
                            commands.push_str(point);
                        }
                        ("lnTo", [point]) => commands.push_str(&format!(" -- {point}")),
                        ("cubicBezTo", [one, two, three]) => {
                            commands.push_str(&format!(" .. controls {one} and {two} .. {three}"))
                        }
                        ("close", []) => commands.push_str(" -- cycle"),
                        _ => return Err(err("unsupported native path command")),
                    }
                }
                lines.push(format!("\\path[{}] {commands};", options.join(",")));
            }
        } else {
            let geometry = required(props, "a:prstGeom")?;
            if geometry.get("prst") != Some("rect") {
                return Err(err("only rectangular preset geometry is supported"));
            }
            lines.push(format!(
                "\\path[{}] {} rectangle {};",
                options.join(","),
                transform.point(0.0, 0.0),
                transform.point(cx, cy)
            ));
        }
    }
    lines.push("\\end{tikzpicture}".into());
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tex2word_backend::DocxPackage;
    use tex2word_ir::{Block, Figure, Inline};

    const SOURCE: &str = "\\begin{figure}[h]\n\\centering\n\\begin{tikzpicture}\n\\draw[fill=blue!15] (0,0) rectangle (4,1.5);\n\\node at (2,.75) {SHAPEBEFORE};\n\\end{tikzpicture}\n\\caption{Editable native figure.}\\label{fig:edit}\n\\end{figure}";

    fn original_document() -> Document {
        Document {
            blocks: vec![Block::Figure(Figure {
                source: SOURCE.into(),
                caption: Some(vec![Inline::text("Editable native figure.")]),
                label: Some("fig:edit".into()),
                ..Default::default()
            })],
            ..Default::default()
        }
    }

    fn package(edit: impl FnOnce(&mut Element)) -> Vec<u8> {
        let mut doc = original_document();
        assign_source_owners(&mut doc).unwrap();
        package_document(&doc, edit)
    }

    fn package_document(doc: &Document, edit: impl FnOnce(&mut Element)) -> Vec<u8> {
        let mut doc = doc.clone();
        let mut xml = include_bytes!("../tests/fixtures/native_tikz_baseline.xml").to_vec();
        let mut initial = fromstring(&xml).unwrap();
        let props = initial
            .find_mut(&qn("w:body"))
            .unwrap()
            .find_mut(&qn("w:sdt"))
            .unwrap()
            .find_mut(&qn("w:sdtPr"))
            .unwrap();
        props.append(el("w:alias", &[("w:val", &format!("{OWNER}/blocks/0"))]));
        xml = serialize(&initial).unwrap();
        let manifest = bind_manifest(&mut doc, &mut xml).unwrap();
        let mut root = fromstring(&xml).unwrap();
        edit(&mut root);
        DocxPackage {
            document_xml: serialize(&root).unwrap(),
            manifest: Some(manifest),
            styles_xml: tex2word_backend::templates::load_styles_xml(),
            ..Default::default()
        }
        .to_bytes()
    }

    fn first_shape(root: &mut Element) -> &mut Element {
        if root.ns.as_deref() == Some(WPS) && root.local == "wsp" {
            return root;
        }
        root.children
            .iter_mut()
            .find_map(|child| {
                if child.iter(Some(&format!("{{{WPS}}}wsp"))).is_empty() {
                    None
                } else {
                    Some(first_shape(child))
                }
            })
            .unwrap()
    }

    fn edit_label(root: &mut Element, text: &str) {
        if root.is(&qn("w:t")) && root.text.as_deref() == Some("SHAPEBEFORE") {
            root.text = Some(text.into());
        }
        for child in &mut root.children {
            edit_label(child, text);
        }
    }

    fn manifestless_caption(runs: Vec<Element>) -> Vec<u8> {
        let docx = package(|root| {
            let content = root
                .find_mut(&qn("w:body"))
                .unwrap()
                .find_mut(&qn("w:sdt"))
                .unwrap()
                .find_mut(&qn("w:sdtContent"))
                .unwrap();
            let caption = content
                .children
                .iter_mut()
                .find(|node| {
                    node.find(&qn("w:pPr"))
                        .and_then(|props| props.find(&qn("w:pStyle")))
                        .and_then(|style| style.get(&qn("w:val")))
                        == Some("Caption")
                })
                .unwrap();
            caption.children.retain(|run| {
                run.find(&qn("w:t")).and_then(|text| text.text.as_deref())
                    != Some("Editable native figure.")
            });
            caption.children.extend(runs);
        });
        let archive = Archive::new(&docx).unwrap();
        let members: Vec<_> = archive
            .names()
            .iter()
            .filter(|name| **name != "word/tex2word/manifest.json")
            .map(|name| (name.to_string(), archive.read(name).unwrap()))
            .collect();
        tex2word_ooxml::zip::write(&members)
    }

    fn caption_text(text: &str, bold: bool) -> Element {
        let mut run = el("w:r", &[]);
        if bold {
            let mut props = el("w:rPr", &[]);
            props.append(el("w:b", &[]));
            run.append(props);
        }
        let mut value = el("w:t", &[]);
        value.text = Some(text.into());
        run.append(value);
        run
    }

    #[test]
    fn manifestless_native_figure_keeps_caption_math_and_required_packages() {
        let docx = manifestless_caption(vec![
            caption_text("Rate: ", false),
            tex2word_math::omml::render_inline(r"\frac{x}{y}").unwrap(),
        ]);
        let latex = crate::roundtrip::to_latex(&docx, true).unwrap().unwrap();
        assert!(latex.contains(r"\caption{Rate: $\frac{x}{y}$}"), "{latex}");
        assert!(latex.contains(r"\usepackage{amsmath}"), "{latex}");
        assert!(latex.contains(r"\usepackage{tikz}"), "{latex}");
        assert!(latex.contains(r"\label{fig:edit}"), "{latex}");
    }

    #[test]
    fn manifestless_native_figure_keeps_caption_emphasis_and_escaping() {
        let docx = manifestless_caption(vec![caption_text("Rate_50% & cost", true)]);
        let latex = crate::roundtrip::to_latex(&docx, true).unwrap().unwrap();
        assert!(
            latex.contains(r"\caption{\textbf{Rate\_50\% \& cost}}"),
            "{latex}"
        );
    }

    #[test]
    fn native_owner_baseline_keeps_unchanged_source_without_guessing_labels() {
        let docx = package(|_| {});
        let latex = crate::roundtrip::to_latex(&docx, true).unwrap().unwrap();
        assert!(latex.contains(SOURCE), "{latex}");
        assert!(
            latex.contains("\\usepackage{tikz}"),
            "recovered TikZ must compile: {latex}"
        );
    }

    #[test]
    fn native_label_edit_is_recovered_and_escaped_as_tikz() {
        let docx = package(|root| edit_label(root, "SHAPEAFTER"));
        let latex = crate::roundtrip::to_latex(&docx, true).unwrap().unwrap();
        assert!(
            latex.contains("SHAPEAFTER") && !latex.contains("SHAPEBEFORE"),
            "{latex}"
        );
        assert!(
            latex.contains("\\label{fig:edit}")
                && latex.contains("\\caption{Editable native figure.}"),
            "{latex}"
        );
        let dangerous = package(|root| edit_label(root, "}%\\input{foreign}"));
        let latex = crate::roundtrip::to_latex(&dangerous, true)
            .unwrap()
            .unwrap();
        assert!(
            latex.contains("\\}\\%\\textbackslash{}input\\{foreign\\}"),
            "native text must remain text: {latex}"
        );
    }

    #[test]
    fn native_path_translation_and_color_are_read_from_bound_geometry() {
        let docx = package(|root| {
            let props = first_shape(root)
                .find_mut(&format!("{{{WPS}}}spPr"))
                .unwrap();
            props
                .find_mut(&qn("a:xfrm"))
                .unwrap()
                .find_mut(&qn("a:off"))
                .unwrap()
                .set("x", "12700");
            props
                .find_mut(&qn("a:solidFill"))
                .unwrap()
                .find_mut(&qn("a:srgbClr"))
                .unwrap()
                .set("val", "FF0000");
        });
        let latex = crate::roundtrip::to_latex(&docx, true).unwrap().unwrap();
        assert!(
            latex.contains("fill={rgb,255:red,255;green,0;blue,0}"),
            "{latex}"
        );
        assert!(
            latex.contains("\\path[") && !latex.contains("\\draw[fill=blue!15]"),
            "stale source path must not win: {latex}"
        );
        let baseline_root =
            fromstring(include_bytes!("../tests/fixtures/native_tikz_baseline.xml")).unwrap();
        let baseline = drawing_to_tikz(native_drawings(&baseline_root)[0]).unwrap();
        assert!(
            !latex.contains(&baseline),
            "translation must change recovered geometry"
        );
    }

    #[test]
    fn missing_owner_and_unknown_visual_edits_fail_instead_of_restoring_old_source() {
        let docx = package(|root| {
            fn remove(node: &mut Element) {
                if let Some(props) = node.find_mut(&qn("w:sdtPr")) {
                    props.children.retain(|child| !child.is(&qn("w:alias")));
                }
                for child in &mut node.children {
                    remove(child);
                }
            }
            remove(root);
        });
        assert!(crate::roundtrip::to_latex(&docx, true)
            .unwrap_err()
            .0
            .contains("owner"));
        let docx = package(|root| {
            first_shape(root)
                .find_mut(&format!("{{{WPS}}}spPr"))
                .unwrap()
                .append(el("a:scene3d", &[]));
        });
        assert!(crate::roundtrip::to_latex(&docx, true)
            .unwrap_err()
            .0
            .contains("without a lossless LaTeX mapping"));
    }

    #[test]
    fn rewritten_nonvisual_shape_ids_do_not_change_bound_source() {
        let docx = package(|root| {
            fn renumber(node: &mut Element) {
                if node.ns.as_deref() == Some(WPS) && node.local == "cNvPr" {
                    let id = node.get("id").unwrap().parse::<usize>().unwrap();
                    node.set("id", (id + 100).to_string());
                }
                for child in &mut node.children {
                    renumber(child);
                }
            }
            renumber(root);
        });
        let latex = crate::roundtrip::to_latex(&docx, true).unwrap().unwrap();
        assert!(latex.contains(SOURCE), "{latex}");
    }

    #[test]
    fn combined_source_pictures_replace_the_bound_body_once() {
        let mut doc = original_document();
        let Block::Figure(figure) = &mut doc.blocks[0] else {
            unreachable!()
        };
        figure.source = SOURCE.replace("\\end{tikzpicture}", "\\end{tikzpicture}\\par\\vspace{4pt}\\begin{tikzpicture}\\draw (0,0)--(1,1);\\end{tikzpicture}");
        assign_source_owners(&mut doc).unwrap();
        let docx = package_document(&doc, |root| edit_label(root, "COMPOSITEAFTER"));
        let latex = crate::roundtrip::to_latex(&docx, true).unwrap().unwrap();
        assert!(
            latex.contains("COMPOSITEAFTER") && !latex.contains("SHAPEBEFORE"),
            "{latex}"
        );
        assert_eq!(latex.matches("\\begin{tikzpicture}").count(), 1, "{latex}");
        assert!(
            latex.contains("\\caption{Editable native figure.}\\label{fig:edit}"),
            "{latex}"
        );
        assert!(
            !latex.contains("\\vspace{4pt}"),
            "old composition program must not be replayed: {latex}"
        );
    }

    #[test]
    fn source_metadata_ranges_preserve_outer_labels_and_reject_ambiguous_edits() {
        let source = "% before\n\\begin{figure*}[tp]\n{\\begin{minipage}{.5\\linewidth}\\begin{tikzpicture}\\node{\\label{nested}word};\\end{tikzpicture}\\end{minipage}}\n\\caption[short]{Long {caption}}% keep\n\\label{outer}\n\\end{figure*}\n";
        let ranges = source_body_ranges(source).unwrap();
        let changed = replace_body(source, &ranges, "NEWBODY").unwrap();
        assert!(changed.starts_with("% before\n\\begin{figure*}[tp]"));
        assert!(changed.contains("\\caption[short]{Long {caption}}% keep\n\\label{outer}"));
        assert!(!changed.contains("nested") && changed.contains("NEWBODY"));
        let interleaved = "\\begin{figure}\\begin{tikzpicture}A\\end{tikzpicture}\\caption{middle}\\begin{tikzpicture}B\\end{tikzpicture}\\end{figure}";
        assert!(replace_body(
            interleaved,
            &source_body_ranges(interleaved).unwrap(),
            "NEW"
        )
        .unwrap_err()
        .contains("interleaved"));
        assert!(source_body_ranges("\\begin{figure}\\verb|unknown|\\end{figure}").is_err());
    }

    #[test]
    fn unknown_visual_fields_and_text_box_resize_are_never_silently_lost() {
        type DrawingEdit = Box<dyn Fn(&mut Element)>;
        let edits: Vec<DrawingEdit> = vec![
            Box::new(|root| {
                first_shape(root)
                    .find_mut(&format!("{{{WPS}}}spPr"))
                    .unwrap()
                    .find_mut(&qn("a:ln"))
                    .unwrap()
                    .set("cap", "rnd");
            }),
            Box::new(|root| {
                first_shape(root)
                    .find_mut(&format!("{{{WPS}}}spPr"))
                    .unwrap()
                    .find_mut(&qn("a:ln"))
                    .unwrap()
                    .append(el("a:miter", &[("lim", "200000")]));
            }),
            Box::new(|root| {
                first_shape(root)
                    .find_mut(&format!("{{{WPS}}}spPr"))
                    .unwrap()
                    .find_mut(&qn("a:custGeom"))
                    .unwrap()
                    .find_mut(&qn("a:pathLst"))
                    .unwrap()
                    .find_mut(&qn("a:path"))
                    .unwrap()
                    .set("fill", "none");
            }),
            Box::new(|root| {
                fn resize(node: &mut Element) {
                    if node.ns.as_deref() == Some(WPS)
                        && node.local == "wsp"
                        && node.find(&format!("{{{WPS}}}txbx")).is_some()
                    {
                        node.find_mut(&format!("{{{WPS}}}spPr"))
                            .unwrap()
                            .find_mut(&qn("a:xfrm"))
                            .unwrap()
                            .find_mut(&qn("a:ext"))
                            .unwrap()
                            .set("cx", "2000000");
                    }
                    for child in &mut node.children {
                        resize(child);
                    }
                }
                resize(root);
            }),
            Box::new(|root| {
                first_shape(root)
                    .find_mut(&format!("{{{WPS}}}spPr"))
                    .unwrap()
                    .set("unknownVisual", "1");
            }),
        ];
        for edit in edits {
            let docx = package(|root| edit(root));
            assert!(crate::roundtrip::to_latex(&docx, true)
                .unwrap_err()
                .0
                .contains("without a lossless LaTeX mapping"));
        }
    }

    #[test]
    fn unsupported_baseline_is_identity_only_and_editing_it_is_explicit_failure() {
        let mut doc = original_document();
        assign_source_owners(&mut doc).unwrap();
        let mut root =
            fromstring(include_bytes!("../tests/fixtures/native_tikz_baseline.xml")).unwrap();
        let owner = root
            .find_mut(&qn("w:body"))
            .unwrap()
            .find_mut(&qn("w:sdt"))
            .unwrap();
        owner
            .find_mut(&qn("w:sdtPr"))
            .unwrap()
            .append(el("w:alias", &[("w:val", &format!("{OWNER}/blocks/0"))]));
        first_shape(owner)
            .find_mut(&format!("{{{WPS}}}spPr"))
            .unwrap()
            .append(el("a:scene3d", &[]));
        let mut xml = serialize(&root).unwrap();
        let manifest = bind_manifest(&mut doc, &mut xml).unwrap();
        let create = |document_xml| {
            DocxPackage {
                document_xml,
                manifest: Some(manifest.clone()),
                styles_xml: tex2word_backend::templates::load_styles_xml(),
                ..Default::default()
            }
            .to_bytes()
        };
        assert!(crate::roundtrip::to_latex(&create(xml.clone()), true)
            .unwrap()
            .unwrap()
            .contains(SOURCE));
        let mut current = fromstring(&xml).unwrap();
        edit_label(&mut current, "CHANGED");
        assert!(crate::roundtrip::to_latex(&create(serialize(&current).unwrap()), true).is_err());
    }

    #[test]
    fn explicit_writer_owners_handle_nested_figures_and_reordered_same_labels() {
        let template = fromstring(include_bytes!("../tests/fixtures/native_tikz_baseline.xml"))
            .unwrap()
            .find(&qn("w:body"))
            .unwrap()
            .find(&qn("w:sdt"))
            .unwrap()
            .clone();
        let mut doc = original_document();
        let Block::Figure(mut outer) = doc.blocks[0].clone() else {
            unreachable!()
        };
        let mut inner = outer.clone();
        inner.source = SOURCE.replace("blue!15", "red!15");
        outer.source = "\\begin{figure}Outer wrapper\\caption{Same caption}\\end{figure}".into();
        outer.blocks = vec![Block::Figure(inner)];
        doc.blocks.insert(0, Block::Figure(outer));
        assign_source_owners(&mut doc).unwrap();
        let mut wrapper = el("w:sdt", &[]);
        let mut props = el("w:sdtPr", &[]);
        props.append(el("w:tag", &[("w:val", "tex2word:figure")]));
        props.append(el("w:alias", &[("w:val", &format!("{OWNER}/blocks/0"))]));
        wrapper.append(props);
        let mut content = el("w:sdtContent", &[]);
        let mut nested = template.clone();
        nested.find_mut(&qn("w:sdtPr")).unwrap().append(el(
            "w:alias",
            &[("w:val", &format!("{OWNER}/blocks/0/blocks/0"))],
        ));
        content.append(nested);
        wrapper.append(content);
        let mut sibling = template;
        sibling
            .find_mut(&qn("w:sdtPr"))
            .unwrap()
            .append(el("w:alias", &[("w:val", &format!("{OWNER}/blocks/1"))]));
        let mut root = el("w:document", &[]);
        let mut body = el("w:body", &[]);
        // XML order intentionally differs from source order, as float scheduling can.
        body.append(sibling);
        body.append(wrapper);
        root.append(body);
        let mut xml = serialize(&root).unwrap();
        let manifest = bind_manifest(&mut doc, &mut xml).unwrap();
        let payload = json::parse(std::str::from_utf8(&manifest).unwrap()).unwrap();
        let bindings = payload
            .get(FIELD)
            .unwrap()
            .get("figures")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(bindings.len(), 2);
        assert_eq!(
            bindings[0].get("owner").unwrap().as_str(),
            Some(format!("{OWNER}/blocks/1").as_str())
        );
        assert_eq!(
            bindings[1].get("source").unwrap().as_str(),
            Some(SOURCE.replace("blue!15", "red!15").as_str())
        );
        let mut current = fromstring(&xml).unwrap();
        edit_label(
            &mut current.find_mut(&qn("w:body")).unwrap().children[1],
            "NESTEDAFTER",
        );
        let docx = DocxPackage {
            document_xml: serialize(&current).unwrap(),
            manifest: Some(manifest),
            styles_xml: tex2word_backend::templates::load_styles_xml(),
            ..Default::default()
        }
        .to_bytes();
        let mut recovered = doc.clone();
        reconcile(&docx, &mut recovered).unwrap();
        let Block::Figure(outer) = &recovered.blocks[0] else {
            unreachable!()
        };
        let Block::Figure(inner) = &outer.blocks[0] else {
            unreachable!()
        };
        assert!(inner.source.contains("NESTEDAFTER"));
        let Block::Figure(sibling) = &recovered.blocks[1] else {
            unreachable!()
        };
        assert_eq!(sibling.source, SOURCE);
        let mut bad = doc;
        let Block::Figure(sibling) = &mut bad.blocks[1] else {
            unreachable!()
        };
        sibling.roundtrip_owner = Some(format!("{OWNER}/blocks/0/blocks/0"));
        assert!(bind_manifest(&mut bad, &mut xml)
            .unwrap_err()
            .contains("source owners"));
    }

    #[test]
    fn ordinary_and_non_native_figures_drop_internal_owner_metadata() {
        let mut doc = original_document();
        assign_source_owners(&mut doc).unwrap();
        let mut body = el("w:body", &[]);
        let mut figure = el("w:sdt", &[]);
        let mut props = el("w:sdtPr", &[]);
        props.append(el("w:tag", &[("w:val", "tex2word:figure")]));
        props.append(el("w:alias", &[("w:val", &format!("{OWNER}/blocks/0"))]));
        figure.append(props);
        figure.append(el("w:sdtContent", &[]));
        body.append(figure);
        let mut root = el("w:document", &[]);
        root.append(body);
        let mut xml = serialize(&root).unwrap();
        let manifest = bind_manifest(&mut doc, &mut xml).unwrap();
        assert!(!String::from_utf8(manifest)
            .unwrap()
            .contains("roundtrip_owner"));
        assert!(!String::from_utf8(xml).unwrap().contains("native-figure"));
        let Block::Figure(figure) = &doc.blocks[0] else {
            unreachable!()
        };
        assert!(figure.roundtrip_owner.is_none());
    }

    #[test]
    fn native_drawings_outside_main_document_fail_with_the_part_name() {
        let docx = package(|_| {});
        let archive = Archive::new(&docx).unwrap();
        let mut members: Vec<_> = archive
            .names()
            .iter()
            .map(|name| (name.to_string(), archive.read(name).unwrap()))
            .collect();
        members.push((
            "word/footnotes.xml".into(),
            include_bytes!("../tests/fixtures/native_tikz_baseline.xml").to_vec(),
        ));
        let error =
            crate::roundtrip::to_latex(&tex2word_ooxml::zip::write(&members), true).unwrap_err();
        assert!(error.0.contains("word/footnotes.xml"), "{error}");
    }
}
