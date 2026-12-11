//! IR -> `word/document.xml` (port of `backend/document.py`).
//!
//! Walks the IR and emits OOXML, dropping to raw math (OMML) and field
//! plumbing as needed. Math goes through the cascade; on failure it degrades
//! to a raw text run recorded in the report -- never an abort.

use std::collections::HashMap;

use tex2word_ir::crossref::{figure_bookmark, sanitize_bookmark};
use tex2word_ir::pyos;
use tex2word_ir::pystr;
use tex2word_ir::walk::{self, NodeRef};
use tex2word_ir::{
    AbstractSection, Algorithm, Bibliography, Block, CSLItem, Cite, ClassPage, CodeBlock, Comment,
    ConversionReport, Dict, Document, DocumentMeta, Emphasis, Endnote, EquationGroup, Figure,
    Footnote, Heading, Image, Inline, ItemList, LayoutRegion, Link, ListItem, Math, MathBlock,
    Paragraph, Quote, Ref, Table, TableCell, TableOfContents, Text, Theorem,
};
use tex2word_math::cascade::{ImageMathRenderer, MathCascade, MathResult};
use tex2word_math::SymbolStyleContext;
use tex2word_ooxml::symbol_font::{is_symbol_glyph, SYMBOL_FONT};
use tex2word_ooxml::xml::{el, preserve_space, qn, serialize, sub, text_el, Element, XmlError};

use crate::package::{
    ListNumbering, FIRST_LIST_NUM_ID, HEADING_APPENDIX_NUM_ID, HEADING_NUM_ID, PART_NUM_ID,
};
use crate::{fields, images, raster, tikz, zotero};

fn heading_style(level: i64) -> &'static str {
    match level {
        0 => "Title",
        1 => "Heading1",
        2 => "Heading2",
        3 => "Heading3",
        4 => "Heading4",
        _ => "Heading5",
    }
}

/// multi-line display envs that number each line
fn is_multiline_numbered_env(env: &str) -> bool {
    matches!(env, "align" | "alignat" | "flalign" | "eqnarray")
}

/// Word TOC field instructions per `\tableofcontents`/`\listof…`.
fn toc_spec(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "figures" => ("List of Figures", "TOC \\h \\z \\c \"Figure\""),
        "tables" => ("List of Tables", "TOC \\h \\z \\c \"Table\""),
        _ => ("Contents", crate::templates::CONTENTS_TOC_CODE),
    }
}

const PIC_URI: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const IMAGE_REL_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";
/// `w:sdt` tags marking regions for faithful round-trip recovery.
pub const BIB_SDT_TAG: &str = "tex2word:bibliography";
pub const FIG_SDT_TAG: &str = "tex2word:figure";
/// Versioned owner for native figures whose source declaration spans columns.
pub const FIG_SPANNING_SDT_TAG: &str = "tex2word:figure:1:spanning";
/// Editable owner for the narrowly supported root-flow `table[t]` case.
pub const TOP_TABLE_SDT_PREFIX: &str = "tex2word:table:1:top:";
/// Only this controlled layout request is supported by the reader/writer.
pub const WIDETEXT_SDT_TAG: &str = "tex2word:layout:widetext:1";
pub const EQUATION_GROUP_SDT_TAG: &str = "tex2word:equation-group";
/// Native paragraph pagination plus source-command metadata for round trips.
pub const PAGE_BREAK_SDT_PREFIX: &str = "tex2word:page-break:";
pub use tex2word_ooxml::column_state::{COLUMN_CHANGE_SDT_PREFIX, INITIAL_COLUMNS_SDT_PREFIX};
pub const ABSTRACT_SECTION_SDT_PREFIX: &str = "tex2word:abstract-section:1:";
pub const ABSTRACT_SECTION_TITLE_SDT_TAG: &str = "tex2word:abstract-section-title:1";
pub const CLASS_PAGE_SDT_PREFIX: &str = "tex2word:class-page:1:";
pub const CLASS_PAGE_TITLE_SDT_TAG: &str = "tex2word:class-page-title:1";
pub const CLASS_PAGE_PARAGRAPH_SDT_PREFIX: &str = "tex2word:class-page-paragraph:1:";
const CLASS_PAGE_AFTER_KIND: &str = "class-page-after";
pub const SOURCE_HEADING_SDT_PREFIX: &str = "tex2word:heading:1:";
const SOURCE_HEADING_LAYOUT_SDT_PREFIX: &str = "tex2word:heading-layout:1:";
const CHAPTER_LABEL_SDT_TAG: &str = "tex2word:chapter-label:1";
pub const SOURCE_TOC_SDT_PREFIX: &str = "tex2word:toc:1:";

struct EquationGroupState {
    bookmark: String,
    suffix_counter: String,
    started: bool,
}

/// Accumulated character formatting, applied at the text leaf.
#[derive(Debug, Clone, Default, PartialEq)]
struct RunStyle {
    bold: bool,
    italic: bool,
    upright: bool,
    underline: bool,
    typewriter: bool,
    smallcaps: bool,
    hyperlink: bool,
    superscript: bool,
    subscript: bool,
    strike: bool,
    highlight: bool,
    color: Option<String>,
    shade: Option<String>,
    size: Option<i64>,
}

impl RunStyle {
    fn with_flag(&self, flag: &str) -> RunStyle {
        let mut s = self.clone();
        match flag {
            "bold" => s.bold = true,
            "italic" => {
                s.italic = true;
                s.upright = false;
            }
            "upright" => {
                s.italic = false;
                s.upright = true;
            }
            "underline" => s.underline = true,
            "typewriter" => s.typewriter = true,
            "smallcaps" => s.smallcaps = true,
            "hyperlink" => s.hyperlink = true,
            "superscript" => s.superscript = true,
            "subscript" => s.subscript = true,
            "strike" => s.strike = true,
            "highlight" => s.highlight = true,
            _ => {}
        }
        s
    }

    fn italic(&self) -> RunStyle {
        RunStyle {
            italic: true,
            upright: false,
            ..self.clone()
        }
    }
}

/// cleveref-style type prefixes, keyed by (target kind, ref style).
fn ref_prefix(kind: &str, style: &str) -> Option<&'static str> {
    let names = match kind {
        "figure" => ("fig. ", "Figure "),
        "table" => ("tab. ", "Table "),
        "section" => ("sec. ", "Section "),
        "theorem" => ("thm. ", "Theorem "),
        "algorithm" => ("alg. ", "Algorithm "),
        "listing" => ("lst. ", "Listing "),
        "equation" => ("eq. ", "Equation "),
        _ => return None,
    };
    match style {
        "abbrev" => Some(names.0),
        "full" => Some(names.1),
        _ => None,
    }
}

fn bookmark_for(label: &str) -> String {
    sanitize_bookmark(label)
}

/// Writer options (the `DocumentWriter` keyword arguments).
pub struct WriterOptions {
    pub base_dir: String,
    /// Directories declared by LaTeX's \\graphicspath.
    pub image_paths: Vec<String>,
    pub image_math_renderer: Option<Box<dyn ImageMathRenderer>>,
    /// Explicit caller-provided unicode-math symbol styles; None keeps the
    /// default TeX alphabet and the unproven-project-context diagnostic.
    pub symbol_styles: Option<SymbolStyleContext>,
    pub number_by_section: bool,
    pub citation_mode: String,
    pub columns: i64,
    /// Resolved spacing between text columns, in Word twips.
    /// None preserves the historical half-inch default.
    pub column_gap_twips: Option<i64>,
    /// page geometry from a `--reference-doc` (ordered attributes)
    pub page_pgsz: Option<Vec<(String, String)>>,
    pub page_pgmar: Option<Vec<(String, String)>>,
    /// (element, w:type, r:id) header/footer references
    pub header_footer_refs: Vec<(String, String, String)>,
    /// document preamble (for compiling TikZ pictures)
    pub preamble: String,
    /// Explicit source title rules: top/bottom (width, text gap) in points.
    pub title_rules: [Option<(f64, f64)>; 2],
    /// Source heading levels explicitly declared with a one-em run-in gap.
    /// Empty preserves the ordinary, separate heading paragraphs.
    pub run_in_heading_levels: Vec<i64>,
    /// Source body alignment, used only when a paragraph has no explicit one.
    pub body_alignment: Option<String>,
    /// Direct first-line indentation for top-level, implicitly aligned prose.
    /// Does not change Normal or nested paragraphs (cells, floats, notes, lists).
    pub body_first_line_indent_twips: Option<i64>,
    /// Executed first-paragraph indentation for each represented heading level.
    /// Missing decisions leave the first following paragraph unchanged.
    pub after_heading_indents: HashMap<i64, bool>,
}

impl Default for WriterOptions {
    fn default() -> Self {
        WriterOptions {
            base_dir: ".".into(),
            image_paths: Vec::new(),
            image_math_renderer: None,
            symbol_styles: None,
            number_by_section: false,
            citation_mode: "static".into(),
            columns: 1,
            column_gap_twips: None,
            page_pgsz: None,
            page_pgmar: None,
            header_footer_refs: Vec::new(),
            preamble: String::new(),
            title_rules: [None, None],
            run_in_heading_levels: Vec::new(),
            body_alignment: None,
            body_first_line_indent_twips: None,
            after_heading_indents: HashMap::new(),
        }
    }
}

/// Builds `word/document.xml` and the notes/comments/media parts.
pub struct DocumentWriter<'r> {
    report: &'r mut ConversionReport,
    language: Option<String>,
    contents_toc_code: String,
    base_dir: String,
    image_paths: Vec<String>,
    preamble: String,
    title_rules: [Option<(f64, f64)>; 2],
    run_in_heading_levels: Vec<i64>,
    body_alignment: Option<String>,
    body_first_line_indent_twips: Option<i64>,
    after_heading_indents: HashMap<i64, bool>,
    number_by_section: bool,
    citation_mode: String,
    columns: i64,
    column_gap_twips: i64,
    page_pgsz: Option<Vec<(String, String)>>,
    page_pgmar: Option<Vec<(String, String)>>,
    /// the output page's text column (EMU)
    pub text_width_emu: i64,
    pub text_height_emu: i64,
    header_footer_refs: Vec<(String, String, String)>,
    cite_items: Dict<CSLItem>,
    /// archive path -> bytes, e.g. "word/media/image1.png"
    pub media: Vec<(String, Vec<u8>)>,
    /// relationship XML strings for word/_rels/document.xml.rels
    pub document_rels: Vec<String>,
    image_counter: usize,
    drawing_counter: usize,
    native_shape_counter: usize,
    media_by_hash: HashMap<Vec<u8>, (String, usize)>,
    footnotes: Vec<Element>,
    footnote_counter: usize,
    endnotes: Vec<Element>,
    endnote_counter: usize,
    comments: Vec<Element>,
    comment_counter: usize,
    math: MathCascade,
    /// (numId, ilvl, start) of every ordered list's own numbering instance
    pub list_restarts: Vec<(i64, i64, i64)>,
    list_numbering: Vec<ListNumbering>,
    /// number of Heading 1 paragraphs so far, and per SEQ counter the value
    /// it had at that counter's last section-relative number
    section_epoch: i64,
    seq_epoch: HashMap<String, i64>,
    equation_group: Option<EquationGroupState>,
    equation_group_counter: usize,
}

enum Region {
    Title,
    TopTable(usize),
    Block(usize),
}

#[derive(Clone, Copy, Default)]
struct ListContext {
    level: i64,
    enumeration_depth: i64,
    itemize_depth: i64,
}

impl ListContext {
    fn nested(self, ordered: Option<bool>) -> Self {
        Self {
            level: self.level + 1,
            enumeration_depth: self.enumeration_depth + i64::from(ordered == Some(true)),
            itemize_depth: self.itemize_depth + i64::from(ordered == Some(false)),
        }
    }
}

fn attrs(pairs: &[(String, String)]) -> Vec<(&str, &str)> {
    pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect()
}

fn get_ppr(p: &mut Element) -> &mut Element {
    p.find_mut(&qn("w:pPr"))
        .expect("styled paragraph has a pPr")
}

fn page_break_marker(kinds: &str) -> Element {
    let mut sdt = el("w:sdt", &[]);
    let properties = sub(&mut sdt, "w:sdtPr", &[]);
    sub(
        properties,
        "w:tag",
        &[("w:val", &format!("{PAGE_BREAK_SDT_PREFIX}{kinds}"))],
    );
    sub(&mut sdt, "w:sdtContent", &[]);
    sdt
}

/// TeX suppresses the positive part of a section heading's before-skip at the
/// top of a page. Word applies a paragraph style's before spacing even when
/// pageBreakBefore starts a new page, so carry the top-of-page decision on
/// the native heading paragraph itself.
fn suppress_page_heading_before_spacing(paragraph: &mut Element, source_section_owned: bool) {
    let style = paragraph
        .find(&qn("w:pPr"))
        .and_then(|properties| properties.find(&qn("w:pStyle")))
        .and_then(|style| style.get(&qn("w:val")));
    let numbered = matches!(
        style,
        Some("Heading1" | "Heading2" | "Heading3" | "Heading4" | "Heading5")
    );
    let local_starred_section = source_section_owned
        && matches!(
            style,
            Some("UnnumberedHeading1" | "UnnumberedHeading2" | "UnnumberedHeading3")
        );
    if !numbered && !local_starred_section {
        return;
    }

    let properties = get_ppr(paragraph);
    if let Some(spacing) = properties.find_mut(&qn("w:spacing")) {
        spacing.set(&qn("w:before"), "0");
        return;
    }
    let index = properties
        .children
        .iter()
        .position(|property| {
            ["w:ind", "w:jc", "w:outlineLvl", "w:sectPr", "w:pPrChange"]
                .iter()
                .any(|name| property.is(&qn(name)))
        })
        .unwrap_or(properties.children.len());
    properties.insert(index, el("w:spacing", &[("w:before", "0")]));
}

fn column_state_marker(tag: &str) -> Element {
    let mut sdt = el("w:sdt", &[]);
    let properties = sub(&mut sdt, "w:sdtPr", &[]);
    sub(properties, "w:tag", &[("w:val", tag)]);
    sub(&mut sdt, "w:sdtContent", &[]);
    sdt
}

fn set_first_section_start(element: &mut Element, start: &str) -> bool {
    if element.is(&qn("w:sectPr")) {
        if let Some(kind) = element.find_mut(&qn("w:type")) {
            kind.set(&qn("w:val"), start);
        } else {
            let index = element
                .children
                .iter()
                .position(|child| {
                    !child.is(&qn("w:headerReference")) && !child.is(&qn("w:footerReference"))
                })
                .unwrap_or(element.children.len());
            element.insert(index, el("w:type", &[("w:val", start)]));
        }
        return true;
    }
    element
        .children
        .iter_mut()
        .any(|child| set_first_section_start(child, start))
}

fn set_first_section_vertical_alignment(element: &mut Element, alignment: &str) -> bool {
    if element.is(&qn("w:sectPr")) {
        if let Some(value) = element.find_mut(&qn("w:vAlign")) {
            value.set(&qn("w:val"), alignment);
        } else {
            let index = element
                .children
                .iter()
                .position(|child| {
                    [
                        "w:noEndnote",
                        "w:titlePg",
                        "w:textDirection",
                        "w:bidi",
                        "w:rtlGutter",
                        "w:docGrid",
                        "w:printerSettings",
                    ]
                    .iter()
                    .any(|name| child.is(&qn(name)))
                })
                .unwrap_or(element.children.len());
            element.insert(index, el("w:vAlign", &[("w:val", alignment)]));
        }
        return true;
    }
    element
        .children
        .iter_mut()
        .any(|child| set_first_section_vertical_alignment(child, alignment))
}

fn has_rendered_content(element: &Element) -> bool {
    if [
        "w:pPr",
        "w:rPr",
        "w:instrText",
        "w:delText",
        "w:del",
        "w:moveFrom",
    ]
    .iter()
    .any(|name| element.is(&qn(name)))
    {
        return false;
    }
    if element.is(&qn("w:r"))
        && element
            .find(&qn("w:rPr"))
            .and_then(|properties| properties.find(&qn("w:vanish")))
            .is_some_and(|hidden| !matches!(hidden.get(&qn("w:val")), Some("0" | "false" | "off")))
    {
        return false;
    }
    if element.is(&qn("w:t")) {
        return element
            .text
            .as_deref()
            .is_some_and(|text| !text.trim().is_empty());
    }
    if [
        "w:drawing",
        "w:pict",
        "w:object",
        "w:sym",
        "w:br",
        "w:footnoteReference",
        "w:endnoteReference",
        "m:oMath",
        "m:oMathPara",
    ]
    .iter()
    .any(|name| element.is(&qn(name)))
    {
        return true;
    }
    element.children.iter().any(has_rendered_content)
}

fn first_content_paragraph(element: &mut Element) -> Option<&mut Element> {
    first_content_paragraph_with_geometry_owner(element, false, false)
        .map(|(paragraph, _, _)| paragraph)
}

fn is_class_page(element: &Element) -> bool {
    element.is(&qn("w:sdt"))
        && element
            .find(&qn("w:sdtPr"))
            .and_then(|properties| properties.find(&qn("w:tag")))
            .and_then(|tag| tag.get(&qn("w:val")))
            .is_some_and(|tag| tag.starts_with(CLASS_PAGE_SDT_PREFIX))
}

/// Preserve audited class-page geometry and the identity of source-bound
/// displayed sections while locating the native page-control paragraph.
fn first_content_paragraph_with_geometry_owner(
    element: &mut Element,
    class_owned: bool,
    source_section_owned: bool,
) -> Option<(&mut Element, bool, bool)> {
    let class_owned = class_owned || is_class_page(element);
    let source_section_owned = source_section_owned
        || (element.is(&qn("w:sdt"))
            && element
                .find(&qn("w:sdtPr"))
                .and_then(|properties| properties.find(&qn("w:tag")))
                .and_then(|tag| tag.get(&qn("w:val")))
                .is_some_and(|tag| tag.starts_with(SOURCE_HEADING_LAYOUT_SDT_PREFIX)));
    if element.is(&qn("w:p")) {
        return has_rendered_content(element).then_some((
            element,
            class_owned,
            source_section_owned,
        ));
    }
    for child in &mut element.children {
        if let Some(target) =
            first_content_paragraph_with_geometry_owner(child, class_owned, source_section_owned)
        {
            return Some(target);
        }
    }
    None
}

fn first_class_paragraph(element: &mut Element) -> Option<&mut Element> {
    if element.is(&qn("w:p")) {
        return Some(element);
    }
    element.children.iter_mut().find_map(first_class_paragraph)
}

fn class_signature_tabs(copyright: bool, date: bool) -> Vec<(i64, bool)> {
    let (left, positions): (i64, &[(i64, bool)]) = if !copyright {
        (
            3061,
            &[(520, false), (2647, true), (3107, false), (4951, true)],
        )
    } else if date {
        (
            860,
            &[
                (720, false),
                (1300, false),
                (2980, true),
                (3980, false),
                (4700, false),
                (5280, false),
                (6960, true),
            ],
        )
    } else {
        (
            860,
            &[
                (1300, false),
                (2980, true),
                (3980, false),
                (5280, false),
                (6960, true),
            ],
        )
    };
    positions
        .iter()
        .map(|(position, underline)| (left + position, *underline))
        .collect()
}

fn page_break_kinds(element: &Element) -> Option<Vec<String>> {
    element.is(&qn("w:sdt")).then_some(())?;
    let content = element.find(&qn("w:sdtContent"))?;
    if !content.children.is_empty() {
        return None;
    }
    let tag = element
        .find(&qn("w:sdtPr"))?
        .find(&qn("w:tag"))?
        .get(&qn("w:val"))?;
    Some(
        tag.strip_prefix(PAGE_BREAK_SDT_PREFIX)?
            .split(',')
            .map(str::to_string)
            .collect(),
    )
}

fn is_spanning_figure(element: &Element) -> bool {
    element.is(&qn("w:sdt"))
        && element
            .find(&qn("w:sdtPr"))
            .and_then(|properties| properties.find(&qn("w:tag")))
            .and_then(|tag| tag.get(&qn("w:val")))
            == Some(FIG_SPANNING_SDT_TAG)
}

fn retain_trailing_page_breaks(element: &mut Element, pending: &[String]) {
    if !pending.is_empty() {
        let index = element
            .children
            .iter()
            .position(|child| child.is(&qn("w:sectPr")))
            .unwrap_or(element.children.len());
        element.insert(index, page_break_marker(&pending.join(",")));
    }
}

/// Merge adjacent requests already resolved inside a transparent wrapper.
/// Nesting two metadata wrappers around one control would make the reader
/// mistake the inner request for a user-deleted native control.
fn merge_first_page_break_marker(element: &mut Element, pending: &[String]) -> bool {
    if element.is(&qn("w:sdt")) {
        if let Some(tag) = element
            .find_mut(&qn("w:sdtPr"))
            .and_then(|pr| pr.find_mut(&qn("w:tag")))
        {
            // An abstract owns its reading-order boundary. A request before
            // it may share the native control, but must not be merged into
            // a source request inside its body.
            if tag.get(&qn("w:val")).is_some_and(|tag| {
                tag.starts_with(ABSTRACT_SECTION_SDT_PREFIX)
                    || tag.starts_with(CLASS_PAGE_SDT_PREFIX)
            }) {
                return false;
            }
            if let Some(kinds) = tag
                .get(&qn("w:val"))
                .and_then(|tag| tag.strip_prefix(PAGE_BREAK_SDT_PREFIX))
            {
                let combined = format!("{PAGE_BREAK_SDT_PREFIX}{},{}", pending.join(","), kinds);
                tag.set(&qn("w:val"), &combined);
                return true;
            }
        }
    }
    for child in &mut element.children {
        if first_content_paragraph(child).is_some() {
            return merge_first_page_break_marker(child, pending);
        }
    }
    false
}

/// Apply a source request to the next real paragraph instead of creating an
/// empty break paragraph whose mark would consume a line at the new page top.
fn resolve_page_break_markers(element: &mut Element, report: &mut ConversionReport) {
    let pending = resolve_page_break_flow(element, report, false, false);
    // An empty trailing request does not force an extra TeX page.
    retain_trailing_page_breaks(element, &pending);
}

fn resolve_table_cell_breaks(
    element: &mut Element,
    report: &mut ConversionReport,
    in_class_page: bool,
) {
    if element.is(&qn("w:tc")) {
        let pending = resolve_page_break_flow(element, report, true, in_class_page);
        if !pending.is_empty() {
            report.warn("page-break", "trailing page request in a table cell retained as metadata; no outer-flow pagination was guessed");
            retain_trailing_page_breaks(element, &pending);
        }
    } else {
        for child in &mut element.children {
            resolve_table_cell_breaks(child, report, in_class_page);
        }
    }
}

/// SDTs are transparent to body flow, but table cells are separate flows.
/// Return unconsumed tail requests so the outer flow can target its next text.
fn resolve_page_break_flow(
    element: &mut Element,
    report: &mut ConversionReport,
    in_table: bool,
    in_class_page: bool,
) -> Vec<String> {
    let mut pending = Vec::new();
    let mut resolved = Vec::new();
    let mut after_floatpage_figures = false;
    for mut child in std::mem::take(&mut element.children) {
        if let Some(kinds) = page_break_kinds(&child) {
            pending.extend(kinds);
            continue;
        }
        if after_floatpage_figures {
            if is_spanning_figure(&child) {
                resolved.push(child);
                continue;
            }
            // End the spanning float region with a page-start boundary.
            // WPS then leaves the preceding two-column body unbalanced,
            // while the figure group begins on the following page. Putting
            // pageBreakBefore on the first figure makes WPS balance the
            // preceding columns first and can move body text into the other
            // column.
            if set_first_section_start(&mut child, "nextPage") {
                // TeX float-only pages distribute the queued float group
                // through the page's vertical glue. A dedicated Word
                // section can express the same page-level alignment while
                // keeping each drawing and caption editable.
                set_first_section_vertical_alignment(&mut child, "center");
                resolved.push(child);
            } else if let Some(paragraph) = first_content_paragraph(&mut child) {
                if paragraph.find(&qn("w:pPr")).is_none() {
                    paragraph.insert(0, el("w:pPr", &[]));
                }
                let properties = get_ppr(paragraph);
                if properties.find(&qn("w:pageBreakBefore")).is_none() {
                    properties.insert(0, el("w:pageBreakBefore", &[]));
                }
                resolved.push(child);
            } else {
                resolved.push(child);
            }
            after_floatpage_figures = false;
            continue;
        }
        let class_owned = in_class_page || is_class_page(&child);
        let trailing = if child.is(&qn("w:sdt")) {
            child
                .find_mut(&qn("w:sdtContent"))
                .map(|content| resolve_page_break_flow(content, report, in_table, class_owned))
                .unwrap_or_default()
        } else {
            if child.is(&qn("w:tbl")) {
                resolve_table_cell_breaks(&mut child, report, in_class_page);
            }
            Vec::new()
        };
        if pending.is_empty() {
            resolved.push(child);
            pending.extend(trailing);
            continue;
        }
        if pending.len() == 1 && pending[0] == "floatpage" && is_spanning_figure(&child) {
            // Keep an empty source marker before the float group. Its native
            // target is the section boundary after the group, not a break
            // before the first figure paragraph. The DOCX reader verifies
            // that section boundary before restoring the source request.
            resolved.push(page_break_marker("floatpage"));
            resolved.push(child);
            pending.clear();
            pending.extend(trailing);
            after_floatpage_figures = true;
            continue;
        }
        let table_target = child.is(&qn("w:tbl"));
        let Some((paragraph, class_owned, source_section_owned)) =
            first_content_paragraph_with_geometry_owner(&mut child, in_class_page, false)
        else {
            resolved.push(child);
            pending.extend(trailing);
            continue;
        };
        if paragraph.find(&qn("w:pPr")).is_none() {
            paragraph.insert(0, el("w:pPr", &[]));
        }
        let properties = get_ppr(paragraph);
        if let Some(control) = properties.find_mut(&qn("w:pageBreakBefore")) {
            control.set(&qn("w:val"), "1");
        } else {
            let index = properties
                .children
                .iter()
                .position(|property| {
                    !["w:pStyle", "w:keepNext", "w:keepLines"]
                        .iter()
                        .any(|name| property.is(&qn(name)))
                })
                .unwrap_or(properties.children.len());
            properties.insert(index, el("w:pageBreakBefore", &[]));
        }
        if !class_owned {
            suppress_page_heading_before_spacing(paragraph, source_section_owned);
        }
        if table_target || in_table {
            report.warn("page-break", "pageBreakBefore targets the first table-cell paragraph; target-renderer table pagination requires verification");
        }
        if merge_first_page_break_marker(&mut child, &pending) {
            resolved.push(child);
        } else {
            let mut wrapper = page_break_marker(&pending.join(","));
            wrapper.find_mut(&qn("w:sdtContent")).unwrap().append(child);
            resolved.push(wrapper);
        }
        pending.clear();
        pending.extend(trailing);
    }
    element.children = resolved;
    pending
}

