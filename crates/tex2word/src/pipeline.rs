//! End-to-end orchestration: LaTeX source -> IR -> transforms -> `.docx`
//! (port of `pipeline.py`).

use std::fmt;
use std::io;

use tex2word_backend::document::{DocumentWriter, WriterOptions};
use tex2word_backend::package::DocxPackage;
use tex2word_backend::reference::{extract_reference, ReferenceParts};
use tex2word_backend::{runninghead, templates};
use tex2word_ir::crossref::resolve_crossrefs;
use tex2word_ir::{pyos, Block, ConversionReport, Document};
use tex2word_ooxml::xml::XmlError;

use crate::geometry;

/// A conversion failure (the exceptions the reference lets escape).
#[derive(Debug)]
pub enum Error {
    /// reading an `\input` file, bibliography, image, ...
    Io(io::Error),
    /// a string that isn't XML compatible reached the document
    Xml(XmlError),
    /// the optional TeX/PDF fixed-page adapter failed
    Fidelity(String),
    /// evaluated layout was invalid or belongs to different source files
    Layout(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Xml(e) => write!(f, "{e}"),
            Error::Fidelity(e) => write!(f, "{e}"),
            Error::Layout(e) => write!(f, "resolved layout: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

impl From<XmlError> for Error {
    fn from(e: XmlError) -> Self {
        Error::Xml(e)
    }
}

/// `convert_source` keyword arguments.
#[derive(Debug, Clone)]
pub struct ConvertOptions {
    /// persist the IR as a custom part for round-tripping
    pub embed_manifest: bool,
    /// number figures/tables/equations `N.M` per section
    pub number_by_section: bool,
    /// `static` (formatted text) or `zotero` (live CSL_CITATION fields)
    pub citation_mode: String,
    /// page columns; 1 auto-detects, >1 overrides
    pub columns: i64,
    /// `pure` or `latexml` (falls back to pure when unavailable)
    pub frontend: String,
    pub math_image_fallback: bool,
    /// Explicit bold-math convention: tex or iso.
    pub math_bold_style: Option<String>,
    /// Explicit sans-math convention: upright or italic.
    pub math_sans_style: Option<String>,
    pub csl: Option<String>,
    /// a Word `.docx` whose styles, theme and page geometry to adopt
    pub reference_doc: Option<String>,
    /// overrides the detected document language
    pub language: Option<String>,
    /// Explicit target Latin body font; overrides source/template defaults.
    pub main_font: Option<String>,
    /// Explicit target East-Asian body font.
    pub cjk_main_font: Option<String>,
    /// Explicit target East-Asian heading/title font.
    pub cjk_sans_font: Option<String>,
    /// Explicit target East-Asian code font.
    pub cjk_mono_font: Option<String>,
    /// Explicit target Latin code font.
    pub mono_font: Option<String>,
    /// source-bound evaluated TeX layout; supported by convert_file only
    pub resolved_layout: Option<String>,
    /// explicit column override, including a forced single column
    pub columns_override: Option<i64>,
}

impl Default for ConvertOptions {
    fn default() -> Self {
        ConvertOptions {
            embed_manifest: true,
            number_by_section: false,
            citation_mode: "static".into(),
            columns: 1,
            frontend: "pure".into(),
            math_image_fallback: false,
            math_bold_style: None,
            math_sans_style: None,
            csl: None,
            reference_doc: None,
            language: None,
            main_font: None,
            cjk_main_font: None,
            cjk_sans_font: None,
            cjk_mono_font: None,
            mono_font: None,
            resolved_layout: None,
            columns_override: None,
        }
    }
}

/// The IR, the report and the `.docx` bytes.
#[derive(Debug, Clone)]
pub struct ConversionResult {
    pub document: Document,
    pub report: ConversionReport,
    pub docx: Vec<u8>,
}

/// Resolve every `\graphicspath` declaration before backend image lookup.
/// Using the frontend resolver also includes paths introduced by flattened
/// input files and preserves absolute-path handling.
fn graphicspaths(source: &str, base_dir: &str) -> Vec<String> {
    tex2word_frontend::preprocess::graphicspath_dirs(source, base_dir)
}

const HF_HEADER: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header";
const HF_FOOTER: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer";

type Parts = Vec<(String, Vec<u8>)>;

/// `(sectPr refs, .xml parts, document rels, extra parts)` for headers and
/// footers.
type HeaderFooterWiring = (Vec<(String, String, String)>, Parts, Vec<String>, Parts);

fn put(parts: &mut Parts, key: String, value: Vec<u8>) {
    match parts.iter_mut().find(|(k, _)| *k == key) {
        Some(slot) => slot.1 = value,
        None => parts.push((key, value)),
    }
}

/// Convert a LaTeX string to a `.docx` + IR + report.
pub fn convert_source(
    source: &str,
    base_dir: &str,
    opts: &ConvertOptions,
) -> Result<ConversionResult, Error> {
    if opts.resolved_layout.is_some() {
        return Err(Error::Layout(
            "use convert_file to validate source-bound metadata".into(),
        ));
    }
    convert_source_with_layout(source, base_dir, opts, None)
}

/// Some tabular sources reserve one blank per *cell* rather than per column
/// under a multicolumn multirow. Only expand an unstyled blank when the two
/// rows have matching cells on both sides and just one possible owner. Never
/// move or discard a nonempty cell in a full-width row. The writer still
/// validates every rectangle, including hand-built and recovered IR.
fn expand_short_continuations(table: &mut tex2word_ir::Table, report: &mut ConversionReport) {
    for row in 1..table.rows.len() {
        let (before, after) = table.rows.split_at_mut(row);
        let previous = &before[row - 1].cells;
        let cells = &mut after[0].cells;
        if previous.len() != cells.len()
            || cells
                .iter()
                .any(|cell| cell.colspan != 1 || cell.rowspan != 1)
        {
            continue;
        }
        let mut spans = previous
            .iter()
            .enumerate()
            .filter(|(_, c)| c.rowspan > 1 || c.colspan > 1);
        let Some((index, owner)) = spans.next() else {
            continue;
        };
        if spans.next().is_some()
            || !(2..=63).contains(&owner.colspan)
            || owner.rowspan != 2
            || index + 1 == cells.len()
            || cells[index + 1].blocks.is_empty()
            || !(table.colspec.len()..=63).contains(&(cells.len() - 1 + owner.colspan as usize))
        {
            continue;
        }
        let placeholder = &mut cells[index];
        if !placeholder.blocks.is_empty()
            || placeholder.shade.is_some()
            || placeholder.border_bottom
            || placeholder.vertical_align.is_some()
        {
            continue;
        }
        let columns = cells.len() - 1 + owner.colspan as usize;
        cells[index].colspan = owner.colspan;
        // A short preamble otherwise produces an extra alignment tab on re-export.
        if columns > table.colspec.len() {
            table
                .colspec
                .resize(columns, previous.last().unwrap().align.clone());
            table.colwidths.resize(columns, None);
        }
        report.warn(
            "table-merge",
            format!(
                "expanded empty continuation at row {}, column {} to {} columns to retain the following cells",
                row + 1, index + 1, owner.colspan
            ),
        );
    }
}

fn convert_source_with_layout(
    source: &str,
    base_dir: &str,
    opts: &ConvertOptions,
    layout: Option<&crate::resolved_layout::ResolvedLayout>,
) -> Result<ConversionResult, Error> {
    if opts.columns_override.is_some_and(|n| !(1..=8).contains(&n)) {
        return Err(Error::Layout(
            "explicit columns must be between 1 and 8".into(),
        ));
    }
    let headings = layout.and_then(|layout| layout.headings.as_ref());
    let annotated = headings.map(|headings| headings.annotated(source));
    let (mut doc, mut report) = if opts.frontend == "latexml" {
        if headings.is_some() {
            return Err(Error::Layout(
                "source heading owners require the native frontend".into(),
            ));
        }
        tex2word_frontend::latexml::parse_document(source, base_dir)?
    } else if let Some(headings) = headings {
        tex2word_frontend::parser::parse_document_with_heading_owners(
            annotated.as_deref().unwrap(),
            base_dir,
            opts.csl.as_deref(),
            &headings.ids(),
        )?
    } else {
        tex2word_frontend::parser::parse_document(source, base_dir, opts.csl.as_deref())?
    };
    if opts.frontend != "latexml" {
        tex2word_ir::walk::tables_mut(&mut doc, |table| {
            expand_short_continuations(table, &mut report)
        });
    }
    let symbol_styles = crate::explicit_math_symbol_styles(opts, &mut report)?;
    // Visible writer output (including TOC titles) must see the same explicit
    // language as the package styles and round-trip manifest.
    if let Some(lang) = &opts.language {
        doc.meta.language = Some(lang.clone());
    }
    for (name, value) in [
        ("main-font", &opts.main_font),
        ("cjk-main-font", &opts.cjk_main_font),
        ("cjk-sans-font", &opts.cjk_sans_font),
        ("cjk-mono-font", &opts.cjk_mono_font),
        ("mono-font", &opts.mono_font),
    ] {
        if let Some(value) = value {
            if value.trim().is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("--{name} requires a nonempty font family"),
                )
                .into());
            }
            report.info("target-font", format!("explicit --{name}: {value}"));
        }
    }
    for (target, value) in [
        (&mut doc.meta.main_font, &opts.main_font),
        (&mut doc.meta.cjk_main_font, &opts.cjk_main_font),
        (&mut doc.meta.cjk_sans_font, &opts.cjk_sans_font),
        (&mut doc.meta.cjk_mono_font, &opts.cjk_mono_font),
    ] {
        if let Some(value) = value {
            *target = Some(value.clone());
        }
    }
    resolve_crossrefs(&mut doc, &mut report);
    if let Some(layout) = layout {
        report.info(
            "resolved-layout",
            format!(
                "used validated TeX layout; engine={}; capture={}; inputs={}; sidecar_sha256={}",
                layout.engine, layout.capture, layout.input_count, layout.sidecar_sha256
            ),
        );
        report.warn("resolved-layout", "body layout is a captured snapshot; later layout changes and TeX font-family mapping are not preserved");
        if layout.has_layout_variations {
            report.warn("resolved-layout", "multiple evaluated body layouts degraded to the most frequent captured geometry; section-by-section changes are not preserved");
        }
        if layout.asymmetric_margins {
            report.warn("resolved-layout", "two-sided margins degraded to the captured odd-page margins; mirrored page placement is not preserved");
        }
        if layout.has_margin_notes {
            report.info("resolved-layout", "captured marginpar dimensions are metadata only; native margin-note placement is not implemented");
        }
    }

