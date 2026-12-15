//! Round-trip support: the IR manifest embedded in the `.docx` (port of the
//! write/read side of `roundtrip.py`).

use std::sync::LazyLock;

use tex2word_backend::package::MANIFEST_PART;
use tex2word_frontend::docx_reader::{read_docx, read_docx_for_roundtrip};
use tex2word_ir::json::{self, DumpOptions, Value};
use tex2word_ir::re::Regex;
use tex2word_ir::walk::{inline_lists_mut, meta_inline_lists_mut};
use tex2word_ir::{pyos, pystr, Block, Document, FromJson, Inline, Paragraph, ToJson};
use tex2word_ooxml::{
    parse::fromstring,
    xml::{qn, Element},
    zip::Archive,
};

use crate::difflib;

mod text_edits;

pub const MANIFEST_VERSION: i64 = 1;

/// Indices of ordinary \ref nodes that target equations. The Python-shaped
/// IR has no field for this distinction, so preserve it as optional private
/// manifest metadata rather than changing the compatible IR JSON.
pub(crate) fn equation_bare_ref_indices(document: &Document) -> Vec<usize> {
    let mut index = 0;
    let mut bare = Vec::new();
    let mut collect = |inlines: &mut Vec<Inline>| {
        for inline in inlines {
            if let Inline::Ref(reference) = inline {
                if reference.equation_bare {
                    bare.push(index);
                }
                index += 1;
            }
        }
    };
    let mut document = document.clone();
    inline_lists_mut(&mut document.blocks, &mut collect);
    meta_inline_lists_mut(&mut document.meta, &mut collect);
    bare
}

pub(crate) fn restore_equation_bare_refs(
    document: &mut Document,
    indices: &[usize],
) -> Result<(), String> {
    if indices.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err("invalid ref_rendering.equation_bare_indices order".into());
    }
    let mut index = 0;
    let mut restore = |inlines: &mut Vec<Inline>| {
        for inline in inlines {
            if let Inline::Ref(reference) = inline {
                reference.equation_bare = indices.binary_search(&index).is_ok();
                index += 1;
            }
        }
    };
    inline_lists_mut(&mut document.blocks, &mut restore);
    meta_inline_lists_mut(&mut document.meta, &mut restore);
    if indices.last().is_some_and(|last| *last >= index) {
        return Err("ref_rendering.equation_bare_indices points past the IR".into());
    }
    Ok(())
}

/// The manifest `generated` time; honours `SOURCE_DATE_EPOCH`.
fn generated_timestamp() -> String {
    if let Ok(epoch) = std::env::var("SOURCE_DATE_EPOCH") {
        let e = pystr::strip(&epoch);
        if !e.is_empty() && e.chars().all(pystr::is_digit) {
            if let Some(secs) = pystr::parse_int(e) {
                return pyos::utc_isoformat(secs);
            }
        }
    }
    pyos::utc_isoformat(pyos::now_secs())
}

/// Serialise the IR + provenance into the manifest JSON bytes.
pub fn build_manifest(doc: &Document) -> Vec<u8> {
    let labels: Vec<(String, Value)> = doc
        .labels
        .iter()
        .map(|(key, info)| {
            (
                key.clone(),
                Value::Object(vec![
                    ("bookmark".into(), Value::Str(info.bookmark.clone())),
                    ("kind".into(), Value::Str(info.kind.clone())),
                    ("counter".into(), Value::Str(info.counter_name.clone())),
                ]),
            )
        })
        .collect();
    let mut payload_fields = vec![
        ("tool".into(), Value::Str("tex2word".into())),
        ("manifest_version".into(), Value::Int(MANIFEST_VERSION)),
        ("generated".into(), Value::Str(generated_timestamp())),
        ("labels".into(), Value::Object(labels)),
        ("ir".into(), doc.to_json()),
    ];
    let bare_refs = equation_bare_ref_indices(doc);
    if !bare_refs.is_empty() {
        payload_fields.push((
            "ref_rendering".into(),
            Value::Object(vec![(
                "equation_bare_indices".into(),
                Value::Array(
                    bare_refs
                        .into_iter()
                        .map(|index| Value::Int(index as i64))
                        .collect(),
                ),
            )]),
        ));
    }
    let payload = Value::Object(payload_fields);
    json::dumps(
        &payload,
        DumpOptions {
            ensure_ascii: false,
            indent: Some(2),
            sort_keys: true,
            compact: false,
        },
    )
    .into_bytes()
}

/// The parsed manifest payload from a `.docx`, or `None` if absent.
pub fn read_manifest(docx_bytes: &[u8]) -> Result<Option<Value>, String> {
    let zf = Archive::new(docx_bytes)?;
    if !zf.names().contains(&MANIFEST_PART) {
        return Ok(None);
    }
    let bytes = zf.read(MANIFEST_PART)?;
    let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
    json::parse(&text).map(Some).map_err(|e| e.to_string())
}

