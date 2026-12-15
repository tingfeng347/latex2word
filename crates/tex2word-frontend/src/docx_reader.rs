//! OOXML `document.xml` -> IR, the round-trip reader (port of
//! `frontend/docx_reader.py`).
//!
//! A best-effort reader for a foreign `.docx` (or one whose tex2word manifest
//! was stripped): Word styles map back to sectioning and blocks, runs to text
//! and emphasis, `m:oMath` to math, complex fields to `\ref`/`\cite`/links,
//! and tables/lists to their IR nodes. This is structural recovery, not a
//! byte-identical inverse.

use std::fmt;
use std::sync::LazyLock;

use tex2word_ir::json::{self, Value};
use tex2word_ir::re::Regex;
use tex2word_ir::{pystr, *};
use tex2word_math::omml_reader::{localname, omath_to_latex, UNSUPPORTED_ELEMENT_ERROR_PREFIX};
use tex2word_ooxml::column_state::{COLUMN_CHANGE_SDT_PREFIX, INITIAL_COLUMNS_SDT_PREFIX};
use tex2word_ooxml::native_controls::{
    class_signature_tabs, first_class_paragraph, ABSTRACT_SECTION_SDT_PREFIX,
    ABSTRACT_SECTION_TITLE_SDT_TAG, BIB_SDT_TAG, CHAPTER_LABEL_SDT_TAG, CLASS_PAGE_AFTER_KIND,
    CLASS_PAGE_PARAGRAPH_SDT_PREFIX, CLASS_PAGE_SDT_PREFIX, CLASS_PAGE_TITLE_SDT_TAG, FIG_SDT_TAG,
    FIG_SPANNING_SDT_TAG, NATIVE_FIGURE_PREFIX, PAGE_BREAK_SDT_PREFIX, SOURCE_HEADING_SDT_PREFIX,
    SOURCE_TOC_SDT_PREFIX, TOP_TABLE_SDT_PREFIX, TRAILING_CLEARPAGE_SDT_TAG, WIDETEXT_SDT_TAG,
};
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::symbol_font::{is_symbol_glyph, SYMBOL_FONT};
use tex2word_ooxml::xml::Element;
use tex2word_ooxml::zip::Archive;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
const WPG: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingGroup";

const FIGURE_SDT_PREFIX: &str = "tex2word:figure:";
const SIDECAR_MARKER: &str = "tex2word:sidecar";
const RUN_IN_GAP_TAG: &str = "tex2word:run-in-gap";

const TOC_TITLES: [&str; 3] = ["Contents", "List of Figures", "List of Tables"];

const THEOREM_KINDS: [&str; 18] = [
    "Theorem",
    "Lemma",
    "Corollary",
    "Proposition",
    "Definition",
    "Remark",
    "Example",
    "Conjecture",
    "Claim",
    "Fact",
    "Observation",
    "Notation",
    "Assumption",
    "Axiom",
    "Exercise",
    "Problem",
    "Question",
    "Proof",
];

/// (rPr child local name, emphasis kind)
const EMPH_FROM_RPR: [(&str, &str); 6] = [
    ("b", "bold"),
    ("i", "italic"),
    ("u", "underline"),
    ("smallCaps", "smallcaps"),
    ("strike", "strike"),
    ("highlight", "highlight"),
];

/// Common LaTeX cross-reference label prefixes (the no-manifest heuristic).
const REF_PREFIXES: [&str; 31] = [
    "eq", "fig", "tab", "tbl", "sec", "subsec", "thm", "lem", "cor", "def", "defn", "prop", "rem",
    "ex", "exa", "alg", "app", "ch", "chap", "chapter", "part", "line", "item", "lst", "list",
    "claim", "assum", "fact", "obs", "note", "step",
];

const QED_CHARS: &str = "\u{2003} □";

static RE_REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"REF\s+(\S+)"));
static RE_PAGEREF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"PAGEREF\s+(\S+)"));
static RE_HYPERLINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"HYPERLINK\s+"([^"]*)""#));
static RE_REC_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<rec-number>([^<]+)</rec-number>"));
static RE_EN_KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<key[^>]*>([^<]+)</key>"));
static RE_ALG_NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\d+\s+"));
static RE_BIB_NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[\d+\]\s*"));

/// An exception the reference lets escape from `read_docx`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadError {
    /// The reference exception type or a native figure/table edit that must
    /// not be masked by an older manifest.
    pub type_name: String,
    /// `str(exc)`
    pub message: String,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ReadError {}

impl ReadError {
    /// Unsupported native math must not disappear or fall back to old source.
    pub fn is_native_math_error(&self) -> bool {
        self.type_name == "NativeMathError"
    }

    /// A native figure owner or edit that cannot safely be replaced by its manifest.
    pub fn is_native_figure_error(&self) -> bool {
        self.type_name == "NativeFigureError"
    }

    /// A native table edit that cannot safely be replaced by its old manifest.
    pub fn is_native_table_error(&self) -> bool {
        self.type_name == "NativeTableError"
    }
}

fn native_table_error(message: impl Into<String>) -> ReadError {
    ReadError {
        type_name: "NativeTableError".into(),
        message: message.into(),
    }
}

fn native_figure_error(message: impl Into<String>) -> ReadError {
    ReadError {
        type_name: "NativeFigureError".into(),
        message: message.into(),
    }
}

fn cell_vertical_alignment(properties: Option<&Element>) -> R<Option<String>> {
    let Some(properties) = properties else {
        return Ok(None);
    };
    let values = properties.findall(&w("vAlign"));
    match values.as_slice() {
        [] => Ok(None),
        [value] => match wval(value) {
            Some(position @ ("top" | "center" | "bottom")) => Ok(Some(position.into())),
            _ => Err(native_table_error(
                "native table has missing or unsupported cell vertical alignment",
            )),
        },
        _ => Err(native_table_error(
            "native table has duplicate cell vertical alignments",
        )),
    }
}

fn cell_vertical_merge(properties: Option<&Element>) -> R<Option<&str>> {
    let Some(properties) = properties else {
        return Ok(None);
    };
    let values = properties.findall(&w("vMerge"));
    match values.as_slice() {
        [] => Ok(None),
        [value] => match wval(value) {
            Some("restart") => Ok(Some("restart")),
            None | Some("continue") => Ok(Some("continue")),
            _ => Err(native_table_error(
                "native table has an unsupported vertical merge value",
            )),
        },
        _ => Err(native_table_error(
            "native table has duplicate vertical merge properties",
        )),
    }
}

fn value_error(message: impl Into<String>) -> ReadError {
    ReadError {
        type_name: "ValueError".into(),
        message: message.into(),
    }
}

type R<T> = Result<T, ReadError>;

fn local(e: &Element) -> R<&str> {
    localname(e).map_err(value_error)
}

fn omath(e: &Element) -> R<String> {
    omath_to_latex(e).map_err(|message| {
        if message.starts_with(UNSUPPORTED_ELEMENT_ERROR_PREFIX) {
            ReadError {
                type_name: "NativeMathError".into(),
                message,
            }
        } else {
            value_error(message)
        }
    })
}

/// Python `int(s)`.
fn py_int(s: &str) -> R<i64> {
    pystr::parse_int(s).ok_or_else(|| {
        value_error(format!(
            "invalid literal for int() with base 10: {}",
            json::py_str_repr(s)
        ))
    })
}

fn w(name: &str) -> String {
    format!("{{{W}}}{name}")
}

fn m(name: &str) -> String {
    format!("{{{M}}}{name}")
}

fn wval(e: &Element) -> Option<&str> {
    e.get(&w("val"))
}

fn text_inline(s: impl Into<String>) -> Inline {
    Inline::Text(Text { value: s.into() })
}

fn paragraph(inlines: Vec<Inline>) -> Block {
    Block::Paragraph(Paragraph {
        inlines,
        align: None,
        indent: None,
    })
}

/// Top-level `Text` only, stripped.
fn plain_text(inlines: &[Inline]) -> String {
    let s: String = inlines
        .iter()
        .filter_map(|i| match i {
            Inline::Text(t) => Some(t.value.as_str()),
            _ => None,
        })
        .collect();
    pystr::strip(&s).to_string()
}

/// All text, recursing into Emphasis/Colored/FontSize wrappers.
fn all_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for i in inlines {
        match i {
            Inline::Text(t) => out.push_str(&t.value),
            Inline::Emphasis(e) => out.push_str(&all_text(&e.inlines)),
            Inline::Colored(c) => out.push_str(&all_text(&c.inlines)),
            Inline::FontSize(f) => out.push_str(&all_text(&f.inlines)),
            _ => {}
        }
    }
    out
}

/// Recover a theorem/proof from its bold (italic for proof) lead paragraph.
fn theorem_block(inlines: &[Inline]) -> Option<Block> {
    let Some(Inline::Emphasis(first)) = inlines.first() else {
        return None;
    };
    if first.kind != "bold" && first.kind != "italic" {
        return None;
    }
    let kind = pystr::strip(&all_text(&inlines[..1])).to_string();
    if !THEOREM_KINDS.contains(&kind.as_str()) {
        return None;
    }
    // the lead runs end at the bold/italic ". " separator
    let sep = (1..inlines.len()).find(|&i| {
        matches!(&inlines[i], Inline::Emphasis(_))
            && pystr::strip(&all_text(&inlines[i..i + 1])) == "."
    })?;
    let lead = &inlines[1..sep];
    let mut content = inlines[sep + 1..].to_vec();
    let title = paren_title(lead);
    if kind == "Proof" {
        content = strip_qed(content);
    }
    Some(Block::Theorem(Theorem {
        kind,
        blocks: vec![paragraph(content)],
        title,
        ..Theorem::default()
    }))
}

/// The `(title)` text from a theorem lead, if any.
fn paren_title(lead: &[Inline]) -> Option<Vec<Inline>> {
    let text = all_text(lead);
    let (start, end) = (text.find('('), text.rfind(')'));
    if let (Some(s), Some(e)) = (start, end) {
        if s < e {
            let inner = pystr::strip(&text[s + 1..e]);
            return if inner.is_empty() {
                None
            } else {
                Some(vec![text_inline(inner)])
            };
        }
    }
    None
}

/// Drop a trailing QED mark from a proof body.
fn strip_qed(mut out: Vec<Inline>) -> Vec<Inline> {
    while matches!(out.last(), Some(Inline::Text(t)) if pystr::strip_chars(&t.value, QED_CHARS).is_empty())
    {
        out.pop();
    }
    if let Some(Inline::Text(t)) = out.last() {
        let stripped = pystr::rstrip_chars(&t.value, QED_CHARS).to_string();
        if stripped != t.value {
            out.pop();
            if !stripped.is_empty() {
                out.push(text_inline(stripped));
            }
        }
    }
    out
}

/// The alt text (image source path) from a drawing's docPr/cNvPr `@descr`.
fn drawing_descr(el: &Element) -> R<String> {
    for e in el.iter_nodes() {
        let name = local(e)?;
        if name == "docPr" || name == "cNvPr" {
            if let Some(d) = e.get("descr").filter(|d| !d.is_empty()) {
                return Ok(d.to_string());
            }
        }
    }
    Ok(String::new())
}

fn is_native_wps_drawing(el: &Element) -> bool {
    !el.iter(Some(&format!("{{{WPG}}}wgp"))).is_empty()
}

/// A toggle/property element is on unless its `w:val` says otherwise.
fn toggle_on(e: Option<&Element>) -> bool {
    match e {
        None => false,
        Some(e) => {
            let v = pystr::lower(wval(e).filter(|v| !v.is_empty()).unwrap_or("true"));
            !matches!(v.as_str(), "false" | "0" | "none" | "off")
        }
    }
}

/// Best-effort reverse of bookmark sanitization without a manifest map.
fn unsanitize(bookmark: &str) -> String {
    let b = bookmark.strip_prefix("ref_").unwrap_or(bookmark);
    if let Some((head, rest)) = b.split_once('_') {
        if !rest.is_empty() && REF_PREFIXES.contains(&pystr::lower(head).as_str()) {
            return format!("{head}:{rest}");
        }
    }
    b.to_string()
}

/// `{comment id -> (author, plain text)}` from `word/comments.xml`.
fn read_comments(comments_xml: &[u8]) -> Vec<(String, (String, String))> {
    let mut out: Vec<(String, (String, String))> = Vec::new();
    let Ok(root) = fromstring(comments_xml) else {
        return out;
    };
    for c in root.findall(&w("comment")) {
        let Some(cid) = c.get(&w("id")) else {
            continue;
        };
        let text: String = c
            .iter(Some(&w("t")))
            .iter()
            .map(|t| t.text.as_deref().unwrap_or(""))
            .collect();
        let entry = (
            c.get(&w("author")).unwrap_or("").to_string(),
            pystr::strip(&text).to_string(),
        );
        match out.iter_mut().find(|(k, _)| k == cid) {
            Some(slot) => slot.1 = entry,
            None => out.push((cid.to_string(), entry)),
        }
    }
    out
}

/// Read a foreign `.docx` to the IR.
///
/// `label_map` maps sanitized Word bookmark names back to the original label
/// keys (built from a manifest, when one is present).
pub fn read_docx(docx_bytes: &[u8], label_map: Option<&[(String, String)]>) -> R<Document> {
    read_docx_with_roundtrip_alignment(docx_bytes, label_map, false)
}

/// Read native table alignment without assigning legacy defaults. Round-trip
/// reconciliation needs to distinguish an absent `w:vAlign` from an explicit
/// `top`, while the public structural reader keeps its historical defaults.
pub fn read_docx_for_roundtrip(
    docx_bytes: &[u8],
    label_map: Option<&[(String, String)]>,
) -> R<Document> {
    read_docx_with_roundtrip_alignment(docx_bytes, label_map, true)
}

fn read_docx_with_roundtrip_alignment(
    docx_bytes: &[u8],
    label_map: Option<&[(String, String)]>,
    preserve_missing_multirow_alignment: bool,
) -> R<Document> {
    let zf = Archive::new(docx_bytes).map_err(|message| ReadError {
        type_name: "BadZipFile".into(),
        message,
    })?;
    let read = |name: &str| {
        if !zf.names().contains(&name) {
            return Err(ReadError {
                type_name: "KeyError".into(),
                message: format!("\"There is no item named '{name}' in the archive\""),
            });
        }
        zf.read(name).map_err(|message| ReadError {
            type_name: "BadZipFile".into(),
            message,
        })
    };
    let root = fromstring(&read("word/document.xml")?).map_err(|e| ReadError {
        type_name: "XMLSyntaxError".into(),
        message: e.0,
    })?;
    let comments = if zf.names().contains(&"word/comments.xml") {
        read_comments(&read("word/comments.xml")?)
    } else {
        Vec::new()
    };
    let mut reader = Reader {
        meta: DocumentMeta::default(),
        book: false,
        comments,
        label_map: label_map.map(<[_]>::to_vec).unwrap_or_default(),
        preserve_missing_multirow_alignment,
    };
    let body = root.find(&w("body")).unwrap_or(&root);
    tex2word_ooxml::column_state::validate(body).map_err(value_error)?;
    let blocks = reader.read_body(body)?;
    Ok(Document {
        blocks,
        book: reader.book,
        meta: reader.meta,
        ..Document::default()
    })
}

/// A complex field being read (`begin` ... `separate` ... `end`).
#[derive(Debug, Clone)]
struct Field {
    instr: String,
    /// `instr` or `result`
    phase: &'static str,
    result: Vec<String>,
}

struct Reader {
    meta: DocumentMeta,
    book: bool,
    comments: Vec<(String, (String, String))>,
    label_map: Vec<(String, String)>,
    preserve_missing_multirow_alignment: bool,
}

fn page_break_before(paragraph: &Element) -> bool {
    paragraph
        .find(&w("pPr"))
        .and_then(|properties| properties.find(&w("pageBreakBefore")))
        .is_some_and(|control| !matches!(wval(control), Some("0" | "false" | "off")))
}

/// A queued spanning-float break is represented by the page-start section
/// boundary after its figure group. Require that native control before
/// restoring the source request, so deleting it in Word stays authoritative.
fn floatpage_boundary_after(body: &Element, marker_index: usize) -> bool {
    let mut saw_spanning_figure = false;
    for child in body.children.iter().skip(marker_index + 1) {
        if sdt_tag(child) == Some(FIG_SPANNING_SDT_TAG) {
            saw_spanning_figure = true;
            continue;
        }
        if !saw_spanning_figure {
            if has_rendered_content(child) {
                return false;
            }
            continue;
        }
        if child.is(&w("p")) {
            if page_break_before(child) {
                return true;
            }
            if !has_rendered_content(child) {
                let section = child
                    .find(&w("pPr"))
                    .and_then(|properties| properties.find(&w("sectPr")));
                if let Some(section) = section {
                    return section.find(&w("type")).and_then(wval) == Some("nextPage");
                }
                continue;
            }
            return false;
        }
        if child.is(&w("sectPr")) {
            return child.find(&w("type")).and_then(wval) == Some("nextPage");
        }
        if has_rendered_content(child) {
            return false;
        }
    }
    false
}

fn has_rendered_content(element: &Element) -> bool {
    if ["pPr", "rPr", "instrText", "delText", "del", "moveFrom"]
        .iter()
        .any(|name| element.is(&w(name)))
    {
        return false;
    }
    if element.is(&w("r"))
        && element
            .find(&w("rPr"))
            .and_then(|properties| properties.find(&w("vanish")))
            .is_some_and(|hidden| !matches!(wval(hidden), Some("0" | "false" | "off")))
    {
        return false;
    }
    if element.is(&w("t")) {
        return element
            .text
            .as_deref()
            .is_some_and(|text| !text.trim().is_empty());
    }
    if [
        "drawing",
        "pict",
        "object",
        "sym",
        "br",
        "footnoteReference",
        "endnoteReference",
    ]
    .iter()
    .any(|name| element.is(&w(name)))
        || ["oMath", "oMathPara"]
            .iter()
            .any(|name| element.is(&format!("{{{M}}}{name}")))
    {
        return true;
    }
    element.children.iter().any(has_rendered_content)
}

fn first_content_paragraph(element: &mut Element) -> Option<&mut Element> {
    if element.is(&w("p")) {
        return has_rendered_content(element).then_some(element);
    }
    for child in &mut element.children {
        if let Some(paragraph) = first_content_paragraph(child) {
            return Some(paragraph);
        }
    }
    None
}

fn read_class_signature_tabs(element: &mut Element) {
    if element.is(&w("tab")) {
        element.local = "t".into();
        element.text = Some("\t".into());
    }
    for child in &mut element.children {
        read_class_signature_tabs(child);
    }
}

fn strip_page_break_before(paragraph: &mut Element) {
    if let Some(properties) = paragraph.find_mut(&w("pPr")) {
        properties
            .children
            .retain(|child| !child.is(&w("pageBreakBefore")));
    }
}

fn remove_first_page_break_before(element: &mut Element) -> bool {
    first_content_paragraph(element).is_some_and(|paragraph| {
        let active = page_break_before(paragraph);
        strip_page_break_before(paragraph);
        active
    })
}

fn sdt_tag(element: &Element) -> Option<&str> {
    element.is(&w("sdt")).then_some(())?;
    element.find(&w("sdtPr"))?.find(&w("tag")).and_then(wval)
}

/// The native writer emits a tag-only control. Accept an optional Word id.
fn layout_control_content<'a>(control: &'a Element, tag: &str) -> Option<&'a Element> {
    let [properties, content] = control.children.as_slice() else {
        return None;
    };
    (sdt_tag(control) == Some(tag)
        && properties.is(&w("sdtPr"))
        && content.is(&w("sdtContent"))
        && properties.findall(&w("tag")).len() == 1
        && properties.findall(&w("id")).len() <= 1
        && properties
            .children
            .iter()
            .all(|c| c.is(&w("tag")) || c.is(&w("id"))))
    .then_some(content)
}

