//! PDF geometry dispatcher for page geometry, character bounds, and images.
//!
//! PDFium is the cross-platform backend. macOS can fall back to PDFKit, whose
//! helper returns a small, versioned JSON contract so this pipeline does not
//! depend on Swift types.

use std::path::Path;
#[cfg(any(target_os = "macos", test))]
use std::path::PathBuf;

/// Geometry and text extracted from a PDF document.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfLayout {
    /// Backend used to extract geometry and render page images.
    pub backend: &'static str,
    pub pages: Vec<PdfPage>,
}

/// One PDF page. Geometry follows the PDF CropBox in points (1/72 inch),
/// with a top-left origin. Rotated pages are rejected by the current adapter.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfPage {
    /// Zero-based page index.
    pub index: usize,
    pub width_pt: f64,
    pub height_pt: f64,
    /// Absolute path to the page PNG rendered at the requested DPI. This is
    /// an adapter detail and is temporary for `apply`; it is not part of the
    /// public geometry contract.
    pub(crate) image_path: String,
    pub glyphs: Vec<PdfGlyph>,
}

/// A composed character sequence extracted from a PDF text layer.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfGlyph {
    pub text: String,
    pub x_pt: f64,
    pub y_pt: f64,
    pub width_pt: f64,
    pub height_pt: f64,
    pub font: Option<String>,
    pub font_size_pt: Option<f64>,
}