/// Reconstruct the IR document from the manifest.
pub fn recover_ir(docx_bytes: &[u8]) -> Result<Option<Document>, String> {
    let Some(payload) = read_manifest(docx_bytes)? else {
        return Ok(None);
    };
    match payload.get("ir") {
        Some(ir) => {
            let mut document = Document::from_json(ir).map_err(|e| e.to_string())?;
            let indices = match payload.get("ref_rendering") {
                None => Vec::new(),
                Some(metadata) => metadata
                    .get("equation_bare_indices")
                    .and_then(Value::as_array)
                    .ok_or_else(|| "invalid ref_rendering metadata in manifest".to_string())?
                    .iter()
                    .map(|value| {
                        value
                            .as_i64()
                            .filter(|index| *index >= 0)
                            .and_then(|index| usize::try_from(index).ok())
                            .ok_or_else(|| "invalid equation-bare reference index".to_string())
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            };
            restore_equation_bare_refs(&mut document, &indices)?;
            Ok(Some(document))
        }
        None => Ok(None),
    }
}

/// A failure the reference lets escape from `to_latex`: an unreadable
/// package or manifest, or a writer `KeyError` on the manifest path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoundtripError(pub String);

impl std::fmt::Display for RoundtripError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RoundtripError {}

fn write(doc: &Document) -> Result<String, RoundtripError> {
    tex2word_latex::write_latex(doc).map_err(|e| RoundtripError(e.0))
}

/// Convert a `.docx` back to LaTeX.
///
/// Prefers the embedded manifest (the exact IR). With `reconcile` the
/// manifest IR is merged with the freshly read document by
/// [`reconcile_blocks`]: an unedited document reconciles to identity, while
/// prose edited in Word is picked up. A foreign `.docx` (no manifest) is read
/// structurally. `Ok(None)` when the document can't be read at all.
pub fn to_latex(docx_bytes: &[u8], reconcile: bool) -> Result<Option<String>, RoundtripError> {
    let manifest_doc = recover_ir(docx_bytes).map_err(RoundtripError)?;
    let Some(mut manifest_doc) = manifest_doc else {
        let mut document = match read_docx(docx_bytes, None) {
            Ok(document) => document,
            Err(error) if error.is_native_math_error() => {
                return Err(RoundtripError(error.to_string()));
            }
            Err(_) => return Ok(None),
        };
        crate::native_drawing_roundtrip::recover_unbound_figures(docx_bytes, &mut document)
            .map_err(RoundtripError)?;
        return Ok(tex2word_latex::write_latex(&document).ok());
    };
    if !reconcile {
        return write(&manifest_doc).map(Some);
    }
    crate::native_drawing_roundtrip::reconcile(docx_bytes, &mut manifest_doc)
        .map_err(RoundtripError)?;
    // map sanitized bookmarks back to the original label keys (last wins)
    let mut label_map: Vec<(String, String)> = Vec::new();
    for (key, info) in manifest_doc.labels.iter() {
        match label_map.iter_mut().find(|(b, _)| *b == info.bookmark) {
            Some(slot) => slot.1 = key.clone(),
            None => label_map.push((info.bookmark.clone(), key.clone())),
        }
    }
    // Column declarations are bound to editable native sections. A damaged
    // binding must never fall back to the old source and resurrect its layout.
    let column_changes = |blocks: &[Block]| -> Vec<i64> {
        blocks
            .iter()
            .filter_map(|block| match block {
                Block::ColumnChange(change) => Some(change.columns),
                _ => None,
            })
            .collect()
    };
    let original_columns = column_changes(&manifest_doc.blocks);
    let class_pages = |blocks: &[Block]| -> Vec<(String, String)> {
        let mut pages = Vec::new();
        tex2word_ir::walk::for_each_node(blocks, |node| {
            if let tex2word_ir::walk::NodeRef::Block(Block::ClassPage(page)) = node {
                pages.push((page.source_command.clone(), page.profile.clone()));
            }
        });
        pages
    };
    let original_class_pages = class_pages(&manifest_doc.blocks);
    let chapters = |blocks: &[Block]| {
        let mut headings = Vec::new();
        tex2word_ir::walk::for_each_node(blocks, |node| {
            if let tex2word_ir::walk::NodeRef::Block(Block::Heading(heading)) = node {
                if heading.source_command.as_deref() == Some("chapter") {
                    headings.push((
                        heading.level,
                        heading.numbered,
                        heading.appendix,
                        heading.chapter_profile.clone(),
                        heading.chapter_class_size,
                    ));
                }
            }
        });
        headings
    };
    let original_chapters = chapters(&manifest_doc.blocks);
    let spanning_source_less_figures = |blocks: &[Block]| {
        let mut figures = Vec::new();
        tex2word_ir::walk::for_each_node(blocks, |node| {
            if let tex2word_ir::walk::NodeRef::Block(Block::Figure(figure)) = node {
                if figure.spanning && figure.source.is_empty() {
                    figures.push((figure.spanning, figure.caption_numbered));
                }
            }
        });
        figures
    };
    let original_spanning_figures = spanning_source_less_figures(&manifest_doc.blocks);
    let source_inline_math = source_native_inline_math_count(&manifest_doc);
    let current_inline_math =
        package_native_inline_math_count(docx_bytes).map_err(RoundtripError)?;

    let current = match read_docx_for_roundtrip(docx_bytes, Some(&label_map)) {
        Ok(c) => c,
        Err(error) if error.is_native_math_error() => {
            return Err(RoundtripError(format!(
                "native math content could not be reconciled: {error}"
            )));
        }
        Err(error) if error.is_native_table_error() => {
            return Err(RoundtripError(format!(
                "native table content could not be reconciled: {error}"
            )));
        }
        Err(error) if error.is_native_figure_error() => {
            return Err(RoundtripError(format!(
                "native figure content could not be reconciled: {error}"
            )));
        }
        Err(error) if !original_columns.is_empty() => {
            return Err(RoundtripError(format!(
                "native column layout could not be reconciled: {error}"
            )));
        }
        Err(error) if !original_class_pages.is_empty() => {
            return Err(RoundtripError(format!(
                "native class-page content could not be reconciled: {error}"
            )));
        }
        Err(error) if !original_chapters.is_empty() => {
            return Err(RoundtripError(format!(
                "native chapter content could not be reconciled: {error}"
            )));
        }
        Err(error) if source_inline_math > 0 || current_inline_math > 0 => {
            return Err(RoundtripError(format!(
                "native inline math could not be reconciled: {error}"
            )));
        }
        Err(_) => return write(&manifest_doc).map(Some),
    };

    if source_inline_math != current_inline_math {
        return Err(RoundtripError(format!(
            "native inline math count changed ({source_inline_math} source, {current_inline_math} native); inserted or deleted formulas need source owners before reconciliation",
        )));
    }
    let archive = Archive::new(docx_bytes).map_err(RoundtripError)?;
    let root = fromstring(&archive.read("word/document.xml").map_err(RoundtripError)?)
        .map_err(|error| RoundtripError(format!("invalid word/document.xml: {error}")))?;
    reconcile_source_notes(&archive, &root, &mut manifest_doc).map_err(RoundtripError)?;
    if !original_columns.is_empty()
        && (manifest_doc.meta.columns != current.meta.columns
            || original_columns != column_changes(&current.blocks))
    {
        return Err(RoundtripError(
            "native column layout metadata changed or was removed; original column declarations cannot be restored automatically".into(),
        ));
    }
    if !original_class_pages.is_empty() && original_class_pages != class_pages(&current.blocks) {
        return Err(RoundtripError(
            "native class-page ownership changed or was removed; original class-generated prose cannot be restored automatically".into(),
        ));
    }
    if !original_chapters.is_empty() && original_chapters != chapters(&current.blocks) {
        return Err(RoundtripError(
            "native chapter ownership changed or was removed; original chapter content cannot be restored automatically".into(),
        ));
    }
    if !original_spanning_figures.is_empty()
        && original_spanning_figures != spanning_source_less_figures(&current.blocks)
    {
        return Err(RoundtripError(
            "native figure ownership changed or was removed; original spanning figure content cannot be restored automatically".into(),
        ));
    }
    // Restore the cell-text anchor before diffing. Otherwise a cell change
    // and a neighbouring prose change form a single opaque replacement.
    text_edits::reconcile_tables(&root, &mut manifest_doc, &current);
    let mut merged = reconcile_blocks(&manifest_doc.blocks, &current.blocks);
    // Keep the original anchors and all existing semantic reconciliation.
    // A displayed citation can put several blocks in one opaque replacement.
    text_edits::recover_plain_appends(&root, &mut merged);
    let merged_doc = Document {
        blocks: merged,
        ..manifest_doc
    };
    write(&merged_doc).map(Some)
}

fn active_note_references(
    root: &Element,
    reference: &str,
) -> Result<std::collections::BTreeSet<String>, String> {
    fn visit(
        node: &Element,
        reference: &str,
        ids: &mut std::collections::BTreeSet<String>,
        duplicate: &mut bool,
    ) -> Result<(), String> {
        if node.is(&qn("w:del")) || node.is(&qn("w:moveFrom")) {
            return Ok(());
        }
        if node.is(&qn(reference)) {
            let id = node
                .get(&qn("w:id"))
                .ok_or_else(|| format!("active {reference} has no note id"))?;
            *duplicate |= !ids.insert(id.to_string());
        }
        for child in &node.children {
            visit(child, reference, ids, duplicate)?;
        }
        Ok(())
    }
    let mut ids = std::collections::BTreeSet::new();
    let mut duplicate = false;
    visit(root, reference, &mut ids, &mut duplicate)?;
    if duplicate {
        return Err(format!(
            "active {reference} ids are duplicated and cannot be mapped to source notes"
        ));
    }
    Ok(ids)
}

fn note_part_ids(
    archive: &Archive<'_>,
    part: &str,
    note_tag: &str,
) -> Result<std::collections::BTreeSet<String>, String> {
    if !archive.names().contains(&part) {
        return Ok(Default::default());
    }
    let root =
        fromstring(&archive.read(part)?).map_err(|error| format!("invalid {part}: {error}"))?;
    let mut ids = std::collections::BTreeSet::new();
    for note in root.iter(Some(&qn(note_tag))) {
        let Some(id) = note.get(&qn("w:id")) else {
            return Err(format!("note in {part} has no id"));
        };
        // The standard separator records use negative and zero IDs; only
        // positive IDs correspond to source notes.
        if id.parse::<i64>().is_ok_and(|value| value > 0) && !ids.insert(id.to_string()) {
            return Err(format!("{part} contains duplicate note id {id}"));
        }
    }
    Ok(ids)
}

fn source_note_count(document: &Document, footnote: bool) -> usize {
    let mut count = 0;
    let mut visit = |node: tex2word_ir::walk::NodeRef<'_>| {
        if let tex2word_ir::walk::NodeRef::Inline(inline) = node {
            count += usize::from(matches!(
                (footnote, inline),
                (true, Inline::Footnote(_)) | (false, Inline::Endnote(_))
            ));
        }
    };
    tex2word_ir::walk::for_each_node(&document.blocks, &mut visit);
    tex2word_ir::walk::meta_for_each_node(&document.meta, &mut visit);
    count
}

fn remove_source_notes(document: &mut Document, footnote: bool) {
    let mut remove = |inlines: &mut Vec<Inline>| {
        inlines.retain(|inline| {
            !matches!(
                (footnote, inline),
                (true, Inline::Footnote(_)) | (false, Inline::Endnote(_))
            )
        });
    };
    tex2word_ir::walk::inline_lists_mut(&mut document.blocks, &mut remove);
    tex2word_ir::walk::meta_inline_lists_mut(&mut document.meta, &mut remove);
}

/// Keep source notes only when each active native reference still maps to a
/// complete note part. A fully deleted reference set makes its notes orphaned.
fn reconcile_source_notes(
    archive: &Archive<'_>,
    root: &Element,
    document: &mut Document,
) -> Result<(), String> {
    for (footnote, reference, note_tag, part) in [
        (
            true,
            "w:footnoteReference",
            "w:footnote",
            "word/footnotes.xml",
        ),
        (
            false,
            "w:endnoteReference",
            "w:endnote",
            "word/endnotes.xml",
        ),
    ] {
        let active = active_note_references(root, reference)?;
        if active.is_empty() {
            if source_note_count(document, footnote) > 0 {
                remove_source_notes(document, footnote);
            }
            continue;
        }
        let available = note_part_ids(archive, part, note_tag)?;
        let source_count = source_note_count(document, footnote);
        if active != available || active.len() != source_count {
            return Err(format!(
                "active {reference} ids do not map one-to-one to source notes ({}/{}, source notes {source_count})",
                active.len(), available.len()
            ));
        }
    }
    Ok(())
}

// --------------------------------------------------------------------------- //
// Block-level reconciliation (manifest = exact source, current = Word edits)
// --------------------------------------------------------------------------- //

static WS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s{}]+"));
static CITE_ARTIFACT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\d[^\]]*\]|\(\s*\)"));