fn is_run_in_gap(control: &Element) -> bool {
    let Some(content) = layout_control_content(control, RUN_IN_GAP_TAG) else {
        return false;
    };
    let [run] = content.children.as_slice() else {
        return false;
    };
    let text = match run.children.as_slice() {
        [text] => text,
        [pr, text] if pr.is(&w("rPr")) => text,
        _ => return false,
    };
    run.is(&w("r"))
        && text.is(&w("t"))
        && matches!(text.text.as_deref(), Some(" " | "\u{2002}" | "\u{2003}"))
}

/// Require the native grid levels visited by `Reader::table`. A new block
/// outside a cell paragraph would otherwise disappear during recovery.
fn sidecar_grid(table: &Element) -> bool {
    fn level(node: &Element, child: &str, properties: &[&str]) -> bool {
        node.find(&w(child)).is_some()
            && node
                .children
                .iter()
                .all(|c| c.is(&w(child)) || properties.iter().any(|name| c.is(&w(name))))
    }
    level(table, "tr", &["tblPr", "tblGrid"])
        && table.findall(&w("tr")).iter().all(|row| {
            level(row, "tc", &["trPr"])
                && row
                    .findall(&w("tc"))
                    .iter()
                    .all(|cell| level(cell, "p", &["tcPr"]))
        })
        && table.iter(Some(&w("sdt"))).is_empty()
}

fn floating_cell_has_object(table: &Element, cell: &Element) -> bool {
    table.find_path(&[&w("tblPr"), &w("tblpPr")]).is_some()
        && cell
            .children
            .iter()
            .any(|child| child.is(&w("tbl")) || sdt_tag(child) == Some(FIG_SDT_TAG))
}

/// `native_sidecars.py` moves whole body children into one floating cell.
/// A damaged carrier must surface a native error to prevent the manifest
/// from silently restoring the old content.
fn sidecar_cell(table: &Element) -> R<Option<&Element>> {
    let properties = table.findall(&w("tblPr"));
    if !properties.iter().any(|pr| {
        pr.findall(&w("tblCaption"))
            .iter()
            .any(|c| wval(c) == Some(SIDECAR_MARKER))
    }) {
        return Ok(None);
    }
    if !table.is(&w("tbl"))
        || properties.len() != 1
        || properties[0].findall(&w("tblCaption")).len() != 1
        || properties[0].findall(&w("tblpPr")).len() != 1
    {
        return Err(native_table_error(
            "sidecar must have one marker and one floating position",
        ));
    }
    let row = match table.children.as_slice() {
        [pr, row] if pr.is(&w("tblPr")) => row,
        [pr, grid, row]
            if pr.is(&w("tblPr"))
                && grid.is(&w("tblGrid"))
                && matches!(grid.children.as_slice(), [col] if col.is(&w("gridCol"))) =>
        {
            row
        }
        _ => return Err(native_table_error("sidecar must have one row and column")),
    };
    let cell = match row.children.as_slice() {
        [cell] => cell,
        [pr, cell] if pr.is(&w("trPr")) => cell,
        _ => return Err(native_table_error("sidecar must have exactly one cell")),
    };
    if !row.is(&w("tr")) || !cell.is(&w("tc")) {
        return Err(native_table_error("invalid sidecar row or cell"));
    }
    let payload = match cell.children.as_slice() {
        [pr, rest @ ..] if pr.is(&w("tcPr")) => {
            if ["gridSpan", "hMerge", "vMerge"]
                .iter()
                .any(|tag| pr.find(&w(tag)).is_some())
            {
                return Err(native_table_error("sidecar cell cannot be merged"));
            }
            rest
        }
        children => children,
    };
    let is_caption = |p: &Element| {
        p.is(&w("p"))
            && p.findall(&w("pPr")).len() == 1
            && p.find(&w("pPr"))
                .is_some_and(|pr| pr.findall(&w("pStyle")).len() == 1)
            && style(p).as_deref() == Some("Caption")
            && p.iter(Some(&w("drawing"))).is_empty()
            && p.iter(Some(&w("sdt"))).is_empty()
    };
    match payload {
        [inner, caption] if inner.is(&w("tbl")) && is_caption(caption) && sidecar_grid(inner) => {}
        [figure] => {
            let content = layout_control_content(figure, FIG_SDT_TAG)
                .ok_or_else(|| native_figure_error("sidecar lost its unique figure owner"))?;
            if !matches!(content.children.as_slice(), [picture, caption]
                if picture.is(&w("p")) && picture.iter(Some(&w("drawing"))).len() == 1
                    && picture.itertext().trim().is_empty() && is_caption(caption))
            {
                return Err(native_figure_error(
                    "sidecar must contain one picture and its caption",
                ));
            }
        }
        _ => {
            return Err(native_table_error(
                "unsupported or ambiguous sidecar content",
            ))
        }
    }
    Ok(Some(cell))
}

fn abstract_section_tag(tag: &str) -> Option<(&str, bool)> {
    let source = tag.strip_prefix(ABSTRACT_SECTION_SDT_PREFIX)?;
    let (source, page_break_before) = source
        .strip_suffix(":page-break-before")
        .map_or((source, false), |source| (source, true));
    matches!(source, "abstract" | "abstract*").then_some((source, page_break_before))
}

fn class_page_tag(tag: &str) -> Option<(&str, &str)> {
    let (command, profile) = tag.strip_prefix(CLASS_PAGE_SDT_PREFIX)?.split_once(':')?;
    matches!(
        (command, profile),
        ("copyrightpage", "thuthesis-graduate-copyright-v1")
            | ("statement", "thuthesis-graduate-statement-v1")
            | ("committee", "thuthesis-graduate-committee-v1")
            | ("comments", "thuthesis-graduate-comments-zh-v1")
            | ("resolution", "thuthesis-graduate-resolution-zh-v1")
            | (
                "acknowledgements",
                "thuthesis-graduate-acknowledgements-zh-v1"
            )
            | ("maketitle", "thuthesis-graduate-cover-zh-academic-v1")
            | ("maketitle", "thuthesis-graduate-cover-en-academic-v1")
    )
    .then_some((command, profile))
}

type SourceHeadingTag<'a> = (&'a str, bool, Option<(&'a str, i64, &'a str)>);

fn source_heading_tag(tag: &str) -> Option<SourceHeadingTag<'_>> {
    let source = tag.strip_prefix(SOURCE_HEADING_SDT_PREFIX)?;
    let (source, page_break_before) = source
        .strip_suffix(":page-break-before")
        .map_or((source, false), |source| (source, true));
    if source == "chapter" {
        return Some((source, page_break_before, None));
    }
    let mut parts = source.split(':');
    if parts.next()? != "chapter" {
        return None;
    }
    let profile = parts.next()?;
    let size = parts.next()?.parse::<i64>().ok()?;
    let state = parts.next()?;
    if parts.next().is_some()
        || !matches!(
            profile,
            "latex-base-book-report-v1" | "latex-base-book-report-v2"
        )
        || !(10..=12).contains(&size)
        || !matches!(state, "numbered" | "appendix" | "starred")
    {
        return None;
    }
    Some(("chapter", page_break_before, Some((profile, size, state))))
}

fn strip_chapter_default_format(element: &mut Element, half_points: i64) {
    if element.is(&w("rPr")) {
        element.children.retain(|child| {
            !((child.is(&w("b")) && matches!(wval(child), None | Some("1" | "true" | "on")))
                || ((child.is(&w("sz")) || child.is(&w("szCs")))
                    && wval(child).and_then(|value| value.parse::<i64>().ok())
                        == Some(half_points)))
        });
    }
    for child in &mut element.children {
        strip_chapter_default_format(child, half_points);
    }
}

fn validate_chapter_paragraph(
    paragraph: &Element,
    expected_style: &str,
    before: &str,
    after: &str,
    line: &str,
) -> R<()> {
    if !paragraph.is(&w("p"))
        || has_inline_page_break(paragraph)
        || style_or_normal(paragraph) != expected_style
        || numpr(paragraph).is_some()
    {
        return Err(value_error(
            "profiled chapter paragraph has unsupported native structure",
        ));
    }
    let properties = paragraph
        .find(&w("pPr"))
        .ok_or_else(|| value_error("profiled chapter paragraph lost native layout properties"))?;
    if properties.children.iter().any(|child| {
        !matches!(
            child.local.as_str(),
            "pStyle" | "spacing" | "jc" | "keepNext"
        )
    }) {
        return Err(value_error(
            "profiled chapter paragraph has unsupported native paragraph formatting",
        ));
    }
    if properties.find(&w("jc")).and_then(wval) != Some("left") {
        return Err(value_error(
            "profiled chapter paragraph alignment was changed",
        ));
    }
    if expected_style == "Normal" && properties.find(&w("keepNext")).is_none() {
        return Err(value_error(
            "profiled chapter label lost its keep-with-title control",
        ));
    }
    if expected_style != "Normal" && properties.find(&w("keepNext")).is_some() {
        return Err(value_error(
            "profiled chapter title has unexpected keep-with-next formatting",
        ));
    }
    class_spacing(
        paragraph,
        &[
            ("before", before),
            ("after", after),
            ("line", line),
            ("lineRule", "exact"),
        ],
    )?;
    validate_class_run_format(paragraph)?;
    Ok(())
}

fn source_toc_tag(tag: &str) -> Option<(&str, bool)> {
    let value = tag.strip_prefix(SOURCE_TOC_SDT_PREFIX)?;
    let (kind, page_break) = value
        .strip_suffix(":page-break-before")
        .map_or((value, false), |kind| (kind, true));
    matches!(kind, "contents" | "figures" | "tables").then_some((kind, page_break))
}

/// Several source requests may share one native control. Leave it for a
/// nested owner on the first visible paragraph's path, so every marked owner
/// observes the same Word edit before the innermost owner consumes it.
fn first_content_has_page_break_owner(element: &Element) -> bool {
    for child in &element.children {
        if !has_rendered_content(child) {
            continue;
        }
        if child.is(&w("p")) {
            return false;
        }
        if let Some(tag) = sdt_tag(child) {
            let page_marker = tag
                .strip_prefix(PAGE_BREAK_SDT_PREFIX)
                .is_some_and(|kinds| {
                    kinds.split(',').all(|kind| {
                        matches!(
                            kind,
                            "newpage" | "clearpage" | "floatpage" | CLASS_PAGE_AFTER_KIND
                        )
                    })
                });
            let abstract_marker = abstract_section_tag(tag).is_some_and(|(_, page)| page);
            let class_page_marker = class_page_tag(tag).is_some();
            let heading_marker = source_heading_tag(tag).is_some_and(|(_, page, _)| page);
            let toc_marker = source_toc_tag(tag).is_some_and(|(_, page)| page);
            if page_marker || abstract_marker || class_page_marker || heading_marker || toc_marker {
                return true;
            }
        }
        return first_content_has_page_break_owner(child);
    }
    false
}

fn consume_first_page_break_before(element: &mut Element) -> bool {
    let active =
        first_content_paragraph(element).is_some_and(|paragraph| page_break_before(paragraph));
    if !first_content_has_page_break_owner(element) {
        remove_first_page_break_before(element);
    }
    active
}

/// Direct profile defaults can be removed from the IR; a different native
/// run size stays as FontSize and is therefore not overwritten on export.
fn strip_class_default_size(element: &mut Element, half_points: i64) {
    if element.is(&w("rPr")) {
        element.children.retain(|child| {
            !((child.is(&w("sz")) || child.is(&w("szCs")))
                && wval(child).and_then(|value| value.parse::<i64>().ok()) == Some(half_points))
        });
    }
    for child in &mut element.children {
        strip_class_default_size(child, half_points);
    }
}

fn class_spacing(paragraph: &Element, expected: &[(&str, &str)]) -> R<()> {
    let spacing = paragraph
        .find(&w("pPr"))
        .and_then(|pr| pr.find(&w("spacing")));
    if expected.is_empty() {
        if spacing.is_some() {
            return Err(value_error("class-page title spacing was edited; this layout change cannot be represented safely"));
        }
        return Ok(());
    }
    let Some(spacing) = spacing else {
        return Err(value_error("class-page native spacing was removed"));
    };
    if expected
        .iter()
        .any(|(name, value)| spacing.get(&w(name)) != Some(*value))
        || spacing.attrs.iter().any(|attribute| {
            attribute.ns.as_deref() != Some(W)
                || !expected.iter().any(|(known, _)| attribute.local == *known)
        })
    {
        return Err(value_error(
            "class-page native spacing was edited; this layout change cannot be represented safely",
        ));
    }
    Ok(())
}

fn class_alignment(paragraph: &Element) -> R<Option<String>> {
    let Some(properties) = paragraph.find(&w("pPr")) else {
        return Err(value_error(
            "class-page paragraph lost its native properties",
        ));
    };
    if properties.children.iter().any(|child| {
        !matches!(
            child.local.as_str(),
            "pStyle" | "pageBreakBefore" | "numPr" | "spacing" | "ind" | "jc" | "tabs"
        )
    }) {
        return Err(value_error("class-page contains a native paragraph-format change that cannot be represented safely"));
    }
    match properties.find(&w("jc")).and_then(wval) {
        None => Ok(None),
        Some("center") => Ok(Some("center".into())),
        Some("right" | "end") => Ok(Some("right".into())),
        Some("left" | "start") => Ok(Some("left".into())),
        Some("both") => Ok(Some("justify".into())),
        _ => Err(value_error(
            "class-page contains an unsupported native paragraph alignment",
        )),
    }
}

fn class_body_indent(paragraph: &Element, copyright: bool) -> R<Option<bool>> {
    let Some(indent) = paragraph
        .find(&w("pPr"))
        .and_then(|properties| properties.find(&w("ind")))
    else {
        // Removing the native control removes the actual first-line indent;
        // do not let the profile or original manifest bring it back.
        return Ok(Some(false));
    };
    if indent.attrs.len() != 1 {
        return Err(value_error(
            "class-page body indentation change cannot be represented safely",
        ));
    }
    let default_indent = if copyright { "560" } else { "480" };
    match indent.get(&w("firstLine")) {
        Some("0") => Ok(Some(false)),
        Some(value) if value == default_indent => Ok(None),
        _ => Err(value_error(
            "class-page body indentation change cannot be represented safely",
        )),
    }
}

fn committee_indent(paragraph: &Element) -> R<Option<bool>> {
    let Some(indent) = paragraph.find(&w("pPr")).and_then(|pr| pr.find(&w("ind"))) else {
        return Ok(None);
    };
    if indent.attrs.len() == 1 && indent.get(&w("firstLine")) == Some("0") {
        return Ok(Some(false));
    }
    Err(value_error(
        "committee paragraph has an indentation change that cannot be represented safely",
    ))
}