    // the preamble (TikZ libraries, colours, macros) for compiling TikZ figures
    let preprocessed =
        tex2word_frontend::preprocess::preprocess(source, base_dir).unwrap_or_default();
    let preamble = tex2word_frontend::parser::split_document(&preprocessed).1;

    let mut image_renderer = None;
    if opts.math_image_fallback {
        image_renderer =
            tex2word_math::imagemath::default_renderer(tex2word_math::imagemath::DEFAULT_DPI);
        if image_renderer.is_none() {
            report.warn(
                "math",
                "no math-image backend (install tex2word[mathimg] or TeX)",
            );
        }
    }

    let reference = load_reference(opts.reference_doc.as_deref(), &mut report);
    if reference.is_none() {
        if let Some(headings) = headings {
            headings.apply(&mut doc).map_err(Error::Layout)?;
        }
    }
    if reference.is_none() {
        if let Some(layout) =
            layout.filter(|layout| layout.paragraph_indent_twips.is_some_and(|n| n > 0))
        {
            let indents = layout
                .typography
                .as_ref()
                .map(|typography| typography.after_heading_indents(source))
                .unwrap_or_default();
            let mut unknown = Vec::new();
            tex2word_ir::walk::for_each_node(&doc.blocks, |node| {
                if let tex2word_ir::walk::NodeRef::Block(Block::Heading(heading)) = node {
                    if !indents.contains_key(&heading.level) && !unknown.contains(&heading.level) {
                        unknown.push(heading.level);
                    }
                }
            });
            if !unknown.is_empty() {
                report.warn("resolved-layout", format!("body first-line indentation applied; first paragraphs after heading levels {unknown:?} lack executed indentation evidence and were left unchanged"));
            }
        }
    }
    let source_alignment = reference
        .is_none()
        .then(|| {
            layout
                .map(|_| "justify".to_string())
                .or_else(|| crate::typography::body_alignment(source, base_dir))
        })
        .flatten();
    let do_not_expand_shift_return = source_alignment.as_deref() == Some("justify");
    // A reference DOCX's explicit geometry wins field-by-field; fill missing
    // geometry from the TeX source or its local style files.
    let source_geometry = geometry::from_source(source, base_dir);
    let (mut hf_refs, mut hf_parts, mut hf_rels, hf_extra) =
        header_footer_wiring(reference.as_ref(), &mut report);
    let mut generated_plain_footer = false;
    if hf_refs.is_empty() {
        if let Some(rh) = doc.meta.running_head.clone().filter(|r| !r.is_empty()) {
            // no template headers -> synthesise a running-head header + page footer
            add_running_head(&rh, &mut hf_refs, &mut hf_parts, &mut hf_rels);
        } else if layout.is_some()
            && reference
                .as_ref()
                .is_none_or(|r| r.headers_footers.is_empty() && r.skipped_header_footers == 0)
        {
            if let Some(evidence) =
                crate::page_numbering::plain_page_style_evidence(&preprocessed, base_dir)
            {
                add_plain_page_footer(&mut hf_refs, &mut hf_parts, &mut hf_rels);
                generated_plain_footer = true;
                report.info(
                    "page-style",
                    format!("native PAGE footer from validated layout; {evidence}"),
                );
            }
        }
    }