/// Stable prose: `Text` through styling wrappers, excluding math, citations,
/// refs and footnotes (which the reader renders differently).
fn prose_text(inlines: &[Inline]) -> String {
    prose_projection(inlines, false)
}

/// Fallback edits must be compared to what Word actually displays. Plain
/// citations are read back as Text, so include their rendered text here only.
fn fallback_display_text(inlines: &[Inline]) -> String {
    prose_projection(inlines, true)
}

fn prose_projection(inlines: &[Inline], display_citations: bool) -> String {
    let mut out = String::new();
    for n in inlines {
        match n {
            Inline::Text(t) => out.push_str(&t.value),
            Inline::Emphasis(e) => out.push_str(&prose_projection(&e.inlines, display_citations)),
            Inline::Link(l) => out.push_str(&prose_projection(&l.inlines, display_citations)),
            Inline::Colored(c) => out.push_str(&prose_projection(&c.inlines, display_citations)),
            Inline::FontSize(f) => out.push_str(&prose_projection(&f.inlines, display_citations)),
            Inline::RawInline(raw) => {
                if let Some(display) = &raw.display_fallback {
                    out.push_str(display);
                }
            }
            Inline::Cite(cite) if display_citations => {
                if let Some(rendered) = &cite.rendered {
                    out.push_str(rendered);
                } else {
                    let keys = cite.keys.join(", ");
                    if cite.mode == "paren" {
                        out.push_str(&format!("[{keys}]"));
                    } else {
                        out.push_str(&keys);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn norm(s: &str) -> String {
    let s = CITE_ARTIFACT.sub("", s);
    pystr::lower(&WS.sub("", &s)).replace([':', '_'], "")
}

const MATH_SYNONYMS: [(&str, &str); 8] = [
    (r"\displaystyle", ""),
    (r"\rightarrow", r"\to"),
    (r"\colon", ":"),
    (r"\begin{matrix}", ""),
    (r"\end{matrix}", ""),
    (r"\left\|", r"\left|"),
    (r"\right\|", r"\right|"),
    (r"\|", "|"),
];

/// A display-math fingerprint stable across the reader's OMML->LaTeX spelling.
fn math_sig(latex: &str) -> String {
    let mut latex = latex.to_string();
    for (a, b) in MATH_SYNONYMS {
        latex = latex.replace(a, b);
    }
    norm(&latex)
}

// Count only source formulas rendered to editable native OMML. Unsupported
// raw/image math is outside this gate and must not trigger a false deletion.
fn source_native_inline_math_count(document: &Document) -> usize {
    // Footnote.inlines is a compatibility fallback. With a block body the
    // writer emits only blocks, so the generic IR walk would count twice.
    let mut projected = document.clone();
    let mut select_note_body = |inlines: &mut Vec<Inline>| {
        for inline in inlines {
            if let Inline::Footnote(note) = inline {
                if !note.blocks.is_empty() {
                    note.inlines.clear();
                }
            }
        }
    };
    tex2word_ir::walk::inline_lists_mut(&mut projected.blocks, &mut select_note_body);
    tex2word_ir::walk::meta_inline_lists_mut(&mut projected.meta, &mut select_note_body);
    let mut count = 0;
    let mut visit = |node: tex2word_ir::walk::NodeRef<'_>| {
        if let tex2word_ir::walk::NodeRef::Inline(Inline::Math(math)) = node {
            if tex2word_math::omml::render_inline(&math.latex).is_ok() {
                count += 1;
            }
        }
    };
    tex2word_ir::walk::for_each_node(&projected.blocks, &mut visit);
    tex2word_ir::walk::meta_for_each_node(&projected.meta, &mut visit);
    count
}

// The reader deliberately flattens captions and does not recover note
// bodies. Their formulas still exist as editable native OMML, so counting
// the lossy readback IR would turn an unchanged caption/note into a deletion.
fn package_native_inline_math_count(docx_bytes: &[u8]) -> Result<usize, String> {
    fn count(element: &Element) -> usize {
        if ["m:oMathPara", "w:del", "w:moveFrom"]
            .iter()
            .any(|tag| element.is(&qn(tag)))
        {
            return 0;
        }
        if element.is(&qn("w:p")) {
            let instructions: String = element
                .iter(Some(&qn("w:instrText")))
                .iter()
                .map(|field| field.itertext())
                .collect();
            if instructions.contains("SEQ Equation") {
                return 0;
            }
        }
        if element.is(&qn("m:oMath")) {
            return 1;
        }
        element.children.iter().map(count).sum()
    }
    let archive = Archive::new(docx_bytes)?;
    let mut total = 0;
    for part in [
        "word/document.xml",
        "word/footnotes.xml",
        "word/endnotes.xml",
    ] {
        if archive.names().contains(&part) {
            let xml = archive.read(part)?;
            let root = fromstring(&xml)
                .map_err(|error| format!("native inline math inventory in {part}: {error}"))?;
            total += count(&root);
        }
    }
    Ok(total)
}

// Compare with what our native writer actually exposes to the same reader.
// The source can spell the same math differently (big delimiters, aliases,
// redundant braces), so source-vs-reader string inequality is not an edit.
fn native_math_unchanged(source: &str, current: &str, display: bool) -> bool {
    let rendered = if display {
        tex2word_math::omml::render_block_lines(source, true)
    } else {
        tex2word_math::omml::render_inline(source).map(|math| vec![math])
    };
    let Ok(rendered) = rendered else {
        return false;
    };
    let [math] = rendered.as_slice() else {
        return false;
    };
    let Ok(baseline) = tex2word_math::omml_reader::omath_to_latex(math) else {
        return false;
    };
    // Whitespace is significant inside \text; do not lowercase variables.
    baseline == current
}

fn math_inlines<'a>(inlines: &'a [Inline], out: &mut Vec<&'a str>) {
    for inline in inlines {
        if let Inline::Math(math) = inline {
            out.push(&math.latex);
        } else if let Some(children) = wrapper_inlines(inline) {
            math_inlines(children, out);
        }
    }
}

fn apply_math_inlines(inlines: &mut [Inline], edits: &[String], index: &mut usize) {
    for inline in inlines {
        match inline {
            Inline::Math(math) => {
                math.latex = edits[*index].clone();
                *index += 1;
            }
            Inline::Emphasis(span) => apply_math_inlines(&mut span.inlines, edits, index),
            Inline::Link(span) => apply_math_inlines(&mut span.inlines, edits, index),
            Inline::Colored(span) => apply_math_inlines(&mut span.inlines, edits, index),
            Inline::FontSize(span) => apply_math_inlines(&mut span.inlines, edits, index),
            _ => {}
        }
    }
}

/// One-to-one native math runs retain their source wrappers and take edited
/// OMML content. Counts must agree; insertions/deletions need stronger owners.
fn merge_inline_math(original: &Paragraph, current: &Paragraph) -> Paragraph {
    let (mut old_math, mut new_math) = (Vec::new(), Vec::new());
    math_inlines(&original.inlines, &mut old_math);
    math_inlines(&current.inlines, &mut new_math);
    if old_math.is_empty() || old_math.len() != new_math.len() {
        return original.clone();
    }
    let edits: Vec<String> = old_math
        .iter()
        .zip(new_math)
        .map(|(old, new)| {
            if native_math_unchanged(old, new, false) {
                (*old).to_string()
            } else {
                new.to_string()
            }
        })
        .collect();
    let mut merged = original.clone();
    apply_math_inlines(&mut merged.inlines, &edits, &mut 0);
    merged
}

fn paragraphs_prose<'a>(blocks: impl Iterator<Item = &'a Block>) -> Vec<String> {
    blocks
        .filter_map(|b| match b {
            Block::Paragraph(p) => Some(prose_text(&p.inlines)),
            _ => None,
        })
        .collect()
}

/// A normalized (kind, text) key robust to lossy round-tripping.
fn block_signature(block: &Block) -> (String, String) {
    match block {
        Block::ColumnChange(change) => ("column-change".into(), change.columns.to_string()),
        Block::MathBlock(m) => ("math".into(), math_sig(&m.latex)),
        Block::Heading(h) if h.source_command.as_deref() == Some("chapter") => (
            format!("source-chapter:{}:{}", h.level, h.numbered),
            h.label.clone().unwrap_or_default(),
        ),
        Block::Figure(figure) if figure.spanning && figure.source.is_empty() => {
            ("source-less-spanning-figure".into(), String::new())
        }
        Block::Heading(h) => (format!("h{}", h.level), norm(&prose_text(&h.inlines))),
        Block::TableOfContents(toc)
            if matches!(toc.kind.as_str(), "contents" | "figures" | "tables")
                && toc.page_break_before.is_some() =>
        {
            (format!("source-toc:{}", toc.kind), String::new())
        }
        Block::Paragraph(p) => ("p".into(), norm(&prose_text(&p.inlines))),
        Block::AbstractSection(section) => (
            "abstract-section".into(),
            section.source_environment.clone(),
        ),
        Block::ClassPage(page) => (
            "class-page".into(),
            format!("{}:{}", page.source_command, page.profile),
        ),
        // Region identity is structural: an edit inside must not turn it into
        // an unmatched opaque replacement and discard the user's new prose.
        Block::LayoutRegion(region) => (
            "layout-region".into(),
            format!("{}:{}", region.source_environment, region.columns),
        ),
        Block::ItemList(l) => {
            let text = paragraphs_prose(l.items.iter().flat_map(|it| it.blocks.iter())).join(" ");
            ("list".into(), norm(&text))
        }
        Block::Table(t) => {
            let text = paragraphs_prose(
                t.rows
                    .iter()
                    .flat_map(|r| r.cells.iter())
                    .flat_map(|c| c.blocks.iter()),
            )
            .join(" ");
            ("table".into(), norm(&text))
        }
        Block::Figure(f) => {
            let cap = norm(&prose_text(f.caption.as_deref().unwrap_or(&[])));
            let img = f.image.as_ref().map(|i| i.path.as_str()).unwrap_or("");
            ("figure".into(), cap + img)
        }
        other => (other.type_name().to_string(), String::new()),
    }
}

fn is_para(b: &Block) -> bool {
    matches!(b, Block::Paragraph(_))
}

fn is_editable_body_or_break(block: &Block) -> bool {
    matches!(block, Block::Paragraph(_) | Block::PageBreak(_))
}

/// Merge the exact `original` (manifest) blocks with `current` (edited), a
/// manifest-biased anchored merge over `difflib` opcodes:
///
/// - `equal` -> the original block (with review comments from the matching
///   read-back paragraph grafted on);
/// - `replace` of one paragraph by one paragraph, possibly with native page
///   requests -> the edit (pure prose) or an inline merge (mixed paragraph),
///   retaining current page requests; any other `replace` keeps the original;
/// - `insert` -> kept when the whole run is paragraphs or native page requests;
/// - `delete` -> paragraphs, native page requests and editable expanded class
///   pages dropped; opaque semantic blocks kept.
pub fn reconcile_blocks(original: &[Block], current: &[Block]) -> Vec<Block> {
    // A changed equation beside another changed semantic block can belong
    // to one large `replace` opcode. Its source label is a stronger anchor
    // than its edited content, provided that owner is unique on both sides.
    // Never infer owners from positions, repeated labels or multiline math.
    let single_line = |math: &tex2word_ir::MathBlock| {
        math.line_labels.len() <= 1 && !math.latex.contains(r"\\") && !math.latex.contains(r"\cr")
    };
    let owned_equations: Vec<&str> = original
        .iter()
        .filter_map(|block| {
            let Block::MathBlock(math) = block else {
                return None;
            };
            let label = math.label.as_deref().filter(|label| !label.is_empty())?;
            if !single_line(math) {
                return None;
            }
            let same_owner = |block: &&Block| {
                matches!(block, Block::MathBlock(candidate)
            if candidate.label.as_deref() == Some(label))
            };
            if original.iter().filter(same_owner).count() != 1 {
                return None;
            }
            let mut matches = current.iter().filter(same_owner);
            match (matches.next(), matches.next()) {
                (Some(Block::MathBlock(candidate)), None)
                    if candidate.numbered == math.numbered && single_line(candidate) =>
                {
                    Some(label)
                }
                _ => None,
            }
        })
        .collect();
    let signature = |block: &Block| {
        if let Block::MathBlock(math) = block {
            if let Some(label) = math
                .label
                .as_deref()
                .filter(|label| owned_equations.contains(label))
            {
                return ("owned-equation".into(), label.to_string());
            }
        }
        block_signature(block)
    };
    let osig: Vec<_> = original.iter().map(&signature).collect();
    let csig: Vec<_> = current.iter().map(&signature).collect();
    let opcodes = difflib::get_opcodes(&osig, &csig);
    let mut out = Vec::new();
    for op in opcodes {
        let (orig_run, cur_run) = (&original[op.i1..op.i2], &current[op.j1..op.j2]);
        match op.tag {
            "equal" => out.extend(
                orig_run
                    .iter()
                    .zip(cur_run)
                    .map(|(o, c)| graft_comments(o, c)),
            ),
            "delete" => out.extend(
                orig_run
                    .iter()
                    .filter(|b| !is_editable_body_or_break(b) && !matches!(b, Block::ClassPage(_)))
                    .cloned(),
            ),
            "insert" => {
                // OOXML can move existing tables and other opaque blocks,
                // grouping them with genuinely new prose in one insertion.
                // Preserve only the editable body changes; accepting the
                // whole mixed run would duplicate opaque source structures.
                out.extend(
                    cur_run
                        .iter()
                        .filter(|b| is_editable_body_or_break(b))
                        .cloned(),
                );
            }
            _ => {
                if let ([Block::MathBlock(original)], [Block::MathBlock(current)]) =
                    (orig_run, cur_run)
                {
                    if original.label == current.label
                        && original.numbered == current.numbered
                        && original.line_labels.len() <= 1
                    {
                        let mut merged = original.clone();
                        if !native_math_unchanged(&original.latex, &current.latex, true) {
                            merged.latex = current.latex.clone();
                        }
                        out.push(Block::MathBlock(merged));
                        continue;
                    }
                }
                // Deleting a native control can join its source PageBreak to
                // an adjacent prose replacement. Keep that Word edit instead
                // of reviving the break from the manifest's larger opcode.
                let orig_paragraphs: Vec<_> =
                    orig_run.iter().filter(|block| is_para(block)).collect();
                let cur_paragraphs: Vec<_> =
                    cur_run.iter().filter(|block| is_para(block)).collect();
                if orig_paragraphs.len() == 1
                    && cur_paragraphs.len() == 1
                    && orig_run.iter().all(is_editable_body_or_break)
                    && cur_run.iter().all(is_editable_body_or_break)
                {
                    let pure_prose = match orig_paragraphs[0] {
                        Block::Paragraph(p) => !has_unreliable_inline(&p.inlines),
                        _ => false,
                    };
                    let paragraph = if pure_prose {
                        cur_paragraphs[0].clone()
                    } else {
                        reconcile_inline(orig_paragraphs[0], cur_paragraphs[0])
                    };
                    out.extend(cur_run.iter().map(|block| {
                        if is_para(block) {
                            paragraph.clone()
                        } else {
                            block.clone()
                        }
                    }));
                } else {
                    out.extend(orig_run.iter().cloned());
                }
            }
        }
    }
    out
}

/// Inline nodes whose rendering injects prose or is unmergeable.
fn is_opaque(n: &Inline) -> bool {
    matches!(n, Inline::Cite(_) | Inline::Ref(_))
        || matches!(n, Inline::RawInline(raw) if raw.display_fallback.is_none())
}

fn has_display_fallback(n: &Inline) -> bool {
    matches!(n, Inline::RawInline(raw) if raw.display_fallback.is_some())
}

/// Inline nodes the reader renders differently from the manifest.
fn is_unreliable(n: &Inline) -> bool {
    matches!(
        n,
        Inline::Math(_)
            | Inline::Cite(_)
            | Inline::Ref(_)
            | Inline::Footnote(_)
            | Inline::Endnote(_)
            | Inline::Image(_)
            | Inline::RawInline(_)
            | Inline::IndexEntry(_)
    )
}

fn wrapper_inlines(n: &Inline) -> Option<&[Inline]> {
    match n {
        Inline::Emphasis(e) => Some(&e.inlines),
        Inline::Link(l) => Some(&l.inlines),
        Inline::Colored(c) => Some(&c.inlines),
        Inline::FontSize(f) => Some(&f.inlines),
        _ => None,
    }
}

fn contains(inlines: &[Inline], pred: fn(&Inline) -> bool) -> bool {
    inlines
        .iter()
        .any(|n| pred(n) || wrapper_inlines(n).is_some_and(|inner| contains(inner, pred)))
}

fn has_unreliable_inline(inlines: &[Inline]) -> bool {
    contains(inlines, is_unreliable)
}

fn is_merge_semantic(n: &Inline) -> bool {
    matches!(
        n,
        Inline::Math(_) | Inline::Footnote(_) | Inline::Endnote(_) | Inline::Image(_)
    )
}

/// Prose segments around the top-level semantic nodes.
fn split_semantic(inlines: &[Inline]) -> (Vec<Vec<Inline>>, Vec<Inline>) {
    let mut segments: Vec<Vec<Inline>> = vec![Vec::new()];
    let mut sem = Vec::new();
    for n in inlines {
        if is_merge_semantic(n) {
            sem.push(n.clone());
            segments.push(Vec::new());
        } else {
            segments.last_mut().unwrap().push(n.clone());
        }
    }
    (segments, sem)
}

fn sem_key(n: &Inline) -> (String, String) {
    match n {
        Inline::Math(m) => ("math".into(), math_sig(&m.latex)),
        Inline::Image(i) => ("img".into(), i.path.clone()),
        Inline::Footnote(f) => ("fn".into(), norm(&prose_text(&f.inlines))),
        Inline::Endnote(e) => ("fn".into(), norm(&prose_text(&e.inlines))),
        _ => ("fn".into(), String::new()),
    }
}

/// Merge a prose edit into a mixed paragraph, keeping the manifest's math,
/// footnotes and images; anything risky keeps the manifest paragraph.
fn reconcile_inline(original: &Block, current: &Block) -> Block {
    let (Block::Paragraph(o), Block::Paragraph(c)) = (original, current) else {
        return original.clone();
    };
    let updated = Block::Paragraph(merge_inline_math(o, c));
    let Block::Paragraph(o) = &updated else {
        unreachable!()
    };
    let original = &updated;
    let fallback_edited = contains(&o.inlines, has_display_fallback)
        && fallback_display_text(&o.inlines) != fallback_display_text(&c.inlines);
    if contains(&o.inlines, is_opaque) {
        // A visible fallback is editable prose, even beside an opaque native
        // reference. Never revive its old primitive after a visible Word edit.
        if fallback_edited {
            return current.clone();
        }
        if contains(&o.inlines, |n| matches!(n, Inline::Ref(_))) {
            let mut edited = o.clone();
            if text_edits::update_run(&mut edited.inlines, &c.inlines) == Some(true) {
                return Block::Paragraph(edited);
            }
        }
        return original.clone();
    }
    let (o_prose, o_sem) = split_semantic(&o.inlines);
    let (c_prose, c_sem) = split_semantic(&c.inlines);
    if o_sem.len() != c_sem.len() || o_prose.len() != c_prose.len() {
        return if fallback_edited {
            current.clone()
        } else {
            original.clone()
        };
    }
    if o_sem
        .iter()
        .zip(&c_sem)
        .any(|(a, b)| sem_key(a) != sem_key(b))
    {
        return if fallback_edited {
            current.clone()
        } else {
            original.clone()
        };
    }
    let mut merged = Vec::new();
    for (i, o_seg) in o_prose.iter().enumerate() {
        let c_seg = &c_prose[i];
        let unchanged = if contains(o_seg, has_display_fallback) {
            fallback_display_text(o_seg) == fallback_display_text(c_seg)
        } else {
            norm(&prose_text(o_seg)) == norm(&prose_text(c_seg))
        };
        if unchanged {
            merged.extend(o_seg.iter().cloned());
        } else {
            merged.extend(c_seg.iter().cloned());
        }
        if i < o_sem.len() {
            merged.push(o_sem[i].clone());
        }
    }
    Block::Paragraph(Paragraph {
        inlines: merged,
        ..o.clone()
    })
}

/// Keep the original block, adding review comments from the matching
/// read-back paragraph that the manifest doesn't already carry.
fn graft_comments(original: &Block, current: &Block) -> Block {
    if let (Block::MathBlock(original), Block::MathBlock(current)) = (original, current) {
        let mut merged = original.clone();
        if original.line_labels.len() <= 1
            && !native_math_unchanged(&original.latex, &current.latex, true)
        {
            merged.latex = current.latex.clone();
        }
        return Block::MathBlock(merged);
    }
    // These audited pages contain editable expanded prose, not an opaque
    // source call. Native deletions, formatting and pagination win outright.
    if let (Block::ClassPage(_), Block::ClassPage(_)) = (original, current) {
        return current.clone();
    }
    if let (Block::Table(original), Block::Table(current)) = (original, current) {
        // A matching native grid owns vertical merges and their position.
        // Retain source-only column specifications and cell inline semantics.
        if original.rows.len() == current.rows.len()
            && original.rows.iter().zip(&current.rows).all(|(old, new)| {
                old.cells.len() == new.cells.len()
                    && old
                        .cells
                        .iter()
                        .zip(&new.cells)
                        .all(|(old, new)| old.colspan == new.colspan)
            })
        {
            let mut table = original.clone();
            for (old_row, new_row) in table.rows.iter_mut().zip(&current.rows) {
                for (old_cell, new_cell) in old_row.cells.iter_mut().zip(&new_row.cells) {
                    old_cell.rowspan = new_cell.rowspan;
                    if new_cell.vertical_align.is_some() {
                        old_cell.vertical_align = new_cell.vertical_align.clone();
                    }
                    old_cell.blocks = reconcile_blocks(&old_cell.blocks, &new_cell.blocks);
                }
            }
            return Block::Table(table);
        }
    }
    if let (Block::TableOfContents(original), Block::TableOfContents(current)) = (original, current)
    {
        if matches!(original.kind.as_str(), "contents" | "figures" | "tables")
            && original.page_break_before.is_some()
            && current.kind == original.kind
            && current.page_break_before.is_some()
        {
            return Block::TableOfContents(tex2word_ir::TableOfContents {
                page_break_before: current.page_break_before,
                ..original.clone()
            });
        }
    }
    if let (Block::Heading(original), Block::Heading(current)) = (original, current) {
        if original.source_command.as_deref() == Some("chapter")
            && current.source_command == original.source_command
        {
            let merged = reconcile_blocks(
                &[Block::Paragraph(Paragraph {
                    inlines: original.inlines.clone(),
                    ..Default::default()
                })],
                &[Block::Paragraph(Paragraph {
                    inlines: current.inlines.clone(),
                    ..Default::default()
                })],
            );
            let inlines = match merged.into_iter().next() {
                Some(Block::Paragraph(paragraph)) => paragraph.inlines,
                _ => original.inlines.clone(),
            };
            return Block::Heading(tex2word_ir::Heading {
                inlines,
                page_break_before: current.page_break_before,
                chapter_label: current.chapter_label.clone(),
                ..original.clone()
            });
        }
    }
    if let (Block::Figure(original), Block::Figure(current)) = (original, current) {
        if original.spanning && original.source.is_empty() {
            return Block::Figure(tex2word_ir::Figure {
                label: original.label.clone(),
                source: String::new(),
                ..current.clone()
            });
        }
    }
    if let (Block::AbstractSection(original), Block::AbstractSection(current)) = (original, current)
    {
        let title = match (&original.title, &current.title) {
            (Some(original), Some(current)) => {
                let merged = reconcile_blocks(
                    &[Block::Paragraph(Paragraph {
                        inlines: original.clone(),
                        ..Default::default()
                    })],
                    &[Block::Paragraph(Paragraph {
                        inlines: current.clone(),
                        ..Default::default()
                    })],
                );
                match merged.into_iter().next() {
                    Some(Block::Paragraph(paragraph)) => Some(paragraph.inlines),
                    _ => Some(current.clone()),
                }
            }
            _ => current.title.clone(),
        };
        return Block::AbstractSection(tex2word_ir::AbstractSection {
            title,
            blocks: reconcile_blocks(&original.blocks, &current.blocks),
            page_break_before: current.page_break_before,
            ..original.clone()
        });
    }
    if let (Block::LayoutRegion(original), Block::LayoutRegion(current)) = (original, current) {
        return Block::LayoutRegion(tex2word_ir::LayoutRegion {
            blocks: reconcile_blocks(&original.blocks, &current.blocks),
            ..original.clone()
        });
    }
    let (Block::Paragraph(o), Block::Paragraph(c)) = (original, current) else {
        return original.clone();
    };
    let updated = Block::Paragraph(merge_inline_math(o, c));
    let Block::Paragraph(o) = &updated else {
        unreachable!()
    };
    let original = &updated;
    // Block signatures deliberately normalize prose. A fallback still needs
    // its exact display compared so normalization cannot hide a native edit.
    if contains(&o.inlines, has_display_fallback)
        && fallback_display_text(&o.inlines) != fallback_display_text(&c.inlines)
    {
        return reconcile_inline(original, current);
    }
    let have: Vec<&str> = o
        .inlines
        .iter()
        .filter_map(|n| match n {
            Inline::Comment(cm) => Some(cm.text.as_str()),
            _ => None,
        })
        .collect();
    let notes: Vec<Inline> = c
        .inlines
        .iter()
        .filter(|n| matches!(n, Inline::Comment(cm) if !have.contains(&cm.text.as_str())))
        .cloned()
        .collect();
    if notes.is_empty() {
        return original.clone();
    }
    let mut inlines = o.inlines.clone();
    inlines.extend(notes);
    Block::Paragraph(Paragraph {
        inlines,
        ..o.clone()
    })
}