fn strip_committee_sans(element: &mut Element) -> R<()> {
    if element.is(&w("rPr")) {
        let fonts = element
            .find(&w("rFonts"))
            .ok_or_else(|| value_error("committee heading lost its explicit sans font"))?;
        if fonts.attrs.len() != 2
            || fonts.get(&w("ascii")) != Some("Arial")
            || fonts.get(&w("hAnsi")) != Some("Arial")
        {
            return Err(value_error(
                "committee heading has an unsupported native font-family edit",
            ));
        }
        if element.find(&w("b")).is_none() {
            return Err(value_error(
                "committee heading lost its explicit weight control",
            ));
        }
        element.children.retain(|child| !child.is(&w("rFonts")));
    }
    for child in &mut element.children {
        strip_committee_sans(child)?;
    }
    Ok(())
}

fn validate_committee_heading(paragraph: &mut Element, title: bool) -> R<()> {
    if has_inline_page_break(paragraph)
        || page_break_before(paragraph)
        || style(paragraph).as_deref()
            != Some(if title {
                "UnnumberedHeading1"
            } else {
                "UnnumberedHeading2"
            })
        || numpr(paragraph).is_some()
        || class_alignment(paragraph)?.as_deref() != Some("center")
        || committee_indent(paragraph)? != Some(false)
    {
        return Err(value_error(
            "committee heading has unsupported native paragraph semantics",
        ));
    }
    class_spacing(
        paragraph,
        &[
            ("before", if title { "540" } else { "520" }),
            ("after", if title { "980" } else { "190" }),
            ("line", "400"),
            ("lineRule", "exact"),
        ],
    )?;
    strip_committee_sans(paragraph)?;
    validate_class_run_format(paragraph)?;
    strip_class_default_size(paragraph, if title { 32 } else { 28 });
    Ok(())
}

fn validate_class_run_format(element: &Element) -> R<()> {
    if element.is(&w("rPr")) {
        // The general inline reader preserves these controls. Font-family,
        // character spacing, position, language and other run overrides have
        // no IR representation and must not silently revert to the profile.
        if element.children.iter().any(|child| {
            !matches!(
                child.local.as_str(),
                "b" | "i"
                    | "u"
                    | "smallCaps"
                    | "strike"
                    | "highlight"
                    | "color"
                    | "shd"
                    | "sz"
                    | "szCs"
            )
        }) {
            return Err(value_error(
                "class-page contains a native run-format change that cannot be represented safely",
            ));
        }
        let size = element.find(&w("sz")).and_then(wval);
        let complex_size = element.find(&w("szCs")).and_then(wval);
        if complex_size.is_some() && size != complex_size {
            return Err(value_error(
                "class-page contains distinct native complex-script sizing",
            ));
        }
    }
    for child in &element.children {
        validate_class_run_format(child)?;
    }
    Ok(())
}

/// Class prose is editable rather than an opaque source-command cache.
/// Keep ordered text and soft line breaks, and reject native additions the
/// general best-effort reader would silently skip. Signature tabs have already
/// been converted to text by this point; body tabs have no faithful IR layout.
fn class_inlines(parent: &Element, signature_size: Option<i64>) -> R<Vec<Inline>> {
    let mut out = Vec::new();
    for child in &parent.children {
        if child.is(&w("pPr"))
            || [
                "bookmarkStart",
                "bookmarkEnd",
                "proofErr",
                "del",
                "moveFrom",
            ]
            .iter()
            .any(|name| child.is(&w(name)))
        {
            continue;
        }
        if child.is(&w("ins")) || child.is(&w("moveTo")) {
            out.extend(class_inlines(child, signature_size)?);
            continue;
        }
        if !child.is(&w("r")) {
            return Err(value_error(
                "class-page contains unsupported native inline content",
            ));
        }
        for content in &child.children {
            if content.is(&w("rPr")) {
                continue;
            }
            if content.is(&w("t")) && content.children.is_empty() {
                let text = content.text.clone().unwrap_or_default();
                if !text.is_empty() {
                    out.push(styled_text(child, text)?);
                }
                continue;
            }
            let soft_break = content.is(&w("cr")) && content.attrs.is_empty()
                || content.is(&w("br"))
                    && content.attrs.iter().all(|attribute| {
                        attribute.ns.as_deref() == Some(W)
                            && attribute.local == "type"
                            && attribute.value == "textWrapping"
                    });
            if soft_break
                && content.children.is_empty()
                && content.text.as_deref().unwrap_or("").is_empty()
            {
                let mut line_break = styled_inline(child, Inline::LineBreak(LineBreak::default()))?;
                if let Some(size) = signature_size {
                    // A break has no glyph size. Keep its signature group even
                    // when Word serializes the break in an unformatted run.
                    if child
                        .find(&w("rPr"))
                        .and_then(|pr| pr.find(&w("sz")))
                        .is_none()
                    {
                        line_break = Inline::FontSize(FontSize {
                            inlines: vec![line_break],
                            half_points: size,
                        });
                    }
                }
                out.push(line_break);
                continue;
            }
            return Err(value_error(
                "class-page contains a native run content change that cannot be represented safely",
            ));
        }
    }
    Ok(out)
}

fn cover_owned_content(wrapper: &Element) -> R<&Element> {
    if wrapper
        .children
        .iter()
        .any(|child| !child.is(&w("sdtPr")) && !child.is(&w("sdtContent")))
        || wrapper.findall(&w("sdtPr")).len() != 1
        || wrapper.findall(&w("sdtContent")).len() != 1
    {
        return Err(value_error(
            "cover field gained unsupported native ownership structure",
        ));
    }
    let properties = wrapper.find(&w("sdtPr")).unwrap();
    if properties.findall(&w("tag")).len() != 1
        || properties
            .children
            .iter()
            .any(|child| !child.is(&w("tag")) && !child.is(&w("id")))
    {
        return Err(value_error(
            "cover field has unsupported native control properties",
        ));
    }
    Ok(wrapper.find(&w("sdtContent")).unwrap())
}

fn class_page_owned_content(wrapper: &Element) -> R<&Element> {
    if !wrapper.is(&w("sdt"))
        || wrapper
            .children
            .iter()
            .any(|child| !child.is(&w("sdtPr")) && !child.is(&w("sdtContent")))
        || wrapper.findall(&w("sdtPr")).len() != 1
        || wrapper.findall(&w("sdtContent")).len() != 1
    {
        return Err(value_error(
            "class-page gained unsupported native ownership structure",
        ));
    }
    let properties = wrapper.find(&w("sdtPr")).unwrap();
    if properties.findall(&w("tag")).len() != 1
        || properties
            .children
            .iter()
            .any(|child| !child.is(&w("tag")) && !child.is(&w("id")))
    {
        return Err(value_error(
            "class-page has unsupported native control properties",
        ));
    }
    Ok(wrapper.find(&w("sdtContent")).unwrap())
}

fn source_heading_owned_content(wrapper: &Element) -> R<&Element> {
    if !wrapper.is(&w("sdt"))
        || wrapper
            .children
            .iter()
            .any(|child| !child.is(&w("sdtPr")) && !child.is(&w("sdtContent")))
        || wrapper.findall(&w("sdtPr")).len() != 1
        || wrapper.findall(&w("sdtContent")).len() != 1
    {
        return Err(value_error(
            "source-heading gained unsupported native ownership structure",
        ));
    }
    let properties = wrapper.find(&w("sdtPr")).unwrap();
    if properties.findall(&w("tag")).len() != 1
        || properties
            .children
            .iter()
            .any(|child| !child.is(&w("tag")) && !child.is(&w("id")))
    {
        return Err(value_error(
            "source-heading has unsupported native control properties",
        ));
    }
    Ok(wrapper.find(&w("sdtContent")).unwrap())
}

/// A cover profile supplies default weight and size. Keep native edits whose
/// controls have a faithful inline representation, and remove only defaults.
fn cover_run_format(element: &mut Element, size: i64, bold: bool) -> R<()> {
    if element.is(&w("r")) {
        let text: String = element
            .children
            .iter()
            .filter(|child| child.is(&w("t")))
            .filter_map(|child| child.text.as_deref())
            .collect();
        let glyph = !text.is_empty();
        if element.findall(&w("rPr")).len() > 1 {
            return Err(value_error("cover run has duplicate native properties"));
        }
        if glyph
            && element
                .find(&w("rPr"))
                .and_then(|properties| properties.find(&w("sz")))
                .is_none()
        {
            return Err(value_error("cover explicit font size was removed; inherited style sizing cannot be represented safely"));
        }
        if bold && glyph && !toggle_on(element.find(&w("rPr")).and_then(|pr| pr.find(&w("b")))) {
            return Err(value_error(
                "cover default bold weight was removed; this edit cannot be represented safely",
            ));
        }
        if let Some(properties) = element.find_mut(&w("rPr")) {
            if let Some(fonts) = properties.find(&w("rFonts")) {
                let generated = properties.findall(&w("rFonts")).len() == 1
                    && glyph
                    && text.chars().all(is_symbol_glyph)
                    && fonts.attrs.len() == 4
                    && fonts.attrs.iter().all(|attribute| {
                        attribute.ns.as_deref() == Some(W)
                            && matches!(
                                attribute.local.as_str(),
                                "ascii" | "hAnsi" | "eastAsia" | "cs"
                            )
                            && attribute.value == SYMBOL_FONT
                    })
                    && ["ascii", "hAnsi", "eastAsia", "cs"]
                        .iter()
                        .all(|name| fonts.get(&w(name)) == Some(SYMBOL_FONT))
                    && fonts.children.is_empty()
                    && fonts.text.as_deref().is_none_or(str::is_empty);
                if !generated {
                    return Err(value_error(
                        "cover has an unsupported native font-family edit",
                    ));
                }
                // The writer derives this exact font from these Unicode
                // glyphs, so removing it does not discard an authored edit.
                properties
                    .children
                    .retain(|property| !property.is(&w("rFonts")));
            }
        }
    }
    if element.is(&w("rPr")) {
        let mut names = std::collections::HashSet::new();
        for property in &element.children {
            if property.ns.as_deref() != Some(W)
                || !names.insert(property.local.as_str())
                || !property.children.is_empty()
                || property
                    .text
                    .as_deref()
                    .is_some_and(|value| !value.trim().is_empty())
            {
                return Err(value_error(
                    "cover has unsupported native run-format structure",
                ));
            }
            let val_only = property
                .attrs
                .iter()
                .all(|attribute| attribute.ns.as_deref() == Some(W) && attribute.local == "val");
            let supported = match property.local.as_str() {
                "b" | "i" | "smallCaps" | "strike" => {
                    val_only
                        && matches!(
                            wval(property),
                            None | Some("" | "1" | "true" | "on" | "0" | "false" | "off" | "none")
                        )
                }
                "u" => {
                    val_only
                        && matches!(
                            wval(property),
                            None | Some("single" | "none" | "0" | "false" | "off")
                        )
                }
                "highlight" => val_only && matches!(wval(property), Some("yellow" | "none")),
                "color" => {
                    val_only
                        && wval(property).is_some_and(|value| {
                            value.len() == 6 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
                        })
                }
                "sz" | "szCs" => {
                    val_only
                        && wval(property)
                            .and_then(|value| value.parse::<i64>().ok())
                            .is_some_and(|value| (1..=1638).contains(&value))
                }
                "shd" => {
                    property.attrs.iter().all(|attribute| {
                        attribute.ns.as_deref() == Some(W)
                            && matches!(attribute.local.as_str(), "val" | "color" | "fill")
                    }) && property.get(&w("val")) == Some("clear")
                        && property.get(&w("color")) == Some("auto")
                        && property.get(&w("fill")).is_some_and(|value| {
                            value.len() == 6 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
                        })
                }
                _ => false,
            };
            if !supported {
                return Err(value_error(
                    "cover contains a native run-format edit that cannot be represented safely",
                ));
            }
        }
        let normal_size = element.find(&w("sz")).and_then(wval);
        let complex_size = element.find(&w("szCs")).and_then(wval);
        if complex_size.is_some() && complex_size != normal_size {
            return Err(value_error(
                "cover contains distinct native complex-script sizing",
            ));
        }
        // Highlight 'none' is an explicit removal, while the generic toggle
        // reader treats the property presence as an active emphasis.
        element.children.retain(|child| {
            !(bold && child.is(&w("b")) || child.is(&w("highlight")) && wval(child) == Some("none"))
        });
    }
    for child in &mut element.children {
        cover_run_format(child, size, bold)?;
    }
    strip_class_default_size(element, size);
    Ok(())
}

fn cover_paragraph(
    page: &ClassPage,
    role: &str,
    source: &Element,
    title: bool,
) -> R<(Vec<Inline>, Option<String>, bool)> {
    if !source.is(&w("p"))
        || has_inline_page_break(source)
        || style(source).as_deref() != Some("Normal")
        || numpr(source).is_some()
    {
        return Err(value_error(
            "cover field requires one editable Normal paragraph",
        ));
    }
    let mut paragraph = source.clone();
    let properties = paragraph
        .find(&w("pPr"))
        .ok_or_else(|| value_error("cover paragraph lost native layout properties"))?;
    let mut names = std::collections::HashSet::new();
    if properties.children.iter().any(|property| {
        property.ns.as_deref() != Some(W)
            || !names.insert(property.local.as_str())
            || !matches!(
                property.local.as_str(),
                "pStyle" | "spacing" | "ind" | "jc" | "pageBreakBefore"
            )
            || !property.children.is_empty()
            || property
                .text
                .as_deref()
                .is_some_and(|value| !value.trim().is_empty())
            || matches!(property.local.as_str(), "pStyle" | "jc" | "pageBreakBefore")
                && property
                    .attrs
                    .iter()
                    .any(|attribute| attribute.ns.as_deref() != Some(W) || attribute.local != "val")
    }) {
        return Err(value_error(
            "cover paragraph contains an unsupported native layout change",
        ));
    }
    let before = page_break_before(&paragraph);
    if !title && before {
        return Err(value_error(
            "cover body gained an unsupported additional page boundary",
        ));
    }
    if properties
        .find(&w("pageBreakBefore"))
        .is_some_and(|property| {
            !matches!(
                wval(property),
                None | Some("" | "1" | "true" | "on" | "0" | "false" | "off")
            )
        })
    {
        return Err(value_error(
            "cover page boundary has unsupported native properties",
        ));
    }
    if properties
        .find(&w("ind"))
        .is_none_or(|indent| indent.attrs.len() != 1 || indent.get(&w("firstLine")) != Some("0"))
    {
        return Err(value_error(
            "cover indentation change cannot be represented safely",
        ));
    }
    let align = class_alignment(&paragraph)?;
    if title && align.as_deref() != Some("center") {
        return Err(value_error(
            "cover title alignment change cannot be represented safely",
        ));
    }
    let (size, line, space_before, after, bold) = page
        .cover_layout(role)
        .ok_or_else(|| value_error("unsupported cover field layout"))?;
    let line = line.to_string();
    let space_before = space_before.to_string();
    let after = after.to_string();
    class_spacing(
        &paragraph,
        &[
            ("before", &space_before),
            ("after", &after),
            ("line", &line),
            ("lineRule", "exact"),
        ],
    )?;
    strip_page_break_before(&mut paragraph);
    cover_run_format(&mut paragraph, size, bold)?;
    Ok((class_inlines(&paragraph, None)?, align, before))
}

fn keep_abstract_body_scoped(element: &mut Element) {
    if element.is(&w("p")) {
        if let Some(style) = element
            .find_mut(&w("pPr"))
            .and_then(|properties| properties.find_mut(&w("pStyle")))
        {
            if wval(style) == Some("Abstract") {
                style.set(&w("val"), "Normal");
            }
        }
    }
    for child in &mut element.children {
        keep_abstract_body_scoped(child);
    }
}

/// A current-view body break does not include text boxes or deleted revisions.
fn has_inline_page_break(element: &Element) -> bool {
    if [
        "drawing",
        "pict",
        "object",
        "txbxContent",
        "del",
        "moveFrom",
    ]
    .iter()
    .any(|name| element.is(&w(name)))
    {
        return false;
    }
    (element.is(&w("br")) && element.get(&w("type")) == Some("page"))
        || element.children.iter().any(has_inline_page_break)
}

/// The IR reader restarts inline field state for each resulting paragraph.
/// Refuse identity/range wrappers and structural semantics rather than silently
/// duplicate them or lose fields when a foreign hard break crosses their scope.
fn safe_native_page_break_split(element: &Element) -> bool {
    if element.is(&w("p")) {
        if is_heading(element) {
            return false;
        }
        return element.children.iter().all(|child| {
            if child.is(&w("pPr")) {
                !child.children.iter().any(|property| {
                    ["numPr", "sectPr", "pPrChange"]
                        .iter()
                        .any(|name| property.is(&w(name)))
                })
            } else {
                safe_native_page_break_split(child)
            }
        });
    }
    if element.is(&w("r")) {
        return element.children.iter().all(|child| {
            if child.is(&w("rPr")) {
                child.find(&w("rPrChange")).is_none()
            } else {
                safe_native_page_break_split(child)
            }
        });
    }
    ["t", "br", "tab", "cr", "noBreakHyphen", "softHyphen", "sym"]
        .iter()
        .any(|name| element.is(&w(name)))
}