    // Explicit override (including one column), legacy multi-column option,
    // evaluated layout, then static frontend detection. With ordered body
    // declarations, use the executed initial state rather than the dominant
    // paragraph snapshot, which may have been captured after a later switch.
    let effective_columns = if let Some(columns) = opts.columns_override {
        columns
    } else if opts.columns > 1 {
        opts.columns
    } else if doc
        .blocks
        .iter()
        .any(|block| matches!(block, Block::ColumnChange(_)))
    {
        layout
            .and_then(|l| l.initial_columns)
            .unwrap_or(doc.meta.columns.max(1))
    } else {
        layout.map_or(doc.meta.columns.max(1), |l| l.columns)
    };
    doc.meta.columns = effective_columns;
    let page_size = reference
        .as_ref()
        .and_then(|r| r.page_pgsz.clone())
        .or_else(|| layout.map(|l| l.page_size.clone()))
        .or_else(|| source_geometry.as_ref().map(|g| g.page_size.clone()));
    let mut page_margins = reference
        .as_ref()
        .and_then(|r| r.page_pgmar.clone())
        .or_else(|| layout.map(|l| l.margins.clone()))
        .or_else(|| source_geometry.as_ref().map(|g| g.margins.clone()));
    if generated_plain_footer && reference.is_none() {
        if let Some(distance) = layout.and_then(|l| l.plain_footer_distance_twips.as_ref()) {
            let distance = distance
                .as_ref()
                .map_err(|error| Error::Layout(error.clone()))?;
            if let Some(margins) = page_margins.as_mut() {
                margins.push(("w:footer".into(), distance.to_string()));
            }
        }
    }
    let gap = layout.map_or(720, |l| l.column_gap_twips);
    validate_column_geometry(
        effective_columns,
        gap,
        page_size.as_deref(),
        page_margins.as_deref(),
    )?;