/// Extract PDF geometry and rasterize each page to PNG.
///
/// PDFium is used on all supported platforms. If it is unavailable, macOS
/// invokes the system Swift runtime and PDFKit as a fallback. The output
/// coordinate convention is points with a top-left origin.
pub fn extract(pdf_path: &Path, output_dir: &Path, dpi: u32) -> Result<PdfLayout, String> {
    match super::pdfium::extract(pdf_path, output_dir, dpi) {
        Ok(layout) => Ok(layout),
        Err(pdfium_error) => {
            #[cfg(target_os = "macos")]
            {
                extract_with_pdfkit(pdf_path, output_dir, dpi).map_err(|pdfkit_error| {
                    format!(
                        "PDFium backend failed: {pdfium_error}; macOS PDFKit fallback failed: {pdfkit_error}"
                    )
                })
            }
            #[cfg(not(target_os = "macos"))]
            {
                Err(pdfium_error)
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn extract_with_pdfkit(pdf_path: &Path, output_dir: &Path, dpi: u32) -> Result<PdfLayout, String> {
    use std::process::Command;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_SCRIPT: AtomicUsize = AtomicUsize::new(0);
    let script_path = output_dir.join(format!(
        ".tex2word-pdfkit-{}-{}.swift",
        std::process::id(),
        NEXT_SCRIPT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&script_path, include_str!("pdfkit.swift"))
        .map_err(|e| format!("cannot write PDFKit helper: {e}"))?;

    let result = Command::new("swift")
        .arg(&script_path)
        .arg(pdf_path)
        .arg(output_dir)
        .arg(dpi.to_string())
        .output()
        .map_err(|e| {
            format!("cannot run Swift PDFKit helper (install Xcode Command Line Tools): {e}")
        });
    let _ = std::fs::remove_file(&script_path);
    let output = result?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if stderr.trim().is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        };
        return Err(format!("PDFKit extraction failed: {detail}"));
    }

    let layout_path = output_dir.join("layout.json");
    let json = std::fs::read_to_string(&layout_path)
        .map_err(|e| format!("PDFKit helper did not write {}: {e}", layout_path.display()))?;
    parse_layout(&json, output_dir)
}

#[cfg(any(target_os = "macos", test))]
fn parse_layout(json: &str, output_dir: &Path) -> Result<PdfLayout, String> {
    use tex2word_ir::json::{parse, Value};

    fn field<'a>(value: &'a Value, key: &str) -> Result<&'a Value, String> {
        value
            .get(key)
            .ok_or_else(|| format!("layout JSON is missing '{key}'"))
    }
    fn number(value: &Value, name: &str) -> Result<f64, String> {
        let n = value
            .as_f64()
            .ok_or_else(|| format!("layout field '{name}' must be a number"))?;
        if !n.is_finite() {
            return Err(format!("layout field '{name}' must be finite"));
        }
        Ok(n)
    }
    fn string(value: &Value, name: &str) -> Result<String, String> {
        value
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("layout field '{name}' must be a string"))
    }

    let root = parse(json).map_err(|e| format!("invalid PDFKit layout JSON: {e}"))?;
    let version = field(&root, "version")?
        .as_i64()
        .ok_or("layout field 'version' must be an integer")?;
    if version != 1 {
        return Err(format!(
            "unsupported PDFKit layout schema version {version}"
        ));
    }
    let raw_pages = field(&root, "pages")?
        .as_array()
        .ok_or("layout field 'pages' must be an array")?;
    if raw_pages.is_empty() {
        return Err("PDF has no pages".into());
    }

    let mut pages = Vec::with_capacity(raw_pages.len());
    for (expected_index, raw_page) in raw_pages.iter().enumerate() {
        let index = field(raw_page, "index")?
            .as_i64()
            .ok_or("page field 'index' must be an integer")?;
        if index < 0 || index as usize != expected_index {
            return Err(format!(
                "page index {index} is invalid; expected zero-based index {expected_index}"
            ));
        }
        let width_pt = number(field(raw_page, "width_pt")?, "width_pt")?;
        let height_pt = number(field(raw_page, "height_pt")?, "height_pt")?;
        if width_pt <= 0.0 || height_pt <= 0.0 {
            return Err(format!("page {index} has non-positive dimensions"));
        }
        let image_name = string(field(raw_page, "image")?, "image")?;
        let image_relative = PathBuf::from(&image_name);
        if image_relative.is_absolute()
            || image_relative
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir))
        {
            return Err(format!(
                "page image path is not relative-safe: {image_name}"
            ));
        }
        let image_path = output_dir.join(image_relative);
        if !image_path.is_file() {
            return Err(format!(
                "page {index} image is missing: {}",
                image_path.display()
            ));
        }
        let raw_glyphs = field(raw_page, "glyphs")?
            .as_array()
            .ok_or("page field 'glyphs' must be an array")?;
        let mut glyphs = Vec::with_capacity(raw_glyphs.len());
        for raw_glyph in raw_glyphs {
            let text = string(field(raw_glyph, "text")?, "text")?;
            let x_pt = number(field(raw_glyph, "x_pt")?, "x_pt")?;
            let y_pt = number(field(raw_glyph, "y_pt")?, "y_pt")?;
            let width_pt = number(field(raw_glyph, "width_pt")?, "width_pt")?;
            let height_pt = number(field(raw_glyph, "height_pt")?, "height_pt")?;
            let font = match field(raw_glyph, "font")? {
                Value::Null => None,
                value => Some(string(value, "font")?),
            };
            let font_size_pt = match field(raw_glyph, "font_size_pt")? {
                Value::Null => None,
                value => Some(number(value, "font_size_pt")?),
            };
            if text.is_empty() || width_pt < 0.0 || height_pt < 0.0 {
                return Err(format!("page {index} contains an invalid glyph"));
            }
            glyphs.push(PdfGlyph {
                text,
                x_pt,
                y_pt,
                width_pt,
                height_pt,
                font,
                font_size_pt,
            });
        }
        pages.push(PdfPage {
            index: expected_index,
            width_pt,
            height_pt,
            image_path: image_path.to_string_lossy().into_owned(),
            glyphs,
        });
    }
    Ok(PdfLayout {
        backend: "pdfkit",
        pages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_layout_and_resolves_page_images() {
        let temp =
            std::env::temp_dir().join(format!("tex2word-layout-test-{}", std::process::id()));
        std::fs::create_dir_all(&temp).unwrap();
        std::fs::write(temp.join("page-0001.png"), b"png").unwrap();
        let json = r#"{"version":1,"pages":[{"index":0,"width_pt":612,"height_pt":792,"image":"page-0001.png","glyphs":[{"text":"A","x_pt":72,"y_pt":72,"width_pt":8,"height_pt":10,"font":"Helvetica","font_size_pt":10}]}]}"#;
        let layout = parse_layout(json, &temp).unwrap();
        assert_eq!(layout.pages.len(), 1);
        assert_eq!(layout.pages[0].width_pt, 612.0);
        assert_eq!(layout.pages[0].glyphs[0].text, "A");
        assert_eq!(layout.pages[0].glyphs[0].font.as_deref(), Some("Helvetica"));
        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn rejects_unsafe_image_paths_and_non_finite_geometry() {
        let temp =
            std::env::temp_dir().join(format!("tex2word-layout-invalid-{}", std::process::id()));
        std::fs::create_dir_all(&temp).unwrap();
        let unsafe_path = r#"{"version":1,"pages":[{"index":0,"width_pt":612,"height_pt":792,"image":"../outside.png","glyphs":[]}] }"#;
        assert!(parse_layout(unsafe_path, &temp)
            .unwrap_err()
            .contains("relative-safe"));
        let nan = r#"{"version":1,"pages":[{"index":0,"width_pt":NaN,"height_pt":792,"image":"page.png","glyphs":[]}] }"#;
        assert!(parse_layout(nan, &temp).unwrap_err().contains("finite"));
        let _ = std::fs::remove_dir_all(temp);
    }
}