/// Split safe plain paragraph/run content; None is a native page break.
fn split_native_page_breaks(element: &Element) -> Vec<Option<Element>> {
    if element.is(&w("br")) && element.get(&w("type")) == Some("page") {
        return vec![None];
    }
    if !has_inline_page_break(element) {
        return vec![Some(element.clone())];
    }
    let mut base = element.clone();
    base.children
        .retain(|child| child.is(&w("pPr")) || child.is(&w("rPr")));
    let mut current = base.clone();
    let mut pieces = Vec::new();
    for child in &element.children {
        if child.is(&w("pPr")) || child.is(&w("rPr")) {
            continue;
        }
        for piece in split_native_page_breaks(child) {
            if let Some(piece) = piece {
                current.append(piece);
            } else {
                pieces.push(Some(current));
                pieces.push(None);
                current = base.clone();
                if current.is(&w("p")) {
                    strip_page_break_before(&mut current);
                    // These optional IDs identify a paragraph, unlike rsids.
                    current.attrs.retain(|attribute| {
                        !matches!(attribute.local.as_str(), "paraId" | "textId")
                    });
                }
            }
        }
    }
    pieces.push(Some(current));
    pieces
}

impl Reader {
    /// A sanitized bookmark -> the original label key.
    fn resolve_label(&self, bookmark: &str) -> String {
        match self.label_map.iter().find(|(k, _)| k == bookmark) {
            Some((_, v)) if !v.is_empty() => v.clone(),
            _ => unsanitize(bookmark),
        }
    }

    // -- body -----------------------------------------------------------------

    fn read_body(&mut self, body: &Element) -> R<Vec<Block>> {
        let mut blocks: Vec<Block> = Vec::new();
        let mut list_run: Vec<&Element> = Vec::new();
        let mut quote_run: Vec<&Element> = Vec::new();
        let mut code_run: Vec<&Element> = Vec::new();
        let mut desc_run: Vec<(Vec<Inline>, Vec<Inline>)> = Vec::new();

        macro_rules! flush_list {
            () => {
                if !list_run.is_empty() {
                    let lists = self.build_lists(&list_run)?;
                    blocks.extend(lists);
                    list_run.clear();
                }
            };
        }
        macro_rules! flush_quote {
            () => {
                if !quote_run.is_empty() {
                    let mut inner = Vec::new();
                    for p in &quote_run {
                        if let Some(b) = self.paragraph(p)? {
                            inner.push(b);
                        }
                    }
                    blocks.push(Block::Quote(Quote {
                        blocks: inner,
                        ..Quote::default()
                    }));
                    quote_run.clear();
                }
            };
        }
        macro_rules! flush_code {
            () => {
                if !code_run.is_empty() {
                    let mut lines = Vec::new();
                    for p in &code_run {
                        lines.push(all_text(&self.inlines(p)?));
                    }
                    blocks.push(Block::CodeBlock(CodeBlock {
                        text: lines.join("\n"),
                        lang: None,
                        ..Default::default()
                    }));
                    code_run.clear();
                }
            };
        }
        macro_rules! flush_desc {
            () => {
                if !desc_run.is_empty() {
                    let items = desc_run
                        .drain(..)
                        .map(|(t, d)| ListItem {
                            blocks: vec![paragraph(d)],
                            term: Some(t),
                            label: None,
                        })
                        .collect();
                    blocks.push(Block::ItemList(ItemList {
                        ordered: false,
                        items,
                        description: true,
                        ..Default::default()
                    }));
                }
            };
        }
        macro_rules! flush_all {
            () => {
                flush_list!();
                flush_quote!();
                flush_code!();
                flush_desc!();
            };
        }

        for (child_index, child) in body.children.iter().enumerate() {
            let tag = local(child)?;
            if tag == "tbl" {
                flush_all!();
                if let Some(cell) = sidecar_cell(child)? {
                    let payload = self.read_body(cell)?;
                    match payload.as_slice() {
                        [Block::Table(t)] if t.caption.is_some() => {}
                        [Block::Figure(f)] if f.image.is_some() && f.caption.is_some() => {}
                        _ => {
                            return Err(native_table_error(
                                "sidecar lost its editable object or caption",
                            ))
                        }
                    }
                    blocks.extend(payload);
                    continue;
                }
                let b = match self.algorithm(child)? {
                    Some(a) => a,
                    None => self.table(child)?,
                };
                blocks.push(b);
                continue;
            }
            if tag == "sdt" {
                flush_all!();
                if sdt_tag(child) == Some(TRAILING_CLEARPAGE_SDT_TAG) {
                    let content = child
                        .find(&w("sdtContent"))
                        .ok_or_else(|| value_error("trailing clearpage has no content"))?;
                    // Recover an edited caption on its original table. If the
                    // user added other blocks, preserve them as normal flow.
                    let mut attached = false;
                    if let ([p], Some(Block::Table(table))) =
                        (content.children.as_slice(), blocks.last_mut())
                    {
                        if p.is(&w("p"))
                            && style_or_normal(p) == "Caption"
                            && table.caption.is_none()
                            && !has_inline_page_break(p)
                            && !page_break_before(p)
                        {
                            table.caption = self.caption_after(p, "Table")?;
                            attached = table.caption.is_some();
                        }
                    }
                    if !attached {
                        blocks.extend(self.read_body(content)?);
                    }
                    blocks.push(Block::PageBreak(PageBreak {
                        kind: "clearpage".into(),
                    }));
                    continue;
                }
                if sdt_tag(child) == Some("tex2word:page-break:floatpage")
                    && child
                        .find(&w("sdtContent"))
                        .is_some_and(|content| content.children.is_empty())
                {
                    if floatpage_boundary_after(body, child_index) {
                        blocks.push(Block::PageBreak(PageBreak {
                            kind: "floatpage".into(),
                        }));
                    }
                    continue;
                }
                if let Some(kinds) = sdt_tag(child)
                    .and_then(|tag| tag.strip_prefix(PAGE_BREAK_SDT_PREFIX))
                    .filter(|kinds| kinds.split(',').any(|kind| kind == CLASS_PAGE_AFTER_KIND))
                {
                    let kinds: Vec<_> = kinds.split(',').collect();
                    if kinds
                        .iter()
                        .filter(|kind| **kind == CLASS_PAGE_AFTER_KIND)
                        .count()
                        != 1
                        || kinds.iter().any(|kind| {
                            !matches!(
                                *kind,
                                "newpage" | "clearpage" | "floatpage" | CLASS_PAGE_AFTER_KIND
                            )
                        })
                    {
                        return Err(value_error(
                            "unsupported class-page trailing pagination metadata",
                        ));
                    }
                    let Some(mut content) = child.find(&w("sdtContent")).cloned() else {
                        return Err(value_error("class-page trailing pagination has no content"));
                    };
                    let active = if content.children.is_empty() {
                        // A metadata-only tail does not create a TeX page. If
                        // visible flow follows it, its native target was moved
                        // or deleted: do not revive the old request.
                        !body.children[child_index + 1..]
                            .iter()
                            .any(has_rendered_content)
                    } else {
                        consume_first_page_break_before(&mut content)
                    };
                    let Some(Block::ClassPage(page)) = blocks.last_mut() else {
                        return Err(value_error(
                            "class-page trailing pagination lost its adjacent page owner",
                        ));
                    };
                    page.page_break_after = active;
                    if active {
                        blocks.extend(
                            kinds
                                .into_iter()
                                .filter(|kind| *kind != CLASS_PAGE_AFTER_KIND)
                                .map(|kind| Block::PageBreak(PageBreak { kind: kind.into() })),
                        );
                    }
                    blocks.extend(self.read_body(&content)?);
                    continue;
                }
                let bs = self.sdt(child)?;
                blocks.extend(bs);
                continue;
            }
            if tag != "p" {
                continue; // sectPr and others
            }
            if has_inline_page_break(child) {
                flush_all!();
                if !safe_native_page_break_split(child) {
                    return Err(value_error("cannot safely split paragraph at hard page break: complex field, range/revision wrapper, or structural paragraph semantics require explicit handling"));
                }
                for piece in split_native_page_breaks(child) {
                    match piece {
                        None => blocks.push(Block::PageBreak(PageBreak::default())),
                        Some(paragraph) => {
                            let mut body = child.clone();
                            body.children = vec![paragraph];
                            blocks.extend(self.read_body(&body)?);
                        }
                    }
                }
                continue;
            }
            if page_break_before(child) {
                flush_all!();
                blocks.push(Block::PageBreak(PageBreak::default()));
            }
            let style = style_or_normal(child);
            if numpr(child).is_some() && !is_heading(child) {
                flush_quote!();
                flush_code!();
                list_run.push(child);
                continue;
            }
            if style == "Quote" {
                flush_list!();
                flush_code!();
                quote_run.push(child);
                continue;
            }
            if style == "SourceCode" {
                flush_list!();
                flush_quote!();
                flush_desc!();
                code_run.push(child);
                continue;
            }
            if style == "Normal" {
                if let Some(td) = self.description_item(child)? {
                    flush_list!();
                    flush_quote!();
                    flush_code!();
                    desc_run.push(td);
                    continue;
                }
            }
            flush_all!();
            // A following Caption must not overwrite an object's own caption.
            if style == "Caption" {
                match blocks.last_mut() {
                    Some(Block::Figure(f)) if f.caption.is_none() => {
                        if let Some(cap) = self.caption_after(child, "Figure")? {
                            f.caption = Some(cap);
                            continue;
                        }
                    }
                    Some(Block::Table(t)) if t.caption.is_none() => {
                        if let Some(cap) = self.caption_after(child, "Table")? {
                            t.caption = Some(cap);
                            continue;
                        }
                    }
                    _ => {}
                }
            }
            // a drawing-only paragraph is a Figure
            if child
                .iter(Some(&w("drawing")))
                .iter()
                .any(|d| !std::ptr::eq(*d, child))
                && plain_text(&self.inlines(child)?).is_empty()
            {
                let fig = self.figure(child)?;
                blocks.push(fig);
                continue;
            }
            if let Some(block) = self.paragraph(child)? {
                // drop a bold "Contents"/"List of ..." title before a TOC field
                if matches!(block, Block::TableOfContents(_)) {
                    if let Some(Block::Paragraph(prev)) = blocks.last() {
                        if TOC_TITLES.contains(&plain_text(&prev.inlines).as_str()) {
                            blocks.pop();
                        }
                    }
                }
                blocks.push(block);
            }
        }
        flush_all!();
        Ok(blocks)
    }

    /// A paragraph carrying a `w:drawing` -> a Figure (path from alt text).
    fn figure(&self, p: &Element) -> R<Block> {
        Ok(Block::Figure(Figure {
            image: Some(Image {
                path: drawing_descr(p)?,
                ..Image::default()
            }),
            ..Figure::default()
        }))
    }

    /// The caption text of a `'<prefix> N: text'` Caption paragraph.
    fn caption_after(&self, p: &Element, prefix: &str) -> R<Option<Vec<Inline>>> {
        fn children(inline: &mut Inline) -> Option<&mut Vec<Inline>> {
            match inline {
                Inline::Emphasis(node) => Some(&mut node.inlines),
                Inline::Colored(node) => Some(&mut node.inlines),
                Inline::FontSize(node) => Some(&mut node.inlines),
                Inline::Link(node) => Some(&mut node.inlines),
                _ => None,
            }
        }
        fn strip_prefix(
            inlines: Vec<Inline>,
            header: &mut String,
            found: &mut bool,
        ) -> Option<Vec<Inline>> {
            let mut out = Vec::new();
            for mut inline in inlines {
                if !*found {
                    if let Inline::Text(text) = &mut inline {
                        if let Some((before, after)) = text.value.split_once(':') {
                            header.push_str(before);
                            text.value = after.to_string();
                            *found = true;
                        } else {
                            header.push_str(&text.value);
                            continue;
                        }
                    } else {
                        let nested = children(&mut inline)?;
                        *nested = strip_prefix(std::mem::take(nested), header, found)?;
                        if nested.is_empty() {
                            continue;
                        }
                    }
                }
                out.push(inline);
            }
            Some(out)
        }
        fn trim_edge(inlines: &mut Vec<Inline>, start: bool) {
            while !inlines.is_empty() {
                let index = if start { 0 } else { inlines.len() - 1 };
                let empty = if let Inline::Text(text) = &mut inlines[index] {
                    text.value = if start {
                        text.value.trim_start()
                    } else {
                        text.value.trim_end()
                    }
                    .into();
                    text.value.is_empty()
                } else if let Some(nested) = children(&mut inlines[index]) {
                    trim_edge(nested, start);
                    nested.is_empty()
                } else {
                    false
                };
                if !empty {
                    break;
                }
                inlines.remove(index);
            }
        }
        let mut header = String::new();
        let mut found = false;
        let Some(mut body) = strip_prefix(self.inlines(p)?, &mut header, &mut found) else {
            return Ok(None);
        };
        if !found || header.split_whitespace().next() != Some(prefix) {
            return Ok(None);
        }
        // Trim only edge text; math, styles and reference objects retain
        // their identities and internal whitespace.
        trim_edge(&mut body, true);
        trim_edge(&mut body, false);
        Ok((!body.is_empty()).then_some(body))
    }

    fn alignment(p: &Element) -> Option<String> {
        let jc = p.find(&w("pPr"))?.find(&w("jc"))?;
        let v = match wval(jc).unwrap_or("") {
            "center" => "center",
            "right" | "end" => "right",
            "left" | "start" => "left",
            _ => return None,
        };
        Some(v.to_string())
    }

    fn paragraph(&mut self, p: &Element) -> R<Option<Block>> {
        let style = style_or_normal(p);
        // display math paragraph (unnumbered: m:oMathPara)
        if active_find(p, &m("oMathPara")).is_some() {
            return Ok(Some(self.math_block(p)?));
        }
        if let Some(eq) = self.numbered_equation(p)? {
            return Ok(Some(eq));
        }
        if let Some(toc) = toc_block(p) {
            return Ok(Some(toc));
        }
        let inlines = self.inlines(p)?;
        let label = self.bookmark(p);
        match style.as_str() {
            "Title" => {
                self.meta.title = Some(inlines);
                return Ok(None);
            }
            "Subtitle" | "Author" => {
                self.meta.authors.push(inlines);
                return Ok(None);
            }
            "Abstract" => {
                self.meta
                    .abstract_
                    .get_or_insert_with(Vec::new)
                    .push(paragraph(inlines));
                return Ok(None);
            }
            _ => {}
        }
        if let Some(level) = heading_level(&style) {
            return Ok(Some(Block::Heading(Heading {
                level,
                inlines,
                label,
                numbered: numpr(p).is_some(),
                ..Heading::default()
            })));
        }
        if style == "Normal" {
            if let Some(thm) = theorem_block(&inlines) {
                return Ok(Some(thm));
            }
        }
        if inlines.is_empty() {
            return Ok(None);
        }
        Ok(Some(Block::Paragraph(Paragraph {
            inlines,
            align: Self::alignment(p),
            indent: None,
        })))
    }

    fn math_block(&self, p: &Element) -> R<Block> {
        let latex = match active_find(p, &m("oMathPara")) {
            Some(para) => active_math_latex(para)?.unwrap_or_default(),
            None => String::new(),
        };
        Ok(Block::MathBlock(MathBlock {
            latex,
            numbered: false,
            env: "displaymath".into(),
            label: self.bookmark(p),
            ..MathBlock::default()
        }))
    }

    fn numbered_equation(&self, p: &Element) -> R<Option<Block>> {
        if !instr_text(p).contains("SEQ Equation") {
            return Ok(None);
        }
        let Some(latex) = active_math_latex(p)? else {
            return Ok(None);
        };
        Ok(Some(Block::MathBlock(MathBlock {
            latex,
            numbered: true,
            env: "equation".into(),
            label: self.bookmark(p),
            ..MathBlock::default()
        })))
    }

