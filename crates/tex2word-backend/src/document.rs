//! IR -> `word/document.xml` (port of `backend/document.py`).
//!
//! Walks the IR and emits OOXML, dropping to raw math (OMML) and field
//! plumbing as needed. Math goes through the cascade; on failure it degrades
//! to a raw text run recorded in the report -- never an abort.

mod class_pages;
mod code_raster;
mod figures;
mod headings;
mod pagination;
mod tables;

#[cfg(test)]
mod source_paragraph_tests;
#[cfg(test)]
mod table_image_tests;

use pagination::{
    empty_metadata_control, first_content_paragraph, first_content_paragraph_with_geometry_owner,
    has_rendered_content, page_break_marker, resolve_page_break_markers, set_first_section_start,
    suppress_page_heading_before_spacing,
};
use std::collections::HashMap;

use tex2word_ir::crossref::sanitize_bookmark;
use tex2word_ir::walk::{self, NodeRef};
use tex2word_ir::{
    AbstractSection, Algorithm, Bibliography, Block, CSLItem, Cite, CodeBlock, Comment,
    ConversionReport, Dict, Document, DocumentMeta, Emphasis, Endnote, EquationGroup, Footnote,
    Inline, ItemList, LayoutRegion, Link, ListItem, Math, MathBlock, Paragraph, Quote, Ref, Table,
    TableOfContents, Text, Theorem,
};
use tex2word_math::cascade::{ImageMathRenderer, MathCascade, MathResult};
use tex2word_math::SymbolStyleContext;
use tex2word_ooxml::symbol_font::{is_symbol_glyph, SYMBOL_FONT};
use tex2word_ooxml::xml::{el, preserve_space, qn, serialize, sub, text_el, Element, XmlError};

use crate::package::{ListNumbering, FIRST_LIST_NUM_ID};
use crate::{fields, zotero};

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

pub use tex2word_ooxml::native_controls::{
    ABSTRACT_SECTION_SDT_PREFIX, ABSTRACT_SECTION_TITLE_SDT_TAG, BIB_SDT_TAG,
    CLASS_PAGE_PARAGRAPH_SDT_PREFIX, CLASS_PAGE_SDT_PREFIX, CLASS_PAGE_TITLE_SDT_TAG, FIG_SDT_TAG,
    FIG_SPANNING_SDT_TAG, PAGE_BREAK_SDT_PREFIX, SOURCE_HEADING_SDT_PREFIX, SOURCE_TOC_SDT_PREFIX,
    TOP_TABLE_SDT_PREFIX, WIDETEXT_SDT_TAG,
};
pub const EQUATION_GROUP_SDT_TAG: &str = "tex2word:equation-group";
pub use tex2word_ooxml::column_state::{COLUMN_CHANGE_SDT_PREFIX, INITIAL_COLUMNS_SDT_PREFIX};
const SOURCE_HEADING_LAYOUT_SDT_PREFIX: &str = "tex2word:heading-layout:1:";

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
                if let Err(error) = tables::validate_merge_placeholders(table) {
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
        let mut flow_title_notes = false;
        let mut section_note_start = self.footnotes.len();
        let mut has_column_transition = false;
        for (cols, region) in regions {
            let is_title = matches!(&region, Region::Title);
            if let Some(p) = prev {
                if cols != p {
                    let has_notes = self.footnotes.len() > section_note_start;
                    section_note_start = self.footnotes.len();
                    if previous_was_title && p == 1 && cols > 1 {
                        flow_title_notes = has_notes;
                    }
                    // WPS moves the next section to a fresh page when a
                    // full-width title owns a page-bottom note. Keep real
                    // footnotes below their section text at width changes.
                    let mut section = self.sect_pr(Some(p), true);
                    if flow_title_notes && has_notes {
                        let mut notes = el("w:footnotePr", &[]);
                        sub(&mut notes, "w:pos", &[("w:val", "beneathText")]);
                        section.insert(self.header_footer_refs.len(), notes);
                    }
                    if previous_was_title
                        && body.children.last().is_some_and(|node| node.is(&qn("w:p")))
                    {
                        get_ppr(body.children.last_mut().unwrap()).append(section);
                    } else {
                        let mut brk = el("w:p", &[]);
                        sub(&mut brk, "w:pPr", &[]).append(section);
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
        body.append(empty_metadata_control(&format!(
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
                let marker = empty_metadata_control(&format!(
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
