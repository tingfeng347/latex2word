//! Cross-platform PDF geometry and raster adapter backed by PDFium.
//!
//! PDFium is loaded dynamically. Package a matching libpdfium/pdfium.dll
//! beside the executable, install it system-wide, or set
//! TEX2WORD_PDFIUM_PATH to the library file. macOS can fall back to the legacy
//! PDFKit adapter when no PDFium library is available; other platforms return
//! a clear setup error.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use image::RgbaImage;
use pdfium_render::prelude::*;

use super::pdfkit::{PdfGlyph, PdfLayout, PdfPage as LayoutPage};

static PDFIUM_INIT: OnceLock<Result<(), String>> = OnceLock::new();

pub fn extract(pdf_path: &Path, output_dir: &Path, dpi: u32) -> Result<PdfLayout, String> {
    if dpi == 0 || dpi > 1200 {
        return Err(format!("DPI must be between 1 and 1200, got {dpi}"));
    }
    if !pdf_path.is_file() {
        return Err(format!("PDF file does not exist: {}", pdf_path.display()));
    }
    std::fs::create_dir_all(output_dir)
        .map_err(|error| format!("cannot create {}: {error}", output_dir.display()))?;

    let init = PDFIUM_INIT.get_or_init(initialize_pdfium);
    init.as_ref()
        .map_err(|error| format!("PDFium initialization failed: {error}"))?;
    // Bindings are process-global inside pdfium-render. The first call above
    // installs them; later calls reuse them without reloading the library.
    let pdfium = Pdfium::default();
    let document = pdfium
        .load_pdf_from_file(pdf_path, None)
        .map_err(|error| format!("PDFium cannot open {}: {error}", pdf_path.display()))?;
    if document.pages().is_empty() {
        return Err("PDF has no pages".into());
    }

    let mut pages = Vec::new();
    for (index, page) in document.pages().iter().enumerate() {
        let rotation = page
            .rotation()
            .map_err(|error| format!("cannot read rotation for page {}: {error}", index + 1))?;
        if rotation != PdfPageRenderRotation::None {
            return Err(format!(
                "page {} has rotation {} degrees; rotated pages are not supported yet",
                index + 1,
                rotation.as_degrees()
            ));
        }
        let crop = page
            .boundaries()
            .crop()
            .or_else(|_| page.boundaries().media())
            .map_err(|error| format!("cannot read page {} bounds: {error}", index + 1))?
            .bounds;
        let width_pt = f64::from(crop.width().value);
        let height_pt = f64::from(crop.height().value);
        if !width_pt.is_finite() || !height_pt.is_finite() || width_pt <= 0.0 || height_pt <= 0.0 {
            return Err(format!("page {} has invalid dimensions", index + 1));
        }

        let target_width = (width_pt * f64::from(dpi) / 72.0)
            .ceil()
            .clamp(1.0, f64::from(i32::MAX)) as i32;
        let bitmap = page
            .render_with_config(&PdfRenderConfig::new().set_target_width(target_width))
            .map_err(|error| format!("cannot render page {}: {error}", index + 1))?;
        let image_name = format!("page-{:04}.png", index + 1);
        let image_path = output_dir.join(&image_name);
        save_bitmap_png(&bitmap, &image_path, index + 1)?;

        let text_page = page
            .text()
            .map_err(|error| format!("cannot extract text from page {}: {error}", index + 1))?;
        let mut glyphs = Vec::new();
        for character in text_page.chars().iter() {
            let Some(text) = character.unicode_char() else {
                continue;
            };
            let Ok(bounds) = character.tight_bounds() else {
                continue;
            };
            let left = f64::from(bounds.left.value) - f64::from(crop.left.value);
            let top = f64::from(crop.top.value) - f64::from(bounds.top.value);
            let glyph_width = f64::from(bounds.width().value);
            let glyph_height = f64::from(bounds.height().value);
            if ![left, top, glyph_width, glyph_height]
                .iter()
                .all(|value| value.is_finite())
                || glyph_width < 0.0
                || glyph_height < 0.0
            {
                continue;
            }
            let font = character.font_name();
            let font_size = f64::from(character.scaled_font_size().value);
            glyphs.push(PdfGlyph {
                text: text.to_string(),
                x_pt: left,
                y_pt: top,
                width_pt: glyph_width,
                height_pt: glyph_height,
                font: (!font.is_empty()).then_some(font),
                font_size_pt: (font_size.is_finite() && font_size > 0.0).then_some(font_size),
            });
        }
        pages.push(LayoutPage {
            index,
            width_pt,
            height_pt,
            image_path: image_path.to_string_lossy().into_owned(),
            glyphs,
        });
    }
    Ok(PdfLayout {
        backend: "pdfium",
        pages,
    })
}