    if opts.embed_manifest {
        crate::native_drawing_roundtrip::assign_source_owners(&mut doc)
            .map_err(|message| Error::Io(io::Error::new(io::ErrorKind::InvalidData, message)))?;
    }
    let (
        mut document_xml,
        rels,
        media,
        mut footnotes,
        mut endnotes,
        mut comments,
        list_numbering_xml,
    ) = {
        let mut writer = DocumentWriter::new(
            &mut report,
            WriterOptions {
                base_dir: base_dir.to_string(),
                // Keep the frontend resolver's paths absolute before handing
                // them to the backend. Public callers may pass a relative
                // base directory; otherwise the backend would prepend that
                // directory a second time while resolving images.
                image_paths: graphicspaths(&preprocessed, &pyos::abspath(base_dir)),
                image_math_renderer: image_renderer,
                number_by_section: opts.number_by_section,
                citation_mode: opts.citation_mode.clone(),
                columns: effective_columns,
                column_gap_twips: layout.map(|l| l.column_gap_twips),
                body_first_line_indent_twips: reference
                    .is_none()
                    .then(|| layout.and_then(|l| l.paragraph_indent_twips))
                    .flatten(),
                after_heading_indents: if reference.is_none() {
                    layout
                        .and_then(|l| l.typography.as_ref())
                        .map(|t| t.after_heading_indents(source))
                        .unwrap_or_default()
                } else {
                    Default::default()
                },
                page_pgsz: page_size,
                page_pgmar: page_margins,
                header_footer_refs: hf_refs,
                preamble,
                title_rules: {
                    let style =
                        tex2word_frontend::parser::title_style::from_source(source, base_dir);
                    [style.top_rule, style.bottom_rule]
                },
                run_in_heading_levels: crate::typography::run_in_heading_levels(source, base_dir),
                body_alignment: source_alignment,
                symbol_styles,
            },
        );
        if let Some(reference) = &reference {
            writer.set_toc_styles(&reference.styles_xml);
        }
        let document_xml = writer.build(&doc)?;
        let footnotes = writer.footnotes_xml()?;
        let endnotes = writer.endnotes_xml()?;
        let comments = writer.comments_xml()?;
        (
            document_xml,
            writer.document_rels.clone(),
            writer.media.clone(),
            footnotes,
            endnotes,
            comments,
            writer.numbering_xml(),
        )
    };
    let mut styles_xml = match &reference {
        Some(r) => r.styles_xml.clone(),
        None => crate::typography::apply_styles(&templates::load_styles_xml(), source, base_dir),
    };
    if reference.is_none() {
        styles_xml = crate::typography::apply_used_upright_defaults(&styles_xml, &document_xml);
        if let Some(layout) = layout {
            document_xml = crate::typography::apply_standard_article_title_skips(
                &document_xml,
                source,
                base_dir,
                &doc.meta,
                layout.font_points,
            );
            styles_xml = crate::typography::apply_resolved_normal(
                &styles_xml,
                layout.font_points,
                layout.leading_points,
                layout.paragraph_after_twips,
            );
            if let Some(typography) = &layout.typography {
                let (styles, warnings) = crate::typography::apply_resolved_roles(
                    &styles_xml,
                    source,
                    typography,
                    doc.meta.date.as_ref().is_some_and(|date| !date.is_empty()),
                );
                styles_xml = styles;
                report.info("resolved-typography", format!("used validated executed font samples; uniform_roles={}; mixed_roles={}; font families were preserved", typography.uniform_roles.len(), typography.mixed_roles.len()));
                for warning in warnings {
                    report.warn("resolved-typography", warning);
                }
            }
        }
    }
    // Word reads w:eastAsia for the CJK proofing language
    let lang = doc.meta.language.clone().filter(|l| !l.is_empty());
    let nonempty = |x: &Option<String>| x.as_deref().is_some_and(|s| !s.is_empty());
    let mut east_asia: Option<String> = None;
    if let Some(l) = &lang {
        if matches!(
            l.split('-').next().unwrap_or("").to_lowercase().as_str(),
            "zh" | "ja" | "ko"
        ) {
            east_asia = Some(l.clone());
        }
    }
    if east_asia.is_none()
        && (nonempty(&doc.meta.cjk_main_font)
            || nonempty(&doc.meta.cjk_sans_font)
            || nonempty(&doc.meta.cjk_mono_font))
    {
        east_asia = Some("zh-CN".into());
    }
    if lang.is_some() || east_asia.is_some() {
        styles_xml = templates::apply_language(&styles_xml, lang.as_deref(), east_asia.as_deref());
    }
    if nonempty(&doc.meta.main_font)
        || nonempty(&doc.meta.cjk_main_font)
        || nonempty(&doc.meta.cjk_sans_font)
        || nonempty(&doc.meta.cjk_mono_font)
    {
        styles_xml = templates::apply_fonts(
            &styles_xml,
            doc.meta.main_font.as_deref(),
            doc.meta.cjk_main_font.as_deref(),
            doc.meta.cjk_sans_font.as_deref(),
            doc.meta.cjk_mono_font.as_deref(),
        );
    }
    styles_xml = templates::apply_body_font_overrides(
        &styles_xml,
        opts.main_font.as_deref(),
        opts.cjk_main_font.as_deref(),
    );
    let source_mono_font = reference
        .is_none()
        .then(|| crate::typography::source_mono_font(source, base_dir))
        .flatten();
    let mono_font = opts
        .mono_font
        .as_deref()
        .filter(|font| !font.is_empty())
        .or(source_mono_font);
    styles_xml = templates::ensure_generated_styles(&styles_xml, &document_xml);
    styles_xml = templates::apply_code_fonts(&styles_xml, mono_font, opts.cjk_mono_font.as_deref());
    document_xml =
        templates::apply_code_fonts(&document_xml, mono_font, opts.cjk_mono_font.as_deref());
    document_xml =
        templates::apply_text_symbol_font_overrides(&document_xml, opts.main_font.as_deref());
    for xml in [&mut footnotes, &mut endnotes, &mut comments]
        .into_iter()
        .flatten()
    {
        *xml = templates::apply_code_fonts(xml, mono_font, opts.cjk_mono_font.as_deref());
        *xml = templates::apply_text_symbol_font_overrides(xml, opts.main_font.as_deref());
    }
    if reference.is_none() {
        if let Some(typography) = layout.and_then(|layout| layout.typography.as_ref()) {
            if let Some(cjk) =
                crate::cjk_typography::CjkTypography::new(&styles_xml, source, typography)
            {
                let (xml, mut changed) = cjk.apply(&document_xml);
                document_xml = xml;
                for xml in [&mut footnotes, &mut endnotes, &mut comments]
                    .into_iter()
                    .flatten()
                {
                    let (updated, count) = cjk.apply(xml);
                    *xml = updated;
                    changed += count;
                }
                if changed > 0 {
                    report.info("resolved-cjk-typography", format!(
                        "applied measured CJK sizes to {changed} text segments; native half-point sizes with character-width rounding compensation; Latin text and paragraph leading preserved"
                    ));
                }
            }
        }
    }
    let mut document_rels = rels;
    document_rels.extend(hf_rels);
    let manifest = if opts.embed_manifest {
        Some(
            crate::native_drawing_roundtrip::bind_manifest(&mut doc, &mut document_xml).map_err(
                |message| Error::Io(io::Error::new(io::ErrorKind::InvalidData, message)),
            )?,
        )
    } else {
        None
    };
    let package = DocxPackage {
        document_xml,
        styles_xml,
        numbering_xml: list_numbering_xml,
        do_not_expand_shift_return,
        document_rels,
        media,
        footnotes,
        endnotes,
        comments,
        manifest,
        theme: reference.as_ref().and_then(|r| r.theme_xml.clone()),
        header_footer_parts: hf_parts,
        extra_parts: hf_extra,
    };
    let docx = package.to_bytes();
    Ok(ConversionResult {
        document: doc,
        report,
        docx,
    })
}