    fn bookmark(&self, p: &Element) -> Option<String> {
        p.children
            .iter()
            .filter(|child| child.is(&w("bookmarkStart")))
            .filter_map(|bookmark| bookmark.get(&w("name")))
            // Native TOC targets and column paragraph identities are separate
            // from source labels. Keep looking for the actual source label.
            .find(|name| {
                !name.is_empty()
                    && !tex2word_ooxml::column_state::is_paragraph_bookmark(name)
                    && !name.strip_prefix("_TocTex2Word").is_some_and(|suffix| {
                        !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit())
                    })
            })
            .map(|name| self.resolve_label(name))
    }

    // -- inline ---------------------------------------------------------------

    fn inlines(&self, parent: &Element) -> R<Vec<Inline>> {
        let mut out = Vec::new();
        self.runs(parent, &mut out, None)?;
        Ok(out)
    }

    /// Walk run-level children, accepting tracked changes (`w:ins`/`w:moveTo`
    /// kept, `w:del`/`w:moveFrom` dropped).
    fn runs(
        &self,
        parent: &Element,
        out: &mut Vec<Inline>,
        mut field: Option<Field>,
    ) -> R<Option<Field>> {
        for el in &parent.children {
            match local(el)? {
                "bookmarkStart" | "bookmarkEnd" | "proofErr" | "del" | "moveFrom" => {}
                "ins" | "moveTo" => field = self.runs(el, out, field)?,
                "sdt" if sdt_tag(el) == Some(RUN_IN_GAP_TAG) => {
                    // A user can replace the separator or add runs inside it.
                    if !is_run_in_gap(el) {
                        for content in el.findall(&w("sdtContent")) {
                            field = self.runs(content, out, field)?;
                        }
                    }
                }
                "oMath" => out.push(Inline::Math(Math { latex: omath(el)? })),
                "hyperlink" => {
                    self.runs(el, out, None)?;
                }
                "r" => field = self.run(el, out, field)?,
                _ => {}
            }
        }
        Ok(field)
    }

    fn run(&self, r: &Element, out: &mut Vec<Inline>, field: Option<Field>) -> R<Option<Field>> {
        // a comment anchor -> the reviewer's note
        if let Some(cref) = r.find(&w("commentReference")) {
            let id = cref.get(&w("id")).unwrap_or("");
            if let Some((_, (author, text))) = self.comments.iter().find(|(k, _)| k == id) {
                out.push(Inline::Comment(Comment {
                    text: text.clone(),
                    author: author.clone(),
                }));
            }
            return Ok(field);
        }
        // complex-field state machine
        if let Some(fld) = r.find(&w("fldChar")) {
            return Ok(match (fld.get(&w("fldCharType")), field) {
                (Some("begin"), _) => Some(Field {
                    instr: String::new(),
                    phase: "instr",
                    result: Vec::new(),
                }),
                (Some("separate"), Some(mut f)) => {
                    f.phase = "result";
                    Some(f)
                }
                (Some("end"), Some(f)) => {
                    self.emit_field(&f, out);
                    None
                }
                (_, f) => f,
            });
        }
        let mut field = field;
        if let Some(instr) = r.find(&w("instrText")) {
            if let Some(f) = field.as_mut() {
                f.instr.push_str(instr.text.as_deref().unwrap_or(""));
                return Ok(field);
            }
        }
        if r.find(&w("drawing")).is_some() && field.is_none() {
            out.push(Inline::Image(Image {
                path: drawing_descr(r)?,
                ..Image::default()
            }));
            return Ok(field);
        }
        let has_soft_break = r.children.iter().any(|child| {
            child.is(&w("cr"))
                || child.is(&w("br"))
                    && matches!(child.get(&w("type")), None | Some("textWrapping"))
        });
        if has_soft_break && r.findall(&w("t")).is_empty() {
            out.push(styled_inline(r, Inline::LineBreak(LineBreak::default()))?);
            return Ok(field);
        }
        let text: String = r
            .findall(&w("t"))
            .iter()
            .map(|t| t.text.as_deref().unwrap_or(""))
            .collect();
        if let Some(f) = field.as_mut() {
            if f.phase == "result" {
                f.result.push(text);
                return Ok(field);
            }
        }
        if !text.is_empty() {
            out.push(styled_text(r, text)?);
        }
        Ok(field)
    }

    fn emit_field(&self, field: &Field, out: &mut Vec<Inline>) {
        let instr = pystr::strip(&field.instr);
        let result: String = field.result.concat();
        if let Some(mt) = RE_REF.match_start(instr) {
            out.push(Inline::Ref(Ref {
                key: self.resolve_label(mt.group_str(1)),
                ref_kind: "generic".into(),
                ..Ref::default()
            }));
            return;
        }
        if let Some(mt) = RE_PAGEREF.match_start(instr) {
            out.push(Inline::Ref(Ref {
                key: self.resolve_label(mt.group_str(1)),
                ref_kind: "page".into(),
                ..Ref::default()
            }));
            return;
        }
        if let Some(mt) = RE_HYPERLINK.match_start(instr) {
            let url = mt.group_str(1).to_string();
            let shown = if result.is_empty() {
                url.clone()
            } else {
                result
            };
            out.push(Inline::Link(Link {
                inlines: vec![text_inline(shown)],
                url,
                anchor: None,
            }));
            return;
        }
        if instr.contains("CSL_CITATION") {
            out.push(csl_cite(instr, &result));
            return;
        }
        if instr.contains("EN.CITE") || instr.contains("EN.REF") {
            out.push(endnote_cite(instr, &result));
            return;
        }
        if instr.starts_with("SEQ") {
            return; // a regenerated number
        }
        if !result.is_empty() {
            out.push(text_inline(result));
        }
    }

    // -- lists ----------------------------------------------------------------

    fn build_lists(&self, paras: &[&Element]) -> R<Vec<Block>> {
        // group by numId; nest by ilvl with a simple stack of paths into roots
        let mut roots: Vec<ItemList> = Vec::new();
        // (ilvl, path) where path indexes roots then (item, block) pairs
        let mut stack: Vec<(i64, Vec<usize>)> = Vec::new();
        for p in paras {
            let np = numpr(p).expect("selected for having numPr");
            let ilvl = py_int(
                np.find(&w("ilvl"))
                    .and_then(wval)
                    .filter(|v| !v.is_empty())
                    .unwrap_or("0"),
            )?;
            let numid = np
                .find(&w("numId"))
                .and_then(wval)
                .filter(|v| !v.is_empty())
                .unwrap_or("1")
                .to_string();
            let item = ListItem {
                blocks: vec![paragraph(self.inlines(p)?)],
                ..ListItem::default()
            };
            while stack.last().is_some_and(|(l, _)| *l > ilvl) {
                stack.pop();
            }
            if let Some((l, path)) = stack.last() {
                if *l == ilvl {
                    list_at(&mut roots, path).items.push(item);
                    continue;
                }
            }
            let lst = ItemList {
                ordered: numid == "2",
                items: vec![item],
                description: false,
                ..Default::default()
            };
            let path = match stack.last() {
                Some((_, parent)) => {
                    let parent_list = list_at(&mut roots, parent);
                    let ii = parent_list.items.len() - 1;
                    let last_item = &mut parent_list.items[ii];
                    last_item.blocks.push(Block::ItemList(lst));
                    let mut path = parent.clone();
                    path.push(ii);
                    path.push(last_item.blocks.len() - 1);
                    path
                }
                None => {
                    roots.push(lst);
                    vec![roots.len() - 1]
                }
            };
            stack.push((ilvl, path));
        }
        Ok(roots.into_iter().map(Block::ItemList).collect())
    }

    // -- algorithm boxes ------------------------------------------------------

    /// A single-cell ruled box of `SourceCode` lines -> an Algorithm.
    fn algorithm(&self, tbl: &Element) -> R<Option<Block>> {
        let trs = tbl.findall(&w("tr"));
        if trs.len() != 1 {
            return Ok(None);
        }
        let tcs = trs[0].findall(&w("tc"));
        if tcs.len() != 1 || floating_cell_has_object(tbl, tcs[0]) {
            return Ok(None);
        }
        let paras = tcs[0].findall(&w("p"));
        if !paras
            .iter()
            .any(|p| style(p).as_deref() == Some("SourceCode"))
        {
            return Ok(None);
        }
        let mut caption = None;
        let mut label = None;
        let mut lines = Vec::new();
        for p in paras {
            let st = style_or_normal(p);
            if st == "Caption" {
                let text = pystr::strip(&all_text(&self.inlines(p)?)).to_string();
                if text.starts_with("Algorithm") {
                    let rest = pystr::strip(text.split_once(':').map(|(_, r)| r).unwrap_or(""));
                    caption = if rest.is_empty() {
                        None
                    } else {
                        Some(vec![text_inline(rest)])
                    };
                    label = self.bookmark(p);
                }
                continue;
            }
            if st == "SourceCode" {
                lines.push(self.alg_line(p)?);
            }
        }
        let numbered = caption.is_some() || label.is_some();
        Ok(Some(Block::Algorithm(Algorithm {
            lines,
            caption,
            label,
            numbered,
        })))
    }

    /// One pseudocode paragraph -> an AlgLine (indent and number peeled).
    fn alg_line(&self, p: &Element) -> R<AlgLine> {
        let left_attr = p
            .find(&w("pPr"))
            .and_then(|ppr| ppr.find(&w("ind")))
            .and_then(|ind| ind.get(&w("left")));
        let left = match left_attr {
            Some(a) if !a.is_empty() && a.chars().all(pystr::is_digit) => py_int(a)?,
            _ => 360,
        };
        let indent = (pystr::round_half_even((left - 360) as f64 / 360.0) as i64).max(0);
        let mut inlines = self.inlines(p)?;
        let mut numbered = false;
        if let Some(Inline::Text(t)) = inlines.first() {
            if RE_ALG_NUMBER.fullmatch(&t.value).is_some() {
                numbered = true;
                inlines.remove(0);
            }
        }
        Ok(AlgLine {
            indent,
            inlines,
            number: numbered,
        })
    }

    // -- description lists ----------------------------------------------------

    /// A description-list item paragraph -> `(term, definition)`.
    fn description_item(&self, p: &Element) -> R<Option<(Vec<Inline>, Vec<Inline>)>> {
        let Some(ppr) = p.find(&w("pPr")) else {
            return Ok(None);
        };
        if ppr.find(&w("ind")).is_none() || ppr.find(&w("numPr")).is_some() {
            return Ok(None);
        }
        let inlines = self.inlines(p)?;
        let mut term = Vec::new();
        let mut i = 0;
        while i < inlines.len() {
            match &inlines[i] {
                Inline::Emphasis(e) if e.kind == "bold" => term.extend(e.inlines.iter().cloned()),
                _ => break,
            }
            i += 1;
        }
        if term.is_empty() || i >= inlines.len() {
            return Ok(None);
        }
        let Inline::Text(sep) = &inlines[i] else {
            return Ok(None);
        };
        let Some(rest) = sep.value.strip_prefix("  ") else {
            return Ok(None);
        };
        let mut definition = if rest.is_empty() {
            Vec::new()
        } else {
            vec![text_inline(rest)]
        };
        definition.extend(inlines[i + 1..].iter().cloned());
        Ok(Some((term, definition)))
    }

    // -- structured document tags ---------------------------------------------

    fn committee_page(&mut self, profile: &str, source: &Element) -> R<Block> {
        let mut content = source.clone();
        let page_break_before = first_class_paragraph(&mut content).is_some_and(|paragraph| {
            let active = page_break_before(paragraph);
            strip_page_break_before(paragraph);
            active
        });
        let mut title = None;
        let mut body = content.clone();
        body.children.clear();
        for child in &content.children {
            if sdt_tag(child) == Some(CLASS_PAGE_TITLE_SDT_TAG) {
                if title.is_some() || !body.children.is_empty() {
                    return Err(value_error("committee has a duplicate or misplaced title"));
                }
                let title_content = child
                    .find(&w("sdtContent"))
                    .ok_or_else(|| value_error("committee title lost its native content"))?;
                if title_content.children.is_empty() {
                    title = Some(Vec::new());
                    continue;
                }
                if title_content.children.len() != 1 || !title_content.children[0].is(&w("p")) {
                    return Err(value_error("committee title must be one native paragraph"));
                }
                let mut paragraph = title_content.children[0].clone();
                validate_committee_heading(&mut paragraph, true)?;
                title = Some(class_inlines(&paragraph, None)?);
            } else {
                body.children.push(child.clone());
            }
        }
        let blocks = self.committee_blocks(&body)?;
        Ok(Block::ClassPage(ClassPage {
            source_command: "committee".into(),
            profile: profile.into(),
            title: title.unwrap_or_default(),
            blocks,
            page_break_before,
            page_break_after: false,
        }))
    }

    fn committee_blocks(&mut self, content: &Element) -> R<Vec<Block>> {
        let mut blocks = Vec::new();
        for child in &content.children {
            if child.is(&w("sdt")) {
                let tag = sdt_tag(child).ok_or_else(|| {
                    value_error("committee has an unowned native content control")
                })?;
                let nested = child
                    .find(&w("sdtContent"))
                    .ok_or_else(|| value_error("committee content control has no body"))?;
                if matches!(
                    tag.strip_prefix(CLASS_PAGE_PARAGRAPH_SDT_PREFIX),
                    Some("committee-body" | "committee-section" | "committee-table")
                ) {
                    blocks.extend(self.committee_blocks(nested)?);
                    continue;
                }
                if let Some(kinds) = tag.strip_prefix(PAGE_BREAK_SDT_PREFIX) {
                    if kinds
                        .split(',')
                        .all(|kind| matches!(kind, "newpage" | "clearpage" | "floatpage"))
                    {
                        let mut nested = nested.clone();
                        if nested.children.is_empty()
                            || consume_first_page_break_before(&mut nested)
                        {
                            blocks.extend(
                                kinds
                                    .split(',')
                                    .map(|kind| Block::PageBreak(PageBreak { kind: kind.into() })),
                            );
                        }
                        blocks.extend(self.committee_blocks(&nested)?);
                        continue;
                    }
                }
                return Err(value_error(
                    "committee contains unsupported native content-control semantics",
                ));
            }
            if child.is(&w("tbl")) {
                blocks.push(self.committee_table(child)?);
                continue;
            }
            if !child.is(&w("p")) || has_inline_page_break(child) {
                return Err(value_error(
                    "committee contains unsupported native block content",
                ));
            }
            let mut paragraph = child.clone();
            if page_break_before(&paragraph) {
                blocks.push(Block::PageBreak(PageBreak::default()));
                strip_page_break_before(&mut paragraph);
            }
            let heading = matches!(style(&paragraph).as_deref(), Some("UnnumberedHeading2"));
            if heading {
                validate_committee_heading(&mut paragraph, false)?;
                blocks.push(Block::Heading(Heading {
                    level: 2,
                    numbered: false,
                    label: self.bookmark(&paragraph),
                    inlines: class_inlines(&paragraph, None)?,
                    ..Default::default()
                }));
            } else {
                if style_or_normal(&paragraph) != "Normal" || numpr(&paragraph).is_some() {
                    return Err(value_error(
                        "committee body has unsupported native paragraph semantics",
                    ));
                }
                validate_class_run_format(&paragraph)?;
                let align = class_alignment(&paragraph)?;
                let indent = committee_indent(&paragraph)?;
                blocks.push(Block::Paragraph(Paragraph {
                    inlines: class_inlines(&paragraph, None)?,
                    align,
                    indent,
                }));
            }
        }
        Ok(blocks)
    }

    /// Read authored cells from the current native grid, including merge
    /// continuations; the original manifest must never supply deleted members.
    fn committee_table(&mut self, source: &Element) -> R<Block> {
        if source
            .children
            .iter()
            .any(|child| !matches!(child.local.as_str(), "tblPr" | "tblGrid" | "tr"))
        {
            return Err(value_error(
                "committee table contains unsupported native structure",
            ));
        }
        let mut table = Table::default();
        let properties = source.find(&w("tblPr"));
        if properties.and_then(|pr| pr.find(&w("jc"))).and_then(wval) != Some("center") {
            return Err(value_error(
                "committee table has an unsupported native placement edit",
            ));
        }
        if properties.is_some_and(|pr| {
            pr.children.iter().any(|child| {
                !matches!(
                    child.local.as_str(),
                    "tblW" | "tblBorders" | "jc" | "tblLayout"
                )
            })
        }) {
            return Err(value_error(
                "committee table has an unsupported native layout edit",
            ));
        }
        if let Some(borders) = properties.and_then(|pr| pr.find(&w("tblBorders"))) {
            if !borders
                .children
                .iter()
                .all(|border| matches!(border.get(&w("val")), Some("nil" | "none")))
                && !borders.children.iter().all(|border| {
                    border.get(&w("val")) == Some("single")
                        && border.get(&w("sz")) == Some("4")
                        && border.get(&w("color")) == Some("auto")
                })
            {
                return Err(value_error(
                    "committee table contains unsupported native border edits",
                ));
            }
        }
        table.booktabs = properties
            .and_then(|pr| pr.find(&w("tblBorders")))
            .is_some_and(|borders| {
                borders
                    .children
                    .iter()
                    .all(|border| matches!(border.get(&w("val")), Some("nil" | "none")))
            });
        if let Some(grid) = source.find(&w("tblGrid")) {
            for column in &grid.children {
                if !column.is(&w("gridCol")) {
                    return Err(value_error("committee table has an unsupported grid"));
                }
                table.colwidths.push(
                    column
                        .get(&w("w"))
                        .map(py_int)
                        .transpose()?
                        .map(|width| width as f64 * 635.0),
                );
            }
        }
        let mut active: Vec<(i64, usize, usize, i64)> = Vec::new();
        let mut columns = 0;
        for (row_index, row) in source.findall(&w("tr")).into_iter().enumerate() {
            if row
                .children
                .iter()
                .any(|child| !matches!(child.local.as_str(), "trPr" | "tc"))
            {
                return Err(value_error("committee table row has unsupported content"));
            }
            let mut current = TableRow {
                is_header: toggle_on(row.find(&w("trPr")).and_then(|pr| pr.find(&w("tblHeader")))),
                ..Default::default()
            };
            if row
                .find(&w("trPr"))
                .is_some_and(|pr| pr.children.iter().any(|child| !child.is(&w("tblHeader"))))
            {
                return Err(value_error(
                    "committee table has an unsupported native row-format edit",
                ));
            }
            let mut column = 0;
            let mut next_active = Vec::new();
            for cell in row.findall(&w("tc")) {
                let properties = cell.find(&w("tcPr"));
                if properties.is_some_and(|pr| {
                    pr.children.iter().any(|child| {
                        !matches!(
                            child.local.as_str(),
                            "tcW" | "gridSpan" | "vMerge" | "shd" | "tcBorders" | "vAlign"
                        )
                    })
                }) {
                    return Err(value_error(
                        "committee table has an unsupported native cell-format edit",
                    ));
                }
                let colspan = properties
                    .and_then(|pr| pr.find(&w("gridSpan")))
                    .and_then(wval)
                    .map(py_int)
                    .transpose()?
                    .unwrap_or(1);
                if colspan < 1 {
                    return Err(value_error("committee table has a nonpositive cell span"));
                }
                if let Some(width) = properties.and_then(|pr| pr.find(&w("tcW"))) {
                    let span = table
                        .colwidths
                        .get(column as usize..(column + colspan) as usize)
                        .filter(|widths| widths.iter().all(Option::is_some));
                    let expected =
                        span.map(|widths| widths.iter().flatten().sum::<f64>() as i64 / 635);
                    if width.get(&w("type")) != Some("dxa")
                        || width.get(&w("w")).map(py_int).transpose()? != expected
                    {
                        return Err(value_error(
                            "committee cell width no longer agrees with the current native grid",
                        ));
                    }
                }
                let mut vertical_align = cell_vertical_alignment(properties)?;
                let merge = cell_vertical_merge(properties)?;
                if merge == Some("restart")
                    && vertical_align.is_none()
                    && !self.preserve_missing_multirow_alignment
                {
                    // OOXML's missing cell alignment means top, including
                    // older exports and a user removing the explicit setting.
                    vertical_align = Some("top".into());
                }
                let body = Element {
                    children: cell
                        .children
                        .iter()
                        .filter(|child| !child.is(&w("tcPr")))
                        .cloned()
                        .collect(),
                    ..cell.clone()
                };
                let blocks = self.committee_blocks(&body)?;
                if merge == Some("continue") {
                    let Some(&(_, start_row, start_cell, expected_span)) =
                        active.iter().find(|(start, _, _, _)| *start == column)
                    else {
                        return Err(value_error(
                            "committee table merge continuation lost its owner",
                        ));
                    };
                    if colspan != expected_span || blocks.iter().any(|block| !matches!(block, Block::Paragraph(paragraph) if paragraph.inlines.is_empty())) { return Err(value_error("committee table merge continuation contains unsupported edits")); }
                    if vertical_align.as_ref().is_some_and(|position| {
                        table.rows[start_row].cells[start_cell]
                            .vertical_align
                            .as_ref()
                            != Some(position)
                    }) {
                        return Err(native_table_error(
                            "committee merge continuation has conflicting vertical alignment",
                        ));
                    }
                    table.rows[start_row].cells[start_cell].rowspan += 1;
                    next_active.push((column, start_row, start_cell, colspan));
                    // Keep the empty logical slot consumed by the native
                    // writer's merge continuation on the next export.
                    current.cells.push(TableCell {
                        colspan,
                        ..Default::default()
                    });
                } else {
                    let mut align = None;
                    for paragraph in cell.findall(&w("p")) {
                        let next = class_alignment(paragraph)?.unwrap_or_else(|| "left".into());
                        if align.as_ref().is_some_and(|old| old != &next) {
                            return Err(value_error(
                                "committee table cell has mixed paragraph alignments",
                            ));
                        }
                        align = Some(next);
                    }
                    let shade = properties
                        .and_then(|pr| pr.find(&w("shd")))
                        .and_then(|shade| shade.get(&w("fill")))
                        .filter(|fill| *fill != "auto")
                        .map(str::to_string);
                    let border_bottom = properties
                        .and_then(|pr| pr.find(&w("tcBorders")))
                        .and_then(|borders| borders.find(&w("bottom")))
                        .is_some_and(|border| {
                            !matches!(border.get(&w("val")), Some("nil" | "none"))
                        });
                    if merge.is_some() {
                        next_active.push((column, row_index, current.cells.len(), colspan));
                    }
                    current.cells.push(TableCell {
                        blocks,
                        colspan,
                        align: align.unwrap_or_else(|| "left".into()),
                        vertical_align,
                        shade,
                        border_bottom,
                        ..Default::default()
                    });
                }
                column += colspan;
            }
            columns = columns.max(column);
            active = next_active;
            table.rows.push(current);
        }
        table.colspec = (0..columns)
            .map(|column| {
                table
                    .rows
                    .iter()
                    .find_map(|row| {
                        let mut start = 0;
                        row.cells.iter().find_map(|cell| {
                            let at = start;
                            start += cell.colspan;
                            (at == column).then(|| cell.align.clone())
                        })
                    })
                    .unwrap_or_else(|| "left".into())
            })
            .collect();
        Ok(Block::Table(table))
    }

    fn cover_page(&mut self, profile: &str, source: &Element) -> R<Block> {
        let mut page = ClassPage {
            source_command: "maketitle".into(),
            profile: profile.into(),
            ..Default::default()
        };
        let roles = page
            .cover_roles()
            .ok_or_else(|| value_error("unsupported native cover profile"))?;
        if source.children.len() != roles.len() + 1 {
            return Err(value_error(
                "cover native fields were deleted, duplicated, or structurally extended",
            ));
        }
        for (index, (wrapper, role)) in source
            .children
            .iter()
            .zip(std::iter::once("title").chain(roles.iter().copied()))
            .enumerate()
        {
            let expected_tag = if index == 0 {
                CLASS_PAGE_TITLE_SDT_TAG.to_string()
            } else {
                format!("{CLASS_PAGE_PARAGRAPH_SDT_PREFIX}{role}")
            };
            if sdt_tag(wrapper) != Some(expected_tag.as_str()) {
                return Err(value_error("cover native field order or ownership changed"));
            }
            let content = cover_owned_content(wrapper)?;
            if content.children.is_empty() && index > 0 {
                page.blocks.push(Block::Paragraph(Paragraph {
                    align: Some("center".into()),
                    ..Default::default()
                }));
                continue;
            }
            if content.children.len() != 1 {
                return Err(value_error(
                    "cover field must contain exactly one editable paragraph",
                ));
            }
            let (inlines, align, before) =
                cover_paragraph(&page, role, &content.children[0], index == 0)?;
            if index == 0 {
                page.title = inlines;
                page.page_break_before = before;
            } else {
                // An empty optional field has no rendered paragraph on export.
                // Its canonical empty slot retains identity and no old text.
                page.blocks.push(Block::Paragraph(Paragraph {
                    inlines,
                    align,
                    ..Default::default()
                }));
            }
        }
        Ok(Block::ClassPage(page))
    }

    /// Ownership-free children may express only a proven native page break.
    /// The generic reader deliberately skips foreign block containers; using
    /// its empty result as proof here would silently delete their visible text.
    fn class_page_unowned_breaks(&mut self, child: &Element) -> R<Vec<Block>> {
        let allow_empty =
            if child.is(&w("p")) {
                if !(page_break_before(child) || has_inline_page_break(child))
                    || !safe_native_page_break_split(child)
                {
                    return Err(value_error(
                        "class-page body lost native paragraph ownership",
                    ));
                }
                false
            } else {
                let marker = sdt_tag(child)
                    .and_then(|tag| tag.strip_prefix(PAGE_BREAK_SDT_PREFIX))
                    .is_some_and(|kinds| {
                        kinds
                            .split(',')
                            .all(|kind| matches!(kind, "newpage" | "clearpage" | "floatpage"))
                    });
                if !marker {
                    return Err(value_error(
                        "class-page body has an unsupported native ownership wrapper",
                    ));
                }
                let content = class_page_owned_content(child)?;
                if content.children.iter().any(|paragraph| {
                    !paragraph.is(&w("p")) || !safe_native_page_break_split(paragraph)
                }) {
                    return Err(value_error(
                        "class-page page-break marker has unsupported native content",
                    ));
                }
                // A supported marker whose real native control was deleted may
                // legitimately decode to no break. Never restore it from metadata.
                true
            };
        let mut isolated = Element::new(&w("body"));
        isolated.append(child.clone());
        let parsed = self.read_body(&isolated)?;
        if (!allow_empty && parsed.is_empty())
            || parsed
                .iter()
                .any(|block| !matches!(block, Block::PageBreak(_)))
        {
            return Err(value_error(
                "class-page body lost native paragraph ownership",
            ));
        }
        Ok(parsed)
    }

    fn backmatter_page(&mut self, command: &str, profile: &str, source: &Element) -> R<Block> {
        let mut content = source.clone();
        let break_before = first_class_paragraph(&mut content).is_some_and(|paragraph| {
            let active = page_break_before(paragraph);
            strip_page_break_before(paragraph);
            active
        });
        let mut title = None;
        let mut blocks = Vec::new();
        for child in &content.children {
            if sdt_tag(child) == Some(CLASS_PAGE_TITLE_SDT_TAG) {
                if title.is_some() || !blocks.is_empty() {
                    return Err(value_error("backmatter has a duplicate or misplaced title"));
                }
                let native = class_page_owned_content(child)?;
                if native.children.is_empty() {
                    title = Some(Vec::new());
                    continue;
                }
                if native.children.len() != 1 || !native.children[0].is(&w("p")) {
                    return Err(value_error(
                        "backmatter title must contain one native paragraph",
                    ));
                }
                let mut paragraph = native.children[0].clone();
                if has_inline_page_break(&paragraph)
                    || page_break_before(&paragraph)
                    || style(&paragraph).as_deref() != Some("Heading1")
                    || numpr(&paragraph)
                        .and_then(|pr| pr.find(&w("numId")))
                        .and_then(wval)
                        != Some("0")
                    || class_alignment(&paragraph)?.as_deref() != Some("center")
                    || committee_indent(&paragraph)? != Some(false)
                {
                    return Err(value_error(
                        "backmatter title has unsupported native paragraph semantics",
                    ));
                }
                class_spacing(
                    &paragraph,
                    &[
                        ("before", "540"),
                        ("after", "540"),
                        ("line", "416"),
                        ("lineRule", "exact"),
                    ],
                )?;
                strip_committee_sans(&mut paragraph)?;
                validate_class_run_format(&paragraph)?;
                strip_class_default_size(&mut paragraph, 32);
                title = Some(class_inlines(&paragraph, None)?);
                continue;
            }
            let Some(role) =
                sdt_tag(child).and_then(|tag| tag.strip_prefix(CLASS_PAGE_PARAGRAPH_SDT_PREFIX))
            else {
                blocks.extend(self.class_page_unowned_breaks(child)?);
                continue;
            };
            if role != "backmatter-body" {
                return Err(value_error("unsupported backmatter paragraph role"));
            }
            let paragraphs = class_page_owned_content(child)?;
            for source in &paragraphs.children {
                if !source.is(&w("p"))
                    || has_inline_page_break(source)
                    || style_or_normal(source) != "Normal"
                    || numpr(source).is_some()
                {
                    return Err(value_error("backmatter requires editable native prose"));
                }
                let mut paragraph = source.clone();
                if page_break_before(&paragraph) {
                    blocks.push(Block::PageBreak(PageBreak::default()));
                    strip_page_break_before(&mut paragraph);
                }
                class_spacing(
                    &paragraph,
                    &[
                        ("before", "0"),
                        ("after", "0"),
                        ("line", "400"),
                        ("lineRule", "exact"),
                    ],
                )?;
                validate_class_run_format(&paragraph)?;
                let align = class_alignment(&paragraph)?;
                let indent = class_body_indent(&paragraph, false)?;
                strip_class_default_size(&mut paragraph, 24);
                blocks.push(Block::Paragraph(Paragraph {
                    inlines: class_inlines(&paragraph, None)?,
                    align,
                    indent,
                }));
            }
        }
        Ok(Block::ClassPage(ClassPage {
            source_command: command.into(),
            profile: profile.into(),
            title: title.unwrap_or_default(),
            blocks,
            page_break_before: break_before,
            page_break_after: false,
        }))
    }

    fn class_page(&mut self, command: &str, profile: &str, source: &Element) -> R<Block> {
        if matches!(command, "comments" | "resolution" | "acknowledgements") {
            return self.backmatter_page(command, profile, source);
        }
        if command == "committee" {
            return self.committee_page(profile, source);
        }
        if command == "maketitle" {
            return self.cover_page(profile, source);
        }
        let copyright = command == "copyrightpage";
        let mut content = source.clone();
        let class_page_break_before =
            first_class_paragraph(&mut content).is_some_and(|paragraph| {
                let active = page_break_before(paragraph);
                strip_page_break_before(paragraph);
                active
            });
        let mut title = None;
        let mut blocks = Vec::new();
        let mut native_paragraphs = Vec::new();
        for child in &content.children {
            if sdt_tag(child) == Some(CLASS_PAGE_TITLE_SDT_TAG) {
                if title.is_some() || !blocks.is_empty() {
                    return Err(value_error(
                        "class-page has a duplicate or misplaced native title",
                    ));
                }
                let title_content = class_page_owned_content(child)?;
                if title_content.children.is_empty() {
                    title = Some(Vec::new());
                    continue;
                }
                if title_content.children.len() != 1 || !title_content.children[0].is(&w("p")) {
                    return Err(value_error(
                        "class-page title must contain one editable paragraph",
                    ));
                }
                let mut paragraph = title_content.children[0].clone();
                if has_inline_page_break(&paragraph) || page_break_before(&paragraph) {
                    return Err(value_error(
                        "class-page title contains unsupported additional pagination",
                    ));
                }
                let expected_style = if copyright {
                    "UnnumberedHeading1"
                } else {
                    "Heading1"
                };
                if style(&paragraph).as_deref() != Some(expected_style)
                    || class_alignment(&paragraph)?.as_deref() != Some("center")
                {
                    return Err(value_error(
                        "class-page native title style or alignment changed",
                    ));
                }
                if !copyright {
                    if numpr(&paragraph)
                        .and_then(|pr| pr.find(&w("numId")))
                        .and_then(wval)
                        != Some("0")
                    {
                        return Err(value_error(
                            "class-page statement title must remain unnumbered",
                        ));
                    }
                } else if numpr(&paragraph).is_some() {
                    return Err(value_error("class-page copyright title gained numbering"));
                }
                class_spacing(
                    &paragraph,
                    if copyright {
                        &[("before", "800"), ("after", "720")]
                    } else {
                        &[]
                    },
                )?;
                validate_class_run_format(&paragraph)?;
                if copyright {
                    strip_class_default_size(&mut paragraph, 44);
                }
                title = Some(class_inlines(&paragraph, None)?);
                continue;
            }
            let Some(role) =
                sdt_tag(child).and_then(|tag| tag.strip_prefix(CLASS_PAGE_PARAGRAPH_SDT_PREFIX))
            else {
                blocks.extend(self.class_page_unowned_breaks(child)?);
                continue;
            };
            if !matches!(role, "body" | "signature" | "date") {
                return Err(value_error("unsupported class-page paragraph role"));
            }
            let paragraphs = class_page_owned_content(child)?;
            for source in &paragraphs.children {
                if !source.is(&w("p"))
                    || has_inline_page_break(source)
                    || style(source).as_deref() != Some("Normal")
                    || numpr(source).is_some()
                {
                    return Err(value_error(
                        "class-page body requires editable prose paragraphs",
                    ));
                }
                let mut paragraph = source.clone();
                validate_class_run_format(&paragraph)?;
                let align = class_alignment(&paragraph)?;
                if role == "body" {
                    strip_class_default_size(&mut paragraph, if copyright { 28 } else { 24 });
                } else {
                    for run in &mut paragraph.children {
                        if !run.is(&w("pPr")) {
                            read_class_signature_tabs(run);
                        }
                    }
                }
                if page_break_before(&paragraph) {
                    blocks.push(Block::PageBreak(PageBreak::default()));
                }
                let mut inlines = class_inlines(
                    &paragraph,
                    (role != "body").then_some(if copyright { 24 } else { 26 }),
                )?;
                if inlines.is_empty() && role != "body" {
                    inlines.push(Inline::FontSize(FontSize {
                        half_points: if copyright { 24 } else { 26 },
                        inlines: Vec::new(),
                    }));
                }
                native_paragraphs.push((blocks.len(), role.to_string(), source.clone()));
                let indent = if role == "body" {
                    class_body_indent(&paragraph, copyright)?
                } else {
                    None
                };
                blocks.push(Block::Paragraph(Paragraph {
                    inlines,
                    align,
                    indent,
                }));
            }
        }
        let page = ClassPage {
            source_command: command.into(),
            profile: profile.into(),
            title: title.unwrap_or_default(),
            blocks,
            page_break_before: class_page_break_before,
            page_break_after: false,
        };
        let signature_start = page.signature_start();
        for (block_index, role, paragraph) in &native_paragraphs {
            let block_index = *block_index;
            let signature = block_index >= signature_start;
            let expected_role = if !signature {
                "body"
            } else if block_index == signature_start {
                "signature"
            } else {
                "date"
            };
            if role != expected_role {
                return Err(value_error("class-page signature structure or sizing changed; the native layout cannot be represented safely"));
            }
            let (line, before) = if signature {
                if copyright {
                    (
                        "468",
                        if block_index == signature_start {
                            "660"
                        } else {
                            "120"
                        },
                    )
                } else {
                    ("360", "1580")
                }
            } else {
                (
                    if copyright { "520" } else { "420" },
                    if block_index == 0 {
                        if copyright {
                            "260"
                        } else {
                            "240"
                        }
                    } else {
                        "0"
                    },
                )
            };
            class_spacing(
                paragraph,
                &[
                    ("before", before),
                    ("after", "0"),
                    ("line", line),
                    ("lineRule", "exact"),
                ],
            )?;
            let indent = paragraph.find(&w("pPr")).and_then(|pr| pr.find(&w("ind")));
            if signature {
                if indent.and_then(|pr| pr.get(&w("left")))
                    != Some(if copyright { "860" } else { "3061" })
                    || indent.and_then(|pr| pr.get(&w("firstLine"))) != Some("0")
                {
                    return Err(value_error("class-page signature indentation changed"));
                }
                let expected = class_signature_tabs(copyright, role == "date");
                let tabs = paragraph.find(&w("pPr")).and_then(|pr| pr.find(&w("tabs")));
                if tabs.is_some_and(|tabs| {
                    tabs.children.len() != expected.len()
                        || tabs
                            .children
                            .iter()
                            .zip(&expected)
                            .any(|(tab, (position, _))| {
                                tab.get(&w("val")) != Some("left")
                                    || tab.get(&w("pos")).and_then(|pos| pos.parse::<i64>().ok())
                                        != Some(*position)
                                    || tab.get(&w("leader")) != Some("none")
                            })
                }) {
                    return Err(value_error(
                        "class-page signature tab positions or leaders changed",
                    ));
                }
                if tabs.is_none() && !paragraph.iter(Some(&w("tab"))).is_empty() {
                    return Err(value_error(
                        "class-page signature lost its native tab stops",
                    ));
                }
            }
        }
        Ok(Block::ClassPage(page))
    }

    fn sdt(&mut self, sdt: &Element) -> R<Vec<Block>> {
        let tag = sdt
            .find(&w("sdtPr"))
            .and_then(|pr| pr.find(&w("tag")))
            .and_then(wval);
        let spanning_figure = match tag {
            Some(FIG_SPANNING_SDT_TAG) => true,
            Some(tag) if tag.starts_with(FIGURE_SDT_PREFIX) => {
                return Err(native_figure_error(
                    "unsupported native figure metadata version or kind",
                ));
            }
            _ => false,
        };
        if spanning_figure {
            let properties = sdt.findall(&w("sdtPr"));
            let contents = sdt.findall(&w("sdtContent"));
            if properties.len() != 1
                || properties[0].findall(&w("tag")).len() != 1
                || contents.len() != 1
            {
                return Err(native_figure_error("versioned spanning figure must have exactly one owner tag and editable content container"));
            }
        }
        let content = if tag.is_some_and(|tag| tag.starts_with(SOURCE_HEADING_SDT_PREFIX)) {
            source_heading_owned_content(sdt)?
        } else if let Some(content) = sdt.find(&w("sdtContent")) {
            content
        } else if spanning_figure {
            return Err(native_figure_error(
                "versioned spanning figure lost its editable content container",
            ));
        } else {
            return Ok(Vec::new());
        };
        if let Some(tag) = tag.and_then(|tag| tag.strip_prefix(TOP_TABLE_SDT_PREFIX)) {
            let caption_numbered = match tag {
                "1" => true,
                "0" => false,
                _ => {
                    return Err(native_table_error(
                        "unsupported root table placement metadata",
                    ))
                }
            };
            return Ok(vec![self.top_table_from_sdt(
                sdt,
                content,
                caption_numbered,
            )?]);
        }
        if let Some(tag) = tag.filter(|tag| tag.starts_with(CLASS_PAGE_SDT_PREFIX)) {
            let Some((command, profile)) = class_page_tag(tag) else {
                return Err(value_error(
                    "unsupported class-page source/profile metadata",
                ));
            };
            return Ok(vec![self.class_page(command, profile, content)?]);
        }
        if let Some(columns) = tag.and_then(|tag| tag.strip_prefix(INITIAL_COLUMNS_SDT_PREFIX)) {
            let columns = columns
                .split_once('|')
                .map_or(columns, |(columns, _)| columns);
            let columns = columns
                .parse::<i64>()
                .ok()
                .filter(|columns| (1..=45).contains(columns))
                .ok_or_else(|| value_error("unsupported initial column metadata"))?;
            if !content.children.is_empty() {
                return Err(value_error(
                    "initial column metadata must not contain document content",
                ));
            }
            self.meta.columns = columns;
            return Ok(Vec::new());
        }
        if let Some(change) = tag.and_then(|tag| tag.strip_prefix(COLUMN_CHANGE_SDT_PREFIX)) {
            let (columns, kinds) = change
                .split_once(':')
                .ok_or_else(|| value_error("invalid column-change metadata"))?;
            let columns = columns
                .parse::<i64>()
                .ok()
                .filter(|columns| matches!(columns, 1 | 2))
                .ok_or_else(|| value_error("unsupported body column metadata"))?;
            if !content.children.is_empty() {
                return Err(value_error(
                    "column-change metadata must not contain document content",
                ));
            }
            let mut blocks = Vec::new();
            if !kinds.is_empty() {
                for kind in kinds.split(',') {
                    if !matches!(kind, "newpage" | "clearpage") {
                        return Err(value_error("invalid shared column-change page request"));
                    }
                    blocks.push(Block::PageBreak(PageBreak { kind: kind.into() }));
                }
            }
            blocks.push(Block::ColumnChange(ColumnChange { columns }));
            return Ok(blocks);
        }
        if let Some(kinds) = tag.and_then(|tag| tag.strip_prefix(PAGE_BREAK_SDT_PREFIX)) {
            let kinds: Vec<_> = kinds.split(',').collect();
            if kinds
                .iter()
                .all(|kind| matches!(*kind, "newpage" | "clearpage" | "floatpage"))
            {
                let mut content = content.clone();
                let empty_marker = content.children.is_empty();
                // Respect a Word edit that removes the actual native control.
                // A trailing metadata-only marker has no visual page to remove.
                let active = empty_marker || consume_first_page_break_before(&mut content);
                let mut blocks = if active {
                    kinds
                        .into_iter()
                        .map(|kind| Block::PageBreak(PageBreak { kind: kind.into() }))
                        .collect()
                } else {
                    Vec::new()
                };
                blocks.extend(self.read_body(&content)?);
                return Ok(blocks);
            }
        }
        if let Some(tag) = tag.filter(|tag| tag.starts_with(SOURCE_TOC_SDT_PREFIX)) {
            let (kind, _tag_page) = source_toc_tag(tag)
                .ok_or_else(|| value_error("unsupported source-TOC kind or metadata"))?;
            let mut content = content.clone();
            let toc_page_break_before = consume_first_page_break_before(&mut content);
            let paragraphs = &content.children;
            if paragraphs.len() < 2
                || paragraphs
                    .iter()
                    .any(|p| !p.is(&w("p")) || has_inline_page_break(p))
            {
                return Err(value_error(
                    "source-TOC requires a title and native TOC field paragraphs",
                ));
            }
            let Some(Block::TableOfContents(mut toc)) = toc_block(&paragraphs[1]) else {
                return Err(value_error("source-TOC is missing its native field"));
            };
            if toc.kind != kind
                || toc_block(&paragraphs[0]).is_some()
                || paragraphs[1..].iter().any(page_break_before)
                || paragraphs[2..].iter().any(|p| {
                    toc_block(p).is_some()
                        || !matches!(
                            style_or_normal(p).as_str(),
                            "TOC1"
                                | "TOC2"
                                | "TOC3"
                                | "TOC4"
                                | "TOC5"
                                | "TOC6"
                                | "TOC7"
                                | "TOC8"
                                | "TOC9"
                        )
                })
            {
                return Err(value_error(
                    "source-TOC contains unsupported content or fields",
                ));
            }
            toc.page_break_before = Some(toc_page_break_before);
            return Ok(vec![Block::TableOfContents(toc)]);
        }
        if let Some(tag) = tag.filter(|tag| tag.starts_with(SOURCE_HEADING_SDT_PREFIX)) {
            let Some((source_command, _, chapter_profile)) = source_heading_tag(tag) else {
                return Err(value_error(
                    "unsupported source-heading command or metadata",
                ));
            };
            let mut content = content.clone();
            let page_break_before = consume_first_page_break_before(&mut content);
            let mut chapter_label = None;
            let heading_index = if let Some((profile, class_size, state)) = chapter_profile {
                if matches!(state, "numbered" | "appendix") {
                    if content.children.len() != 2
                        || sdt_tag(&content.children[0]) != Some(CHAPTER_LABEL_SDT_TAG)
                    {
                        return Err(value_error("numbered source chapter must retain its separate editable label paragraph"));
                    }
                    let label_content = content.children[0]
                        .find(&w("sdtContent"))
                        .ok_or_else(|| value_error("chapter label has no content"))?;
                    if label_content.children.len() != 1 || !label_content.children[0].is(&w("p")) {
                        return Err(value_error(
                            "chapter label must contain exactly one paragraph",
                        ));
                    }
                    let label_size = if class_size == 12 { 50 } else { 40 };
                    let label_line = if class_size == 12 { "600" } else { "500" };
                    let label_paragraph = &label_content.children[0];
                    let before = if profile == "latex-base-book-report-v1" {
                        "1000"
                    } else {
                        "1520"
                    };
                    validate_chapter_paragraph(
                        label_paragraph,
                        "Normal",
                        before,
                        "400",
                        label_line,
                    )?;
                    let mut label_paragraph = label_paragraph.clone();
                    strip_chapter_default_format(&mut label_paragraph, label_size);
                    let Some(Block::Paragraph(label_block)) = self.paragraph(&label_paragraph)?
                    else {
                        return Err(value_error(
                            "chapter label paragraph is empty or unsupported",
                        ));
                    };
                    if label_block.inlines.is_empty()
                        || label_block
                            .inlines
                            .iter()
                            .any(|inline| !matches!(inline, Inline::Text(_)))
                    {
                        return Err(value_error("chapter label must remain plain editable text"));
                    }
                    let label = all_text(&label_block.inlines);
                    if label.trim().is_empty() {
                        return Err(value_error("chapter label is empty"));
                    }
                    chapter_label = Some(label);
                    1
                } else {
                    if content.children.len() != 1 {
                        return Err(value_error(
                            "starred source chapter must contain exactly one title paragraph",
                        ));
                    }
                    0
                }
            } else {
                if content.children.len() != 1 {
                    return Err(value_error(
                        "source-heading must contain exactly one heading paragraph",
                    ));
                }
                0
            };
            let paragraph = content
                .children
                .get(heading_index)
                .ok_or_else(|| value_error("source heading has no title paragraph"))?;
            if has_inline_page_break(paragraph) {
                return Err(value_error(
                    "source-heading contains an unsupported hard page break",
                ));
            }
            let mut paragraph = paragraph.clone();
            if let Some((profile, _class_size, state)) = chapter_profile {
                let expected_style = if state == "starred" {
                    "UnnumberedHeading1"
                } else {
                    "Heading1"
                };
                let before = if state == "starred" && profile == "latex-base-book-report-v2" {
                    "1520"
                } else {
                    "0"
                };
                validate_chapter_paragraph(&paragraph, expected_style, before, "800", "600")?;
                strip_chapter_default_format(&mut paragraph, 50);
            }
            let Some(Block::Heading(mut heading)) = self.paragraph(&paragraph)? else {
                return Err(value_error(
                    "source-heading paragraph has no native heading style",
                ));
            };
            if heading.level != 1 {
                return Err(value_error(
                    "source chapter must use a native level-one heading style",
                ));
            }
            heading.source_command = Some(source_command.into());
            heading.page_break_before = page_break_before;
            if let Some((profile, class_size, state)) = chapter_profile {
                heading.chapter_profile = Some(profile.into());
                heading.chapter_class_size = Some(class_size);
                heading.numbered = state != "starred";
                heading.appendix = state == "appendix";
                heading.chapter_label = chapter_label;
            }
            self.book = true;
            return Ok(vec![Block::Heading(heading)]);
        }
        if let Some(tag) = tag.filter(|tag| tag.starts_with(ABSTRACT_SECTION_SDT_PREFIX)) {
            let Some((source_environment, requested_page_break)) = abstract_section_tag(tag) else {
                return Err(value_error(
                    "unsupported abstract-section source environment or metadata",
                ));
            };
            let mut content = content.clone();
            let section_page_break_before =
                requested_page_break && consume_first_page_break_before(&mut content);
            let mut title = None;
            let mut leading_title_break = false;
            let mut body_children = Vec::new();
            for child in std::mem::take(&mut content.children) {
                if sdt_tag(&child) == Some(ABSTRACT_SECTION_TITLE_SDT_TAG) {
                    if title.is_some() {
                        return Err(value_error("abstract-section contains more than one title"));
                    }
                    let Some(title_content) = child.find(&w("sdtContent")) else {
                        return Err(value_error("abstract-section title has no content"));
                    };
                    if title_content.children.len() != 1 || !title_content.children[0].is(&w("p")) {
                        return Err(value_error(
                            "abstract-section title must contain exactly one paragraph",
                        ));
                    }
                    let paragraph = &title_content.children[0];
                    if has_inline_page_break(paragraph) {
                        return Err(value_error(
                            "abstract-section title contains an unsupported hard page break",
                        ));
                    }
                    // A newly inserted Word break on an originally unpaged
                    // title remains an explicit request before the section.
                    leading_title_break |= page_break_before(paragraph);
                    title = Some(self.inlines(paragraph)?);
                } else {
                    body_children.push(child);
                }
            }
            content.children = body_children;
            keep_abstract_body_scoped(&mut content);
            let section = Block::AbstractSection(AbstractSection {
                source_environment: source_environment.into(),
                title,
                blocks: self.read_body(&content)?,
                page_break_before: section_page_break_before,
            });
            let mut blocks = Vec::new();
            if leading_title_break {
                blocks.push(Block::PageBreak(PageBreak::default()));
            }
            blocks.push(section);
            return Ok(blocks);
        }
        match tag {
            Some(BIB_SDT_TAG) => Ok(vec![self.bibliography_from_sdt(content)?]),
            Some(FIG_SDT_TAG) => Ok(vec![self.figure_from_sdt(sdt, content, false)?]),
            Some(FIG_SPANNING_SDT_TAG) => Ok(vec![self.figure_from_sdt(sdt, content, true)?]),
            Some(WIDETEXT_SDT_TAG) => Ok(vec![Block::LayoutRegion(LayoutRegion {
                blocks: self.read_body(content)?,
                source_environment: "widetext".into(),
                columns: 1,
            })]),
            _ => self.read_body(content),
        }
    }

    fn top_table_from_sdt(
        &mut self,
        wrapper: &Element,
        content: &Element,
        caption_numbered: bool,
    ) -> R<Block> {
        let properties = wrapper.findall(&w("sdtPr"));
        let contents = wrapper.findall(&w("sdtContent"));
        if properties.len() != 1
            || properties[0].findall(&w("tag")).len() != 1
            || contents.len() != 1
            || wrapper
                .children
                .iter()
                .any(|child| !child.is(&w("sdtPr")) && !child.is(&w("sdtContent")))
        {
            return Err(native_table_error(
                "root table float must have exactly one editable owner and content container",
            ));
        }
        let (caption_paragraph, table_element) = match content.children.as_slice() {
            [table] if table.is(&w("tbl")) => (None, table),
            [caption, table]
                if caption.is(&w("p"))
                    && style(caption).as_deref() == Some("Caption")
                    && table.is(&w("tbl")) =>
            {
                (Some(caption), table)
            }
            _ => return Err(native_table_error(
                "root table float must contain an optional caption followed by one editable table",
            )),
        };
        let mut table = match self.table(table_element)? {
            Block::Table(table) => table,
            _ => unreachable!("table parser returns a table block"),
        };
        if let Some(caption) = caption_paragraph {
            let caption_text = if caption_numbered {
                self.caption_after(caption, "Table")?.ok_or_else(|| {
                    native_table_error(
                        "numbered root table caption lost its sequence field or text",
                    )
                })?
            } else {
                self.inlines(caption)?
            };
            table.label = self.bookmark(caption);
            table.caption = Some(caption_text);
        }
        table.caption_numbered = caption_numbered;
        table.float_placement = Some("t".into());
        Ok(Block::Table(table))
    }

    /// Recover a figure (incl. a sub-figure grid) from its tagged SDT.
    fn figure_from_sdt(
        &mut self,
        wrapper: &Element,
        content: &Element,
        spanning: bool,
    ) -> R<Block> {
        let mut paths = Vec::new();
        let mut has_native_drawing = false;
        for d in content.iter(Some(&w("drawing"))) {
            if is_native_wps_drawing(d) {
                has_native_drawing = true;
            } else {
                paths.push(drawing_descr(d)?);
            }
        }
        let mut caption = None;
        let mut label = None;
        for p in content.findall(&w("p")) {
            if let Some(cap) = self.caption_after(p, "Figure")? {
                caption = Some(cap);
                label = self.bookmark(p);
                break;
            }
        }
        let roundtrip_owner = wrapper
            .find(&w("sdtPr"))
            .and_then(|properties| properties.find(&w("alias")))
            .and_then(wval)
            .filter(|owner| owner.starts_with(NATIVE_FIGURE_PREFIX))
            .map(str::to_string);
        if paths.len() <= 1 {
            let image = paths.pop().map(|path| Image {
                path,
                ..Image::default()
            });
            let blocks = if spanning && image.is_none() && !has_native_drawing {
                let mut body = content.clone();
                body.children.retain(|child| {
                    !(child.is(&w("p")) && style(child).as_deref() == Some("Caption"))
                });
                self.read_body(&body)?
            } else {
                Vec::new()
            };
            return Ok(Block::Figure(Figure {
                image,
                caption,
                label,
                spanning,
                blocks,
                roundtrip_owner,
                ..Figure::default()
            }));
        }
        let subfigures = paths
            .into_iter()
            .map(|path| SubFigure {
                image: Some(Image {
                    path,
                    ..Image::default()
                }),
                ..SubFigure::default()
            })
            .collect();
        Ok(Block::Figure(Figure {
            image: None,
            caption,
            label,
            spanning,
            subfigures,
            roundtrip_owner,
            ..Figure::default()
        }))
    }

    /// Recover the reference list from its tagged SDT.
    fn bibliography_from_sdt(&self, content: &Element) -> R<Block> {
        fn clip_text(inlines: &mut [Inline], start: usize, end: usize, cursor: &mut usize) {
            for inline in inlines {
                if let Inline::Text(text) = inline {
                    let length = text.value.len();
                    let first = start.saturating_sub(*cursor).min(length);
                    let last = end.saturating_sub(*cursor).min(length).max(first);
                    text.value = text.value[first..last].to_string();
                    *cursor += length;
                } else if let Some(children) = inline.inlines_mut() {
                    clip_text(children, start, end, cursor);
                }
            }
        }
        let mut entries: Vec<CSLItem> = Vec::new();
        let mut common_size: Option<Option<i64>> = None;
        let mut mixed_size = false;
        for p in content.findall(&w("p")) {
            if style(p).as_deref() != Some("Bibliography") {
                continue;
            }
            let mut inlines = self.inlines(p)?;
            let full = all_text(&inlines);
            let trimmed = full.trim();
            let text = RE_BIB_NUMBER.sub("", trimmed);
            let start = full.len() - full.trim_start().len() + trimmed.len() - text.len();
            clip_text(&mut inlines, start, start + text.len(), &mut 0);
            let size = p
                .findall(&w("r"))
                .into_iter()
                .find(|run| !run.iter(Some(&w("t"))).is_empty())
                .and_then(|run| run.find_path(&[&w("rPr"), &w("sz")]))
                .and_then(wval)
                .and_then(|size| size.parse::<i64>().ok());
            if let Some(previous) = common_size {
                mixed_size |= previous != size;
            } else {
                common_size = Some(size);
            }
            let bm = self.bookmark(p).unwrap_or_default();
            let fallback = format!("ref{}", entries.len() + 1);
            let cid = match bm.strip_prefix("bib_") {
                Some(rest) if !rest.is_empty() => rest.to_string(),
                Some(_) => fallback,
                None => fallback,
            };
            let mut csl_fields = tex2word_ir::dict::Dict::new();
            csl_fields.insert("note".to_string(), Value::Str(text));
            entries.push(CSLItem {
                id: cid,
                item_type: String::new(),
                csl_fields,
                formatted_inlines: tex2word_bib::render::formatted_inlines_text(&inlines)
                    .is_some_and(|_| {
                        inlines
                            .iter()
                            .any(|inline| !matches!(inline, Inline::Text(_)))
                    })
                    .then_some(inlines),
            });
        }
        Ok(Block::Bibliography(Bibliography {
            entries,
            font_size_half_points: if mixed_size {
                None
            } else {
                common_size.flatten()
            },
            ..Bibliography::default()
        }))
    }

    // -- tables ---------------------------------------------------------------

    fn table(&mut self, tbl: &Element) -> R<Block> {
        let mut rows: Vec<TableRow> = Vec::new();
        let mut ncols = 0;
        let mut active: Vec<(i64, usize, usize, i64)> = Vec::new();
        for (row_index, tr) in tbl.findall(&w("tr")).into_iter().enumerate() {
            let mut cells = Vec::new();
            let mut column = 0;
            let mut next_active = Vec::new();
            for tc in tr.findall(&w("tc")) {
                let mut span = 1;
                let mut shade = None;
                let properties = tc.find(&w("tcPr"));
                let mut vertical_align = cell_vertical_alignment(properties)?;
                let merge = cell_vertical_merge(properties)?;
                if merge == Some("restart")
                    && vertical_align.is_none()
                    && !self.preserve_missing_multirow_alignment
                {
                    vertical_align = Some("top".into());
                }
                if let Some(tcpr) = properties {
                    if let Some(gs) = tcpr.find(&w("gridSpan")) {
                        span = py_int(wval(gs).filter(|v| !v.is_empty()).unwrap_or("1"))?;
                    }
                    if let Some(fill) = tcpr.find(&w("shd")).and_then(|s| s.get(&w("fill"))) {
                        if !fill.is_empty() && fill != "auto" {
                            shade = Some(fill.to_string());
                        }
                    }
                }
                if span < 1 {
                    return Err(native_table_error(
                        "native table has a nonpositive column span",
                    ));
                }
                // A floating cell without our marker remains a real cell.
                // Keep its nested objects in place rather than reading just
                // their neighbouring paragraphs.
                let blocks = if floating_cell_has_object(tbl, tc) {
                    self.read_body(tc)?
                } else {
                    let mut blocks = Vec::new();
                    for p in tc.findall(&w("p")) {
                        blocks.push(self.paragraph(p)?.unwrap_or_else(|| paragraph(Vec::new())));
                    }
                    blocks
                };
                if merge == Some("continue") {
                    let Some(&(_, start_row, start_cell, expected_span)) =
                        active.iter().find(|(start, _, _, _)| *start == column)
                    else {
                        return Err(native_table_error(
                            "native table merge continuation lost its owner",
                        ));
                    };
                    if span != expected_span
                        || blocks.iter().any(|block| !matches!(block, Block::Paragraph(paragraph) if paragraph.inlines.is_empty()))
                        || tc.children.iter().any(|child| !child.is(&w("tcPr")) && !child.is(&w("p")))
                    { return Err(native_table_error("native table merge continuation contains unsupported edits")); }
                    let owner = &mut rows[start_row].cells[start_cell];
                    if vertical_align
                        .as_ref()
                        .is_some_and(|position| owner.vertical_align.as_ref() != Some(position))
                    {
                        return Err(native_table_error(
                            "native table merge continuation has conflicting vertical alignment",
                        ));
                    }
                    owner.rowspan += 1;
                    next_active.push((column, start_row, start_cell, span));
                    // Match the logical placeholder consumed by the writer.
                    cells.push(TableCell {
                        colspan: span,
                        ..Default::default()
                    });
                } else {
                    if merge.is_some() {
                        next_active.push((column, row_index, cells.len(), span));
                    }
                    cells.push(TableCell {
                        blocks,
                        colspan: span,
                        shade,
                        vertical_align,
                        ..TableCell::default()
                    });
                }
                column += span;
            }
            ncols = ncols.max(column);
            active = next_active;
            rows.push(TableRow {
                cells,
                is_header: toggle_on(
                    tr.find(&w("trPr"))
                        .and_then(|properties| properties.find(&w("tblHeader"))),
                ),
                ..TableRow::default()
            });
        }
        Ok(Block::Table(Table {
            rows,
            colspec: vec!["left".to_string(); ncols.max(0) as usize],
            align: tbl
                .find_path(&[&w("tblPr"), &w("jc")])
                .and_then(wval)
                .filter(|alignment| matches!(*alignment, "left" | "center" | "right"))
                .map(str::to_owned),
            ..Table::default()
        }))
    }
}