fn suppress_first_line_indent(p: &mut Element) {
    let ppr = get_ppr(p);
    if let Some(indent) = ppr.children.iter_mut().find(|child| child.is(&qn("w:ind"))) {
        indent.remove_attr(&qn("w:hanging"));
        indent.remove_attr(&qn("w:firstLineChars"));
        indent.remove_attr(&qn("w:hangingChars"));
        indent.set(&qn("w:firstLine"), "0");
    } else {
        let position = ppr
            .children
            .iter()
            .position(|child| child.is(&qn("w:jc")))
            .unwrap_or(ppr.children.len());
        ppr.insert(position, el("w:ind", &[("w:firstLine", "0")]));
    }
}

/// The audited committee overrides chapter/section geometry locally. The
/// UnnumberedHeading styles retain source-resolved CJK sans fonts; explicit
/// Latin sans and non-bold runs avoid inheriting an unrelated template face.
fn committee_heading_properties(paragraph: &mut Element, title: bool) {
    let properties = get_ppr(paragraph);
    properties
        .children
        .retain(|child| !child.is(&qn("w:spacing")) && !child.is(&qn("w:numPr")));
    sub(
        properties,
        "w:spacing",
        &[
            ("w:before", if title { "540" } else { "520" }),
            ("w:after", if title { "980" } else { "190" }),
            ("w:line", "400"),
            ("w:lineRule", "exact"),
        ],
    );
    set_align(paragraph, "center");
    suppress_first_line_indent(paragraph);
}

fn committee_sans_defaults(element: &mut Element, half_points: i64) {
    if element.is(&qn("w:r")) {
        if element.find(&qn("w:rPr")).is_none() {
            element.insert(0, el("w:rPr", &[]));
        }
        let properties = element.find_mut(&qn("w:rPr")).unwrap();
        if properties.find(&qn("w:rFonts")).is_none() {
            properties.insert(
                0,
                el("w:rFonts", &[("w:ascii", "Arial"), ("w:hAnsi", "Arial")]),
            );
        }
        if properties.find(&qn("w:b")).is_none() {
            sub(properties, "w:b", &[("w:val", "0")]);
        }
        if properties.find(&qn("w:sz")).is_none() {
            sub(properties, "w:sz", &[("w:val", &half_points.to_string())]);
            sub(properties, "w:szCs", &[("w:val", &half_points.to_string())]);
        }
    }
    for child in &mut element.children {
        committee_sans_defaults(child, half_points);
    }
}

impl<'r> DocumentWriter<'r> {
    pub fn new(report: &'r mut ConversionReport, opts: WriterOptions) -> Self {
        let mut w = DocumentWriter {
            report,
            language: None,
            contents_toc_code: crate::templates::CONTENTS_TOC_CODE.into(),
            base_dir: opts.base_dir,
            image_paths: opts.image_paths,
            preamble: opts.preamble,
            title_rules: opts.title_rules,
            run_in_heading_levels: opts.run_in_heading_levels,
            body_alignment: opts.body_alignment,
            body_first_line_indent_twips: opts.body_first_line_indent_twips,
            after_heading_indents: opts.after_heading_indents,
            number_by_section: opts.number_by_section,
            citation_mode: opts.citation_mode,
            columns: opts.columns.max(1),
            column_gap_twips: opts.column_gap_twips.unwrap_or(720).max(0),
            page_pgsz: opts.page_pgsz,
            page_pgmar: opts.page_pgmar,
            text_width_emu: 0,
            text_height_emu: 0,
            header_footer_refs: opts.header_footer_refs,
            cite_items: Dict::new(),
            media: Vec::new(),
            document_rels: Vec::new(),
            image_counter: 0,
            drawing_counter: 0,
            native_shape_counter: 0,
            media_by_hash: HashMap::new(),
            footnotes: Vec::new(),
            footnote_counter: 0,
            endnotes: Vec::new(),
            endnote_counter: 0,
            comments: Vec::new(),
            comment_counter: 0,
            math: MathCascade::new(opts.image_math_renderer),
            list_restarts: Vec::new(),
            list_numbering: Vec::new(),
            section_epoch: 0,
            seq_epoch: HashMap::new(),
            equation_group: None,
            equation_group_counter: 0,
        };
        w.math.symbol_styles = opts.symbol_styles;
        let (tw, th) = w.text_box_emu(w.columns);
        w.text_width_emu = tw;
        w.text_height_emu = th;
        fields::reset_bookmark_ids();
        w
    }

    // -- public ----------------------------------------------------------- //

    /// Use the reference template's actual style names in a native TOC field.
    pub fn set_toc_styles(&mut self, styles_xml: &[u8]) {
        self.contents_toc_code = crate::templates::contents_toc_code(styles_xml);
    }