/// Validate the *merged* geometry, after explicit reference/column overrides.
/// A previously valid snapshot can become impossible when its gutter is used
/// with a smaller reference page or a higher explicit column count.
fn validate_column_geometry(
    columns: i64,
    gap: i64,
    size: Option<&[(String, String)]>,
    margins: Option<&[(String, String)]>,
) -> Result<(), Error> {
    let attr = |items: Option<&[(String, String)]>, key: &str, fallback| {
        items
            .and_then(|v| v.iter().find(|(k, _)| k == key))
            .and_then(|(_, v)| v.parse::<i64>().ok())
            .unwrap_or(fallback)
    };
    let width = attr(size, "w:w", 12240)
        .saturating_sub(attr(margins, "w:left", 1440))
        .saturating_sub(attr(margins, "w:right", 1440));
    if !(1..=8).contains(&columns)
        || gap < 0
        || width.saturating_sub(gap.saturating_mul(columns.saturating_sub(1)))
            < columns.saturating_mul(20)
    {
        return Err(Error::Layout(
            "effective columns and gap do not fit the merged page geometry".into(),
        ));
    }
    Ok(())
}

/// Turn carried headers/footers into (sectPr refs, .xml parts, doc rels,
/// extra parts).
fn header_footer_wiring(
    reference: Option<&ReferenceParts>,
    report: &mut ConversionReport,
) -> HeaderFooterWiring {
    let mut refs = Vec::new();
    let mut parts: Parts = Vec::new();
    let mut rels = Vec::new();
    let mut extra: Parts = Vec::new();
    if let Some(r) = reference {
        for (i, hf) in r.headers_footers.iter().enumerate() {
            let rid = format!("rIdHF{}", i + 1);
            put(
                &mut parts,
                format!("word/{}", hf.part_name),
                hf.content.clone(),
            );
            refs.push((
                format!("{}Reference", hf.kind),
                hf.w_type.clone(),
                rid.clone(),
            ));
            let ty = if hf.kind == "header" {
                HF_HEADER
            } else {
                HF_FOOTER
            };
            rels.push(format!(
                "<Relationship Id=\"{rid}\" Type=\"{ty}\" Target=\"{}\"/>",
                hf.part_name
            ));
            if let Some(hr) = &hf.rels {
                put(
                    &mut extra,
                    format!("word/_rels/{}.rels", hf.part_name),
                    hr.clone(),
                );
            }
            for (k, v) in &hf.media {
                put(&mut extra, k.clone(), v.clone());
            }
        }
        if r.skipped_header_footers > 0 {
            report.info(
                "reference-doc",
                format!(
                    "skipped {} header/footer(s) with unsupported sub-resources",
                    r.skipped_header_footers
                ),
            );
        }
    }
    (refs, parts, rels, extra)
}

