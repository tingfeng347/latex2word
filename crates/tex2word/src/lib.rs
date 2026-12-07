//! tex2word: LaTeX -> Microsoft Word (`.docx`) with native OMML math.
//!
//! A port of the Python `tex2word` package (core install). The entry points
//! are [`convert_source`] and [`convert_file`].

pub mod benchmark;
mod cjk_typography;
pub mod difflib;
pub mod fidelity;
mod geometry;
mod native_drawing_roundtrip;
mod page_numbering;
pub mod pipeline;
mod resolved_layout;
pub mod roundtrip;
mod source_heading_layout;
mod typography;

pub use pipeline::{convert_file, convert_source, ConversionResult, ConvertOptions, Error};
pub use tex2word_ir as ir;

/// Resolve only caller-supplied unicode-math symbol choices. Source class
/// names and unevaluated TeX settings are deliberately not used as evidence.
fn explicit_math_symbol_styles(
    opts: &ConvertOptions,
    report: &mut ir::ConversionReport,
) -> Result<Option<tex2word_math::SymbolStyleContext>, Error> {
    use tex2word_math::{BoldSymbolStyle, SansSymbolStyle, SymbolStyleContext};
    if opts.math_bold_style.is_none() && opts.math_sans_style.is_none() {
        return Ok(None);
    }
    let invalid = |flag: &str, value: &str, choices: &str| {
        Error::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("--{flag}: invalid value {value:?}; choose from {choices}"),
        ))
    };
    let bold = match opts.math_bold_style.as_deref() {
        None | Some("tex") => BoldSymbolStyle::TeX,
        Some("iso") => BoldSymbolStyle::Iso,
        Some(value) => return Err(invalid("math-bold-style", value, "tex, iso")),
    };
    let sans = match opts.math_sans_style.as_deref() {
        None | Some("upright") => SansSymbolStyle::Upright,
        Some("italic") => SansSymbolStyle::Italic,
        Some(value) => return Err(invalid("math-sans-style", value, "upright, italic")),
    };
    let disclosure = |flag: &str, choice: Option<&str>, default: &str| match choice {
        Some(value) => format!("explicit --{flag}: {value}"),
        None => format!("--{flag} omitted; unicode-math TeX default: {default}"),
    };
    report.info(
        "math-symbol-style",
        format!(
            "{}; {}",
            disclosure("math-bold-style", opts.math_bold_style.as_deref(), "tex"),
            disclosure(
                "math-sans-style",
                opts.math_sans_style.as_deref(),
                "upright"
            )
        ),
    );
    Ok(Some(SymbolStyleContext { bold, sans }))
}
