//! Experimental fixed-page export. The TeX engine produces the visual source
//! of truth; a platform PDF adapter extracts page geometry and raster pages,
//! which are embedded into DOCX. The semantic DOCX remains available as an
//! editable appendix while source-to-page object matching is developed.

mod compile;
mod package;
mod pdfium;
pub mod pdfkit;
pub mod positioned;
pub mod source_map;
pub mod synctex;

use pdfkit::{extract, PdfLayout};
use std::fmt;

#[derive(Debug)]
pub struct FidelityError(pub String);

impl fmt::Display for FidelityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FidelityError {}

/// Observable properties of the experimental output. `source_mapping` is
/// deliberately explicit: extracted glyphs do not yet map back to TeX spans.
#[derive(Debug, Clone, PartialEq)]
pub struct FidelityReport {
    pub engine: String,
    pub pdf_backend: &'static str,
    pub page_count: usize,
    pub glyph_count: usize,
    pub raster_dpi: u32,
    pub source_mapping: &'static str,
    pub editable_content: &'static str,
    pub layout: PdfLayout,
}

impl FidelityReport {
    pub fn to_json(&self) -> String {
        use tex2word_ir::json::{dumps, DumpOptions, Value};

        let pages = self
            .layout
            .pages
            .iter()
            .map(|page| {
                let glyphs = page
                    .glyphs
                    .iter()
                    .map(|glyph| {
                        Value::Object(vec![
                            ("text".into(), Value::Str(glyph.text.clone())),
                            ("x_pt".into(), Value::Float(glyph.x_pt)),
                            ("y_pt".into(), Value::Float(glyph.y_pt)),
                            ("width_pt".into(), Value::Float(glyph.width_pt)),
                            ("height_pt".into(), Value::Float(glyph.height_pt)),
                            (
                                "font".into(),
                                glyph.font.clone().map_or(Value::Null, Value::Str),
                            ),
                            (
                                "font_size_pt".into(),
                                glyph.font_size_pt.map_or(Value::Null, Value::Float),
                            ),
                        ])
                    })
                    .collect();
                Value::Object(vec![
                    ("index".into(), Value::Int(page.index as i64)),
                    ("width_pt".into(), Value::Float(page.width_pt)),
                    ("height_pt".into(), Value::Float(page.height_pt)),
                    ("glyph_count".into(), Value::Int(page.glyphs.len() as i64)),
                    ("glyphs".into(), Value::Array(glyphs)),
                ])
            })
            .collect();
        let value = Value::Object(vec![
            ("schema_version".into(), Value::Int(1)),
            ("engine".into(), Value::Str(self.engine.clone())),
            ("pdf_backend".into(), Value::Str(self.pdf_backend.into())),
            ("page_count".into(), Value::Int(self.page_count as i64)),
            ("glyph_count".into(), Value::Int(self.glyph_count as i64)),
            ("raster_dpi".into(), Value::Int(self.raster_dpi as i64)),
            (
                "source_mapping".into(),
                Value::Str(self.source_mapping.into()),
            ),
            (
                "editable_content".into(),
                Value::Str(self.editable_content.into()),
            ),
            ("pages".into(), Value::Array(pages)),
        ]);
        format!(
            "{}\n",
            dumps(
                &value,
                DumpOptions {
                    indent: Some(2),
                    ensure_ascii: false,
                    ..DumpOptions::default()
                }
            )
        )
    }
}

/// Add fixed-position PDF page images and retain the ordinary editable DOCX
/// body after them. All external work is kept behind the compiler and PDFKit
/// adapters; temporary outputs are removed on every return path.
pub fn apply(
    source: &str,
    base_dir: &str,
    editable_docx: &[u8],
) -> Result<(Vec<u8>, FidelityReport), FidelityError> {
    apply_with_jobname(source, base_dir, editable_docx, "fidelity")
}

/// Like the default apply entry point, while preserving the source file's TeX job name.
pub fn apply_with_jobname(
    source: &str,
    base_dir: &str,
    editable_docx: &[u8],
    jobname: &str,
) -> Result<(Vec<u8>, FidelityReport), FidelityError> {
    let temp = compile::TempDir::new()?;
    let engine = compile::compile_source(source, base_dir, temp.path(), jobname)?;
    let pdf = temp.path().join(format!("{jobname}.pdf"));
    apply_pdf(editable_docx, &pdf, engine)
}

/// Build the visual fidelity preview from an already compiled PDF.
///
/// File-based callers can use this when a current sibling PDF exists, keeping
/// the page images tied to the exact PDF the author supplied instead of a
/// second compilation with potentially different tool flags or cache state.
pub fn apply_pdf_file(
    editable_docx: &[u8],
    pdf_path: &std::path::Path,
) -> Result<(Vec<u8>, FidelityReport), FidelityError> {
    apply_pdf(editable_docx, pdf_path, "existing-pdf".to_string())
}

fn apply_pdf(
    editable_docx: &[u8],
    pdf: &std::path::Path,
    engine: String,
) -> Result<(Vec<u8>, FidelityReport), FidelityError> {
    if !pdf.is_file() {
        return Err(FidelityError(format!(
            "PDF file does not exist: {}",
            pdf.display()
        )));
    }
    let temp = compile::TempDir::new()?;
    let layout_dir = temp.path().join("layout");
    std::fs::create_dir_all(&layout_dir).map_err(io_error)?;
    let layout = extract(pdf, &layout_dir, 300).map_err(FidelityError)?;
    let glyph_count = layout.pages.iter().map(|p| p.glyphs.len()).sum();
    let output = package::with_page_images(editable_docx, &layout)?;
    let report = FidelityReport {
        engine,
        pdf_backend: layout.backend,
        page_count: layout.pages.len(),
        glyph_count,
        raster_dpi: 300,
        source_mapping: "not-yet-mapped-to-TeX-spans",
        editable_content: "semantic-DOCX-appendix",
        layout,
    };
    Ok((output, report))
}