/// Preserve the standard plain style with a live, editable Word PAGE field.
fn add_plain_page_footer(
    refs: &mut Vec<(String, String, String)>,
    parts: &mut Parts,
    rels: &mut Vec<String>,
) {
    put(
        parts,
        "word/footer_plain.xml".into(),
        runninghead::footer_xml(),
    );
    refs.push((
        "footerReference".into(),
        "default".into(),
        "rIdPlainFoot".into(),
    ));
    rels.push(format!(
        "<Relationship Id=\"rIdPlainFoot\" Type=\"{HF_FOOTER}\" Target=\"footer_plain.xml\"/>"
    ));
}

/// Synthesise a default running-head header + page-number footer.
fn add_running_head(
    running_head: &str,
    refs: &mut Vec<(String, String, String)>,
    parts: &mut Parts,
    rels: &mut Vec<String>,
) {
    put(
        parts,
        "word/header_rh.xml".into(),
        runninghead::header_xml(running_head),
    );
    put(
        parts,
        "word/footer_rh.xml".into(),
        runninghead::footer_xml(),
    );
    refs.push((
        "headerReference".into(),
        "default".into(),
        "rIdRunHead".into(),
    ));
    refs.push((
        "footerReference".into(),
        "default".into(),
        "rIdRunFoot".into(),
    ));
    rels.push(format!(
        "<Relationship Id=\"rIdRunHead\" Type=\"{HF_HEADER}\" Target=\"header_rh.xml\"/>"
    ));
    rels.push(format!(
        "<Relationship Id=\"rIdRunFoot\" Type=\"{HF_FOOTER}\" Target=\"footer_rh.xml\"/>"
    ));
}