/// The list at `path` (a root index, then (item, block) index pairs).
fn list_at<'a>(roots: &'a mut [ItemList], path: &[usize]) -> &'a mut ItemList {
    let mut cur = &mut roots[path[0]];
    let mut i = 1;
    while i + 1 < path.len() {
        let Block::ItemList(next) = &mut cur.items[path[i]].blocks[path[i + 1]] else {
            unreachable!("paths point at lists");
        };
        cur = next;
        i += 2;
    }
    cur
}

fn style(p: &Element) -> Option<String> {
    p.find(&w("pPr"))?
        .find(&w("pStyle"))
        .and_then(wval)
        .map(str::to_string)
}

fn style_or_normal(p: &Element) -> String {
    style(p)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Normal".into())
}

fn heading_level(style: &str) -> Option<i64> {
    Some(match style {
        "Heading1" | "UnnumberedHeading1" => 1,
        "Heading2" | "UnnumberedHeading2" => 2,
        "Heading3" | "UnnumberedHeading3" => 3,
        "Heading4" | "UnnumberedHeading4" => 4,
        "Heading5" | "UnnumberedHeading5" => 5,
        _ => return None,
    })
}

fn is_heading(p: &Element) -> bool {
    heading_level(&style(p).unwrap_or_default()).is_some()
}