/// Report for the narrow source-mapped, native-positioned prototype.
#[derive(Debug, Clone, PartialEq)]
pub struct PositionedReport {
    pub engine: String,
    pub pdf_backend: &'static str,
    pub page_count: usize,
    /// Geometry for each PDF page in page-index order.
    pub pages: Vec<PositionedPageGeometry>,
    /// First-page dimensions retained for compatibility with existing callers.
    pub page_width_pt: f64,
    pub page_height_pt: f64,
    pub mappings: Vec<source_map::SourceMapping>,
    pub unmapped_objects: usize,
    pub unsupported_source_segments: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PositionedPageGeometry {
    pub page_index: usize,
    pub width_pt: f64,
    pub height_pt: f64,
}

impl PositionedReport {
    pub fn to_json(&self) -> String {
        use tex2word_ir::json::{dumps, DumpOptions, Value};

        let mappings = self
            .mappings
            .iter()
            .map(|mapping| {
                Value::Object(vec![
                    ("source_line".into(), Value::Int(mapping.source_line as i64)),
                    ("kind".into(), Value::Str(mapping.kind.into())),
                    ("page_index".into(), Value::Int(mapping.page_index as i64)),
                    ("x_pt".into(), Value::Float(mapping.rect.x)),
                    ("y_pt".into(), Value::Float(mapping.rect.y)),
                    ("width_pt".into(), Value::Float(mapping.rect.width)),
                    ("height_pt".into(), Value::Float(mapping.rect.height)),
                ])
            })
            .collect();
        let pages = self
            .pages
            .iter()
            .map(|page| {
                Value::Object(vec![
                    ("page_index".into(), Value::Int(page.page_index as i64)),
                    ("width_pt".into(), Value::Float(page.width_pt)),
                    ("height_pt".into(), Value::Float(page.height_pt)),
                ])
            })
            .collect();
        let value = Value::Object(vec![
            ("schema_version".into(), Value::Int(1)),
            ("engine".into(), Value::Str(self.engine.clone())),
            ("pdf_backend".into(), Value::Str(self.pdf_backend.into())),
            ("page_count".into(), Value::Int(self.page_count as i64)),
            ("pages".into(), Value::Array(pages)),
            ("page_width_pt".into(), Value::Float(self.page_width_pt)),
            ("page_height_pt".into(), Value::Float(self.page_height_pt)),
            (
                "mapped_objects".into(),
                Value::Int(self.mappings.len() as i64),
            ),
            (
                "unmapped_objects".into(),
                Value::Int(self.unmapped_objects as i64),
            ),
            (
                "unsupported_source_segments".into(),
                Value::Int(self.unsupported_source_segments as i64),
            ),
            ("mappings".into(), Value::Array(mappings)),
        ]);
        format!(
            "{}\n",
            dumps(
                &value,
                DumpOptions {
                    indent: Some(2),
                    ensure_ascii: false,
                    ..DumpOptions::default()
                }
            )
        )
    }
}

/// Compile TeX, map supported source objects through SyncTeX, and package
/// native Word paragraphs at their PDF-derived page positions. The first
/// prototype refuses incomplete mappings rather than silently dropping text.
pub fn apply_positioned_with_jobname(
    source: &str,
    base_dir: &str,
    editable_docx: &[u8],
    jobname: &str,
) -> Result<(Vec<u8>, PositionedReport), FidelityError> {
    let temp = compile::TempDir::new()?;
    let engine = compile::compile_source(source, base_dir, temp.path(), jobname)?;
    let tex_path = temp.path().join(format!("{jobname}.tex"));
    let pdf_path = temp.path().join(format!("{jobname}.pdf"));
    let layout_dir = temp.path().join("positioned-layout");
    std::fs::create_dir_all(&layout_dir).map_err(io_error)?;
    let layout = pdfkit::extract(&pdf_path, &layout_dir, 300).map_err(FidelityError)?;
    let mapped =
        source_map::map_supported_source(source, &tex_path, &pdf_path, editable_docx, &layout)?;
    if mapped.unmapped_objects > 0 || mapped.unsupported_source_segments > 0 {
        return Err(FidelityError(format!(
            "positioned export refused an incomplete source map: {} unmapped semantic object(s), {} unsupported source segment(s); use fidelity preview or simplify the document to supported one-line text and equation* blocks",
            mapped.unmapped_objects, mapped.unsupported_source_segments
        )));
    }
    let docx = positioned::apply(editable_docx, &mapped.pages)?;
    let report = PositionedReport {
        engine,
        pdf_backend: layout.backend,
        page_count: layout.pages.len(),
        pages: layout
            .pages
            .iter()
            .map(|page| PositionedPageGeometry {
                page_index: page.index,
                width_pt: page.width_pt,
                height_pt: page.height_pt,
            })
            .collect(),
        page_width_pt: layout.pages[0].width_pt,
        page_height_pt: layout.pages[0].height_pt,
        mappings: mapped.mappings,
        unmapped_objects: mapped.unmapped_objects,
        unsupported_source_segments: mapped.unsupported_source_segments,
    };
    Ok((docx, report))
}

fn io_error(e: std::io::Error) -> FidelityError {
    FidelityError(e.to_string())
}