    /// Build `word/document.xml`.
    pub fn build(&mut self, doc: &Document) -> Result<Vec<u8>, XmlError> {
        let mut invalid_class_page = None;
        let mut invalid_table_merge = None;
        let mut validate = |node: NodeRef<'_>| {
            if let NodeRef::Block(Block::Table(table)) = node {
                if let Err(error) = validate_merge_placeholders(table) {
                    invalid_table_merge = Some(error);
                }
            }
            if let NodeRef::Block(Block::ClassPage(page)) = node {
                if !page.has_supported_profile() {
                    invalid_class_page = Some(format!(
                        "unsupported class-page source/profile {:?}/{:?}", page.source_command, page.profile
                    ));
                } else if !page.has_supported_blocks() {
                    invalid_class_page = Some("class-page contains a body structure unsupported by its audited profile".into());
                } else if page.blocks.iter().any(|block| matches!(block, Block::Paragraph(paragraph)
                    if paragraph.align.as_deref().is_some_and(|align| !matches!(align, "left" | "right" | "center" | "justify")))) {
                    invalid_class_page = Some("class-page has an unsupported paragraph alignment".into());
                }
            }
        };
        walk::for_each_node(&doc.blocks, &mut validate);
        walk::meta_for_each_node(&doc.meta, &mut validate);
        if let Some(error) = invalid_class_page {
            return Err(XmlError(error));
        }
        if let Some(error) = invalid_table_merge {
            self.report.warn("table-merge", error.clone());
            return Err(XmlError(error));
        }
        zotero::reset_ids();
        self.language = doc.meta.language.clone();
        // CJK glyphs inside math get the document's East-Asian font (xeCJK)
        self.math.cjk_font = doc
            .meta
            .cjk_main_font
            .clone()
            .filter(|f| !f.is_empty())
            .or_else(|| doc.meta.cjk_sans_font.clone().filter(|f| !f.is_empty()));
        self.cite_items.clear();
        walk::for_each_node(&doc.blocks, |node| {
            if let NodeRef::Block(Block::Bibliography(b)) = node {
                for item in &b.entries {
                    self.cite_items.insert(item.id.clone(), item.clone());
                }
            }
        });
        let max_body_columns = doc
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::ColumnChange(change) => Some(change.columns),
                _ => None,
            })
            .fold(self.columns, i64::max);
        if max_body_columns > 1 {
            let mut has_newpage = false;
            let mut detect = |node: NodeRef<'_>| {
                if matches!(node, NodeRef::Block(Block::PageBreak(page)) if page.kind == "newpage")
                {
                    has_newpage = true;
                }
            };
            walk::for_each_node(&doc.blocks, &mut detect);
            walk::meta_for_each_node(&doc.meta, &mut detect);
            if has_newpage {
                self.report.warn("newpage", format!(
                    "multi-column target ({} columns): native physical page break retained; TeX column-break semantics are not evaluated, so source layout equivalence is not guaranteed",
                    max_body_columns,
                ));
            }
        }
        let mut body = el("w:body", &[]);
        self.emit_body(doc, &mut body);
        resolve_page_break_markers(&mut body, self.report);
        for note in self.footnotes.iter_mut().chain(self.endnotes.iter_mut()) {
            resolve_page_break_markers(note, self.report);
        }
        // real cached numbers for SEQ/STYLEREF/REF (viewers that don't update
        // fields would otherwise show "Figure 1" everywhere and "see 0")
        let numbering = self.numbering_xml();
        crate::field_results::fill_field_results(
            &mut body,
            &numbering,
            self.footnotes.iter_mut().chain(self.endnotes.iter_mut()),
        )?;
        crate::field_results::fill_toc_cache(&mut body, &numbering)?;
        tex2word_ooxml::column_state::bind(&mut body).map_err(XmlError)?;
        let mut document = el("w:document", &[]);
        document.append(body);
        serialize(&document)
    }

    /// The exact numbering definitions used by this document and its fields.
    pub fn numbering_xml(&self) -> Vec<u8> {
        crate::package::numbering_xml_for_lists(&self.list_numbering)
    }

    /// Continuous section breaks let `figure*`/`table*` (and a multi-column
    /// paper's title/abstract) span the page while text flows in N columns.
    fn emit_body(&mut self, doc: &Document, body: &mut Element) {
        if doc
            .blocks
            .iter()
            .any(|block| matches!(block, Block::ColumnChange(_)))
        {
            self.emit_column_body(doc, body);
            return;
        }
        let n = self.columns;
        let m = &doc.meta;
        let has_title = m.title.as_ref().is_some_and(|t| !t.is_empty())
            || !m.authors.is_empty()
            || !m.affiliations.is_empty()
            || m.date.as_ref().is_some_and(|d| !d.is_empty())
            || m.abstract_.as_ref().is_some_and(|a| !a.is_empty())
            || m.keywords.as_ref().is_some_and(|k| !k.is_empty())
            || m.subtitle.as_ref().is_some_and(|s| !s.is_empty())
            || !m.front_notes.is_empty();
        let has_abstract = m
            .abstract_
            .as_ref()
            .is_some_and(|abstract_| !abstract_.is_empty())
            || doc.blocks.iter().any(|block| {
                matches!(
                    block,
                    Block::AbstractSection(section)
                        if section.source_environment == "abstract" && !section.blocks.is_empty()
                )
            });
        let first_table = doc
            .blocks
            .iter()
            .position(|block| matches!(block, Block::Table(_)));
        let top_table_index = doc.blocks.iter().enumerate().find_map(|(index, block)| {
            matches!(block, Block::Table(table) if table.float_placement.as_deref() == Some("t"))
                .then_some(index)
        }).filter(|index| {
            *index == first_table.unwrap_or(usize::MAX)
                && n == 2
                && m.title.as_ref().is_some_and(|title| !title.is_empty())
                && has_abstract
                && m.author_grid_columns.is_none()
                && !self.number_by_section
        });
        // A stock two-column article's abstract belongs to the body. Its
        // ordinary table[t] shares that column, not the page-wide title box.
        // Keep the legacy metadata-abstract path unchanged for other classes.
        let column_top_table = top_table_index.filter(|_| {
            m.abstract_.as_ref().is_none_or(Vec::is_empty)
                && doc.blocks.iter().any(|block| {
                    matches!(block,
                    Block::AbstractSection(section) if section.source_environment == "abstract"
                        && !section.page_break_before && !section.blocks.is_empty())
                })
        });
        let mut regions: Vec<(i64, Region)> = Vec::new();
        if has_title {
            // A page-wide table inside a narrow column does not reserve
            // vertical space in the other columns: WPS clips its right side
            // under the body. Use a real single-column title section.
            regions.push((1, Region::Title));
        }
        if let Some(index) = column_top_table {
            regions.push((n, Region::TopTable(index)));
        }
        for (i, block) in doc.blocks.iter().enumerate() {
            if Some(i) == top_table_index {
                continue;
            }
            let spanning = match block {
                Block::Table(t) => t.spanning,
                Block::Figure(f) => f.spanning,
                Block::LayoutRegion(region) => {
                    region.source_environment == "widetext" && region.columns == 1
                }
                _ => false,
            };
            regions.push((if n > 1 && spanning { 1 } else { n }, Region::Block(i)));
        }
        let mut prev: Option<i64> = None;
        let mut previous_was_title = false;
        let mut has_column_transition = false;
        for (cols, region) in regions {
            let is_title = matches!(&region, Region::Title);
            if let Some(p) = prev {
                if cols != p {
                    if previous_was_title
                        && body.children.last().is_some_and(|node| node.is(&qn("w:p")))
                    {
                        // Close the title section on its actual last
                        // paragraph. Both adjacent starts are continuous,
                        // so WPS can place the body below it on this page.
                        let section = self.sect_pr(Some(p), true);
                        get_ppr(body.children.last_mut().unwrap()).append(section);
                    } else {
                        let brk = self.column_break_para(p);
                        body.append(brk);
                    }
                    has_column_transition = true;
                }
            }
            // Every width-sensitive child uses its active region, rather
            // than the page-wide text box. A spanning float/title restores
            // the full width only for the duration of that region.
            let (width, height) = self.text_box_emu(cols);
            self.text_width_emu = width;
            self.text_height_emu = height;
            match region {
                Region::Title => self.title_block(
                    &doc.meta,
                    top_table_index
                        .filter(|index| Some(*index) != column_top_table)
                        .and_then(|index| match &doc.blocks[index] {
                            Block::Table(table) => Some(table),
                            _ => None,
                        }),
                    body,
                ),
                Region::TopTable(index) => {
                    if let Block::Table(table) = &doc.blocks[index] {
                        self.top_table(table, body);
                    }
                }
                Region::Block(i) => {
                    if let Block::LayoutRegion(region) = &doc.blocks[i] {
                        self.layout_region(region, body, "Normal", true);
                    } else {
                        self.block(&doc.blocks[i], body, "Normal");
                    }
                    self.postprocess_body_block(&doc.blocks, i, body);
                }
            }
            prev = Some(cols);
            previous_was_title = is_title;
        }
        // A section's type determines how that section starts. The final
        // body's sectPr must retain the continuous start too; omitting it
        // defaults the body after a full-width title/float to a new page.
        let sect = self.sect_pr(Some(prev.unwrap_or(n)), has_column_transition);
        body.append(sect);
    }

    /// Reuse the established scoped-region writer within each persistent
    /// column segment. A source declaration starts the next nonempty segment
    /// on a new page; title and spanning regions inside it remain continuous.
    fn emit_column_body(&mut self, doc: &Document, body: &mut Element) {
        let original_columns = self.columns;
        body.append(column_state_marker(&format!(
            "{INITIAL_COLUMNS_SDT_PREFIX}{original_columns}"
        )));
        let mut active_columns = original_columns;
        let mut start = 0;
        let mut metadata_emitted = false;
        let mut has_physical_segment = false;
        for end in 0..=doc.blocks.len() {
            let change = match doc.blocks.get(end) {
                Some(Block::ColumnChange(change)) => Some(change),
                None => None,
                _ => continue,
            };
            let mut content_end = end;
            let mut shared_breaks = Vec::new();
            if change.is_some() {
                while let Some(Block::PageBreak(page)) = content_end
                    .checked_sub(1)
                    .filter(|index| *index >= start)
                    .and_then(|index| doc.blocks.get(index))
                {
                    if !matches!(page.kind.as_str(), "newpage" | "clearpage") {
                        break;
                    }
                    shared_breaks.push(page.kind.clone());
                    content_end -= 1;
                }
                shared_breaks.reverse();
            }
            // Leading declarations set the first real segment's width; they
            // must not flush title metadata into an otherwise empty segment.
            let include_metadata = !metadata_emitted && (content_end > start || change.is_none());
            let segment = Document {
                blocks: doc.blocks[start..content_end].to_vec(),
                meta: if include_metadata {
                    doc.meta.clone()
                } else {
                    DocumentMeta::default()
                },
                ..Document::default()
            };
            self.columns = active_columns;
            let mut content = el("w:body", &[]);
            self.emit_body(&segment, &mut content);
            if has_rendered_content(&content) {
                if has_physical_segment {
                    // The final body sectPr describes the preceding section.
                    // Move it onto its actual last paragraph before appending
                    // the next section, rather than leaving two body sectPrs.
                    let index = body
                        .children
                        .iter()
                        .rposition(|node| node.is(&qn("w:sectPr")))
                        .unwrap();
                    let section = body.children.remove(index);
                    let last = body
                        .children
                        .iter()
                        .rposition(has_rendered_content)
                        .unwrap();
                    if body.children[last].is(&qn("w:p")) {
                        if body.children[last].find(&qn("w:pPr")).is_none() {
                            body.children[last].insert(0, el("w:pPr", &[]));
                        }
                        get_ppr(&mut body.children[last]).append(section);
                    } else {
                        // Word requires a paragraph carrier after a table or
                        // an SDT. Its paragraph mark must not consume a normal
                        // line at the bottom of the previous page.
                        let mut carrier = el("w:p", &[]);
                        let properties = sub(&mut carrier, "w:pPr", &[]);
                        sub(
                            properties,
                            "w:spacing",
                            &[
                                ("w:before", "0"),
                                ("w:after", "0"),
                                ("w:line", "1"),
                                ("w:lineRule", "exact"),
                            ],
                        );
                        let run = sub(properties, "w:rPr", &[]);
                        sub(run, "w:sz", &[("w:val", "2")]);
                        properties.append(section);
                        body.insert(last + 1, carrier);
                    }
                    if let Some((paragraph, class_owned, source_section_owned)) =
                        first_content_paragraph_with_geometry_owner(&mut content, false, false)
                    {
                        if !class_owned {
                            suppress_page_heading_before_spacing(paragraph, source_section_owned);
                        }
                    }
                    set_first_section_start(&mut content, "nextPage");
                }
                let section = content.children.pop().expect("body section");
                debug_assert!(section.is(&qn("w:sectPr")));
                body.children.extend(content.children);
                // Keep section last even when a trailing declaration has no
                // visible following content and therefore no new Word page.
                body.children.push(section);
                has_physical_segment = true;
                metadata_emitted |= include_metadata;
            } else {
                // Empty segments can still own trailing source pagination
                // metadata. Preserve it without creating an empty section.
                let position = body
                    .children
                    .iter()
                    .position(|node| node.is(&qn("w:sectPr")))
                    .unwrap_or(body.children.len());
                for node in content
                    .children
                    .into_iter()
                    .filter(|node| !node.is(&qn("w:sectPr")))
                    .rev()
                {
                    body.insert(position, node);
                }
            }
            if let Some(change) = change {
                if matches!(change.columns, 1 | 2) {
                    active_columns = change.columns;
                } else {
                    self.report.warn(
                        "column-change",
                        format!(
                            "unsupported body column count {}; the previous columns are retained",
                            change.columns
                        ),
                    );
                }
                let marker = column_state_marker(&format!(
                    "{COLUMN_CHANGE_SDT_PREFIX}{}:{}",
                    change.columns,
                    shared_breaks.join(",")
                ));
                let position = body
                    .children
                    .iter()
                    .position(|node| node.is(&qn("w:sectPr")))
                    .unwrap_or(body.children.len());
                body.insert(position, marker);
            }
            start = end + 1;
        }
        if !has_physical_segment {
            body.append(self.sect_pr(Some(active_columns), false));
        }
        self.columns = original_columns;
    }

    fn postprocess_body_block(&self, blocks: &[Block], index: usize, body: &mut Element) {
        // Source paragraph defaults belong to ordinary body
        // paragraphs, not to a shared style inherited by cells,
        // captions, headings, abstracts or nested environments.
        if let Block::Paragraph(p) = &blocks[index] {
            let indent = match p.indent {
                Some(false) => Some(0),
                // TeX's heading everypar handler removes the indentation box
                // even when it was inserted by an explicit \indent.
                _ => match (
                    blocks.get(index.wrapping_sub(1)),
                    self.body_first_line_indent_twips,
                ) {
                    (Some(Block::Heading(_)), Some(_))
                        if self.is_run_in_pair(blocks, index - 1) =>
                    {
                        Some(0)
                    }
                    (Some(Block::Heading(heading)), Some(indent)) if indent > 0 => self
                        .after_heading_indents
                        .get(&heading.level)
                        .map(|apply| if *apply { indent } else { 0 }),
                    (_, indent) => indent,
                },
            }
            .filter(|_| p.align.is_none());
            if let (Some(indent), Some(paragraph)) = (indent, body.children.last_mut()) {
                let ppr = get_ppr(paragraph);
                if ppr.find(&qn("w:ind")).is_none() {
                    let position = ppr
                        .children
                        .iter()
                        .position(|child| child.is(&qn("w:jc")))
                        .unwrap_or(ppr.children.len());
                    let (attribute, value) = if indent < 0 {
                        ("w:hanging", indent.saturating_abs())
                    } else {
                        ("w:firstLine", indent)
                    };
                    ppr.insert(position, el("w:ind", &[(attribute, &value.to_string())]));
                }
            }
        }
        if self.is_run_in_pair(blocks, index) {
            if let Some(heading) = body.children.last_mut() {
                // A native Word style separator hides only the
                // paragraph mark. The heading, its bookmark and its
                // paragraph style remain available to navigation
                // and the round-trip reader.
                let ppr = get_ppr(heading);
                sub(ppr, "w:spacing", &[("w:after", "0")]);
                let rpr = sub(ppr, "w:rPr", &[]);
                sub(rpr, "w:vanish", &[]);
                sub(rpr, "w:specVanish", &[]);
            }
        } else if index > 0 && self.is_run_in_pair(blocks, index - 1) {
            if let Some(paragraph) = body.children.last_mut() {
                // The negative one-em after-skip is horizontal
                // space in the body's font, not an extra paragraph.
                // Tag this layout-only space so the round-trip
                // reader never treats it as edited source prose.
                let mut gap = el("w:sdt", &[]);
                let properties = sub(&mut gap, "w:sdtPr", &[]);
                sub(properties, "w:tag", &[("w:val", "tex2word:run-in-gap")]);
                sub(&mut gap, "w:sdtContent", &[]).append(run("\u{2003}", &RunStyle::default()));
                paragraph.insert(1, gap);
            }
        }
    }

    fn is_run_in_pair(&self, blocks: &[Block], index: usize) -> bool {
        matches!(
            (blocks.get(index), blocks.get(index + 1)),
            (Some(Block::Heading(heading)), Some(Block::Paragraph(paragraph)))
                if self.run_in_heading_levels.contains(&heading.level)
                    && paragraph.align.is_none()
        )
    }

    /// An empty paragraph carrying a continuous section break.
    fn column_break_para(&self, columns: i64) -> Element {
        let mut p = el("w:p", &[]);
        let ppr = sub(&mut p, "w:pPr", &[]);
        ppr.append(self.sect_pr(Some(columns), true));
        p
    }

    // -- title / meta ----------------------------------------------------- //

    fn author_grid(&mut self, authors: &[Vec<Inline>], columns: usize, body: &mut Element) {
        let cell_width = self.text_width_emu / 635 / columns as i64;
        for row in authors.chunks(columns) {
            let mut table = el("w:tbl", &[]);
            let properties = sub(&mut table, "w:tblPr", &[]);
            sub(
                properties,
                "w:tblW",
                &[
                    ("w:w", &(cell_width * row.len() as i64).to_string()),
                    ("w:type", "dxa"),
                ],
            );
            sub(properties, "w:jc", &[("w:val", "center")]);
            let borders = sub(properties, "w:tblBorders", &[]);
            for edge in ["top", "left", "bottom", "right", "insideH", "insideV"] {
                sub(borders, &format!("w:{edge}"), &[("w:val", "nil")]);
            }
            sub(properties, "w:tblLayout", &[("w:type", "fixed")]);
            let grid = sub(&mut table, "w:tblGrid", &[]);
            let width = cell_width.to_string();
            for _ in row {
                sub(grid, "w:gridCol", &[("w:w", &width)]);
            }
            let tr = sub(&mut table, "w:tr", &[]);
            sub(sub(tr, "w:trPr", &[]), "w:cantSplit", &[]);
            for author in row {
                let cell = sub(tr, "w:tc", &[]);
                sub(
                    sub(cell, "w:tcPr", &[]),
                    "w:tcW",
                    &[("w:w", &width), ("w:type", "dxa")],
                );
                let paragraph = sub(cell, "w:p", &[]);
                let properties = sub(paragraph, "w:pPr", &[]);
                sub(
                    properties,
                    "w:spacing",
                    &[
                        ("w:before", "0"),
                        ("w:after", "100"),
                        ("w:line", "205"),
                        ("w:lineRule", "auto"),
                    ],
                );
                sub(properties, "w:ind", &[("w:firstLine", "0")]);
                sub(properties, "w:jc", &[("w:val", "center")]);
                let style = RunStyle {
                    size: Some(18),
                    ..Default::default()
                };
                for inline in author {
                    self.emit(inline, paragraph, &style);
                }
            }
            body.append(table);
        }
    }

    fn title_block(&mut self, meta: &DocumentMeta, top_table: Option<&Table>, body: &mut Element) {
        let target = body;
        if let Some(title) = meta.title.as_ref().filter(|t| !t.is_empty()) {
            let mut p = styled_paragraph("Title");
            if self.title_rules.iter().any(Option::is_some) {
                let borders = sub(get_ppr(&mut p), "w:pBdr", &[]);
                for (side, rule) in ["top", "bottom"].into_iter().zip(self.title_rules) {
                    if let Some((width, gap)) = rule {
                        if !width.is_finite() || !gap.is_finite() {
                            continue;
                        }
                        let size = (width * 8.0).round().clamp(2.0, 96.0).to_string();
                        let space = gap.round().clamp(0.0, 31.0).to_string();
                        sub(
                            borders,
                            &format!("w:{side}"),
                            &[
                                ("w:val", "single"),
                                ("w:sz", &size),
                                ("w:space", &space),
                                ("w:color", "auto"),
                            ],
                        );
                    }
                }
            }
            if meta.author_grid_columns.is_some() {
                let style = RunStyle {
                    size: Some(35),
                    bold: true,
                    ..Default::default()
                };
                for inline in title {
                    self.emit(inline, &mut p, &style);
                }
            } else {
                self.inlines(title, &mut p);
            }
            target.append(p);
        }
        if let Some(subtitle) = meta.subtitle.as_ref().filter(|s| !s.is_empty()) {
            let mut p = styled_paragraph("Subtitle");
            let em = Inline::Emphasis(Emphasis {
                inlines: subtitle.clone(),
                kind: "bold".into(),
            });
            self.inlines(std::slice::from_ref(&em), &mut p);
            target.append(p);
        }
        if let Some(columns) = meta.author_grid_columns.filter(|columns| *columns > 0) {
            let columns = (columns as usize).min(meta.authors.len().max(1));
            self.author_grid(&meta.authors, columns, target);
        } else {
            for author in &meta.authors {
                let mut p = styled_paragraph("Subtitle");
                self.inlines(author, &mut p);
                target.append(p);
            }
        }
        for affil in &meta.affiliations {
            let mut p = styled_paragraph("Subtitle");
            let em = Inline::Emphasis(Emphasis {
                inlines: affil.clone(),
                kind: "italic".into(),
            });
            self.inlines(std::slice::from_ref(&em), &mut p);
            target.append(p);
        }
        for note in &meta.front_notes {
            let mut p = styled_paragraph("Subtitle");
            self.inlines(note, &mut p);
            target.append(p);
        }
        if let Some(date) = meta.date.as_ref().filter(|d| !d.is_empty()) {
            let mut p = styled_paragraph("Subtitle");
            self.inlines(date, &mut p);
            target.append(p);
        }
        if let Some(table) = top_table {
            self.top_table(table, target);
        }
        if let Some(abs) = meta.abstract_.as_ref().filter(|a| !a.is_empty()) {
            for block in abs {
                self.block(block, target, "Abstract");
            }
        }
        if let Some(kw) = meta.keywords.as_ref().filter(|k| !k.is_empty()) {
            let mut p = styled_paragraph("Abstract");
            p.append(run(
                "Keywords: ",
                &RunStyle {
                    bold: true,
                    ..RunStyle::default()
                },
            ));
            self.inlines(kw, &mut p);
            target.append(p);
        }
    }

    // -- blocks ----------------------------------------------------------- //

    fn class_page(&mut self, page: &ClassPage, body: &mut Element) {
        if page.is_backmatter() {
            self.backmatter_page(page, body);
            return;
        }
        if page.cover_roles().is_some() {
            self.cover_page(page, body);
            return;
        }
        if page.is_committee() {
            self.committee_page(page, body);
            return;
        }
        let copyright = page.source_command == "copyrightpage";
        let mut sdt = el("w:sdt", &[]);
        let properties = sub(&mut sdt, "w:sdtPr", &[]);
        sub(
            properties,
            "w:tag",
            &[(
                "w:val",
                &format!(
                    "{CLASS_PAGE_SDT_PREFIX}{}:{}",
                    page.source_command, page.profile
                ),
            )],
        );
        let content = sub(&mut sdt, "w:sdtContent", &[]);
        let mut title = el("w:sdt", &[]);
        sub(
            sub(&mut title, "w:sdtPr", &[]),
            "w:tag",
            &[("w:val", CLASS_PAGE_TITLE_SDT_TAG)],
        );
        let mut paragraph = styled_paragraph(if copyright {
            "UnnumberedHeading1"
        } else {
            "Heading1"
        });
        if !copyright {
            // This source chapter enters the TOC, but owns no chapter number.
            sub(
                sub(get_ppr(&mut paragraph), "w:numPr", &[]),
                "w:numId",
                &[("w:val", "0")],
            );
        } else {
            sub(
                get_ppr(&mut paragraph),
                "w:spacing",
                &[("w:before", "800"), ("w:after", "720")],
            );
        }
        set_align(&mut paragraph, "center");
        suppress_first_line_indent(&mut paragraph);
        let title_style = RunStyle {
            size: copyright.then_some(44),
            ..Default::default()
        };
        for inline in &page.title {
            self.emit(inline, &mut paragraph, &title_style);
        }
        sub(&mut title, "w:sdtContent", &[]).append(paragraph);
        content.append(title);
        let signature_start = page.signature_start();
        for (index, block) in page.blocks.iter().enumerate() {
            let Block::Paragraph(source) = block else {
                self.block(block, content, "Normal");
                continue;
            };
            let signature = index >= signature_start;
            let role = if !signature {
                "body"
            } else if index == signature_start {
                "signature"
            } else {
                "date"
            };
            let mut wrapper = el("w:sdt", &[]);
            sub(
                sub(&mut wrapper, "w:sdtPr", &[]),
                "w:tag",
                &[("w:val", &format!("{CLASS_PAGE_PARAGRAPH_SDT_PREFIX}{role}"))],
            );
            let mut paragraph = styled_paragraph("Normal");
            let (line, before) = if signature {
                if copyright {
                    (468, if index == signature_start { 660 } else { 120 })
                } else {
                    (360, 1580)
                }
            } else {
                (
                    if copyright { 520 } else { 420 },
                    if index == 0 {
                        if copyright {
                            260
                        } else {
                            240
                        }
                    } else {
                        0
                    },
                )
            };
            sub(
                get_ppr(&mut paragraph),
                "w:spacing",
                &[
                    ("w:before", &before.to_string()),
                    ("w:after", "0"),
                    ("w:line", &line.to_string()),
                    ("w:lineRule", "exact"),
                ],
            );
            if signature {
                sub(
                    get_ppr(&mut paragraph),
                    "w:ind",
                    &[
                        ("w:left", if copyright { "860" } else { "3061" }),
                        ("w:firstLine", "0"),
                    ],
                );
                let tabs = sub(get_ppr(&mut paragraph), "w:tabs", &[]);
                for (position, _) in class_signature_tabs(copyright, role == "date") {
                    sub(
                        tabs,
                        "w:tab",
                        &[
                            ("w:val", "left"),
                            ("w:pos", &position.to_string()),
                            ("w:leader", "none"),
                        ],
                    );
                }
            } else {
                let first_line = if source.indent == Some(false) {
                    "0"
                } else if copyright {
                    "560"
                } else {
                    "480"
                };
                sub(
                    get_ppr(&mut paragraph),
                    "w:ind",
                    &[("w:firstLine", first_line)],
                );
            }
            if let Some(align) = source.align.as_deref().or(self.body_alignment.as_deref()) {
                if align == "left" {
                    sub(get_ppr(&mut paragraph), "w:jc", &[("w:val", "start")]);
                } else {
                    set_align(&mut paragraph, align);
                }
            }
            let style = RunStyle {
                size: Some(if copyright { 28 } else { 24 }),
                ..Default::default()
            };
            for inline in &source.inlines {
                if signature {
                    self.class_signature_inline(inline, &mut paragraph, &style);
                } else {
                    self.emit(inline, &mut paragraph, &style);
                }
            }
            sub(&mut wrapper, "w:sdtContent", &[]).append(paragraph);
            content.append(wrapper);
        }
        if page.page_break_before {
            if let Some(paragraph) = first_class_paragraph(content) {
                sub(get_ppr(paragraph), "w:pageBreakBefore", &[]);
            }
        }
        body.append(sdt);
        if page.page_break_after {
            body.append(page_break_marker(CLASS_PAGE_AFTER_KIND));
        }
    }

    fn backmatter_page(&mut self, page: &ClassPage, body: &mut Element) {
        let mut sdt = el("w:sdt", &[]);
        sub(
            sub(&mut sdt, "w:sdtPr", &[]),
            "w:tag",
            &[(
                "w:val",
                &format!(
                    "{CLASS_PAGE_SDT_PREFIX}{}:{}",
                    page.source_command, page.profile
                ),
            )],
        );
        let content = sub(&mut sdt, "w:sdtContent", &[]);
        let mut title = el("w:sdt", &[]);
        sub(
            sub(&mut title, "w:sdtPr", &[]),
            "w:tag",
            &[("w:val", CLASS_PAGE_TITLE_SDT_TAG)],
        );
        // These mainmatter=false chapters enter the TOC without numbering.
        let mut paragraph = styled_paragraph("Heading1");
        sub(
            sub(get_ppr(&mut paragraph), "w:numPr", &[]),
            "w:numId",
            &[("w:val", "0")],
        );
        sub(
            get_ppr(&mut paragraph),
            "w:spacing",
            &[
                ("w:before", "540"),
                ("w:after", "540"),
                ("w:line", "416"),
                ("w:lineRule", "exact"),
            ],
        );
        set_align(&mut paragraph, "center");
        suppress_first_line_indent(&mut paragraph);
        for inline in &page.title {
            self.emit(
                inline,
                &mut paragraph,
                &RunStyle {
                    size: Some(32),
                    ..Default::default()
                },
            );
        }
        committee_sans_defaults(&mut paragraph, 32);
        sub(&mut title, "w:sdtContent", &[]).append(paragraph);
        content.append(title);
        for block in &page.blocks {
            let Block::Paragraph(source) = block else {
                self.block(block, content, "Normal");
                continue;
            };
            let mut wrapper = el("w:sdt", &[]);
            sub(
                sub(&mut wrapper, "w:sdtPr", &[]),
                "w:tag",
                &[(
                    "w:val",
                    &format!("{CLASS_PAGE_PARAGRAPH_SDT_PREFIX}backmatter-body"),
                )],
            );
            let mut paragraph = styled_paragraph("Normal");
            sub(
                get_ppr(&mut paragraph),
                "w:spacing",
                &[
                    ("w:before", "0"),
                    ("w:after", "0"),
                    ("w:line", "400"),
                    ("w:lineRule", "exact"),
                ],
            );
            sub(
                get_ppr(&mut paragraph),
                "w:ind",
                &[(
                    "w:firstLine",
                    if source.indent == Some(false) {
                        "0"
                    } else {
                        "480"
                    },
                )],
            );
            if let Some(align) = source.align.as_deref().or(self.body_alignment.as_deref()) {
                set_align(&mut paragraph, align);
            }
            for inline in &source.inlines {
                self.emit(
                    inline,
                    &mut paragraph,
                    &RunStyle {
                        size: Some(24),
                        ..Default::default()
                    },
                );
            }
            sub(&mut wrapper, "w:sdtContent", &[]).append(paragraph);
            content.append(wrapper);
        }
        if page.page_break_before {
            if let Some(paragraph) = first_class_paragraph(content) {
                sub(get_ppr(paragraph), "w:pageBreakBefore", &[]);
            }
        }
        body.append(sdt);
        if page.page_break_after {
            body.append(page_break_marker(CLASS_PAGE_AFTER_KIND));
        }
    }

    fn cover_page(&mut self, page: &ClassPage, body: &mut Element) {
        let mut sdt = el("w:sdt", &[]);
        sub(
            sub(&mut sdt, "w:sdtPr", &[]),
            "w:tag",
            &[(
                "w:val",
                &format!(
                    "{CLASS_PAGE_SDT_PREFIX}{}:{}",
                    page.source_command, page.profile
                ),
            )],
        );
        let content = sub(&mut sdt, "w:sdtContent", &[]);
        let roles = page.cover_roles().expect("validated cover profile");
        for (index, role) in std::iter::once("title")
            .chain(roles.iter().copied())
            .enumerate()
        {
            let (inlines, align) = if index == 0 {
                (page.title.as_slice(), Some("center"))
            } else {
                let Block::Paragraph(paragraph) = &page.blocks[index - 1] else {
                    unreachable!("validated cover slots")
                };
                (paragraph.inlines.as_slice(), paragraph.align.as_deref())
            };
            let mut wrapper = el("w:sdt", &[]);
            let tag = if index == 0 {
                CLASS_PAGE_TITLE_SDT_TAG.to_string()
            } else {
                format!("{CLASS_PAGE_PARAGRAPH_SDT_PREFIX}{role}")
            };
            sub(
                sub(&mut wrapper, "w:sdtPr", &[]),
                "w:tag",
                &[("w:val", &tag)],
            );
            let target = sub(&mut wrapper, "w:sdtContent", &[]);
            // Empty optional slots retain identity without consuming a line.
            // The title paragraph always anchors the native page boundary.
            if index == 0 || !inlines.is_empty() {
                let (size, line, before, after, bold) = page.cover_layout(role).unwrap();
                let mut paragraph = styled_paragraph("Normal");
                sub(
                    get_ppr(&mut paragraph),
                    "w:spacing",
                    &[
                        ("w:before", &before.to_string()),
                        ("w:after", &after.to_string()),
                        ("w:line", &line.to_string()),
                        ("w:lineRule", "exact"),
                    ],
                );
                suppress_first_line_indent(&mut paragraph);
                if let Some(align) = align {
                    set_align(&mut paragraph, align);
                }
                if index == 0 && page.page_break_before {
                    sub(get_ppr(&mut paragraph), "w:pageBreakBefore", &[]);
                }
                let style = RunStyle {
                    size: Some(size),
                    bold,
                    ..Default::default()
                };
                for inline in inlines {
                    self.emit(inline, &mut paragraph, &style);
                }
                target.append(paragraph);
            }
            content.append(wrapper);
        }
        body.append(sdt);
        if page.page_break_after {
            body.append(page_break_marker(CLASS_PAGE_AFTER_KIND));
        }
    }

    fn committee_page(&mut self, page: &ClassPage, body: &mut Element) {
        let mut sdt = el("w:sdt", &[]);
        sub(
            sub(&mut sdt, "w:sdtPr", &[]),
            "w:tag",
            &[(
                "w:val",
                &format!(
                    "{CLASS_PAGE_SDT_PREFIX}{}:{}",
                    page.source_command, page.profile
                ),
            )],
        );
        let content = sub(&mut sdt, "w:sdtContent", &[]);
        let mut title = el("w:sdt", &[]);
        sub(
            sub(&mut title, "w:sdtPr", &[]),
            "w:tag",
            &[("w:val", CLASS_PAGE_TITLE_SDT_TAG)],
        );
        let mut paragraph = styled_paragraph("UnnumberedHeading1");
        committee_heading_properties(&mut paragraph, true);
        for inline in &page.title {
            self.emit(
                inline,
                &mut paragraph,
                &RunStyle {
                    size: Some(32),
                    ..Default::default()
                },
            );
        }
        committee_sans_defaults(&mut paragraph, 32);
        sub(&mut title, "w:sdtContent", &[]).append(paragraph);
        content.append(title);
        for block in &page.blocks {
            if matches!(block, Block::PageBreak(_)) {
                self.block(block, content, "Normal");
                continue;
            }
            let role = match block {
                Block::Heading(_) => "committee-section",
                Block::Table(_) => "committee-table",
                _ => "committee-body",
            };
            let mut wrapper = el("w:sdt", &[]);
            sub(
                sub(&mut wrapper, "w:sdtPr", &[]),
                "w:tag",
                &[("w:val", &format!("{CLASS_PAGE_PARAGRAPH_SDT_PREFIX}{role}"))],
            );
            let target = sub(&mut wrapper, "w:sdtContent", &[]);
            self.block(block, target, "Normal");
            if let Block::Heading(_) = block {
                if let Some(paragraph) = target.find_mut(&qn("w:p")) {
                    committee_heading_properties(paragraph, false);
                    committee_sans_defaults(paragraph, 28);
                }
            }
            if let Block::Table(table) = block {
                if let Some(native) = target.find_mut(&qn("w:tbl")) {
                    let properties = native
                        .find_mut(&qn("w:tblPr"))
                        .expect("native table properties");
                    let alignment_position = properties
                        .children
                        .iter()
                        .position(|property| property.is(&qn("w:tblBorders")))
                        .unwrap_or(properties.children.len());
                    properties.insert(alignment_position, el("w:jc", &[("w:val", "center")]));
                    if !table.colwidths.is_empty()
                        && table
                            .colwidths
                            .iter()
                            .all(|width| width.is_some_and(|width| width > 0.0))
                    {
                        let total: i64 = table
                            .colwidths
                            .iter()
                            .flatten()
                            .map(|width| (width / 635.0) as i64)
                            .sum();
                        let width = properties
                            .find_mut(&qn("w:tblW"))
                            .expect("native table width");
                        width.set(&qn("w:w"), total.to_string());
                        width.set(&qn("w:type"), "dxa");
                        let layout_position = properties
                            .children
                            .iter()
                            .position(|property| property.is(&qn("w:tblCellMar")))
                            .unwrap_or(properties.children.len());
                        properties
                            .insert(layout_position, el("w:tblLayout", &[("w:type", "fixed")]));
                    }
                }
            }
            content.append(wrapper);
        }
        if page.page_break_before {
            if let Some(paragraph) = first_class_paragraph(content) {
                sub(get_ppr(paragraph), "w:pageBreakBefore", &[]);
            }
        }
        body.append(sdt);
        if page.page_break_after {
            body.append(page_break_marker(CLASS_PAGE_AFTER_KIND));
        }
    }

    fn class_signature_inline(
        &mut self,
        inline: &Inline,
        paragraph: &mut Element,
        style: &RunStyle,
    ) {
        match inline {
            Inline::Text(text) => {
                for (index, piece) in text.value.split('\t').enumerate() {
                    if index > 0 {
                        let mut tab = run("", style);
                        tab.children.retain(|child| !child.is(&qn("w:t")));
                        sub(&mut tab, "w:tab", &[]);
                        paragraph.append(tab);
                    }
                    if !piece.is_empty() {
                        append_text_runs(paragraph, piece, style);
                    }
                }
            }
            Inline::Emphasis(emphasis) => {
                let style = style.with_flag(&emphasis.kind);
                for inline in &emphasis.inlines {
                    self.class_signature_inline(inline, paragraph, &style);
                }
            }
            Inline::FontSize(font) => {
                let style = RunStyle {
                    size: Some(font.half_points),
                    ..style.clone()
                };
                for inline in &font.inlines {
                    self.class_signature_inline(inline, paragraph, &style);
                }
            }
            Inline::Colored(colored) => {
                let style = RunStyle {
                    color: colored.fg.clone().or_else(|| style.color.clone()),
                    shade: colored.bg.clone().or_else(|| style.shade.clone()),
                    ..style.clone()
                };
                for inline in &colored.inlines {
                    self.class_signature_inline(inline, paragraph, &style);
                }
            }
            _ => self.emit(inline, paragraph, style),
        }
    }

    fn abstract_section(&mut self, section: &AbstractSection, body: &mut Element) {
        let mut sdt = el("w:sdt", &[]);
        let properties = sub(&mut sdt, "w:sdtPr", &[]);
        let break_suffix = if section.page_break_before {
            ":page-break-before"
        } else {
            ""
        };
        sub(
            properties,
            "w:tag",
            &[(
                "w:val",
                &format!(
                    "{ABSTRACT_SECTION_SDT_PREFIX}{}{break_suffix}",
                    section.source_environment
                ),
            )],
        );
        let content = sub(&mut sdt, "w:sdtContent", &[]);
        if let Some(title) = &section.title {
            let article_heading = section.source_environment == "abstract"
                && !section.page_break_before
                && matches!(title.as_slice(), [Inline::Text(text)] if text.value == "Abstract");
            let mut title_sdt = el("w:sdt", &[]);
            let title_properties = sub(&mut title_sdt, "w:sdtPr", &[]);
            sub(
                title_properties,
                "w:tag",
                &[("w:val", ABSTRACT_SECTION_TITLE_SDT_TAG)],
            );
            let title_content = sub(&mut title_sdt, "w:sdtContent", &[]);
            // Abstract titles remain native paragraphs without consuming
            // section or chapter numbering.
            let mut paragraph = styled_paragraph(if article_heading {
                "ArticleAbstractHeading"
            } else {
                "UnnumberedHeading1"
            });
            if !article_heading {
                set_align(&mut paragraph, "center");
            }
            suppress_first_line_indent(&mut paragraph);
            self.inlines(title, &mut paragraph);
            title_content.append(paragraph);
            content.append(title_sdt);
        }
        for block in &section.blocks {
            // The legacy Abstract style is extracted into title metadata by
            // the reader; scoped abstracts own their body paragraphs instead.
            self.block(block, content, "Normal");
        }
        if section.page_break_before {
            if let Some(paragraph) = first_content_paragraph(content) {
                if paragraph.find(&qn("w:pPr")).is_none() {
                    paragraph.insert(0, el("w:pPr", &[]));
                }
                let properties = get_ppr(paragraph);
                if let Some(control) = properties.find_mut(&qn("w:pageBreakBefore")) {
                    control.set(&qn("w:val"), "1");
                } else {
                    let index = properties
                        .children
                        .iter()
                        .position(|property| {
                            !["w:pStyle", "w:keepNext", "w:keepLines"]
                                .iter()
                                .any(|name| property.is(&qn(name)))
                        })
                        .unwrap_or(properties.children.len());
                    properties.insert(index, el("w:pageBreakBefore", &[]));
                }
            }
        }
        body.append(sdt);
    }

    fn layout_region(
        &mut self,
        region: &LayoutRegion,
        body: &mut Element,
        default_style: &str,
        body_level: bool,
    ) {
        let supported = region.source_environment == "widetext" && region.columns == 1;
        if !body_level || !supported {
            self.report.warn(
                "layout-region",
                format!(
                    "layout region {} ({} columns) degraded: {}. Content is retained without a section break",
                    region.source_environment,
                    region.columns,
                    if !body_level {
                        "section changes are supported only at document body level"
                    } else {
                        "only widetext with one column is supported"
                    }
                ),
            );
        }
        let mut sdt = el("w:sdt", &[]);
        let properties = sub(&mut sdt, "w:sdtPr", &[]);
        // Unknown metadata must never be read back as a trusted layout request.
        sub(
            properties,
            "w:tag",
            &[(
                "w:val",
                if supported {
                    WIDETEXT_SDT_TAG
                } else {
                    "tex2word:layout:unsupported"
                },
            )],
        );
        let content = sub(&mut sdt, "w:sdtContent", &[]);
        for (index, block) in region.blocks.iter().enumerate() {
            self.block(block, content, default_style);
            if body_level {
                self.postprocess_body_block(&region.blocks, index, content);
            }
        }
        if content.children.is_empty() {
            content.append(styled_paragraph(default_style));
        }
        body.append(sdt);
    }

    fn block(&mut self, block: &Block, body: &mut Element, default_style: &str) {
        match block {
            Block::ColumnChange(_) => self.report.warn("column-change", "persistent column declarations are supported only at document body level; no nested section was guessed"),
            Block::PageBreak(page) => {
                if matches!(page.kind.as_str(), "newpage" | "clearpage" | "floatpage") {
                    body.append(page_break_marker(&page.kind));
                } else {
                    self.report.warn("page-break", format!("unsupported page-break kind {:?}; no pagination was guessed", page.kind));
                }
            }
            Block::Heading(h) => self.heading(h, body),
            Block::AbstractSection(section) => self.abstract_section(section, body),
            Block::ClassPage(page) => self.class_page(page, body),
            Block::Paragraph(para) => {
                let mut p = styled_paragraph(default_style);
                if let Some(a) = para
                    .align
                    .as_deref()
                    .or(self.body_alignment.as_deref())
                    .filter(|a| !a.is_empty())
                {
                    set_align(&mut p, a);
                }
                if para.indent == Some(false) {
                    suppress_first_line_indent(&mut p);
                }
                self.inlines(&para.inlines, &mut p);
                body.append(p);
            }
            Block::MathBlock(m) => self.math_block(m, body),
            Block::EquationGroup(group) => self.equation_group(group, body, default_style),
            Block::LayoutRegion(region) => self.layout_region(region, body, default_style, false),
            Block::ItemList(l) => self.list(l, body, ListContext::default()),
            Block::Table(t) => self.table(t, body),
            Block::Figure(f) => self.figure(f, body),
            Block::CodeBlock(c) => self.code_block(c, body),
            Block::Quote(q) => {
                if q.shade.as_deref().is_some_and(|s| !s.is_empty())
                    || q.border.as_deref().is_some_and(|s| !s.is_empty())
                    || q.title.as_ref().is_some_and(|t| !t.is_empty())
                {
                    self.callout(q, body);
                } else {
                    for inner in &q.blocks {
                        self.block(inner, body, "Quote");
                    }
                }
            }
            Block::Theorem(t) => self.theorem(t, body),
            Block::Algorithm(a) => self.algorithm(a, body),
            Block::Bibliography(b) => self.bibliography(b, body),
            Block::TableOfContents(t) => {
                if t.page_break_before.is_some() && !matches!(t.kind.as_str(), "contents" | "figures" | "tables") {
                    self.report.warn("source-toc", "source TOC pagination has an unsupported kind; no pagination was guessed");
                }
                toc(
                    t,
                    body,
                    self.language.as_deref(),
                    &self.contents_toc_code,
                    self.text_width_emu / 635,
                );
            }
            Block::Index(_) => {
                let mut p = styled_paragraph("Normal");
                for r in fields::field("INDEX \\c \"2\" \\z \"1033\"", "") {
                    p.append(r);
                }
                body.append(p);
            }
            Block::RawPassthrough(r) => {
                let mut p = styled_paragraph("SourceCode");
                p.append(run(&r.latex, &RunStyle::default()));
                body.append(p);
            }
        }
    }

    fn heading(&mut self, block: &Heading, body: &mut Element) {
        let style = heading_style(block.level);
        if style == "Heading1" {
            self.section_epoch += 1;
        }
        let has_profile_label = block
            .chapter_label
            .as_deref()
            .is_some_and(|label| !label.is_empty());
        let chapter_state_is_valid = if block.numbered {
            has_profile_label
        } else {
            !has_profile_label
        };
        let known_chapter_profile = matches!(
            block.chapter_profile.as_deref(),
            Some("latex-base-book-report-v1" | "latex-base-book-report-v2")
        );
        let legacy_chapter_layout =
            block.chapter_profile.as_deref() == Some("latex-base-book-report-v1");
        let native_chapter = block.source_command.as_deref() == Some("chapter")
            && block.level == 1
            && !block.part
            && known_chapter_profile
            && matches!(block.chapter_class_size, Some(10..=12))
            && chapter_state_is_valid
            && (!block.appendix || block.numbered);
        if known_chapter_profile && !native_chapter {
            self.report.warn(
                "chapter-heading-style",
                "unsupported built-in chapter font-size option; retaining generic heading style",
            );
        }
        // Keep an outline/Heading-derived style for navigation, while a TOC
        // driven by the exact numbered styles excludes LaTeX starred headings.
        let unnumbered_style = format!("Unnumbered{style}");
        let mut p = styled_paragraph(if !block.numbered && (1..=3).contains(&block.level) {
            &unnumbered_style
        } else {
            style
        });
        if block.part && block.numbered {
            let numpr = sub(get_ppr(&mut p), "w:numPr", &[]);
            sub(numpr, "w:ilvl", &[("w:val", "0")]);
            sub(numpr, "w:numId", &[("w:val", &PART_NUM_ID.to_string())]);
        } else if block.numbered && (1..=4).contains(&block.level) && !native_chapter {
            let numpr = sub(get_ppr(&mut p), "w:numPr", &[]);
            sub(
                numpr,
                "w:ilvl",
                &[("w:val", &(block.level - 1).to_string())],
            );
            let num_id = if block.appendix {
                HEADING_APPENDIX_NUM_ID
            } else {
                HEADING_NUM_ID
            };
            sub(numpr, "w:numId", &[("w:val", &num_id.to_string())]);
        }
        let start = block
            .label
            .as_deref()
            .filter(|l| !l.is_empty())
            .map(|l| fields::bookmark_start(&bookmark_for(l)));
        if let Some(s) = &start {
            p.append(s.clone());
        }
        self.inlines(&block.inlines, &mut p);
        let mut local_heading_spacing = false;
        if let Some(layout) = &block.source_layout {
            if let (Some(before), Some(after)) = (layout.before_twips, layout.after_twips) {
                if (0..=31680).contains(&before) && (0..=31680).contains(&after) {
                    let properties = get_ppr(&mut p);
                    if properties.find(&qn("w:spacing")).is_none() {
                        sub(properties, "w:spacing", &[]);
                    }
                    let spacing = properties.find_mut(&qn("w:spacing")).unwrap();
                    spacing.set(&qn("w:before"), before.to_string());
                    spacing.set(&qn("w:after"), after.to_string());
                    local_heading_spacing = true;
                }
            }
        }
        if native_chapter {
            let before_twips = if has_profile_label || legacy_chapter_layout {
                0
            } else {
                1520
            };
            chapter_paragraph_defaults(&mut p, 50, 600, before_twips, 800, false);
        }
        if let Some(s) = &start {
            p.append(fields::bookmark_end_for(s));
        }
        let source_chapter =
            block.source_command.as_deref() == Some("chapter") && block.level == 1 && !block.part;
        if source_chapter {
            if block.page_break_before && !(native_chapter && has_profile_label) {
                let properties = get_ppr(&mut p);
                let index = properties
                    .children
                    .iter()
                    .position(|property| {
                        !["w:pStyle", "w:keepNext", "w:keepLines"]
                            .iter()
                            .any(|name| property.is(&qn(name)))
                    })
                    .unwrap_or(properties.children.len());
                properties.insert(index, el("w:pageBreakBefore", &[]));
            }
            let mut sdt = el("w:sdt", &[]);
            let properties = sub(&mut sdt, "w:sdtPr", &[]);
            let suffix = if block.page_break_before {
                ":page-break-before"
            } else {
                ""
            };
            let style_identity = if native_chapter {
                let state = if block.appendix {
                    "appendix"
                } else if block.numbered {
                    "numbered"
                } else {
                    "starred"
                };
                format!(
                    ":{}:{}:{state}",
                    block.chapter_profile.as_deref().unwrap(),
                    block.chapter_class_size.unwrap()
                )
            } else {
                String::new()
            };
            sub(
                properties,
                "w:tag",
                &[(
                    "w:val",
                    &format!("{SOURCE_HEADING_SDT_PREFIX}chapter{style_identity}{suffix}"),
                )],
            );
            let content = sub(&mut sdt, "w:sdtContent", &[]);
            if native_chapter {
                if let Some(label) = block.chapter_label.as_deref() {
                    let mut label_paragraph = styled_paragraph("Normal");
                    let label_line_twips = if block.chapter_class_size == Some(12) {
                        600
                    } else {
                        500
                    };
                    let label_size = if block.chapter_class_size == Some(12) {
                        50
                    } else {
                        40
                    };
                    self.inlines(&[Inline::text(label)], &mut label_paragraph);
                    let before_twips = if legacy_chapter_layout { 1000 } else { 1520 };
                    chapter_paragraph_defaults(
                        &mut label_paragraph,
                        label_size,
                        label_line_twips,
                        before_twips,
                        400,
                        true,
                    );
                    if block.page_break_before {
                        let properties = get_ppr(&mut label_paragraph);
                        let index = properties
                            .children
                            .iter()
                            .position(|property| {
                                !["w:pStyle", "w:keepNext", "w:keepLines"]
                                    .iter()
                                    .any(|name| property.is(&qn(name)))
                            })
                            .unwrap_or(properties.children.len());
                        properties.insert(index, el("w:pageBreakBefore", &[]));
                    }
                    let mut label_sdt = el("w:sdt", &[]);
                    let label_properties = sub(&mut label_sdt, "w:sdtPr", &[]);
                    sub(
                        label_properties,
                        "w:tag",
                        &[("w:val", CHAPTER_LABEL_SDT_TAG)],
                    );
                    sub(&mut label_sdt, "w:sdtContent", &[]).append(label_paragraph);
                    content.append(label_sdt);
                }
            }
            content.append(p);
            body.append(sdt);
        } else {
            if block.source_command.is_some() || block.page_break_before {
                self.report.warn("source-heading", "unsupported source heading identity; native chapter pagination was not guessed");
            }
            if local_heading_spacing {
                let mut sdt = el("w:sdt", &[]);
                let properties = sub(&mut sdt, "w:sdtPr", &[]);
                let owner = &block.source_layout.as_ref().unwrap().owner_id;
                sub(
                    properties,
                    "w:tag",
                    &[(
                        "w:val",
                        &format!("{SOURCE_HEADING_LAYOUT_SDT_PREFIX}{owner}"),
                    )],
                );
                sub(&mut sdt, "w:sdtContent", &[]).append(p);
                body.append(sdt);
            } else {
                body.append(p);
            }
        }
    }

    fn equation_group(&mut self, group: &EquationGroup, body: &mut Element, style: &str) {
        let previous = self.equation_group.take();
        if previous.is_some() {
            self.report.warn(
                "subequations",
                "nested subequations numbering is not supported; native content is retained",
            );
        }
        self.equation_group_counter += 1;
        let bookmark = group
            .label
            .as_deref()
            .filter(|label| !label.is_empty())
            .map(bookmark_for)
            .unwrap_or_else(|| format!("t2wEquationGroup{}", self.equation_group_counter));
        self.equation_group = Some(EquationGroupState {
            bookmark,
            suffix_counter: format!("SubEquation{}", self.equation_group_counter),
            started: false,
        });
        let mut sdt = el("w:sdt", &[]);
        let pr = sub(&mut sdt, "w:sdtPr", &[]);
        sub(pr, "w:tag", &[("w:val", EQUATION_GROUP_SDT_TAG)]);
        if let Some(label) = &group.label {
            sub(pr, "w:alias", &[("w:val", label)]);
        }
        let content = sub(&mut sdt, "w:sdtContent", &[]);
        for block in &group.blocks {
            self.block(block, content, style);
        }
        if !self
            .equation_group
            .as_ref()
            .is_some_and(|state| state.started)
        {
            self.report.warn("subequations", "subequations without a successfully rendered numbered display cannot establish a parent equation number");
        }
        if content.children.is_empty() {
            content.append(styled_paragraph(style));
        }
        body.append(sdt);
        self.equation_group = previous;
    }

    fn equation_number_runs(&mut self) -> Vec<Element> {
        let Some(mut group) = self.equation_group.take() else {
            return self.number_runs("Equation", self.number_by_section);
        };
        let first = !group.started;
        let mut runs = if first {
            let mark = fields::bookmark_start(&group.bookmark);
            let mut runs = vec![mark.clone()];
            runs.extend(self.number_runs("Equation", self.number_by_section));
            runs.push(fields::bookmark_end_for(&mark));
            runs
        } else {
            let mut runs = Vec::new();
            if self.number_by_section {
                runs.extend(fields::field("STYLEREF 1 \\n", "1"));
                runs.push(run(".", &RunStyle::default()));
            }
            runs.extend(fields::field("SEQ Equation \\c \\* ARABIC", "1"));
            runs
        };
        let reset = if first { " \\r 1" } else { "" };
        runs.extend(fields::field(
            &format!("SEQ {}{reset} \\* alphabetic", group.suffix_counter),
            "a",
        ));
        group.started = true;
        self.equation_group = Some(group);
        runs
    }

    fn math_block(&mut self, block: &MathBlock, body: &mut Element) {
        // top-level numbered align/eqnarray keep per-line numbers; everything
        // else collapses to one column-aligned matrix
        let collapse = !(block.numbered && is_multiline_numbered_env(&block.env));
        let result = self.math.block(&block.latex, collapse, self.report);
        match result {
            MathResult::Image(data, fmt) => {
                let mut p = styled_paragraph("Normal");
                set_align(&mut p, "center");
                let mut r = el("w:r", &[]);
                r.append(self.embed_image_bytes(&data, &fmt, "equation"));
                p.append(r);
                body.append(p);
            }
            MathResult::Raw(_) => {
                let mut p = styled_paragraph("Normal");
                p.append(run(
                    &format!("\\[{}\\]", block.latex),
                    &RunStyle::default().italic(),
                ));
                body.append(p);
            }
            MathResult::Omml(omaths) => {
                for (idx, omath) in omaths.into_iter().enumerate() {
                    if block.numbered {
                        body.append(self.numbered_equation(omath, block, idx));
                    } else {
                        let mut p = styled_paragraph("Normal");
                        let mut para = el("m:oMathPara", &[]);
                        para.append(omath);
                        p.append(para);
                        body.append(p);
                    }
                }
            }
        }
    }

    fn numbered_equation(&mut self, omath: Element, block: &MathBlock, idx: usize) -> Element {
        let mut p = el("w:p", &[]);
        let ppr = sub(&mut p, "w:pPr", &[]);
        let tabs = sub(ppr, "w:tabs", &[]);
        // Tabs are relative to the actual text area, not the default Letter
        // page's 6.5-inch column. Journal/source margins can be much narrower.
        let width_twips = self.text_width_emu / 635;
        let center = (width_twips / 2).to_string();
        let right = width_twips.to_string();
        sub(tabs, "w:tab", &[("w:val", "center"), ("w:pos", &center)]);
        sub(tabs, "w:tab", &[("w:val", "right"), ("w:pos", &right)]);
        // tab -> equation -> tab -> (SEQ)
        p.append(tab_run());
        p.append(omath);
        p.append(tab_run());
        p.append(run("(", &RunStyle::default()));
        // each numbered line bookmarks its own \label
        let line_label: Option<&str> = if idx < block.line_labels.len() {
            block.line_labels[idx].as_deref()
        } else if idx == 0 && block.line_labels.is_empty() {
            block.label.as_deref()
        } else {
            None
        };
        let start = line_label
            .filter(|l| !l.is_empty())
            .map(|l| fields::bookmark_start(&bookmark_for(l)));
        if let Some(s) = &start {
            p.append(s.clone());
        }
        for r in self.equation_number_runs() {
            p.append(r);
        }
        if let Some(s) = &start {
            p.append(fields::bookmark_end_for(s));
        }
        p.append(run(")", &RunStyle::default()));
        p
    }

    fn list(&mut self, block: &ItemList, body: &mut Element, context: ListContext) {
        if block.description {
            for item in &block.items {
                self.description_item(item, body, context, context.nested(None));
            }
            return;
        }
        // Each source list has its own instance. Counter style depends on
        // ancestors of the same kind; Word's ilvl still keeps all nesting.
        let num_id = FIRST_LIST_NUM_ID + self.list_numbering.len() as i64;
        self.list_numbering.push(ListNumbering {
            num_id,
            level: context.level,
            style_level: if block.ordered {
                context.enumeration_depth
            } else {
                context.itemize_depth
            },
            ordered: block.ordered,
            start: block.start,
        });
        if block.ordered {
            self.list_restarts
                .push((num_id, context.level, block.start));
        }
        for item in &block.items {
            self.list_item(
                item,
                body,
                context,
                context.nested(Some(block.ordered)),
                num_id,
            );
        }
    }

    fn numbered_para(&self, level: i64, num_id: i64) -> Element {
        let mut p = styled_paragraph("Normal");
        let numpr = sub(get_ppr(&mut p), "w:numPr", &[]);
        sub(numpr, "w:ilvl", &[("w:val", &level.to_string())]);
        sub(numpr, "w:numId", &[("w:val", &num_id.to_string())]);
        p
    }

    fn list_item(
        &mut self,
        item: &ListItem,
        body: &mut Element,
        context: ListContext,
        child_context: ListContext,
        num_id: i64,
    ) {
        let level = context.level;
        if item.term.as_ref().is_some_and(|t| !t.is_empty()) {
            // a custom \item[label] -> show the label, suppress the bullet
            self.description_item(item, body, context, child_context);
            return;
        }
        let mut marked = false;
        // an item leading with a nested list gets its own (empty) numbered
        // paragraph first so its number renders above the sub-list
        let first_structural = item
            .blocks
            .iter()
            .find(|b| matches!(b, Block::Paragraph(_) | Block::ItemList(_)));
        if matches!(first_structural, Some(Block::ItemList(_))) {
            let mut p = self.numbered_para(level, num_id);
            bookmark_list_item(item, &mut p);
            body.append(p);
            marked = true;
        }
        for inner in &item.blocks {
            match inner {
                Block::ItemList(l) => {
                    self.list(l, body, child_context);
                    continue;
                }
                Block::Paragraph(para) => {
                    let mut p;
                    if !marked {
                        p = self.numbered_para(level, num_id);
                        // bookmark the numbered paragraph so \ref resolves to its number
                        bookmark_list_item(item, &mut p);
                        marked = true;
                    } else {
                        p = styled_paragraph("Normal");
                        sub(
                            get_ppr(&mut p),
                            "w:ind",
                            &[("w:left", &((level + 1) * 360).to_string())],
                        );
                        if para.indent == Some(false) {
                            suppress_first_line_indent(&mut p);
                        }
                    }
                    self.inlines(&para.inlines, &mut p);
                    body.append(p);
                }
                other => self.block(other, body, "Normal"),
            }
        }
        if !marked {
            let mut p = self.numbered_para(level, num_id);
            bookmark_list_item(item, &mut p);
            body.append(p);
        }
    }

    fn description_item(
        &mut self,
        item: &ListItem,
        body: &mut Element,
        context: ListContext,
        child_context: ListContext,
    ) {
        let level = context.level;
        let mut p = styled_paragraph("Normal");
        sub(
            get_ppr(&mut p),
            "w:ind",
            &[("w:left", &((level + 1) * 360).to_string())],
        );
        if let Some(term) = item.term.as_ref().filter(|t| !t.is_empty()) {
            for t in term {
                self.emit(t, &mut p, &RunStyle::default().with_flag("bold"));
            }
            p.append(run("  ", &RunStyle::default()));
        }
        let first_para = item
            .blocks
            .iter()
            .position(|b| matches!(b, Block::Paragraph(_)));
        if let Some(i) = first_para {
            if let Block::Paragraph(fp) = &item.blocks[i] {
                self.inlines(&fp.inlines, &mut p);
            }
        }
        body.append(p);
        for (i, inner) in item.blocks.iter().enumerate() {
            if Some(i) == first_para {
                continue;
            }
            match inner {
                Block::ItemList(l) => self.list(l, body, child_context),
                other => self.block(other, body, "Normal"),
            }
        }
    }

    fn table(&mut self, block: &Table, body: &mut Element) {
        body.append(self.table_element(block));
        if let Some(caption) = &block.caption {
            let c = self.caption(
                "Table",
                caption,
                block.label.as_deref(),
                None,
                block.caption_numbered,
            );
            body.append(c);
        }
    }

    fn top_table(&mut self, block: &Table, body: &mut Element) {
        let mut sdt = el("w:sdt", &[]);
        let properties = sub(&mut sdt, "w:sdtPr", &[]);
        let numbered = if block.caption_numbered { "1" } else { "0" };
        let tag = format!("{TOP_TABLE_SDT_PREFIX}{numbered}");
        sub(properties, "w:tag", &[("w:val", &tag)]);
        let content = sub(&mut sdt, "w:sdtContent", &[]);
        if let Some(caption) = &block.caption {
            content.append(self.caption(
                "Table",
                caption,
                block.label.as_deref(),
                None,
                block.caption_numbered,
            ));
        }
        content.append(self.table_element(block));
        body.append(sdt);
    }

    fn table_element(&mut self, block: &Table) -> Element {
        let mut tbl = el("w:tbl", &[]);
        let ncols = block
            .rows
            .iter()
            .map(|r| r.cells.iter().map(|c| c.colspan).sum::<i64>())
            .max()
            .unwrap_or(1);
        let text_width_twips = self.text_width_emu / 635;
        let infer_merged_widths = !block.layout
            && block
                .rows
                .iter()
                .any(|row| row.cells.iter().any(|cell| cell.colspan > 1))
            && (0..ncols.max(0) as usize).any(|column| {
                block
                    .colwidths
                    .get(column)
                    .copied()
                    .flatten()
                    .is_none_or(|width| width == 0.0)
            });
        let mut widths: Vec<Option<i64>>;
        let mut cell_margin_twips = 108;
        {
            let tpr = sub(&mut tbl, "w:tblPr", &[]);
            if block.layout {
                // side-by-side minipages: a borderless grid spanning the column
                sub(tpr, "w:tblW", &[("w:w", "5000"), ("w:type", "pct")]);
                let borders = sub(tpr, "w:tblBorders", &[]);
                for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
                    sub(borders, &format!("w:{side}"), &[("w:val", "nil")]);
                }
                let col_tw = (self.text_width_emu as f64 / 635.0 / ncols.max(1) as f64) as i64;
                widths = vec![Some(col_tw); ncols.max(0) as usize];
            } else {
                sub(tpr, "w:tblW", &[("w:w", "0"), ("w:type", "auto")]);
                let borders = sub(tpr, "w:tblBorders", &[]);
                for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
                    if block.booktabs {
                        sub(borders, &format!("w:{side}"), &[("w:val", "nil")]);
                    } else {
                        sub(
                            borders,
                            &format!("w:{side}"),
                            &[("w:val", "single"), ("w:sz", "4"), ("w:color", "auto")],
                        );
                    }
                }
                // p{width} column widths -> twips (dxa); 914400 EMU = 1440 twips
                widths = block
                    .colwidths
                    .iter()
                    .map(|w| w.filter(|w| *w != 0.0).map(|w| (w / 635.0) as i64))
                    .collect();
            }
            if let Some(alignment) = block
                .align
                .as_deref()
                .filter(|alignment| matches!(*alignment, "left" | "center" | "right"))
            {
                // CT_TblPr orders jc after tblW and before tblBorders.
                tpr.insert(1, el("w:jc", &[("w:val", alignment)]));
            }
            if infer_merged_widths {
                // Give every column in a merged table a common measurable
                // grid. Without it some readers assign a spanning header the
                // width of one cell, despite its correct gridSpan.
                widths.resize(ncols.max(0) as usize, None);
                let fixed_width: i64 = widths.iter().flatten().sum();
                let auto_columns = widths.iter().filter(|width| width.is_none()).count() as i64;
                let remaining_width = (text_width_twips - fixed_width).max(auto_columns);
                let auto_width = remaining_width / auto_columns;
                let mut remainder = remaining_width % auto_columns;
                for width in &mut widths {
                    if width.is_none() {
                        *width = Some(auto_width + i64::from(remainder > 0));
                        remainder = (remainder - 1).max(0);
                    }
                }
                // Preserve at least 90% of even a narrow column for its
                // content. The normal 108-twip side margins can consume nearly
                // half of a dense numeric column and split editable numbers.
                cell_margin_twips = widths.iter().flatten().min().copied().unwrap_or(2160) / 20;
                cell_margin_twips = cell_margin_twips.min(108);
                let margins = sub(tpr, "w:tblCellMar", &[]);
                for side in ["left", "right"] {
                    sub(
                        margins,
                        &format!("w:{side}"),
                        &[("w:w", &cell_margin_twips.to_string()), ("w:type", "dxa")],
                    );
                }
            }
        }
        {
            let grid = sub(&mut tbl, "w:tblGrid", &[]);
            for i in 0..ncols.max(0) as usize {
                match widths.get(i).copied().flatten().filter(|w| *w != 0) {
                    Some(w) => {
                        sub(grid, "w:gridCol", &[("w:w", &w.to_string())]);
                    }
                    None => {
                        sub(grid, "w:gridCol", &[]);
                    }
                }
            }
        }
        // vertical-merge continuations keyed by starting column index ->
        // (rows still to merge, vertical grid span, proven vertical alignment)
        let fixed_width: i64 = widths.iter().flatten().sum();
        let auto_columns = (0..ncols.max(0) as usize)
            .filter(|&i| widths.get(i).copied().flatten().is_none())
            .count();
        let auto_width = if auto_columns > 0 {
            ((text_width_twips - fixed_width).max(0) / auto_columns as i64).max(1)
        } else {
            0
        };
        let mut vmerge_pending: HashMap<i64, (i64, i64, Option<&str>)> = HashMap::new();
        for row in &block.rows {
            let mut tr = el("w:tr", &[]);
            if row.is_header {
                let trpr = sub(&mut tr, "w:trPr", &[]);
                sub(trpr, "w:tblHeader", &[]); // repeat header on each page
            }
            let mut col: i64 = 0;
            let mut cell_index = 0;
            while cell_index < row.cells.len() {
                let cell = &row.cells[cell_index];
                if let Some(&(remaining, merged_colspan, vertical_align)) = vmerge_pending.get(&col)
                {
                    if remaining > 0 {
                        let consumed =
                            merge_placeholder_count(&row.cells[cell_index..], merged_colspan)
                                .expect("table merge placeholders were validated before export");
                        merge_continue_cell(&mut tr, merged_colspan, vertical_align);
                        vmerge_pending.insert(col, (remaining - 1, merged_colspan, vertical_align));
                        cell_index += consumed;
                        col += merged_colspan;
                        continue;
                    }
                }
                let span_w: i64 = (col..col + cell.colspan)
                    .filter(|&c| c >= 0 && (c as usize) < widths.len())
                    .map(|c| widths[c as usize].unwrap_or(0))
                    .sum();
                let available_width: i64 = (col..col + cell.colspan)
                    .map(|c| {
                        widths
                            .get(c as usize)
                            .copied()
                            .flatten()
                            .unwrap_or(auto_width)
                    })
                    .sum();
                self.table_cell(
                    &mut tr,
                    cell,
                    if span_w != 0 { Some(span_w) } else { None },
                    available_width,
                    cell_margin_twips,
                );
                if block.booktabs {
                    if let Some(cell_xml) = tr.children.last_mut() {
                        if row.rule_above {
                            set_table_cell_border(cell_xml, "top", "8");
                        }
                        if row.rule_below {
                            set_table_cell_border(cell_xml, "bottom", "6");
                        }
                    }
                }
                if cell.rowspan > 1 {
                    let vertical_align = cell
                        .vertical_align
                        .as_deref()
                        .filter(|value| matches!(*value, "top" | "center" | "bottom"));
                    vmerge_pending.insert(col, (cell.rowspan - 1, cell.colspan, vertical_align));
                }
                col += cell.colspan;
                cell_index += 1;
            }
            tbl.append(tr);
        }
        tbl
    }

    fn table_cell(
        &mut self,
        tr: &mut Element,
        cell: &TableCell,
        width: Option<i64>,
        available_width: i64,
        horizontal_margin: i64,
    ) {
        let mut tc = el("w:tc", &[]);
        {
            let tcpr = sub(&mut tc, "w:tcPr", &[]);
            // CT_TcPr child order: tcW, gridSpan, vMerge, ..., shd
            if let Some(w) = width {
                sub(tcpr, "w:tcW", &[("w:w", &w.to_string()), ("w:type", "dxa")]);
            }
            if cell.colspan > 1 {
                sub(tcpr, "w:gridSpan", &[("w:val", &cell.colspan.to_string())]);
            }
            if cell.rowspan > 1 {
                sub(tcpr, "w:vMerge", &[("w:val", "restart")]);
            }
            if cell.border_bottom {
                let borders = sub(tcpr, "w:tcBorders", &[]);
                sub(
                    borders,
                    "w:bottom",
                    &[
                        ("w:val", "single"),
                        ("w:sz", "4"),
                        ("w:space", "0"),
                        ("w:color", "auto"),
                    ],
                );
            }
            if let Some(shade) = cell.shade.as_deref().filter(|s| !s.is_empty()) {
                sub(
                    tcpr,
                    "w:shd",
                    &[("w:val", "clear"), ("w:color", "auto"), ("w:fill", shade)],
                );
            }
            if let Some(position) = cell.vertical_align.as_deref() {
                if matches!(position, "top" | "center" | "bottom") {
                    sub(tcpr, "w:vAlign", &[("w:val", position)]);
                } else {
                    self.report.warn(
                        "table-cell-vertical-align",
                        "unsupported native cell vertical alignment",
                    );
                }
            }
        }
        // Images and relative widths use the same content box as cell text,
        // including inside a Figure, an inline wrapper or another table.
        let page_width = self.text_width_emu;
        self.text_width_emu =
            ((available_width - horizontal_margin * 2).max(1) * 635).min(page_width);
        let mut last_is_para = false;
        for cb in &cell.blocks {
            if let Block::Paragraph(para) = cb {
                let mut p = styled_paragraph("Normal");
                set_align(&mut p, &cell.align);
                if para.indent == Some(false) {
                    suppress_first_line_indent(&mut p);
                }
                self.inlines(&para.inlines, &mut p);
                tc.append(p);
                last_is_para = true;
            } else {
                self.block(cb, &mut tc, "Normal");
                last_is_para = false;
            }
        }
        // a table cell must end with a paragraph
        if !last_is_para {
            tc.append(styled_paragraph("Normal"));
        }
        self.text_width_emu = page_width;
        tr.append(tc);
    }

    fn figure(&mut self, block: &Figure, body: &mut Element) {
        // a tagged block SDT so the round-trip reader recovers one Figure
        let mut sdt = el("w:sdt", &[]);
        let sdtpr = sub(&mut sdt, "w:sdtPr", &[]);
        sub(
            sdtpr,
            "w:tag",
            &[(
                "w:val",
                if block.spanning {
                    FIG_SPANNING_SDT_TAG
                } else {
                    FIG_SDT_TAG
                },
            )],
        );
        if let Some(owner) = &block.roundtrip_owner {
            sub(sdtpr, "w:alias", &[("w:val", owner)]);
        }
        let mut content = el("w:sdtContent", &[]);
        if !block.subfigures.is_empty() {
            self.subfigures(block, &mut content);
        } else if block.image.is_none() && !block.blocks.is_empty() {
            // a graphic-less figure: its body is the figure content
            if !self.code_raster(block, &mut content) {
                for inner in &block.blocks {
                    self.block(inner, &mut content, "Normal");
                }
            }
        } else if block.image.is_none() {
            // no convertible graphic: try compiling TikZ, else caption-only
            for rendered in self.render_tikz(block) {
                content.append(rendered);
            }
        } else if let Some(img) = &block.image {
            let p = self.image_paragraph(img, None);
            content.append(p);
        }
        if let Some(caption) = &block.caption {
            let bookmark = figure_bookmark(block);
            let c = self.caption(
                "Figure",
                caption,
                block.label.as_deref(),
                bookmark.as_deref(),
                block.caption_numbered,
            );
            content.append(c);
        }
        sdt.append(content);
        body.append(sdt);
    }

    /// Restore an explicitly declared tcolorbox listing raster without
    /// guessing columns for ordinary sequences of listings. The frontend
    /// preserves the raster source but flattens its CodeBlocks, so only a
    /// single raster containing exclusively code has an unambiguous mapping.
    fn code_raster(&mut self, block: &Figure, body: &mut Element) -> bool {
        if block.blocks.len() < 2
            || !block
                .blocks
                .iter()
                .all(|inner| matches!(inner, Block::CodeBlock(_)))
        {
            return false;
        }
        let raster =
            tex2word_ir::re::Regex::new(r"\\begin\s*\{tcbraster\}\s*\[(?P<options>[^\]]*)\]");
        let matches = raster.find_iter(&block.source);
        let [declaration] = matches.as_slice() else {
            return false;
        };
        let Some(columns) = declaration
            .name("options")
            .and_then(|options| {
                options.split(',').rev().find_map(|option| {
                    let (key, value) = option.split_once('=')?;
                    (key.trim() == "raster columns")
                        .then(|| {
                            value
                                .trim()
                                .trim_matches(['{', '}'])
                                .trim()
                                .parse::<usize>()
                                .ok()
                        })
                        .flatten()
                })
            })
            .filter(|columns| (2..=16).contains(columns))
        else {
            return false;
        };
        let width = self.text_width_emu / 635;
        let column_width = width / columns as i64;
        let widths: Vec<_> = (0..columns)
            .map(|i| column_width + i64::from((i as i64) < width % columns as i64))
            .collect();
        let mut table = el("w:tbl", &[]);
        let properties = sub(&mut table, "w:tblPr", &[]);
        sub(
            properties,
            "w:tblW",
            &[("w:w", &width.to_string()), ("w:type", "dxa")],
        );
        let borders = sub(properties, "w:tblBorders", &[]);
        for edge in ["top", "left", "bottom", "right", "insideH", "insideV"] {
            sub(borders, &format!("w:{edge}"), &[("w:val", "nil")]);
        }
        sub(properties, "w:tblLayout", &[("w:type", "fixed")]);
        let margins = sub(properties, "w:tblCellMar", &[]);
        for edge in ["top", "left", "bottom", "right"] {
            sub(
                margins,
                &format!("w:{edge}"),
                &[("w:w", "0"), ("w:type", "dxa")],
            );
        }
        let grid = sub(&mut table, "w:tblGrid", &[]);
        for width in &widths {
            sub(grid, "w:gridCol", &[("w:w", &width.to_string())]);
        }
        let listing_options = code_raster_listing_options(&block.source);
        if listing_options.iter().any(code_panel_uses_newtxtt_metrics) {
            self.report.info("code", "mapped declared newtxtt listing metrics to Courier New at 87% character width; glyph shapes may differ");
        }
        for (row_index, row) in block.blocks.chunks(columns).enumerate() {
            let mut tr = el("w:tr", &[]);
            // A LaTeX figure raster is one unbreakable float. Keep each row
            // intact and bind it to the following row; ordinary tables retain
            // their existing pagination behavior.
            sub(sub(&mut tr, "w:trPr", &[]), "w:cantSplit", &[]);
            for (index, width) in widths.iter().enumerate() {
                let mut cell = el("w:tc", &[]);
                let properties = sub(&mut cell, "w:tcPr", &[]);
                sub(
                    properties,
                    "w:tcW",
                    &[("w:w", &width.to_string()), ("w:type", "dxa")],
                );
                sub(properties, "w:vAlign", &[("w:val", "top")]);
                if let Some(Block::CodeBlock(code)) = row.get(index) {
                    self.code_block(code, &mut cell);
                    if let Some(options) = listing_options.get(row_index * columns + index) {
                        style_code_panel(&mut cell, options);
                    }
                } else {
                    // Word requires even an unused trailing cell to end in a paragraph.
                    cell.append(styled_paragraph("Normal"));
                }
                if (row_index + 1) * columns < block.blocks.len() {
                    for paragraph in &mut cell.children {
                        if paragraph.is(&qn("w:p")) {
                            let properties = get_ppr(paragraph);
                            if properties.find(&qn("w:keepNext")).is_none() {
                                sub(properties, "w:keepNext", &[]);
                            }
                        }
                    }
                }
                tr.append(cell);
            }
            table.append(tr);
        }
        body.append(table);
        true
    }

    /// Convert supported TikZ pictures to editable DrawingML, falling back to
    /// raster output with a reported reason when native conversion is unsafe.
    fn render_tikz(&mut self, block: &Figure) -> Vec<Element> {
        if block.source.is_empty() {
            return Vec::new();
        }
        let pictures = tikz::extract_pictures(&block.source);
        if pictures.is_empty()
            && !tikz::DRAWING_ENVS
                .iter()
                .any(|env| block.source.contains(&format!("\\begin{{{env}}}")))
        {
            return Vec::new(); // no drawing at all: the parser already reported the figure
        }
        if pictures.is_empty() {
            self.report.warn(
                "figure",
                "TikZ figure not rendered: no recognized picture could be extracted",
            );
            return Vec::new();
        }

        let mut out: Vec<Element> = Vec::new();

        // Shared saved boxes and remembered positions need one TeX drawing
        // context. Keep those intact as a single raster fallback.
        if tikz::needs_composition(&block.source) {
            self.report.warn(
                "figure",
                "native editable TikZ conversion skipped because pictures share TeX drawing state; using one composed raster fallback",
            );
            let results = tikz::render_figure(
                &block.source,
                &self.preamble,
                &self.base_dir,
                self.text_width_emu,
            );
            if let Some((data, width, height)) = results.into_iter().flatten().next() {
                out.push(self.tikz_png_paragraph(&data, width, height));
            } else if let Some((data, width, height)) = tikz::render_composed_with_verbatim_listings(
                &block.source,
                &self.preamble,
                &self.base_dir,
                self.text_width_emu,
            ) {
                self.report.warn(
                    "figure",
                    "composed TikZ figure rendered with verbatim listings after the frozen minted cache could not be used; syntax highlighting was omitted",
                );
                out.push(self.tikz_png_paragraph(&data, width, height));
            } else {
                self.report.warn(
                    "figure",
                    "TikZ figure not rendered: composed PNG fallback failed",
                );
            }
            return out;
        }

        let composite = pictures.len() > 1;
        let candidates = if composite {
            vec![(
                String::new(),
                tikz::render_native_figure(
                    &block.source,
                    &self.preamble,
                    &self.base_dir,
                    self.text_width_emu,
                ),
            )]
        } else {
            pictures
                .into_iter()
                .map(|picture| {
                    let native = tikz::render_native_picture(
                        &picture,
                        &block.source,
                        &self.preamble,
                        &self.base_dir,
                    );
                    (picture, native)
                })
                .collect()
        };
        for (picture, converted) in candidates {
            let converted = converted.and_then(|mut native| {
                let drawing_id = self
                    .drawing_counter
                    .checked_add(1)
                    .and_then(|id| u32::try_from(id).ok())
                    .ok_or_else(|| "native TikZ drawing ID space exhausted".to_string())?;
                let first_shape_id = self
                    .native_shape_counter
                    .checked_add(1)
                    .and_then(|id| u32::try_from(id).ok())
                    .ok_or_else(|| "native TikZ shape ID space exhausted".to_string())?;
                let shape_count = usize::try_from(native.set_shape_id_start(first_shape_id)?)
                    .map_err(|_| "native TikZ shape count exceeds writer limits".to_string())?;
                let next_shape_counter = self
                    .native_shape_counter
                    .checked_add(shape_count)
                    .ok_or_else(|| "native TikZ shape ID space exhausted".to_string())?;
                native.set_drawing_id(drawing_id);
                self.drawing_counter = drawing_id as usize;
                self.native_shape_counter = next_shape_counter;
                Ok(native)
            });

            match converted {
                Ok(native) => {
                    let mut paragraph = styled_paragraph("Normal");
                    set_align(&mut paragraph, "center");
                    let mut run = el("w:r", &[]);
                    run.append(native.drawing);
                    paragraph.append(run);
                    out.push(paragraph);
                }
                Err(reason) => {
                    self.report.warn(
                        "figure",
                        format!(
                            "native editable TikZ conversion failed; using PNG fallback: {reason}"
                        ),
                    );
                    let fallback = if composite {
                        tikz::render_composed_fallback(
                            &block.source,
                            &self.preamble,
                            &self.base_dir,
                            self.text_width_emu,
                        )
                    } else {
                        tikz::render_picture(
                            &picture,
                            &block.source,
                            &self.preamble,
                            &self.base_dir,
                        )
                    };
                    if let Some((data, width, height)) = fallback {
                        out.push(self.tikz_png_paragraph(&data, width, height));
                    } else {
                        let fallback_reason = if tikz::available_engines().is_empty() {
                            "no TeX engine is available"
                        } else if !raster::has_pdf_support() {
                            "Poppler pdftoppm is unavailable"
                        } else {
                            "the PNG fallback compile or rasterization failed"
                        };
                        self.report.warn(
                            "figure",
                            format!("TikZ picture not rendered: {fallback_reason}"),
                        );
                    }
                }
            }
        }
        out
    }

    fn tikz_png_paragraph(&mut self, data: &[u8], width: i64, height: i64) -> Element {
        self.report
            .info("figure", "rendered TikZ picture to a PNG fallback");
        let mut paragraph = styled_paragraph("Normal");
        set_align(&mut paragraph, "center");
        let mut run = el("w:r", &[]);
        let info = images::ImageInfo {
            fmt: "png".into(),
            width_px: width,
            height_px: height,
        };
        // Raster size at DEFAULT_DPI retains the TeX picture's physical
        // dimensions; clamp oversized images to the active text column.
        let physical = width * images::EMU_PER_INCH / i64::from(raster::DEFAULT_DPI);
        let limit = physical.min(self.text_width_emu).max(1);
        run.append(self.register_and_draw(data, &info, "tikz.png", Some(limit), None));
        paragraph.append(run);
        paragraph
    }

    fn subfigures(&mut self, block: &Figure, body: &mut Element) {
        // side by side in a borderless 1-row table; each cell holds the image
        // and its "(a)" sub-caption
        let subs = &block.subfigures;
        let ncols = subs.len().max(1);
        let col_emu = (self.text_width_emu as f64 / ncols as f64) as i64 - 90000;
        let mut tbl = el("w:tbl", &[]);
        let tpr = sub(&mut tbl, "w:tblPr", &[]);
        sub(tpr, "w:tblW", &[("w:w", "0"), ("w:type", "auto")]);
        sub(tpr, "w:jc", &[("w:val", "center")]);
        let grid = sub(&mut tbl, "w:tblGrid", &[]);
        for _ in 0..ncols {
            sub(grid, "w:gridCol", &[]);
        }
        let mut tr = el("w:tr", &[]);
        for (idx, subfig) in subs.iter().enumerate() {
            let letter = char::from_u32('a' as u32 + idx as u32).unwrap_or('?');
            let mut tc = el("w:tc", &[]);
            let tcpr = sub(&mut tc, "w:tcPr", &[]);
            sub(tcpr, "w:tcW", &[("w:w", "0"), ("w:type", "auto")]);
            match &subfig.image {
                Some(img) => {
                    let p = self.image_paragraph(img, Some(col_emu));
                    tc.append(p);
                }
                None => {
                    let mut ph = styled_paragraph("Normal");
                    set_align(&mut ph, "center");
                    ph.append(run("[sub-figure omitted]", &RunStyle::default().italic()));
                    tc.append(ph);
                }
            }
            let mut cap = styled_paragraph("Caption");
            cap.append(run(
                &format!("({letter}) "),
                &RunStyle::default().with_flag("bold"),
            ));
            if let Some(c) = subfig.caption.as_ref().filter(|c| !c.is_empty()) {
                self.inlines(c, &mut cap);
            }
            tc.append(cap);
            tr.append(tc);
        }
        tbl.append(tr);
        body.append(tbl);
    }

    fn image_paragraph(&mut self, image: &Image, max_width_emu: Option<i64>) -> Element {
        let mut p = styled_paragraph("Normal");
        set_align(&mut p, "center");
        match self.embed_image(image, max_width_emu) {
            None => p.append(run(
                &format!("[image: {}]", image.path),
                &RunStyle::default().italic(),
            )),
            Some(drawing) => {
                let mut r = el("w:r", &[]);
                r.append(drawing);
                p.append(r);
            }
        }
        p
    }

    fn embed_image(&mut self, image: &Image, max_width_emu: Option<i64>) -> Option<Element> {
        let Some(path) = self.resolve_image_path(&image.path) else {
            self.report.warn(
                "includegraphics",
                format!("image file not found: {}", image.path),
            );
            return None;
        };
        let fmt = match path.rsplit_once('.') {
            Some((_, e)) => pystr::lower(e),
            None => String::new(),
        };
        let name = pyos::basename(&path).to_string();
        if let Some(info) = images::probe(&path).filter(|i| i.embeddable()) {
            let data = std::fs::read(&path).ok()?;
            return Some(self.register_and_draw(&data, &info, &name, max_width_emu, Some(image)));
        }
        // vector formats (PDF/EPS): rasterise to PNG when a backend is available
        if matches!(fmt.as_str(), "pdf" | "eps" | "ps") {
            if let Some((data, w, h)) = raster::rasterize(&path, &fmt, raster::DEFAULT_DPI) {
                self.report.info(
                    "includegraphics",
                    format!("rasterised {fmt} -> png: {}", image.path),
                );
                let info = images::ImageInfo {
                    fmt: "png".into(),
                    width_px: w,
                    height_px: h,
                };
                return Some(self.register_and_draw(
                    &data,
                    &info,
                    &name,
                    max_width_emu,
                    Some(image),
                ));
            }
            // name the system tool that would embed it (the Python
            // reference points at its `pdf` extra instead)
            let hint = if fmt == "pdf" && !raster::has_pdf_support() {
                "install poppler (pdftoppm) to embed PDF figures".to_string()
            } else if fmt != "pdf" && !raster::has_gs() {
                "install Ghostscript (gs) to embed EPS figures".to_string()
            } else {
                format!("{fmt} rasterisation failed")
            };
            self.report.warn(
                "includegraphics",
                format!("image not embedded ({hint}): {}", image.path),
            );
            return None;
        }
        self.report.warn(
            "includegraphics",
            format!("unsupported image format '{fmt}': {}", image.path),
        );
        None
    }

    fn resolve_image_path(&self, rel: &str) -> Option<String> {
        let mut roots = vec![self.base_dir.clone()];
        roots.extend(self.image_paths.iter().map(|path| {
            if path.starts_with('/') {
                path.clone()
            } else {
                pyos::join(&self.base_dir, &[path])
            }
        }));
        for root in roots {
            let path = if rel.starts_with('/') {
                rel.to_string()
            } else {
                pyos::join(&root, &[rel])
            };
            if pyos::isfile(&path) {
                return Some(path);
            }
            // graphicx resolves a missing extension against known formats
            let base = pyos::splitext(&path).0.to_string();
            for candidate in [&path, &base] {
                for ext in [".pdf", ".png", ".jpg", ".jpeg", ".eps", ".ps"] {
                    let c = format!("{candidate}{ext}");
                    if pyos::isfile(&c) {
                        return Some(c);
                    }
                }
            }
        }
        None
    }

    fn embed_image_bytes(&mut self, data: &[u8], fmt: &str, name: &str) -> Element {
        let info = images::probe_bytes(data, fmt);
        self.register_and_draw(data, &info, name, None, None)
    }

    fn register_and_draw(
        &mut self,
        data: &[u8],
        info: &images::ImageInfo,
        name: &str,
        max_width_emu: Option<i64>,
        image: Option<&Image>,
    ) -> Element {
        // dedup identical image bytes -> one media part + one relationship
        let rel_id = match self.media_by_hash.get(data) {
            Some((rel_id, _)) => rel_id.clone(),
            None => {
                self.image_counter += 1;
                let n = self.image_counter;
                let ext = if info.fmt == "jpg" {
                    "jpeg"
                } else {
                    info.fmt.as_str()
                };
                let rel_id = format!("rIdImg{n}");
                self.media
                    .push((format!("word/media/image{n}.{ext}"), data.to_vec()));
                self.document_rels.push(format!(
                    "<Relationship Id=\"{rel_id}\" Type=\"{IMAGE_REL_TYPE}\" Target=\"media/image{n}.{ext}\"/>"
                ));
                self.media_by_hash
                    .insert(data.to_vec(), (rel_id.clone(), n));
                rel_id
            }
        };
        // each drawing instance needs a unique wp:docPr id
        self.drawing_counter += 1;
        let draw_id = self.drawing_counter;
        let (cx, cy) = self.image_extent(info, image, max_width_emu);
        let rot = rotation(image);
        let src_rect = src_rect(info, image);
        let alt = match image {
            Some(i) if !i.alt.is_empty() => i.alt.clone(),
            _ => name.to_string(),
        };
        drawing(&rel_id, cx, cy, draw_id, name, rot, src_rect, &alt)
    }

    /// The output page's text column (width, height) in EMU.
    fn text_box_emu(&self, columns: i64) -> (i64, i64) {
        const EMU_PER_TWIP: i64 = 635;
        let default_sz = vec![
            ("w:w".to_string(), "12240".to_string()),
            ("w:h".to_string(), "15840".to_string()),
        ];
        let default_mar = vec![
            ("w:top".to_string(), "1440".to_string()),
            ("w:right".to_string(), "1440".to_string()),
            ("w:bottom".to_string(), "1440".to_string()),
            ("w:left".to_string(), "1440".to_string()),
        ];
        let pgsz = self.page_pgsz.clone().unwrap_or(default_sz);
        let pgmar = self.page_pgmar.clone().unwrap_or(default_mar);
        let tw = |d: &[(String, String)], key: &str| -> i64 {
            let v = d
                .iter()
                .find(|(k, _)| k == key)
                .map_or("0", |(_, v)| v.as_str());
            pystr::parse_int(v).unwrap_or(0)
        };
        let w = tw(&pgsz, "w:w") - tw(&pgmar, "w:left") - tw(&pgmar, "w:right");
        let h = tw(&pgsz, "w:h") - tw(&pgmar, "w:top") - tw(&pgmar, "w:bottom");
        let columns = columns.max(1);
        let gaps = self.column_gap_twips.saturating_mul(columns - 1);
        let width = (w.max(1440).saturating_sub(gaps) / columns).max(1);
        (width * EMU_PER_TWIP, h.max(1440) * EMU_PER_TWIP)
    }

    /// Final (cx, cy) in EMU: relative sizes against the text box,
    /// `keepaspectratio` for a width+height box, clamped to the column.
    fn image_extent(
        &self,
        info: &images::ImageInfo,
        image: Option<&Image>,
        max_width_emu: Option<i64>,
    ) -> (i64, i64) {
        let nat_cx = (info.width_px * images::EMU_PER_PX) as f64;
        let nat_cy = (info.height_px * images::EMU_PER_PX) as f64;
        let truthy = |x: Option<f64>| x.filter(|v| *v != 0.0);
        let mut w = image.and_then(|i| i.width);
        let mut h = image.and_then(|i| i.height);
        if let Some(rw) = image.and_then(|i| truthy(i.rel_width)) {
            w = Some(rw * self.text_width_emu as f64);
        }
        if let Some(rh) = image.and_then(|i| truthy(i.rel_height)) {
            h = Some(rh * self.text_height_emu as f64);
        }
        let scale = image.and_then(|i| truthy(i.scale));
        let keep = image.is_some_and(|i| i.keep_aspect);
        let (cx, cy) = match (truthy(w), truthy(h)) {
            (Some(w), Some(h)) => {
                if keep && nat_cx != 0.0 && nat_cy != 0.0 {
                    let (a, b) = (w / nat_cx, h / nat_cy);
                    let f = if b < a { b } else { a }; // fit inside the box
                    (nat_cx * f, nat_cy * f)
                } else {
                    (w, h)
                }
            }
            (Some(w), None) => (
                w,
                if nat_cx != 0.0 {
                    nat_cy * w / nat_cx
                } else {
                    nat_cy
                },
            ),
            (None, Some(h)) => (
                if nat_cy != 0.0 {
                    nat_cx * h / nat_cy
                } else {
                    nat_cx
                },
                h,
            ),
            (None, None) => match scale {
                Some(s) => (nat_cx * s, nat_cy * s),
                None => {
                    let limit = max_width_emu.unwrap_or(self.text_width_emu);
                    return images::emu_size(info, Some(limit as f64));
                }
            },
        };
        let limit = max_width_emu.unwrap_or(self.text_width_emu) as f64;
        let (mut cx, mut cy) = (cx, cy);
        if cx > limit {
            cy *= limit / cx;
            cx = limit;
        }
        (cx as i64, cy as i64)
    }

    /// `fields::number_field` plus an explicit restart on the first
    /// section-relative number of each counter after a new Heading 1.
    fn number_runs(&mut self, counter: &str, by_section: bool) -> Vec<Element> {
        let restart = by_section && self.seq_epoch.get(counter) != Some(&self.section_epoch);
        if by_section {
            self.seq_epoch
                .insert(counter.to_string(), self.section_epoch);
        }
        fields::number_field(counter, by_section, restart)
    }

    fn code_block(&mut self, block: &CodeBlock, body: &mut Element) {
        if block.caption.as_ref().is_some_and(|c| !c.is_empty())
            || block.label.as_ref().is_some_and(|l| !l.is_empty())
        {
            // lstlisting caption=/label=: "Listing N: ..." above the code
            let cap = self.caption(
                "Listing",
                block.caption.as_deref().unwrap_or(&[]),
                block.label.as_deref(),
                None,
                block.caption_numbered,
            );
            body.append(cap);
        }
        for line in block.text.split('\n') {
            let style = if block.plain_verbatim == Some(true) {
                "PlainVerbatim"
            } else {
                "SourceCode"
            };
            let mut p = styled_paragraph(style);
            p.append(run(line, &RunStyle::default()));
            body.append(p);
        }
    }

    fn caption(
        &mut self,
        counter: &str,
        caption: &[Inline],
        label: Option<&str>,
        bookmark: Option<&str>,
        numbered: bool,
    ) -> Element {
        let mut p = styled_paragraph("Caption");
        if !numbered {
            // \caption*: no counter/SEQ, no "Figure N:" prefix
            self.inlines(caption, &mut p);
            return p;
        }
        p.append(run(&format!("{counter} "), &RunStyle::default()));
        let name = match bookmark.filter(|b| !b.is_empty()) {
            Some(b) => Some(b.to_string()),
            None => label.filter(|l| !l.is_empty()).map(bookmark_for),
        };
        let start = name
            .filter(|n| !n.is_empty())
            .map(|n| fields::bookmark_start(&n));
        if let Some(s) = &start {
            p.append(s.clone());
        }
        for r in self.number_runs(counter, self.number_by_section) {
            p.append(r);
        }
        if let Some(s) = &start {
            p.append(fields::bookmark_end_for(s));
        }
        p.append(run(": ", &RunStyle::default()));
        self.inlines(caption, &mut p);
        p
    }

    fn bibliography(&mut self, block: &Bibliography, body: &mut Element) {
        if block.entries.is_empty() {
            return;
        }
        // a tagged block SDT so the round-trip reader recovers it as one block
        let mut sdt = el("w:sdt", &[]);
        let sdtpr = sub(&mut sdt, "w:sdtPr", &[]);
        sub(sdtpr, "w:tag", &[("w:val", BIB_SDT_TAG)]);
        let mut content = el("w:sdtContent", &[]);
        let mut heading = styled_paragraph("Heading1");
        heading.append(run("References", &RunStyle::default()));
        content.append(heading);
        let zot = self.citation_mode == "zotero";
        let entry_style = RunStyle {
            size: block.font_size_half_points,
            ..RunStyle::default()
        };
        for (i, item) in block.entries.iter().enumerate() {
            let i = i + 1;
            let mut p = styled_paragraph("Bibliography");
            let start = fields::bookmark_start(&bookmark_for(&format!("bib_{}", item.id)));
            p.append(start.clone());
            if i == 1 && zot {
                for r in zotero::bibliography_field_runs(&[]) {
                    p.append(r);
                }
            }
            if block.style == "numeric" {
                let label = item
                    .csl_fields
                    .get("_label")
                    .filter(|label| label.py_truthy())
                    .map_or_else(|| i.to_string(), |label| label.py_str());
                p.append(run(&format!("[{label}]\t"), &entry_style));
            }
            let reference = tex2word_bib::render::format_reference(item);
            let formatted = item.formatted_inlines.as_deref().filter(|inlines| {
                tex2word_bib::render::formatted_inlines_text(inlines).as_deref()
                    == Some(reference.as_str())
            });
            if let Some(inlines) = formatted {
                for inline in inlines {
                    self.emit(inline, &mut p, &entry_style);
                }
            } else {
                if item.formatted_inlines.is_some() {
                    self.report.warn(r"\bibliography", format!(
                        "entry '{}': native inline formatting does not match the authoritative plain reference; the plain reference was retained",
                        item.id,
                    ));
                }
                p.append(run(&reference, &entry_style));
            }
            p.append(fields::bookmark_end_for(&start));
            content.append(p);
        }
        sdt.append(content);
        body.append(sdt);
    }

    /// A coloured callout box: a full-width single-cell table with a coloured
    /// border and background fill holding the box's content.
    fn callout(&mut self, block: &Quote, body: &mut Element) {
        let mut tbl = el("w:tbl", &[]);
        {
            let tpr = sub(&mut tbl, "w:tblPr", &[]);
            sub(tpr, "w:tblW", &[("w:w", "5000"), ("w:type", "pct")]);
            // CT_TblPr order: tblW -> tblBorders -> tblCellMar
            let borders = sub(tpr, "w:tblBorders", &[]);
            let color = block
                .border
                .as_deref()
                .filter(|c| !c.is_empty())
                .unwrap_or("auto");
            for side in ["top", "bottom", "left", "right"] {
                sub(
                    borders,
                    &format!("w:{side}"),
                    &[("w:val", "single"), ("w:sz", "8"), ("w:color", color)],
                );
            }
            for side in ["insideH", "insideV"] {
                sub(borders, &format!("w:{side}"), &[("w:val", "nil")]);
            }
            let cellmar = sub(tpr, "w:tblCellMar", &[]);
            for (side, w) in [
                ("top", "60"),
                ("bottom", "60"),
                ("left", "108"),
                ("right", "108"),
            ] {
                sub(
                    cellmar,
                    &format!("w:{side}"),
                    &[("w:w", w), ("w:type", "dxa")],
                );
            }
        }
        let grid = sub(&mut tbl, "w:tblGrid", &[]);
        sub(grid, "w:gridCol", &[]);
        if let Some(title) = block.title.as_ref().filter(|t| !t.is_empty()) {
            // tcolorbox title bar: its own shaded row above the body
            let mut ttc = el("w:tc", &[]);
            if let Some(ts) = block.title_shade.as_deref().filter(|s| !s.is_empty()) {
                let ttcpr = sub(&mut ttc, "w:tcPr", &[]);
                sub(
                    ttcpr,
                    "w:shd",
                    &[("w:val", "clear"), ("w:color", "auto"), ("w:fill", ts)],
                );
            }
            let mut tp = styled_paragraph("Normal");
            self.inlines(title, &mut tp);
            ttc.append(tp);
            let mut tr = el("w:tr", &[]);
            tr.append(ttc);
            tbl.append(tr);
        }
        let mut tc = el("w:tc", &[]);
        if let Some(shade) = block.shade.as_deref().filter(|s| !s.is_empty()) {
            let tcpr = sub(&mut tc, "w:tcPr", &[]);
            sub(
                tcpr,
                "w:shd",
                &[("w:val", "clear"), ("w:color", "auto"), ("w:fill", shade)],
            );
        }
        for inner in &block.blocks {
            self.block(inner, &mut tc, "Normal");
        }
        // a table cell must end with a paragraph (not a table or nothing)
        let wp = qn("w:p");
        if tc.find(&wp).is_none() || tc.is_empty() || !tc.children.last().unwrap().is(&wp) {
            tc.append(styled_paragraph("Normal"));
        }
        let mut tr = el("w:tr", &[]);
        tr.append(tc);
        tbl.append(tr);
        body.append(tbl);
    }

    /// A "ruled" box: a full-width single-cell table with top and bottom
    /// borders, the caption ruled off from the numbered body lines.
    fn algorithm(&mut self, block: &Algorithm, body: &mut Element) {
        let mut tbl = el("w:tbl", &[]);
        {
            let tpr = sub(&mut tbl, "w:tblPr", &[]);
            sub(tpr, "w:tblW", &[("w:w", "5000"), ("w:type", "pct")]);
            let borders = sub(tpr, "w:tblBorders", &[]);
            for side in ["top", "bottom"] {
                sub(
                    borders,
                    &format!("w:{side}"),
                    &[("w:val", "single"), ("w:sz", "12"), ("w:color", "auto")],
                );
            }
            for side in ["left", "right", "insideH", "insideV"] {
                sub(borders, &format!("w:{side}"), &[("w:val", "nil")]);
            }
        }
        let grid = sub(&mut tbl, "w:tblGrid", &[]);
        sub(grid, "w:gridCol", &[]);
        let mut tc = el("w:tc", &[]);
        let label = block.label.as_deref().filter(|l| !l.is_empty());
        if block.caption.is_some() || label.is_some() {
            let mut cap = styled_paragraph("Caption");
            let pbdr = sub(get_ppr(&mut cap), "w:pBdr", &[]);
            sub(
                pbdr,
                "w:bottom",
                &[
                    ("w:val", "single"),
                    ("w:sz", "6"),
                    ("w:space", "2"),
                    ("w:color", "auto"),
                ],
            );
            let bold = RunStyle::default().with_flag("bold");
            cap.append(run("Algorithm ", &bold));
            let start = label.map(|l| fields::bookmark_start(&bookmark_for(l)));
            if let Some(s) = &start {
                cap.append(s.clone());
            }
            for r in self.number_runs("Algorithm", self.number_by_section) {
                cap.append(r);
            }
            if let Some(s) = &start {
                cap.append(fields::bookmark_end_for(s));
            }
            cap.append(run(": ", &bold));
            if let Some(c) = block.caption.as_ref().filter(|c| !c.is_empty()) {
                self.inlines(c, &mut cap);
            }
            tc.append(cap);
        }
        // numbered, indented pseudocode lines
        let mut line_no = 0;
        for aline in &block.lines {
            let mut p = styled_paragraph("SourceCode");
            sub(
                get_ppr(&mut p),
                "w:ind",
                &[("w:left", &(360 + aline.indent * 360).to_string())],
            );
            if aline.number {
                line_no += 1;
                p.append(run(&format!("{line_no:>2}  "), &RunStyle::default()));
            }
            self.inlines(&aline.inlines, &mut p);
            tc.append(p);
        }
        if block.lines.is_empty() {
            tc.append(styled_paragraph("SourceCode"));
        }
        let mut tr = el("w:tr", &[]);
        tr.append(tc);
        tbl.append(tr);
        body.append(tbl);
    }

    fn theorem(&mut self, block: &Theorem, body: &mut Element) {
        let empty = [Block::Paragraph(Paragraph::default())];
        let blocks: &[Block] = if block.blocks.is_empty() {
            &empty
        } else {
            &block.blocks
        };
        let mut p = styled_paragraph("Normal");
        self.write_theorem_prefix(block, &mut p);
        let rest: &[Block] = if let Block::Paragraph(first) = &blocks[0] {
            self.inlines(&first.inlines, &mut p);
            &blocks[1..]
        } else {
            blocks
        };
        body.append(p);
        for inner in rest {
            self.block(inner, body, "Normal");
        }
        if block.kind == "Proof" {
            append_qed(body);
        }
    }

    fn write_theorem_prefix(&mut self, block: &Theorem, p: &mut Element) {
        let is_proof = block.kind == "Proof";
        let emphasis = if is_proof { "italic" } else { "bold" };
        let flag = RunStyle::default().with_flag(emphasis);
        p.append(run(&block.kind, &flag));
        if let Some(counter) = block.counter.as_deref().filter(|c| !c.is_empty()) {
            p.append(run(" ", &flag));
            let start = block
                .label
                .as_deref()
                .filter(|l| !l.is_empty())
                .map(|l| fields::bookmark_start(&bookmark_for(l)));
            if let Some(s) = &start {
                p.append(s.clone());
            }
            // \newtheorem{thm}{Theorem}[section] numbers "section.n" even
            // when the document's figures/equations are numbered flat
            let by_section = self.number_by_section
                || matches!(block.within.as_deref(), Some("section" | "chapter"));
            for r in self.number_runs(counter, by_section) {
                p.append(r);
            }
            if let Some(s) = &start {
                p.append(fields::bookmark_end_for(s));
            }
        }
        if let Some(title) = block.title.as_ref().filter(|t| !t.is_empty()) {
            p.append(run(" (", &RunStyle::default()));
            for t in title {
                self.emit(t, p, &RunStyle::default().with_flag(emphasis));
            }
            p.append(run(")", &RunStyle::default()));
        }
        p.append(run(". ", &flag));
    }

    // -- inline ----------------------------------------------------------- //

    fn inlines(&mut self, inlines: &[Inline], p: &mut Element) {
        for node in inlines {
            self.emit(node, p, &RunStyle::default());
        }
    }

    fn emit(&mut self, node: &Inline, p: &mut Element, st: &RunStyle) {
        // leaf + style-carrying nodes thread the accumulated run style; the
        // rest (math, refs, links, ...) render once
        match node {
            Inline::Text(Text { value }) => append_text_runs(p, value, st),
            Inline::Emphasis(e) => {
                let st2 = st.with_flag(&e.kind);
                for child in &e.inlines {
                    self.emit(child, p, &st2);
                }
            }
            Inline::Colored(c) => {
                let st2 = RunStyle {
                    color: c
                        .fg
                        .clone()
                        .filter(|s| !s.is_empty())
                        .or_else(|| st.color.clone()),
                    shade: c
                        .bg
                        .clone()
                        .filter(|s| !s.is_empty())
                        .or_else(|| st.shade.clone()),
                    ..st.clone()
                };
                for child in &c.inlines {
                    self.emit(child, p, &st2);
                }
            }
            Inline::FontSize(f) => {
                let st2 = RunStyle {
                    size: Some(f.half_points),
                    ..st.clone()
                };
                for child in &f.inlines {
                    self.emit(child, p, &st2);
                }
            }
            Inline::RawInline(r) => match &r.display_fallback {
                Some(display) => p.append(run(display, st)),
                None => p.append(run(&r.latex, &st.italic())),
            },
            Inline::LineBreak(_) => {
                let mut r = el("w:r", &[]);
                sub(&mut r, "w:br", &[]);
                p.append(r);
            }
            Inline::Image(img) => {
                if let Some(drawing) = self.embed_image(img, None) {
                    let mut r = el("w:r", &[]);
                    r.append(drawing);
                    p.append(r);
                }
            }
            Inline::Math(m) => self.inline_math(m, p, st),
            Inline::Ref(r) => {
                if r.ref_kind == "page" && r.bookmark.is_some() {
                    self.report.warn(
                        "\\pageref",
                        format!(
                            "page reference '{}' remains live; its cached page is unknown until target-application pagination updates the field",
                            r.key
                        ),
                    );
                }
                ref_runs(r, p);
            }
            Inline::Cite(c) => self.cite(c, p),
            Inline::Link(l) => self.link(l, p),
            Inline::Footnote(f) => self.footnote(f, p),
            Inline::Endnote(e) => self.endnote(e, p),
            Inline::Comment(c) => self.comment(c, p),
            Inline::IndexEntry(e) => {
                for r in fields::index_entry(&e.term) {
                    p.append(r);
                }
            }
        }
    }

    fn comment(&mut self, node: &Comment, p: &mut Element) {
        self.comment_counter += 1;
        let cid = self.comment_counter.to_string();
        // a point anchor in the body: empty range + a reference mark
        sub(p, "w:commentRangeStart", &[("w:id", &cid)]);
        sub(p, "w:commentRangeEnd", &[("w:id", &cid)]);
        let r = sub(p, "w:r", &[]);
        sub(r, "w:commentReference", &[("w:id", &cid)]);
        // the comment body (lives in comments.xml)
        let mut cp = styled_paragraph("Normal");
        self.inlines(&[Inline::text(node.text.clone())], &mut cp);
        let author = if node.author.is_empty() {
            "tex2word"
        } else {
            node.author.as_str()
        };
        let mut c = el("w:comment", &[]);
        c.append(cp);
        c.set(&qn("w:id"), cid.as_str());
        c.set(&qn("w:author"), author);
        c.set(&qn("w:date"), "2026-01-01T00:00:00Z");
        self.comments.push(c);
    }

    /// `word/comments.xml`, or `None` when there are no comments.
    pub fn comments_xml(&self) -> Result<Option<Vec<u8>>, XmlError> {
        if self.comments.is_empty() {
            return Ok(None);
        }
        let mut root = el("w:comments", &[]);
        for c in &self.comments {
            root.append(c.clone());
        }
        serialize(&root).map(Some)
    }

    fn inline_math(&mut self, node: &Math, p: &mut Element, st: &RunStyle) {
        match self.math.inline(&node.latex, self.report) {
            MathResult::Omml(mut v) if !v.is_empty() => {
                let mut omath = v.swap_remove(0);
                if st.color.as_deref().is_some_and(|c| !c.is_empty())
                    || st.size.is_some_and(|s| s != 0)
                {
                    style_math_runs(&mut omath, st.color.as_deref(), st.size);
                }
                p.append(omath);
            }
            MathResult::Image(data, fmt) => {
                let e = self.embed_image_bytes(&data, &fmt, "math");
                p.append(e);
            }
            _ => p.append(run(&format!("${}$", node.latex), &st.italic())),
        }
    }

    fn cite(&mut self, node: &Cite, p: &mut Element) {
        let rendered = node.rendered.as_deref();
        if let Some(rendered) = rendered.filter(|_| {
            self.citation_mode == "zotero"
                && node.keys.iter().any(|k| self.cite_items.contains_key(k))
        }) {
            for r in zotero::citation_field(node, &self.cite_items, rendered) {
                p.append(r);
            }
            return;
        }
        if let Some(r) = rendered {
            p.append(run(r, &RunStyle::default()));
            return;
        }
        // fallback when no bibliography is present
        let text = node.keys.join(", ");
        let s = if node.mode == "paren" {
            format!("[{text}]")
        } else {
            text
        };
        p.append(run(&s, &RunStyle::default()));
    }

    fn link(&mut self, node: &Link, p: &mut Element) {
        let instr = match node.anchor.as_deref().filter(|a| !a.is_empty()) {
            Some(a) => format!("HYPERLINK \\l \"{a}\""),
            None => format!("HYPERLINK \"{}\"", node.url),
        };
        p.append(fields::fldchar("begin"));
        p.append(fields::instr_run(&instr));
        p.append(fields::fldchar("separate"));
        for child in &node.inlines {
            self.emit(child, p, &RunStyle::default().with_flag("hyperlink"));
        }
        p.append(fields::fldchar("end"));
    }

    fn footnote(&mut self, node: &Footnote, p: &mut Element) {
        self.footnote_counter += 1;
        let note_id = self.footnote_counter.to_string();
        // reference mark in the body
        let mut r = el("w:r", &[]);
        let rpr = sub(&mut r, "w:rPr", &[]);
        sub(rpr, "w:rStyle", &[("w:val", "FootnoteReference")]);
        sub(&mut r, "w:footnoteReference", &[("w:id", &note_id)]);
        p.append(r);
        // the footnote content (lives in footnotes.xml)
        let mut mark = el("w:r", &[]);
        let mrpr = sub(&mut mark, "w:rPr", &[]);
        sub(mrpr, "w:rStyle", &[("w:val", "FootnoteReference")]);
        sub(&mut mark, "w:footnoteRef", &[]);
        if !node.blocks.is_empty() {
            let mut footnote = el("w:footnote", &[("w:id", &note_id)]);
            for block in &node.blocks {
                self.block(block, &mut footnote, "FootnoteText");
            }
            let wp = qn("w:p");
            let first = footnote.children.iter().position(|c| c.is(&wp));
            if first != Some(0) {
                footnote.insert(0, styled_paragraph("FootnoteText"));
            }
            let first = &mut footnote.children[0];
            let wppr = qn("w:pPr");
            let at = first
                .children
                .iter()
                .position(|c| c.is(&wppr))
                .map_or(0, |i| i + 1);
            first.insert(at, mark);
            first.insert(at + 1, run(" ", &RunStyle::default()));
            self.footnotes.push(footnote);
            return;
        }
        let mut fp = styled_paragraph("FootnoteText");
        fp.append(mark);
        fp.append(run(" ", &RunStyle::default()));
        self.inlines(&node.inlines, &mut fp);
        let mut footnote = el("w:footnote", &[]);
        footnote.append(fp);
        footnote.set(&qn("w:id"), note_id.as_str());
        self.footnotes.push(footnote);
    }

    /// `word/footnotes.xml`, or `None` when there are no notes.
    pub fn footnotes_xml(&self) -> Result<Option<Vec<u8>>, XmlError> {
        if self.footnotes.is_empty() {
            return Ok(None);
        }
        let mut root = el("w:footnotes", &[]);
        root.append(special_note("w:footnote", "separator", -1, "w:separator"));
        root.append(special_note(
            "w:footnote",
            "continuationSeparator",
            0,
            "w:continuationSeparator",
        ));
        for f in &self.footnotes {
            root.append(f.clone());
        }
        serialize(&root).map(Some)
    }

    fn endnote(&mut self, node: &Endnote, p: &mut Element) {
        self.endnote_counter += 1;
        let note_id = self.endnote_counter.to_string();
        let mut r = el("w:r", &[]);
        let rpr = sub(&mut r, "w:rPr", &[]);
        sub(rpr, "w:rStyle", &[("w:val", "FootnoteReference")]);
        sub(&mut r, "w:endnoteReference", &[("w:id", &note_id)]);
        p.append(r);
        let mut ep = styled_paragraph("FootnoteText");
        let mut mark = el("w:r", &[]);
        let mrpr = sub(&mut mark, "w:rPr", &[]);
        sub(mrpr, "w:rStyle", &[("w:val", "FootnoteReference")]);
        sub(&mut mark, "w:endnoteRef", &[]);
        ep.append(mark);
        ep.append(run(" ", &RunStyle::default()));
        self.inlines(&node.inlines, &mut ep);
        let mut e = el("w:endnote", &[]);
        e.append(ep);
        e.set(&qn("w:id"), note_id.as_str());
        self.endnotes.push(e);
    }

    /// `word/endnotes.xml`, or `None` when there are no endnotes.
    pub fn endnotes_xml(&self) -> Result<Option<Vec<u8>>, XmlError> {
        if self.endnotes.is_empty() {
            return Ok(None);
        }
        let mut root = el("w:endnotes", &[]);
        root.append(special_note("w:endnote", "separator", -1, "w:separator"));
        root.append(special_note(
            "w:endnote",
            "continuationSeparator",
            0,
            "w:continuationSeparator",
        ));
        for e in &self.endnotes {
            root.append(e.clone());
        }
        serialize(&root).map(Some)
    }

    fn sect_pr(&self, columns: Option<i64>, continuous: bool) -> Element {
        let cols = match columns {
            None => self.columns,
            Some(c) => c.max(1),
        };
        let mut sect = el("w:sectPr", &[]);
        // CT_SectPr child order: hdr/ftr refs, type, pgSz, pgMar, cols, …, titlePg
        for (tag, w_type, rid) in &self.header_footer_refs {
            sub(
                &mut sect,
                &format!("w:{tag}"),
                &[("w:type", w_type), ("r:id", rid)],
            );
        }
        if continuous {
            sub(&mut sect, "w:type", &[("w:val", "continuous")]);
        }
        let default_sz = vec![
            ("w:w".to_string(), "12240".to_string()),
            ("w:h".to_string(), "15840".to_string()),
        ];
        let default_mar: Vec<(String, String)> = [
            ("w:top", "1440"),
            ("w:right", "1440"),
            ("w:bottom", "1440"),
            ("w:left", "1440"),
            ("w:header", "720"),
            ("w:footer", "720"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let pgsz = self.page_pgsz.clone().unwrap_or(default_sz);
        let pgmar = self.page_pgmar.clone().unwrap_or(default_mar);
        sub(&mut sect, "w:pgSz", &attrs(&pgsz));
        sub(&mut sect, "w:pgMar", &attrs(&pgmar));
        // only a multi-column section needs w:cols
        if cols > 1 {
            sub(
                &mut sect,
                "w:cols",
                &[
                    ("w:num", &cols.to_string()),
                    ("w:space", &self.column_gap_twips.to_string()),
                ],
            );
        }
        if self.header_footer_refs.iter().any(|(_, t, _)| t == "first") {
            sub(&mut sect, "w:titlePg", &[]);
        }
        sect
    }
}

/// Set one horizontal rule on a table cell, preserving any other cell borders
/// (for example a partial `\cmidrule` already emitted by the table parser).
fn set_table_cell_border(cell: &mut Element, side: &str, size: &str) {
    let tcpr = cell
        .find_mut(&qn("w:tcPr"))
        .expect("table cell properties exist");
    let borders = if let Some(borders) = tcpr.find_mut(&qn("w:tcBorders")) {
        borders
    } else {
        sub(tcpr, "w:tcBorders", &[])
    };
    let border = if let Some(border) = borders.find_mut(&qn(&format!("w:{side}"))) {
        border
    } else {
        sub(borders, &format!("w:{side}"), &[])
    };
    border.set(&qn("w:val"), "single");
    border.set(&qn("w:sz"), size);
    border.set(&qn("w:space"), "0");
    border.set(&qn("w:color"), "auto");
}

// -- run / paragraph primitives ------------------------------------------- //

fn run(text: &str, st: &RunStyle) -> Element {
    run_with_symbol_font(text, st, false)
}

/// Split text around symbol stand-ins so the symbol font never captures
/// adjacent body text in the same Word run.
fn append_text_runs(p: &mut Element, text: &str, st: &RunStyle) {
    let mut start = 0;
    let mut segment_is_symbol = None;
    for (index, ch) in text.char_indices() {
        let is_symbol = is_symbol_glyph(ch);
        if let Some(previous) = segment_is_symbol {
            if previous != is_symbol {
                p.append(run_with_symbol_font(&text[start..index], st, previous));
                start = index;
            }
        }
        segment_is_symbol = Some(is_symbol);
    }
    if let Some(is_symbol) = segment_is_symbol {
        p.append(run_with_symbol_font(&text[start..], st, is_symbol));
    } else {
        p.append(run(text, st));
    }
}

fn run_with_symbol_font(text: &str, st: &RunStyle, symbol_font: bool) -> Element {
    let mut r = el("w:r", &[]);
    // Icon macros are normalized to Unicode by the frontend. Letting Word or
    // WPS choose a fallback font makes the same document render differently
    // on macOS and Windows. Pin only the symbol run; adjacent text keeps its
    // document font.
    let color = st.color.as_deref().filter(|c| !c.is_empty());
    let shade = st.shade.as_deref().filter(|c| !c.is_empty());
    let size = st.size.filter(|s| *s != 0);
    if st.bold
        || st.italic
        || st.upright
        || st.underline
        || st.typewriter
        || st.smallcaps
        || st.hyperlink
        || st.superscript
        || st.subscript
        || color.is_some()
        || shade.is_some()
        || st.strike
        || st.highlight
        || size.is_some()
        || symbol_font
    {
        let rpr = sub(&mut r, "w:rPr", &[]);
        // ECMA-376 CT_RPr order: rStyle, rFonts, b, i, smallCaps, strike,
        // color, sz, szCs, highlight, u, shd, vertAlign
        if st.hyperlink {
            sub(rpr, "w:rStyle", &[("w:val", "Hyperlink")]);
        }
        if symbol_font {
            sub(
                rpr,
                "w:rFonts",
                &[
                    ("w:ascii", SYMBOL_FONT),
                    ("w:hAnsi", SYMBOL_FONT),
                    ("w:eastAsia", SYMBOL_FONT),
                    ("w:cs", SYMBOL_FONT),
                ],
            );
        } else if st.typewriter {
            sub(
                rpr,
                "w:rFonts",
                &[("w:ascii", "Consolas"), ("w:hAnsi", "Consolas")],
            );
        }
        if st.bold {
            sub(rpr, "w:b", &[]);
        }
        if st.italic {
            sub(rpr, "w:i", &[]);
        } else if st.upright {
            sub(rpr, "w:i", &[("w:val", "0")]);
        }
        if st.smallcaps {
            sub(rpr, "w:smallCaps", &[]);
        }
        if st.strike {
            sub(rpr, "w:strike", &[]);
        }
        if let Some(c) = color {
            sub(rpr, "w:color", &[("w:val", c)]);
        }
        if let Some(s) = size {
            sub(rpr, "w:sz", &[("w:val", &s.to_string())]);
            sub(rpr, "w:szCs", &[("w:val", &s.to_string())]);
        }
        if st.highlight {
            sub(rpr, "w:highlight", &[("w:val", "yellow")]);
        }
        if st.underline {
            sub(rpr, "w:u", &[("w:val", "single")]);
        }
        if let Some(s) = shade {
            sub(
                rpr,
                "w:shd",
                &[("w:val", "clear"), ("w:color", "auto"), ("w:fill", s)],
            );
        }
        if st.superscript {
            sub(rpr, "w:vertAlign", &[("w:val", "superscript")]);
        }
        if st.subscript {
            sub(rpr, "w:vertAlign", &[("w:val", "subscript")]);
        }
    }
    let mut t = text_el("w:t", text, &[]);
    preserve_space(&mut t);
    r.append(t);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbol_font_does_not_capture_neighboring_body_text() {
        let mut paragraph = el("w:p", &[]);
        append_text_runs(&mut paragraph, "body ✉ body", &RunStyle::default());
        let xml = String::from_utf8(serialize(&paragraph).unwrap()).unwrap();

        assert_eq!(xml.matches("<w:r>").count(), 3);
        assert_eq!(xml.matches("Segoe UI Symbol").count(), 4);
        assert!(xml.contains("body "));
        assert!(xml.contains("✉"));
        assert!(xml.contains(" body"));
    }
}

fn tab_run() -> Element {
    let mut r = el("w:r", &[]);
    sub(&mut r, "w:tab", &[]);
    r
}

fn styled_paragraph(style: &str) -> Element {
    let mut p = el("w:p", &[]);
    let ppr = sub(&mut p, "w:pPr", &[]);
    sub(ppr, "w:pStyle", &[("w:val", style)]);
    p
}

/// Apply class-owned chapter defaults at paragraph scope, leaving authored
/// inline formatting untouched for native round-trip recovery.
fn chapter_paragraph_defaults(
    paragraph: &mut Element,
    half_points: i64,
    line_twips: i64,
    before_twips: i64,
    after_twips: i64,
    keep_next: bool,
) {
    let properties = get_ppr(paragraph);
    if keep_next {
        sub(properties, "w:keepNext", &[]);
    }
    sub(
        properties,
        "w:spacing",
        &[
            ("w:before", &before_twips.to_string()),
            ("w:after", &after_twips.to_string()),
            ("w:line", &line_twips.to_string()),
            ("w:lineRule", "exact"),
        ],
    );
    sub(properties, "w:jc", &[("w:val", "left")]);
    chapter_run_defaults(paragraph, half_points);
}

fn chapter_run_defaults(element: &mut Element, half_points: i64) {
    if element.is(&qn("w:r")) {
        let properties = if let Some(properties) = element.find_mut(&qn("w:rPr")) {
            properties
        } else {
            element.insert(0, el("w:rPr", &[]));
            element.find_mut(&qn("w:rPr")).unwrap()
        };
        if properties.find(&qn("w:b")).is_none() {
            sub(properties, "w:b", &[]);
        }
        if properties.find(&qn("w:sz")).is_none() {
            sub(properties, "w:sz", &[("w:val", &half_points.to_string())]);
        }
        let size = properties
            .find(&qn("w:sz"))
            .and_then(|size| size.get(&qn("w:val")))
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(half_points);
        if properties.find(&qn("w:szCs")).is_none() {
            sub(properties, "w:szCs", &[("w:val", &size.to_string())]);
        }
        return;
    }
    for child in &mut element.children {
        chapter_run_defaults(child, half_points);
    }
}

fn set_align(p: &mut Element, align: &str) {
    if align == "left" {
        return;
    }
    let jc = match align {
        "center" => "center",
        "right" => "end",
        "justify" => "both",
        _ => "start",
    };
    sub(get_ppr(p), "w:jc", &[("w:val", jc)]);
}

/// Wrap a numbered list-item paragraph in its label bookmark, if any.
fn bookmark_list_item(item: &ListItem, p: &mut Element) {
    let Some(label) = item.label.as_deref().filter(|l| !l.is_empty()) else {
        return;
    };
    let start = fields::bookmark_start(&bookmark_for(label));
    p.append(start.clone());
    p.append(fields::bookmark_end_for(&start));
}

/// Source rows carry one empty slot per column; native read-back may instead
/// carry one empty cell spanning the continuation. Consume either form only
/// when it exactly covers the proven vertical merge and contains no content.
fn merge_placeholder_count(cells: &[TableCell], colspan: i64) -> Option<usize> {
    let mut covered = 0_i64;
    for (index, cell) in cells.iter().enumerate() {
        if cell.colspan < 1
            || cell.rowspan > 1
            || cell.shade.is_some()
            || cell.border_bottom
            || cell.vertical_align.is_some()
            || cell.blocks.iter().any(|block| {
                !matches!(block,
            Block::Paragraph(paragraph) if paragraph.inlines.iter().all(|inline| matches!(inline,
                Inline::Text(text) if text.value.trim().is_empty())))
            })
        {
            return None;
        }
        covered = covered.checked_add(cell.colspan)?;
        if covered == colspan {
            return Some(index + 1);
        }
        if covered > colspan {
            return None;
        }
    }
    None
}

fn validate_merge_placeholders(table: &Table) -> Result<(), String> {
    let mut pending: HashMap<i64, (i64, i64)> = HashMap::new();
    for (row_index, row) in table.rows.iter().enumerate() {
        let required: Vec<i64> = pending
            .iter()
            .filter_map(|(start, (remaining, _))| (*remaining > 0).then_some(*start))
            .collect();
        let mut continued = Vec::new();
        let (mut column, mut index) = (0_i64, 0_usize);
        while index < row.cells.len() {
            let cell = &row.cells[index];
            if cell.colspan < 1 {
                return Err(format!(
                    "table merge has a nonpositive cell span at row {}",
                    row_index + 1
                ));
            }
            let cell_end = column
                .checked_add(cell.colspan)
                .ok_or_else(|| "table merge column overflow".to_string())?;
            if let Some(&(remaining, span)) =
                pending.get(&column).filter(|(remaining, _)| *remaining > 0)
            {
                let span_end = column
                    .checked_add(span)
                    .ok_or_else(|| "table merge column overflow".to_string())?;
                if pending
                    .iter()
                    .any(|(start, (other_remaining, other_span))| {
                        *other_remaining > 0
                            && *start != column
                            && *start < span_end
                            && start.saturating_add(*other_span) > column
                    })
                {
                    return Err(format!(
                        "overlapping vertical table merges at row {}, column {}",
                        row_index + 1,
                        column + 1
                    ));
                }
                let consumed = merge_placeholder_count(&row.cells[index..], span).ok_or_else(|| format!(
                    "vertical table merge at row {}, column {} overlaps authored cell content or incomplete continuation slots; export refused to preserve the source",
                    row_index + 1, column + 1
                ))?;
                pending.insert(column, (remaining - 1, span));
                continued.push(column);
                index += consumed;
                column += span;
                continue;
            }
            if pending.iter().any(|(start, (remaining, span))| {
                *remaining > 0 && *start < cell_end && start.saturating_add(*span) > column
            }) {
                return Err(format!(
                    "vertical table merge at row {}, column {} is crossed by an authored cell",
                    row_index + 1,
                    column + 1
                ));
            }
            if cell.rowspan > 1 {
                let end_row = row_index
                    .checked_add(cell.rowspan as usize)
                    .ok_or_else(|| "table merge row overflow".to_string())?;
                if end_row > table.rows.len() {
                    return Err(format!(
                        "vertical table merge at row {} extends beyond the table",
                        row_index + 1
                    ));
                }
                pending.insert(column, (cell.rowspan - 1, cell.colspan));
            }
            column += cell.colspan;
            index += 1;
        }
        if required.iter().any(|start| !continued.contains(start)) {
            return Err(format!(
                "vertical table merge at row {} has an incomplete continuation row",
                row_index + 1
            ));
        }
    }
    if pending.values().any(|(remaining, _)| *remaining > 0) {
        return Err("vertical table merge extends beyond the table".into());
    }
    Ok(())
}

fn merge_continue_cell(tr: &mut Element, colspan: i64, vertical_align: Option<&str>) {
    let mut tc = el("w:tc", &[]);
    let tcpr = sub(&mut tc, "w:tcPr", &[]);
    if colspan > 1 {
        sub(tcpr, "w:gridSpan", &[("w:val", &colspan.to_string())]);
    }
    sub(tcpr, "w:vMerge", &[]); // continue the merge
    if let Some(position) = vertical_align {
        sub(tcpr, "w:vAlign", &[("w:val", position)]);
    }
    tc.append(styled_paragraph("Normal"));
    tr.append(tc);
}

fn toc(
    block: &TableOfContents,
    body: &mut Element,
    language: Option<&str>,
    contents_code: &str,
    text_width_twips: i64,
) {
    let start = body.children.len();
    let source_page = block
        .page_break_before
        .filter(|_| matches!(block.kind.as_str(), "contents" | "figures" | "tables"));
    let (title, default_code) = toc_spec(&block.kind);
    let code = if matches!(block.kind.as_str(), "figures" | "tables") {
        default_code
    } else {
        contents_code
    };
    let primary_language = language
        .unwrap_or("")
        .split(['-', '_'])
        .next()
        .unwrap_or("");
    let title = match (
        primary_language.to_ascii_lowercase().as_str(),
        block.kind.as_str(),
    ) {
        ("ja", "figures") => "図目次",
        ("ja", "tables") => "表目次",
        ("ja", _) => "目次",
        ("zh", "figures") => "插图目录",
        ("zh", "tables") => "表格目录",
        ("zh", _) => "目录",
        _ => title,
    };
    let mut heading = styled_paragraph("Normal");
    if source_page == Some(true) {
        sub(get_ppr(&mut heading), "w:pageBreakBefore", &[]);
    }
    heading.append(run(title, &RunStyle::default().with_flag("bold")));
    body.append(heading);
    let mut p = styled_paragraph("Normal");
    let tabs = sub(get_ppr(&mut p), "w:tabs", &[]);
    sub(
        tabs,
        "w:tab",
        &[
            ("w:val", "right"),
            ("w:leader", "dot"),
            ("w:pos", &text_width_twips.max(1).to_string()),
        ],
    );
    for r in fields::field(code, "") {
        p.append(r);
    }
    body.append(p);
    if let Some(page) = source_page {
        let paragraphs = body.children.split_off(start);
        let mut sdt = el("w:sdt", &[]);
        let properties = sub(&mut sdt, "w:sdtPr", &[]);
        let suffix = if page { ":page-break-before" } else { "" };
        sub(
            properties,
            "w:tag",
            &[(
                "w:val",
                &format!("{SOURCE_TOC_SDT_PREFIX}{}{suffix}", block.kind),
            )],
        );
        sub(&mut sdt, "w:sdtContent", &[])
            .children
            .extend(paragraphs);
        body.append(sdt);
    }
}

fn append_qed(body: &mut Element) {
    let wp = qn("w:p");
    match body.children.last_mut() {
        Some(last) if last.is(&wp) => last.append(run("\u{2003}□", &RunStyle::default())), // em-space + QED box
        _ => {
            let mut q = styled_paragraph("Normal");
            set_align(&mut q, "right");
            q.append(run("□", &RunStyle::default()));
            body.append(q);
        }
    }
}

fn special_note(tag: &str, kind: &str, note_id: i64, mark_tag: &str) -> Element {
    let mut r = el("w:r", &[]);
    sub(&mut r, mark_tag, &[]);
    let mut p = el("w:p", &[]);
    p.append(r);
    let mut n = el(tag, &[]);
    n.append(p);
    n.set(&qn("w:type"), kind);
    n.set(&qn("w:id"), note_id.to_string());
    n
}

fn ref_runs(node: &Ref, p: &mut Element) {
    let Some(bookmark) = &node.bookmark else {
        p.append(run("??", &RunStyle::default()));
        return;
    };
    // cleveref-style type prefix ("Figure ", "fig. ", ...)
    if let Some(prefix) = ref_prefix(&node.ref_kind, &node.style) {
        p.append(run(prefix, &RunStyle::default()));
    }
    let runs = match node.ref_kind.as_str() {
        // Pagination belongs to the target application. A real live PAGEREF
        // with an explicitly unknown cache is preferable to inventing page 0.
        "page" => fields::pageref_field(bookmark, "?"),
        "equation" if !node.equation_bare => {
            p.append(run("(", &RunStyle::default()));
            for r in fields::ref_field(bookmark, "??", false) {
                p.append(r);
            }
            p.append(run(")", &RunStyle::default()));
            return;
        }
        "equation_bare" => fields::ref_field(bookmark, "??", false),
        // \r inserts the paragraph's (list) number
        "section" | "listitem" => fields::ref_field(bookmark, "??", true),
        _ => fields::ref_field(bookmark, "??", false),
    };
    for r in runs {
        p.append(r);
    }
}

fn rotation(image: Option<&Image>) -> Option<i64> {
    let angle = image?.angle.filter(|a| *a != 0.0)?;
    // OOXML rot is 1/60000 deg, clockwise; LaTeX angle is counter-clockwise
    Some(pystr::round_half_even((-angle).rem_euclid(360.0) * 60000.0) as i64)
}

fn src_rect(info: &images::ImageInfo, image: Option<&Image>) -> Option<Vec<(String, String)>> {
    // graphicx only crops the trimmed region when `clip` is given
    let image = image?;
    let trim = image.trim.as_ref().filter(|t| !t.is_empty())?;
    if !image.clip || trim.len() != 4 {
        return None;
    }
    let or1 = |v: i64| if v == 0 { 1.0 } else { v as f64 };
    let nat_cx = or1(info.width_px * images::EMU_PER_PX);
    let nat_cy = or1(info.height_px * images::EMU_PER_PX);
    let (left, bottom, right, top) = (trim[0], trim[1], trim[2], trim[3]); // l b r t
    let pct = |v: f64, n: f64| ((v / n * 100000.0) as i64).to_string();
    Some(vec![
        ("l".into(), pct(left, nat_cx)),
        ("t".into(), pct(top, nat_cy)),
        ("r".into(), pct(right, nat_cx)),
        ("b".into(), pct(bottom, nat_cy)),
    ])
}

#[allow(clippy::too_many_arguments)]
fn drawing(
    rel_id: &str,
    cx: i64,
    cy: i64,
    n: usize,
    name: &str,
    rot: Option<i64>,
    src_rect: Option<Vec<(String, String)>>,
    alt: &str,
) -> Element {
    let mut d = el("w:drawing", &[]);
    let inline = sub(
        &mut d,
        "wp:inline",
        &[
            ("distT", "0"),
            ("distB", "0"),
            ("distL", "0"),
            ("distR", "0"),
        ],
    );
    sub(
        inline,
        "wp:extent",
        &[("cx", &cx.to_string()), ("cy", &cy.to_string())],
    );
    sub(
        inline,
        "wp:docPr",
        &[
            ("id", &n.to_string()),
            ("name", &format!("Picture {n}")),
            ("descr", alt),
        ],
    );
    let frame = sub(inline, "wp:cNvGraphicFramePr", &[]);
    sub(frame, "a:graphicFrameLocks", &[("noChangeAspect", "1")]);
    let graphic = sub(inline, "a:graphic", &[]);
    let gdata = sub(graphic, "a:graphicData", &[("uri", PIC_URI)]);
    let pic = sub(gdata, "pic:pic", &[]);
    {
        let nv = sub(pic, "pic:nvPicPr", &[]);
        sub(
            nv,
            "pic:cNvPr",
            &[("id", "0"), ("name", name), ("descr", alt)],
        );
        sub(nv, "pic:cNvPicPr", &[]);
    }
    {
        let blipfill = sub(pic, "pic:blipFill", &[]);
        sub(blipfill, "a:blip", &[("r:embed", rel_id)]);
        if let Some(sr) = &src_rect {
            sub(blipfill, "a:srcRect", &attrs(sr));
        }
        let stretch = sub(blipfill, "a:stretch", &[]);
        sub(stretch, "a:fillRect", &[]);
    }
    let sppr = sub(pic, "pic:spPr", &[]);
    {
        let rot_s = rot.filter(|r| *r != 0).map(|r| r.to_string());
        let xattrs: Vec<(&str, &str)> = match &rot_s {
            Some(r) => vec![("rot", r.as_str())],
            None => vec![],
        };
        let xfrm = sub(sppr, "a:xfrm", &xattrs);
        sub(xfrm, "a:off", &[("x", "0"), ("y", "0")]);
        sub(
            xfrm,
            "a:ext",
            &[("cx", &cx.to_string()), ("cy", &cy.to_string())],
        );
    }
    let geom = sub(sppr, "a:prstGeom", &[("prst", "rect")]);
    sub(geom, "a:avLst", &[]);
    d
}

/// Apply `w:color`/`w:sz` to every math run (`m:r`) of an OMML tree: the
/// `w:rPr` goes after any `m:rPr`, before the run content.
fn style_math_runs(omath: &mut Element, color: Option<&str>, size: Option<i64>) {
    let (m_r, m_rpr) = (qn("m:r"), qn("m:rPr"));
    omath.for_each_mut(&mut |mr| {
        if !mr.is(&m_r) {
            return;
        }
        let mut wrpr = el("w:rPr", &[]);
        if let Some(c) = color.filter(|c| !c.is_empty()) {
            sub(&mut wrpr, "w:color", &[("w:val", c)]);
        }
        if let Some(s) = size.filter(|s| *s != 0) {
            sub(&mut wrpr, "w:sz", &[("w:val", &s.to_string())]);
            sub(&mut wrpr, "w:szCs", &[("w:val", &s.to_string())]);
        }
        match mr.children.iter().position(|c| c.is(&m_rpr)) {
            Some(i) => mr.insert(i + 1, wrpr),
            None => mr.insert(0, wrpr),
        }
    });
}

/// Internal listing tokens keep static tcolorbox presentation options next
/// to their source-order code blocks; no program text is parsed as markup.
fn code_raster_listing_options(source: &str) -> Vec<HashMap<String, String>> {
    let listing = tex2word_ir::re::Regex::new(
        r"\\twinputlisting(?![A-Za-z@])\s*(?:\[(?P<options>[^\]]*)\])?",
    );
    listing
        .find_iter(source)
        .iter()
        .map(|found| {
            let mut options = HashMap::new();
            let source = found.name("options").unwrap_or("");
            let mut depth = 0i64;
            let mut start = 0;
            for (offset, c) in source
                .char_indices()
                .chain(std::iter::once((source.len(), ',')))
            {
                match c {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    ',' if depth == 0 => {
                        if let Some((key, value)) = source[start..offset].split_once('=') {
                            options.insert(key.trim().to_string(), value.trim().to_string());
                        }
                        start = offset + 1;
                    }
                    _ => {}
                }
            }
            options
        })
        .collect()
}

fn code_panel_size(value: &str) -> Option<(i64, i64)> {
    let size = tex2word_ir::re::Regex::new(
        r"\\fontsize\s*\{\s*(?P<size>[0-9]+(?:\.[0-9]+)?)\s*\}\s*\{\s*(?P<leading>[0-9]+(?:\.[0-9]+)?)\s*\}",
    );
    let found = size.search(value)?;
    let points = found.name("size")?.parse::<f64>().ok()?;
    let leading = found.name("leading")?.parse::<f64>().ok()?;
    if !(0.5..=72.0).contains(&points) || !(0.5..=144.0).contains(&leading) {
        return None;
    }
    Some((
        (points * 2.0).round() as i64,
        (leading * 20.0).round() as i64,
    ))
}

fn code_panel_uses_newtxtt_metrics(options: &HashMap<String, String>) -> bool {
    options
        .get("fontupper")
        .and_then(|value| code_panel_size(value))
        .is_some()
        && options
            .get("fontfamily")
            .is_some_and(|family| family.trim().trim_matches(['{', '}']).trim() == "newtxtt")
}

/// newtxtt has a 0.525-em advance, while Courier New has a 0.6-em
/// advance. Converting TeX points to Word points gives 87.17%; OOXML's
/// integer-percent text scale is 87%. This preserves the declared font
/// size/leading and avoids an unavailable Consolas silently becoming a
/// proportional face. It is a metric fallback, not an identical font.
fn apply_newtxtt_metric_fallback(properties: &mut Element) {
    properties
        .children
        .retain(|child| !child.is(&qn("w:rFonts")) && !child.is(&qn("w:w")));
    sub(
        properties,
        "w:rFonts",
        &[
            ("w:ascii", "Courier New"),
            ("w:hAnsi", "Courier New"),
            ("w:eastAsia", "Courier New"),
            ("w:cs", "Courier New"),
            ("w:hint", "default"),
        ],
    );
    sub(properties, "w:w", &[("w:val", "87")]);
}

fn style_code_panel(cell: &mut Element, options: &HashMap<String, String>) {
    let code_size = options
        .get("fontupper")
        .and_then(|value| code_panel_size(value));
    let title_size = options
        .get("fonttitle")
        .and_then(|value| code_panel_size(value));
    let newtxtt_metrics = code_panel_uses_newtxtt_metrics(options);
    let highlighted: Vec<_> = options
        .get("highlightlines")
        .into_iter()
        .flat_map(|value| {
            value
                .trim()
                .trim_matches(['{', '}'])
                .split(',')
                .filter_map(|n| n.trim().parse::<usize>().ok())
        })
        .collect();
    let mut line_number = 0;
    for paragraph in &mut cell.children {
        if !paragraph.is(&qn("w:p")) {
            continue;
        }
        let code = paragraph
            .find_path(&[&qn("w:pPr"), &qn("w:pStyle")])
            .is_some_and(|style| style.get(&qn("w:val")) == Some("SourceCode"));
        if let Some((size, leading)) = if code { code_size } else { title_size } {
            let ppr = get_ppr(paragraph);
            ppr.children.retain(|child| !child.is(&qn("w:spacing")));
            sub(
                ppr,
                "w:spacing",
                &[
                    ("w:before", "0"),
                    ("w:after", "0"),
                    ("w:line", &leading.to_string()),
                    ("w:lineRule", "atLeast"),
                ],
            );
            if ppr.find(&qn("w:rPr")).is_none() {
                ppr.append(el("w:rPr", &[]));
            }
            let mark = ppr.find_mut(&qn("w:rPr")).unwrap();
            mark.children
                .retain(|child| !child.is(&qn("w:sz")) && !child.is(&qn("w:szCs")));
            sub(mark, "w:sz", &[("w:val", &size.to_string())]);
            sub(mark, "w:szCs", &[("w:val", &size.to_string())]);
            if code && newtxtt_metrics {
                apply_newtxtt_metric_fallback(mark);
            }
            paragraph.for_each_mut(&mut |run| {
                if run.is(&qn("w:r")) {
                    if run.find(&qn("w:rPr")).is_none() {
                        run.insert(0, el("w:rPr", &[]));
                    }
                    let rpr = run.find_mut(&qn("w:rPr")).unwrap();
                    rpr.children
                        .retain(|child| !child.is(&qn("w:sz")) && !child.is(&qn("w:szCs")));
                    sub(rpr, "w:sz", &[("w:val", &size.to_string())]);
                    sub(rpr, "w:szCs", &[("w:val", &size.to_string())]);
                    if code && newtxtt_metrics {
                        apply_newtxtt_metric_fallback(rpr);
                    }
                }
            });
        }
        if code {
            line_number += 1;
            if highlighted.contains(&line_number) {
                sub(
                    get_ppr(paragraph),
                    "w:shd",
                    &[("w:val", "clear"), ("w:fill", "FFFF00")],
                );
            }
        }
    }
    if options
        .get("title position")
        .is_some_and(|position| position.trim().trim_matches(['{', '}']).trim() == "bottom")
    {
        if let Some(index) = cell.children.iter().position(|paragraph| {
            paragraph
                .find_path(&[&qn("w:pPr"), &qn("w:pStyle")])
                .is_some_and(|style| style.get(&qn("w:val")) == Some("Caption"))
        }) {
            let title = cell.children.remove(index);
            cell.append(title);
        }
    }
}

#[cfg(test)]
mod code_raster_tests {
    use super::*;
    use tex2word_ooxml::parse::fromstring;

    fn code(text: &str) -> Block {
        Block::CodeBlock(CodeBlock {
            text: text.into(),
            ..CodeBlock::default()
        })
    }

    fn render(source: &str, blocks: Vec<Block>) -> Element {
        let doc = Document {
            blocks: vec![Block::Figure(Figure {
                source: source.into(),
                blocks,
                caption: Some(vec![Inline::Text(Text {
                    value: "Code comparison".into(),
                })]),
                ..Figure::default()
            })],
            ..Document::default()
        };
        let original = doc.clone();
        let mut report = ConversionReport::default();
        let xml = DocumentWriter::new(&mut report, WriterOptions::default())
            .build(&doc)
            .unwrap();
        assert_eq!(doc, original, "layout must not alter recoverable source IR");
        fromstring(&xml).unwrap()
    }

    #[test]
    fn explicit_code_raster_preserves_native_lines_in_row_major_cells() {
        let root = render(
            r"\begin{figure}\begin{tcbraster}[raster columns=2,raster equal height=rows]\end{tcbraster}\end{figure}",
            vec![
                code("one\n  indented"),
                code("two"),
                code("three"),
                code("four"),
            ],
        );
        let tables = root.iter(Some(&qn("w:tbl")));
        assert_eq!(
            tables.len(),
            1,
            "an explicit raster must remain side by side"
        );
        let table = tables[0];
        let rows = table.findall(&qn("w:tr"));
        assert_eq!(rows.len(), 2);
        for (index, row) in rows.iter().enumerate() {
            assert!(row
                .find_path(&[&qn("w:trPr"), &qn("w:cantSplit")])
                .is_some());
            for paragraph in row.iter(Some(&qn("w:p"))) {
                assert_eq!(
                    paragraph
                        .find_path(&[&qn("w:pPr"), &qn("w:keepNext")])
                        .is_some(),
                    index == 0
                );
            }
        }
        let cells: Vec<_> = rows
            .iter()
            .flat_map(|row| row.findall(&qn("w:tc")))
            .collect();
        assert_eq!(cells.len(), 4);
        let texts: Vec<Vec<String>> = cells
            .iter()
            .map(|cell| {
                cell.findall(&qn("w:p"))
                    .iter()
                    .map(|p| {
                        p.iter(Some(&qn("w:t")))
                            .iter()
                            .filter_map(|t| t.text.as_deref())
                            .collect::<String>()
                    })
                    .collect()
            })
            .collect();
        assert_eq!(
            texts,
            vec![
                vec!["one", "  indented"],
                vec!["two"],
                vec!["three"],
                vec!["four"]
            ]
        );
        let grid = table.find(&qn("w:tblGrid")).unwrap();
        let widths: Vec<_> = grid
            .findall(&qn("w:gridCol"))
            .iter()
            .map(|c| c.get(&qn("w:w")).unwrap().parse::<i64>().unwrap())
            .collect();
        assert_eq!(widths.iter().sum::<i64>(), 9360);
        assert_eq!(
            table
                .find_path(&[&qn("w:tblPr"), &qn("w:tblLayout")])
                .unwrap()
                .get(&qn("w:type")),
            Some("fixed")
        );
        let sdt = root.iter(Some(&qn("w:sdtContent")))[0];
        assert!(
            sdt.children.last().unwrap().is(&qn("w:p")),
            "the figure caption follows the raster"
        );
    }

    #[test]
    fn an_incomplete_code_raster_row_ends_in_a_valid_empty_cell() {
        let root = render(
            r"\begin{tcbraster}[raster columns = {2}]\end{tcbraster}",
            vec![code("one"), code("two"), code("three")],
        );
        let rows = root.iter(Some(&qn("w:tr")));
        assert_eq!(rows.len(), 2);
        let cells = rows[1].findall(&qn("w:tc"));
        assert_eq!(cells.len(), 2);
        assert_eq!(cells[1].findall(&qn("w:p")).len(), 1);
        assert!(cells[1].iter(Some(&qn("w:t"))).is_empty());
    }

    #[test]
    fn code_without_an_explicit_supported_raster_stays_in_source_order() {
        for source in [
            "",
            r"\begin{tcbraster}[raster columns=invalid]\end{tcbraster}",
            r"\begin{tcbraster}[raster columns=0]\end{tcbraster}",
            r"\begin{tcbraster}[raster columns=2]\begin{tcbraster}[raster columns=2]\end{tcbraster}\end{tcbraster}",
        ] {
            let root = render(source, vec![code("one"), code("two")]);
            assert!(root.iter(Some(&qn("w:tbl"))).is_empty(), "{source}");
        }
        let root = render(
            r"\begin{tcbraster}[raster columns=2]\end{tcbraster}",
            vec![
                code("one"),
                Block::Paragraph(Paragraph {
                    inlines: vec![Inline::Text(Text {
                        value: "explanation".into(),
                    })],
                    ..Paragraph::default()
                }),
            ],
        );
        assert!(
            root.iter(Some(&qn("w:tbl"))).is_empty(),
            "mixed contents cannot be safely grouped by the flattened IR"
        );
    }

    #[test]
    fn raster_listing_typography_is_local_and_preserves_every_literal_line() {
        let root = render(
            r"\begin{tcbraster}[raster columns=2]\twinputlisting[fontupper={\fontsize{6}{7}},fonttitle={\fontsize{7}{8}},highlightlines={2}]{Panel A}{1}\twinputlisting[fontupper={\fontsize{8}{10}}]{Panel B}{2}\end{tcbraster}",
            vec![
                Block::CodeBlock(CodeBlock {
                    text: "one\n  two".into(),
                    caption: Some(vec![Inline::Text(Text {
                        value: "Panel A".into(),
                    })]),
                    caption_numbered: false,
                    ..CodeBlock::default()
                }),
                code("three"),
            ],
        );
        let cells = root.iter(Some(&qn("w:tc")));
        let paragraphs = cells[0].findall(&qn("w:p"));
        assert_eq!(
            paragraphs[0]
                .find_path(&[&qn("w:r"), &qn("w:rPr"), &qn("w:sz")])
                .unwrap()
                .get(&qn("w:val")),
            Some("14")
        );
        for paragraph in &paragraphs[1..] {
            assert_eq!(
                paragraph
                    .find_path(&[&qn("w:r"), &qn("w:rPr"), &qn("w:sz")])
                    .unwrap()
                    .get(&qn("w:val")),
                Some("12")
            );
            assert_eq!(
                paragraph
                    .find_path(&[&qn("w:pPr"), &qn("w:spacing")])
                    .unwrap()
                    .get(&qn("w:line")),
                Some("140")
            );
        }
        assert!(paragraphs[1]
            .find_path(&[&qn("w:pPr"), &qn("w:shd")])
            .is_none());
        assert_eq!(
            paragraphs[2]
                .find_path(&[&qn("w:pPr"), &qn("w:shd")])
                .unwrap()
                .get(&qn("w:fill")),
            Some("FFFF00")
        );
        assert_eq!(
            cells[1]
                .find_path(&[&qn("w:p"), &qn("w:r"), &qn("w:rPr"), &qn("w:sz")])
                .unwrap()
                .get(&qn("w:val")),
            Some("16")
        );
        let text: Vec<_> = root
            .iter(Some(&qn("w:t")))
            .into_iter()
            .filter_map(|t| t.text.as_deref())
            .collect();
        assert!(text.contains(&"  two"));
    }

    #[test]
    fn source_newtxtt_metrics_map_only_explicitly_sized_code_runs() {
        for (options, mapped) in [
            (r"fontfamily={newtxtt},fontupper={\fontsize{6}{7}}", true),
            (r"fontfamily={newtxtt}", false),
            (r"fontupper={\fontsize{6}{7}}", false),
            (r"fontfamily={other},fontupper={\fontsize{6}{7}}", false),
            (r"fontfamily={newtxtt},fontupper={unknown}", false),
        ] {
            let source = format!(
                r"\begin{{tcbraster}}[raster columns=2]\twinputlisting[{options},fonttitle={{\fontsize{{7}}{{8}}}}]{{Title}}{{1}}\twinputlisting{{Other}}{{2}}\end{{tcbraster}}"
            );
            let root = render(
                &source,
                vec![
                    Block::CodeBlock(CodeBlock {
                        text: "literal code\n  indented".into(),
                        caption: Some(vec![Inline::Text(Text {
                            value: "Title".into(),
                        })]),
                        caption_numbered: false,
                        ..CodeBlock::default()
                    }),
                    code("other"),
                ],
            );
            let cells = root.iter(Some(&qn("w:tc")));
            let paragraphs = cells[0].findall(&qn("w:p"));
            assert!(
                paragraphs[0].iter(Some(&qn("w:w"))).is_empty(),
                "titles retain their own face: {options}"
            );
            for paragraph in &paragraphs[1..] {
                let fonts = paragraph.find_path(&[&qn("w:r"), &qn("w:rPr"), &qn("w:rFonts")]);
                assert_eq!(fonts.is_some(), mapped, "{options}");
                if let Some(fonts) = fonts {
                    for slot in ["w:ascii", "w:hAnsi", "w:eastAsia", "w:cs"] {
                        assert_eq!(fonts.get(&qn(slot)), Some("Courier New"));
                    }
                    assert_eq!(fonts.get(&qn("w:hint")), Some("default"));
                    assert_eq!(
                        paragraph
                            .find_path(&[&qn("w:r"), &qn("w:rPr"), &qn("w:w")])
                            .unwrap()
                            .get(&qn("w:val")),
                        Some("87")
                    );
                    assert_eq!(
                        paragraph
                            .find_path(&[&qn("w:r"), &qn("w:rPr"), &qn("w:sz")])
                            .unwrap()
                            .get(&qn("w:val")),
                        Some("12")
                    );
                    assert_eq!(
                        paragraph
                            .find_path(&[&qn("w:pPr"), &qn("w:spacing")])
                            .unwrap()
                            .get(&qn("w:line")),
                        Some("140")
                    );
                }
            }
            assert!(
                cells[1].iter(Some(&qn("w:rFonts"))).is_empty(),
                "mapping does not leak to adjacent code"
            );
        }
    }

    #[test]
    fn a_bottom_title_styles_nested_hyperlinks_without_changing_their_targets() {
        let root = render(
            r"\begin{tcbraster}[raster columns=2]\twinputlisting[fonttitle={\fontsize{7}{8}},title position={bottom}]{Panel}{1}\twinputlisting{Other}{2}\end{tcbraster}",
            vec![
                Block::CodeBlock(CodeBlock {
                    text: "literal code".into(),
                    caption: Some(vec![Inline::Link(Link {
                        url: "https://example.test/panel".into(),
                        inlines: vec![Inline::Emphasis(Emphasis {
                            kind: "smallcaps".into(),
                            inlines: vec![Inline::Text(Text {
                                value: "Panel".into(),
                            })],
                        })],
                        ..Link::default()
                    })]),
                    caption_numbered: false,
                    ..CodeBlock::default()
                }),
                code("other code"),
            ],
        );
        let cells = root.iter(Some(&qn("w:tc")));
        let paragraphs = cells[0].findall(&qn("w:p"));
        assert_eq!(paragraphs[0].itertext(), "literal code");
        let title_text: String = paragraphs[1]
            .iter(Some(&qn("w:t")))
            .iter()
            .filter_map(|t| t.text.as_deref())
            .collect();
        assert_eq!(title_text, "Panel");
        assert!(paragraphs[1]
            .iter(Some(&qn("w:instrText")))
            .iter()
            .any(|instruction| {
                instruction
                    .text
                    .as_deref()
                    .is_some_and(|code| code.contains("https://example.test/panel"))
            }));
        let runs = paragraphs[1].iter(Some(&qn("w:r")));
        assert!(!runs.is_empty());
        for run in runs {
            assert_eq!(
                run.find_path(&[&qn("w:rPr"), &qn("w:sz")])
                    .unwrap()
                    .get(&qn("w:val")),
                Some("14")
            );
            if !run.findall(&qn("w:t")).is_empty() {
                assert!(run.find_path(&[&qn("w:rPr"), &qn("w:smallCaps")]).is_some());
            }
        }
        // Word also allows actual nested w:hyperlink runs, unlike the
        // HYPERLINK fields emitted above; apply the same local typography.
        let mut cell = el("w:tc", &[]);
        let mut caption = styled_paragraph("Caption");
        let link = sub(&mut caption, "w:hyperlink", &[("r:id", "rIdLink")]);
        link.append(run(
            "Nested title",
            &RunStyle::default().with_flag("smallcaps"),
        ));
        cell.append(caption);
        style_code_panel(
            &mut cell,
            &HashMap::from([("fonttitle".into(), r"\fontsize{7}{8}".into())]),
        );
        let link = cell.iter(Some(&qn("w:hyperlink")))[0];
        assert_eq!(link.get(&qn("r:id")), Some("rIdLink"));
        assert_eq!(
            link.find_path(&[&qn("w:r"), &qn("w:rPr"), &qn("w:sz")])
                .unwrap()
                .get(&qn("w:val")),
            Some("14")
        );
    }
}

#[cfg(test)]
mod source_paragraph_tests {
    use super::*;
    use tex2word_ir::TableRow;
    use tex2word_ooxml::parse::fromstring;

    fn prose(text: &str, align: Option<&str>) -> Block {
        Block::Paragraph(Paragraph {
            inlines: vec![Inline::Text(Text { value: text.into() })],
            align: align.map(str::to_string),
            ..Default::default()
        })
    }

    fn heading(level: i64) -> Block {
        Block::Heading(Heading {
            level,
            inlines: vec![Inline::Text(Text {
                value: "Compiler Diagnostics".into(),
            })],
            numbered: false,
            label: Some("sec:diagnostics".into()),
            ..Heading::default()
        })
    }

    fn build(blocks: Vec<Block>, opts: WriterOptions) -> (Document, Vec<u8>) {
        let doc = Document {
            blocks,
            ..Document::default()
        };
        let mut report = ConversionReport::default();
        let bytes = DocumentWriter::new(&mut report, opts).build(&doc).unwrap();
        (doc, bytes)
    }

    #[test]
    fn configured_run_in_heading_uses_a_style_separator_and_preserves_structure() {
        let blocks = vec![
            heading(4),
            prose("The diagnostics-based scoring function.", None),
        ];
        let original = blocks.clone();
        let (doc, bytes) = build(
            blocks,
            WriterOptions {
                run_in_heading_levels: vec![4],
                ..WriterOptions::default()
            },
        );
        assert_eq!(doc.blocks, original, "layout must not mutate the source IR");
        let tree = fromstring(&bytes).unwrap();
        let paragraphs = tree.find(&qn("w:body")).unwrap().findall(&qn("w:p"));
        assert_eq!(
            paragraphs.len(),
            2,
            "keep the heading/prose round-trip boundary"
        );
        let heading = paragraphs[0];
        assert!(heading
            .find_path(&[&qn("w:pPr"), &qn("w:rPr"), &qn("w:specVanish")])
            .is_some());
        assert!(heading
            .find_path(&[&qn("w:pPr"), &qn("w:rPr"), &qn("w:vanish")])
            .is_some());
        assert_eq!(
            heading
                .find_path(&[&qn("w:pPr"), &qn("w:pStyle")])
                .unwrap()
                .get(&qn("w:val")),
            Some("Heading4")
        );
        assert!(heading.find(&qn("w:bookmarkStart")).is_some());
        assert!(heading.find(&qn("w:bookmarkEnd")).is_some());
        assert_eq!(
            paragraphs[1].children[1]
                .find_path(&[&qn("w:sdtContent"), &qn("w:r"), &qn("w:t")])
                .unwrap()
                .text
                .as_deref(),
            Some("\u{2003}")
        );
        assert!(paragraphs[1]
            .find_path(&[&qn("w:pPr"), &qn("w:rPr")])
            .is_none());
    }

    #[test]
    fn run_in_heading_only_joins_an_immediately_following_plain_paragraph() {
        for next in [
            Block::MathBlock(MathBlock::default()),
            Block::Table(Table::default()),
        ] {
            let (_, bytes) = build(
                vec![heading(4), next, prose("Later prose.", None)],
                WriterOptions {
                    run_in_heading_levels: vec![4],
                    ..WriterOptions::default()
                },
            );
            let tree = fromstring(&bytes).unwrap();
            let body = tree.find(&qn("w:body")).unwrap();
            let h = body.find(&qn("w:p")).unwrap();
            assert!(h
                .find_path(&[&qn("w:pPr"), &qn("w:rPr"), &qn("w:specVanish")])
                .is_none());
        }
        let (_, bytes) = build(
            vec![heading(3), prose("Separate subsection prose.", None)],
            WriterOptions {
                run_in_heading_levels: vec![4],
                ..WriterOptions::default()
            },
        );
        let tree = fromstring(&bytes).unwrap();
        assert!(tree.iter(Some(&qn("w:specVanish"))).is_empty());
    }

    #[test]
    fn source_body_alignment_is_scoped_and_explicit_alignment_wins() {
        let table = Table {
            rows: vec![TableRow {
                cells: vec![TableCell {
                    blocks: vec![prose("A table cell.", None)],
                    align: "left".into(),
                    ..TableCell::default()
                }],
                ..TableRow::default()
            }],
            ..Table::default()
        };
        let (_, bytes) = build(
            vec![
                prose("Source body.", None),
                prose("Explicitly left.", Some("left")),
                prose("Explicitly centered.", Some("center")),
                Block::Table(table),
            ],
            WriterOptions {
                body_alignment: Some("justify".into()),
                ..WriterOptions::default()
            },
        );
        let tree = fromstring(&bytes).unwrap();
        let body = tree.find(&qn("w:body")).unwrap();
        let paragraphs = body.findall(&qn("w:p"));
        assert_eq!(
            paragraphs[0]
                .find_path(&[&qn("w:pPr"), &qn("w:jc")])
                .unwrap()
                .get(&qn("w:val")),
            Some("both")
        );
        assert!(paragraphs[1]
            .find_path(&[&qn("w:pPr"), &qn("w:jc")])
            .is_none());
        assert_eq!(
            paragraphs[2]
                .find_path(&[&qn("w:pPr"), &qn("w:jc")])
                .unwrap()
                .get(&qn("w:val")),
            Some("center")
        );
        let table = body.find(&qn("w:tbl")).unwrap();
        assert!(table.iter(Some(&qn("w:jc"))).is_empty());
    }

    #[test]
    fn empty_source_paragraph_options_preserve_existing_output() {
        let blocks = vec![
            heading(4),
            prose("The diagnostics-based scoring function.", None),
        ];
        let (_, bytes) = build(blocks.clone(), WriterOptions::default());
        let (_, explicit_defaults) = build(
            blocks,
            WriterOptions {
                run_in_heading_levels: Vec::new(),
                body_alignment: None,
                ..WriterOptions::default()
            },
        );
        assert_eq!(bytes, explicit_defaults);
        let tree = fromstring(&bytes).unwrap();
        assert!(tree.iter(Some(&qn("w:specVanish"))).is_empty());
        assert!(tree.iter(Some(&qn("w:jc"))).is_empty());
    }
}

#[cfg(test)]
mod table_image_tests {
    use super::*;
    use tex2word_ir::TableRow;
    use tex2word_ooxml::parse::fromstring;

    #[test]
    fn booktabs_tables_use_horizontal_rules_without_a_grid() {
        let table = Table {
            booktabs: true,
            rows: vec![
                TableRow {
                    cells: vec![TableCell::default(), TableCell::default()],
                    rule_above: true,
                    rule_below: true,
                    ..TableRow::default()
                },
                TableRow {
                    cells: vec![TableCell::default(), TableCell::default()],
                    rule_below: true,
                    ..TableRow::default()
                },
            ],
            ..Table::default()
        };
        let mut report = ConversionReport::default();
        let mut writer = DocumentWriter::new(&mut report, WriterOptions::default());
        let xml = writer
            .build(&Document {
                blocks: vec![Block::Table(table)],
                ..Document::default()
            })
            .unwrap();
        let tree = fromstring(&xml).unwrap();
        let table = tree.find_path(&[&qn("w:body"), &qn("w:tbl")]).unwrap();
        let table_borders = table
            .find_path(&[&qn("w:tblPr"), &qn("w:tblBorders")])
            .unwrap();
        for side in ["top", "bottom", "left", "right", "insideH", "insideV"] {
            assert_eq!(
                table_borders
                    .find(&qn(&format!("w:{side}")))
                    .unwrap()
                    .get(&qn("w:val")),
                Some("nil")
            );
        }
        let rows = table.findall(&qn("w:tr"));
        assert_eq!(rows.len(), 2);
        let first_cells = rows[0].findall(&qn("w:tc"));
        let second_cells = rows[1].findall(&qn("w:tc"));
        for cell in &first_cells {
            let borders = cell
                .find_path(&[&qn("w:tcPr"), &qn("w:tcBorders")])
                .unwrap();
            assert_eq!(
                borders.find(&qn("w:top")).unwrap().get(&qn("w:sz")),
                Some("8")
            );
            assert_eq!(
                borders.find(&qn("w:bottom")).unwrap().get(&qn("w:sz")),
                Some("6")
            );
        }
        for cell in &second_cells {
            let borders = cell
                .find_path(&[&qn("w:tcPr"), &qn("w:tcBorders")])
                .unwrap();
            assert!(borders.find(&qn("w:top")).is_none());
            assert_eq!(
                borders.find(&qn("w:bottom")).unwrap().get(&qn("w:sz")),
                Some("6")
            );
        }
    }

    #[test]
    fn automatic_columns_give_merged_headers_their_full_grid_width() {
        let table = Table {
            rows: vec![
                TableRow {
                    cells: vec![
                        TableCell::default(),
                        TableCell {
                            colspan: 7,
                            ..TableCell::default()
                        },
                        TableCell {
                            colspan: 7,
                            ..TableCell::default()
                        },
                    ],
                    ..TableRow::default()
                },
                TableRow {
                    cells: vec![TableCell::default(); 15],
                    ..TableRow::default()
                },
            ],
            // A fixed first column must keep its source width while the
            // unmeasured columns share the remaining text width.
            colwidths: vec![Some(635_000.0)],
            ..Table::default()
        };
        let mut report = ConversionReport::default();
        let mut writer = DocumentWriter::new(&mut report, WriterOptions::default());
        let page_width = writer.text_width_emu / 635;
        let mut body = el("w:body", &[]);
        writer.table(&table, &mut body);
        let table = &body.children[0];
        let grid = table.find(&qn("w:tblGrid")).unwrap();
        let widths: Vec<i64> = grid
            .children
            .iter()
            .map(|column| {
                column
                    .get(&qn("w:w"))
                    .expect("merged tables need an explicit width for every grid column")
                    .parse()
                    .unwrap()
            })
            .collect();
        assert_eq!(widths.len(), 15);
        assert_eq!(widths[0], 1000);
        assert_eq!(widths.iter().sum::<i64>(), page_width);
        for row in table.findall(&qn("w:tr")) {
            let mut column = 0;
            for cell in row.findall(&qn("w:tc")) {
                let properties = cell.find(&qn("w:tcPr")).unwrap();
                let span: usize = properties
                    .find(&qn("w:gridSpan"))
                    .map(|span| span.get(&qn("w:val")).unwrap().parse().unwrap())
                    .unwrap_or(1);
                let width: i64 = properties
                    .find(&qn("w:tcW"))
                    .expect("merged table cells need widths matching the shared grid")
                    .get(&qn("w:w"))
                    .unwrap()
                    .parse()
                    .unwrap();
                assert_eq!(width, widths[column..column + span].iter().sum::<i64>());
                column += span;
            }
        }
        let margins = table
            .find(&qn("w:tblPr"))
            .unwrap()
            .find(&qn("w:tblCellMar"))
            .expect("narrow columns need explicit margins to preserve content space");
        for side in ["w:left", "w:right"] {
            let margin: i64 = margins
                .find(&qn(side))
                .unwrap()
                .get(&qn("w:w"))
                .unwrap()
                .parse()
                .unwrap();
            assert!(margin * 20 <= *widths.iter().min().unwrap());
        }
    }

    #[test]
    fn cell_images_fit_their_own_content_width_and_restore_page_width() {
        let path = std::env::temp_dir().join(format!("tex2word-cell-{}.png", std::process::id()));
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&1000_u32.to_be_bytes());
        png.extend_from_slice(&500_u32.to_be_bytes());
        std::fs::write(&path, png).unwrap();
        let image = Image {
            path: path.to_string_lossy().into_owned(),
            rel_width: Some(0.5),
            ..Image::default()
        };
        let table = Table {
            rows: vec![TableRow {
                cells: vec![
                    TableCell {
                        blocks: vec![Block::Paragraph(Paragraph {
                            inlines: vec![Inline::Image(image.clone())],
                            ..Paragraph::default()
                        })],
                        ..TableCell::default()
                    },
                    TableCell {
                        blocks: vec![Block::Figure(Figure {
                            image: Some(Image {
                                rel_width: None,
                                width: Some(9_000_000.0),
                                ..image
                            }),
                            ..Figure::default()
                        })],
                        ..TableCell::default()
                    },
                ],
                ..TableRow::default()
            }],
            ..Table::default()
        };
        let mut report = ConversionReport::default();
        let mut writer = DocumentWriter::new(&mut report, WriterOptions::default());
        let page_width = writer.text_width_emu;
        let xml = writer
            .build(&Document {
                blocks: vec![Block::Table(table)],
                ..Document::default()
            })
            .unwrap();
        assert_eq!(writer.text_width_emu, page_width);
        let tree = fromstring(&xml).unwrap();
        let extents = tree.iter(Some(&qn("wp:extent")));
        assert_eq!(extents.len(), 2);
        let widths: Vec<i64> = extents
            .iter()
            .map(|e| e.get("cx").unwrap().parse().unwrap())
            .collect();
        let cell_content = page_width / 2 - 216 * 635;
        assert!(widths[0] <= cell_content / 2 + 635, "{widths:?}");
        assert!(widths[1] <= cell_content, "{widths:?}");
        for extent in extents {
            let width: i64 = extent.get("cx").unwrap().parse().unwrap();
            let height: i64 = extent.get("cy").unwrap().parse().unwrap();
            assert!((width - height * 2).abs() <= 2);
        }
        std::fs::remove_file(path).unwrap();
    }
}