fn numpr(p: &Element) -> Option<&Element> {
    p.find(&w("pPr"))?.find(&w("numPr"))
}

fn instr_text(p: &Element) -> String {
    fn visit(node: &Element, out: &mut String) {
        if node.is(&w("del")) || node.is(&w("moveFrom")) {
            return;
        }
        if node.is(&w("instrText")) {
            out.push_str(node.text.as_deref().unwrap_or(""));
        } else {
            for child in &node.children {
                visit(child, out);
            }
        }
    }
    let mut out = String::new();
    visit(p, &mut out);
    out
}

fn active_find<'a>(node: &'a Element, target: &str) -> Option<&'a Element> {
    if node.is(&w("del")) || node.is(&w("moveFrom")) {
        return None;
    }
    if node.is(target) {
        return Some(node);
    }
    node.children
        .iter()
        .find_map(|child| active_find(child, target))
}

/// A display paragraph may contain several OfficeMath objects after editing.
/// Recover all active fragments in order, stopping at each math root so that
/// nested objects are not counted again. A space keeps TeX control words in
/// adjacent fragments separate without altering text inside either fragment.
fn active_math_latex(node: &Element) -> R<Option<String>> {
    if ["del", "moveFrom", "drawing", "pict", "object"]
        .iter()
        .any(|name| node.is(&w(name)))
    {
        return Ok(None);
    }
    if node.is(&m("oMath")) {
        return omath(node).map(Some);
    }
    let mut fragments = Vec::new();
    for child in &node.children {
        if let Some(latex) = active_math_latex(child)? {
            fragments.push(latex);
        }
    }
    Ok((!fragments.is_empty()).then(|| fragments.join(" ")))
}

