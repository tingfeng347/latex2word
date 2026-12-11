//! Experimental fixed-page LaTeX-to-DOCX export.

use crate::pipeline::{convert_source, ConversionResult, ConvertOptions, Error};
pub use tex2word_fidelity::PositionedPageGeometry;
use tex2word_fidelity::{FidelityReport, PositionedReport};

/// Compile the source PDF, convert semantic content through the standard
/// pipeline, then prepend fixed-page raster previews. The ordinary semantic
/// DOCX follows as an editable appendix.
pub fn convert_source_fidelity(
    source: &str,
    base_dir: &str,
    opts: &ConvertOptions,
) -> Result<(ConversionResult, FidelityReport), Error> {
    convert_source_fidelity_named(source, base_dir, opts, "fidelity")
}

/// Convert a narrowly supported source file into native page-positioned
/// paragraphs using SyncTeX geometry. Incomplete mappings are rejected.
pub fn convert_source_positioned(
    source: &str,
    base_dir: &str,
    opts: &ConvertOptions,
) -> Result<(ConversionResult, PositionedReport), Error> {
    convert_source_positioned_named(source, base_dir, opts, "positioned")
}

fn convert_source_positioned_named(
    source: &str,
    base_dir: &str,
    opts: &ConvertOptions,
    jobname: &str,
) -> Result<(ConversionResult, PositionedReport), Error> {
    let mut conversion = convert_source(source, base_dir, opts)?;
    let (docx, report) = tex2word_fidelity::apply_positioned_with_jobname(
        source,
        base_dir,
        &conversion.docx,
        jobname,
    )
    .map_err(|error| Error::Fidelity(error.to_string()))?;
    conversion.docx = docx;
    Ok((conversion, report))
}

fn convert_source_fidelity_named(
    source: &str,
    base_dir: &str,
    opts: &ConvertOptions,
    jobname: &str,
) -> Result<(ConversionResult, FidelityReport), Error> {
    let mut conversion = convert_source(source, base_dir, opts)?;
    let (docx, report) =
        tex2word_fidelity::apply_with_jobname(source, base_dir, &conversion.docx, jobname)
            .map_err(|e| Error::Fidelity(e.to_string()))?;
    conversion.docx = docx;
    Ok((conversion, report))
}

/// Convert a source file into fixed-page previews plus an editable semantic
/// appendix. Returns the output path, conversion result, and fidelity report.
pub fn convert_file_fidelity(
    input_path: &str,
    output_path: Option<&str>,
    opts: &ConvertOptions,
) -> Result<(String, ConversionResult, FidelityReport), Error> {
    use tex2word_ir::pyos;

    let source = pyos::read_tex_source(input_path, pyos::Errors::Strict)?;
    let base_dir = pyos::dirname(&pyos::abspath(input_path));
    let jobname = std::path::Path::new(input_path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .unwrap_or("fidelity");
    let (result, report) = convert_source_fidelity_named(&source, &base_dir, opts, jobname)?;
    let out = match output_path {
        Some(path) => path.to_string(),
        None => format!("{}.docx", pyos::splitext(input_path).0),
    };
    std::fs::write(&out, &result.docx)?;
    Ok((out, result, report))
}

/// Convert a TeX source file to a source-mapped native-positioned DOCX.
pub fn convert_file_positioned(
    input_path: &str,
    output_path: Option<&str>,
    opts: &ConvertOptions,
) -> Result<(String, ConversionResult, PositionedReport), Error> {
    use tex2word_ir::pyos;

    let source = pyos::read_tex_source(input_path, pyos::Errors::Strict)?;
    let base_dir = pyos::dirname(&pyos::abspath(input_path));
    let jobname = std::path::Path::new(input_path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .unwrap_or("positioned");
    let (result, report) = convert_source_positioned_named(&source, &base_dir, opts, jobname)?;
    let out = match output_path {
        Some(path) => path.to_string(),
        None => format!("{}.docx", pyos::splitext(input_path).0),
    };
    std::fs::write(&out, &result.docx)?;
    Ok((out, result, report))
}