/// Load a `--reference-doc` template, or warn and use the bundled styles.
fn load_reference(
    reference_doc: Option<&str>,
    report: &mut ConversionReport,
) -> Option<ReferenceParts> {
    let path = reference_doc.filter(|p| !p.is_empty())?;
    let exc = match std::fs::read(path) {
        Err(e) => pyos::os_error_str(&e, path),
        Ok(bytes) => match extract_reference(&bytes) {
            Ok(r) => {
                report.info(
                    "reference-doc",
                    format!("using template styles from {path}"),
                );
                return Some(r);
            }
            Err(msg) => msg,
        },
    };
    report.warn(
        "reference-doc",
        format!("ignored ({exc}); used the built-in styles"),
    );
    None
}

/// Convert a `.tex` file to `.docx` on disk; returns the output path.
pub fn convert_file(
    input_path: &str,
    output_path: Option<&str>,
    opts: &ConvertOptions,
) -> Result<(String, ConversionResult), Error> {
    let source = pyos::read_tex_source(input_path, pyos::Errors::Strict)?;
    let base_dir = pyos::dirname(&pyos::abspath(input_path));
    let layout = opts
        .resolved_layout
        .as_deref()
        .map(|path| crate::resolved_layout::ResolvedLayout::load(path, input_path))
        .transpose()
        .map_err(Error::Layout)?;
    let out = match output_path {
        Some(p) => p.to_string(),
        None => format!("{}.docx", pyos::splitext(input_path).0),
    };
    if let Some(layout) = &layout {
        layout.validate_output_path(&out).map_err(Error::Layout)?;
    }
    let result = convert_source_with_layout(&source, &base_dir, opts, layout.as_ref())?;
    std::fs::write(&out, &result.docx)?;
    Ok((out, result))
}