fn save_bitmap_png(bitmap: &PdfBitmap<'_>, path: &Path, page: usize) -> Result<(), String> {
    let width =
        usize::try_from(bitmap.width()).map_err(|_| format!("page {page} has invalid width"))?;
    let height =
        usize::try_from(bitmap.height()).map_err(|_| format!("page {page} has invalid height"))?;
    if width == 0 || height == 0 {
        return Err(format!("page {page} has an empty rendered bitmap"));
    }
    let bytes = bitmap.as_bytes();
    let stride = bytes
        .len()
        .checked_div(height)
        .filter(|stride| *stride >= width)
        .ok_or_else(|| format!("page {page} has an invalid bitmap stride"))?;
    let format = bitmap
        .format()
        .map_err(|error| format!("cannot read rendered page {page} format: {error}"))?;
    let bytes_per_pixel = match format {
        PdfBitmapFormat::Gray => 1,
        PdfBitmapFormat::BGR => 3,
        PdfBitmapFormat::BGRx | PdfBitmapFormat::BGRA => 4,
        #[allow(deprecated)]
        PdfBitmapFormat::BRGx => 4,
    };
    if stride < width * bytes_per_pixel {
        return Err(format!("page {page} has a truncated bitmap row"));
    }
    let mut rgba = Vec::with_capacity(width * height * 4);
    for row in bytes.chunks(stride).take(height) {
        for pixel in row.chunks_exact(bytes_per_pixel).take(width) {
            rgba.extend_from_slice(&rgba_pixel(pixel, &format));
        }
    }
    let image = RgbaImage::from_raw(width as u32, height as u32, rgba)
        .ok_or_else(|| format!("cannot decode rendered page {page} bitmap"))?;
    image
        .save(path)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// BGRx's fourth byte is unused. Treating it as alpha can make an otherwise
/// valid PDF page disappear when PDFium initializes that byte to zero.
fn rgba_pixel(pixel: &[u8], format: &PdfBitmapFormat) -> [u8; 4] {
    match format {
        PdfBitmapFormat::Gray => [pixel[0], pixel[0], pixel[0], 255],
        PdfBitmapFormat::BGRA => [pixel[2], pixel[1], pixel[0], pixel[3]],
        PdfBitmapFormat::BGR | PdfBitmapFormat::BGRx => [pixel[2], pixel[1], pixel[0], 255],
        #[allow(deprecated)]
        PdfBitmapFormat::BRGx => [pixel[2], pixel[1], pixel[0], 255],
    }
}

fn initialize_pdfium() -> Result<(), String> {
    let explicit = std::env::var_os("TEX2WORD_PDFIUM_PATH");
    let mut candidates = Vec::new();
    if let Some(path) = explicit {
        candidates.push(PathBuf::from(path));
    } else {
        candidates.push(Pdfium::pdfium_platform_library_name_at_path("."));
        if let Ok(executable) = std::env::current_exe() {
            if let Some(parent) = executable.parent() {
                candidates.push(Pdfium::pdfium_platform_library_name_at_path(parent));
            }
        }
    }

    let mut failures = Vec::new();
    for candidate in candidates {
        if !candidate.is_file() {
            failures.push(format!("{} does not exist", candidate.display()));
            continue;
        }
        match Pdfium::bind_to_library(&candidate) {
            Ok(bindings) => {
                let _ = Pdfium::new(bindings);
                return Ok(());
            }
            Err(error) => failures.push(format!("{}: {error}", candidate.display())),
        }
    }
    if std::env::var_os("TEX2WORD_PDFIUM_PATH").is_none() {
        match Pdfium::bind_to_system_library() {
            Ok(bindings) => {
                let _ = Pdfium::new(bindings);
                return Ok(());
            }
            Err(error) => failures.push(format!("system library: {error}")),
        }
    }
    Err(format!(
        "place {} next to the executable or set TEX2WORD_PDFIUM_PATH to its full path; tried {}",
        Pdfium::pdfium_platform_library_name().to_string_lossy(),
        failures.join("; ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitmap_formats_preserve_color_and_only_bgra_uses_alpha() {
        assert_eq!(rgba_pixel(&[17], &PdfBitmapFormat::Gray), [17, 17, 17, 255]);
        assert_eq!(
            rgba_pixel(&[1, 2, 3], &PdfBitmapFormat::BGR),
            [3, 2, 1, 255]
        );
        assert_eq!(
            rgba_pixel(&[1, 2, 3, 0], &PdfBitmapFormat::BGRx),
            [3, 2, 1, 255]
        );
        assert_eq!(
            rgba_pixel(&[1, 2, 3, 0], &PdfBitmapFormat::BGRA),
            [3, 2, 1, 0]
        );
    }
}