fn toc_block(p: &Element) -> Option<Block> {
    let instr = instr_text(p);
    if !pystr::split_ws(&instr).contains(&"TOC") {
        return None;
    }
    let kind = if instr.contains("\\c \"Figure\"") {
        "figures"
    } else if instr.contains("\\c \"Table\"") {
        "tables"
    } else {
        "contents"
    };
    Some(Block::TableOfContents(TableOfContents {
        kind: kind.into(),
        ..Default::default()
    }))
}

fn styled_text(r: &Element, text: String) -> R<Inline> {
    styled_inline(r, text_inline(text))
}

fn styled_inline(r: &Element, mut node: Inline) -> R<Inline> {
    let Some(rpr) = r.find(&w("rPr")) else {
        return Ok(node);
    };
    if rpr.find(&w("rStyle")).and_then(wval) == Some("Hyperlink") {
        return Ok(node); // handled by the hyperlink wrapper
    }
    for (child, kind) in EMPH_FROM_RPR {
        if toggle_on(rpr.find(&w(child))) {
            node = Inline::Emphasis(Emphasis {
                inlines: vec![node],
                kind: kind.into(),
            });
        }
    }
    if rpr
        .find(&w("i"))
        .is_some_and(|value| !toggle_on(Some(value)))
    {
        node = Inline::Emphasis(Emphasis {
            inlines: vec![node],
            kind: "upright".into(),
        });
    }
    if rpr.find(&w("rStyle")).and_then(wval) == Some("SourceCodeChar")
        || rpr
            .find(&w("rFonts"))
            .is_some_and(|fonts| fonts.get(&w("ascii")).unwrap_or("").starts_with("Consolas"))
    {
        node = Inline::Emphasis(Emphasis {
            inlines: vec![node],
            kind: "typewriter".into(),
        });
    }
    if let Some(v) = rpr.find(&w("vertAlign")).and_then(wval) {
        if v == "superscript" || v == "subscript" {
            node = Inline::Emphasis(Emphasis {
                inlines: vec![node],
                kind: v.into(),
            });
        }
    }
    let fg = rpr
        .find(&w("color"))
        .and_then(wval)
        .filter(|v| !v.is_empty() && *v != "auto");
    let bg = rpr
        .find(&w("shd"))
        .and_then(|s| s.get(&w("fill")))
        .filter(|v| !v.is_empty() && *v != "auto");
    if fg.is_some() || bg.is_some() {
        node = Inline::Colored(Colored {
            inlines: vec![node],
            fg: fg.map(str::to_string),
            bg: bg.map(str::to_string),
        });
    }
    if let Some(sz) = rpr.find(&w("sz")).and_then(wval) {
        if !sz.is_empty() && sz.chars().all(pystr::is_digit) {
            node = Inline::FontSize(FontSize {
                inlines: vec![node],
                half_points: py_int(sz)?,
            });
        }
    }
    Ok(node)
}

/// A Zotero/Mendeley `...CSL_CITATION {...}` field -> a Cite.
fn csl_cite(instr: &str, result: &str) -> Inline {
    let mut keys: Vec<String> = Vec::new();
    // any failure keeps the keys gathered so far (Python's `except: pass`)
    let _ = (|| -> Option<()> {
        let payload_text = instr.split_once("CSL_CITATION")?.1;
        let payload = json::parse(pystr::strip(payload_text)).ok()?;
        let obj = payload.as_object()?;
        let items = match obj.iter().find(|(k, _)| k == "citationItems") {
            Some((_, v)) => v.clone(),
            None => Value::Array(Vec::new()),
        };
        for it in py_iter(&items)? {
            let it_obj = it.as_object()?;
            let get = |k: &str| it_obj.iter().find(|(kk, _)| kk == k).map(|(_, v)| v);
            let uris = get("uris").filter(|v| v.py_truthy());
            let mut key = match uris {
                Some(u) => {
                    let first = py_index0(u)?;
                    let s = first.as_str()?;
                    s.rsplit_once('/').map(|(_, t)| t).unwrap_or(s).to_string()
                }
                None => String::new(),
            };
            if key.is_empty() {
                let item_data = match get("itemData") {
                    Some(d) => Some(d.as_object()?),
                    None => None,
                };
                let data_id =
                    item_data.and_then(|d| d.iter().find(|(k, _)| k == "id").map(|(_, v)| v));
                let v = data_id
                    .filter(|v| v.py_truthy())
                    .or_else(|| get("id").filter(|v| v.py_truthy()));
                key = v.map(Value::py_str).unwrap_or_default();
            }
            if !key.is_empty() {
                keys.push(key);
            }
        }
        Some(())
    })();
    Inline::Cite(Cite {
        keys,
        mode: "paren".into(),
        rendered: if result.is_empty() {
            None
        } else {
            Some(result.to_string())
        },
        ..Cite::default()
    })
}

/// `for x in v` over a JSON value (`None` where Python raises).
fn py_iter(v: &Value) -> Option<Vec<Value>> {
    match v {
        Value::Array(a) => Some(a.clone()),
        Value::Object(o) => Some(o.iter().map(|(k, _)| Value::Str(k.clone())).collect()),
        Value::Str(s) => Some(s.chars().map(|c| Value::Str(c.to_string())).collect()),
        _ => None,
    }
}

/// `v[0]` over a truthy JSON value (`None` where Python raises).
fn py_index0(v: &Value) -> Option<Value> {
    match v {
        Value::Array(a) => a.first().cloned(),
        Value::Str(s) => s.chars().next().map(|c| Value::Str(c.to_string())),
        _ => None,
    }
}

/// An EndNote `ADDIN EN.CITE ...<rec-number>...` field -> a Cite.
fn endnote_cite(instr: &str, result: &str) -> Inline {
    let mut keys = RE_REC_NUMBER.findall(instr);
    if keys.is_empty() {
        keys = RE_EN_KEY.findall(instr);
    }
    Inline::Cite(Cite {
        keys: keys
            .into_iter()
            .map(pystr::strip)
            .filter(|k| !k.is_empty())
            .map(str::to_string)
            .collect(),
        mode: "paren".into(),
        rendered: if result.is_empty() {
            None
        } else {
            Some(result.to_string())
        },
        ..Cite::default()
    })
}