#[cfg(test)]
mod graphicspath_tests {
    use super::graphicspaths;

    #[test]
    fn reads_multiple_directories_from_graphicspath() {
        assert_eq!(
            graphicspaths(r"\graphicspath{{graphics/}{figures/sub/}}", "."),
            ["graphics", "figures/sub"]
        );
    }

    #[test]
    fn missing_graphicspath_is_empty() {
        assert!(graphicspaths(r"\includegraphics{figure.png}", ".").is_empty());
    }
}

#[cfg(test)]
mod merged_layout_tests {
    use super::validate_column_geometry;

    #[test]
    fn rejects_impossible_column_override_and_reference_geometry() {
        let size = vec![("w:w".into(), "10000".into())];
        let margins = vec![
            ("w:left".into(), "1563".into()),
            ("w:right".into(), "1563".into()),
        ];
        assert!(validate_column_geometry(2, 2391, Some(&size), Some(&margins)).is_ok());
        assert!(validate_column_geometry(4, 2391, Some(&size), Some(&margins)).is_err());
        let narrow_reference = vec![("w:w".into(), "4000".into())];
        assert!(
            validate_column_geometry(2, 2391, Some(&narrow_reference), Some(&margins)).is_err()
        );
        assert!(validate_column_geometry(1, 2391, Some(&narrow_reference), Some(&margins)).is_ok());
    }
}
