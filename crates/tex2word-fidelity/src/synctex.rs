//! SyncTeX forward-search adapter.
//!
//! SyncTeX returns TeX box coordinates in PDF points. h is the horizontal
//! box origin, v is its baseline-side coordinate, and H is its height;
//! converting to the PDFKit adapter's top-left convention gives y = v - H.

use std::path::Path;
use std::process::Command;

use crate::FidelityError;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SyncTexRect {
    pub x_pt: f64,
    pub y_pt: f64,
    pub width_pt: f64,
    pub height_pt: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SyncTexBox {
    /// Zero-based PDF page index.
    pub page_index: usize,
    pub rect: SyncTexRect,
}

/// Map one physical TeX source line and column to its SyncTeX boxes.
///
/// A single source position can yield multiple boxes (for example a display
/// equation and its surrounding line), so callers must select or combine the
/// returned rectangles according to the semantic object being positioned.
pub fn query_source(
    tex_path: &Path,
    pdf_path: &Path,
    line: usize,
    column: usize,
) -> Result<Vec<SyncTexBox>, FidelityError> {
    if line == 0 || column == 0 {
        return Err(FidelityError("SyncTeX line and column are 1-based".into()));
    }
    // SyncTeX associates a source file by the path string stored at compile
    // time. On macOS, canonicalizing a temporary `/var/...` path changes it
    // to `/private/var/...`, which is a different string to SyncTeX even
    // though both paths resolve to the same file. Try the original spelling
    // first, then a canonical spelling for callers that compiled with one.
    let mut candidates = vec![tex_path.to_path_buf()];
    if let Ok(canonical) = tex_path.canonicalize() {
        if canonical != tex_path {
            candidates.push(canonical);
        }
    }
    let mut last_error = None;
    for source_path in candidates {
        let input = format!("{line}:{column}:{}", source_path.display());
        let output = Command::new("synctex")
            .arg("view")
            .arg("-i")
            .arg(input)
            .arg("-o")
            .arg(pdf_path)
            .output()
            .map_err(|error| {
                FidelityError(format!(
                    "cannot run synctex; install SyncTeX and add it to PATH: {error}"
                ))
            })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            let detail = if stderr.trim().is_empty() {
                stdout.trim()
            } else {
                stderr.trim()
            };
            last_error = Some(format!("SyncTeX query failed: {detail}"));
            continue;
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        match parse_output(&stdout) {
            Ok(boxes) => return Ok(boxes),
            Err(error) => last_error = Some(error.0),
        }
    }
    Err(FidelityError(last_error.unwrap_or_else(|| {
        "SyncTeX returned no usable source boxes for this location".into()
    })))
}

fn parse_output(output: &str) -> Result<Vec<SyncTexBox>, FidelityError> {
    let mut boxes = Vec::new();
    let mut page: Option<usize> = None;
    let mut h = None;
    let mut v = None;
    let mut width = None;
    let mut height = None;

    let flush = |boxes: &mut Vec<SyncTexBox>,
                 page: &mut Option<usize>,
                 h: &mut Option<f64>,
                 v: &mut Option<f64>,
                 width: &mut Option<f64>,
                 height: &mut Option<f64>|
     -> Result<(), FidelityError> {
        let values = (*page, *h, *v, *width, *height);
        let Some((page_value, h_value, v_value, width_value, height_value)) = values
            .0
            .zip(values.1)
            .zip(values.2)
            .zip(values.3)
            .zip(values.4)
            .map(|((((page, h), v), width), height)| (page, h, v, width, height))
        else {
            *page = None;
            *h = None;
            *v = None;
            *width = None;
            *height = None;
            return Ok(());
        };
        if page_value == 0
            || ![h_value, v_value, width_value, height_value]
                .iter()
                .all(|value| value.is_finite())
            || width_value <= 0.0
            || height_value <= 0.0
        {
            *page = None;
            *h = None;
            *v = None;
            *width = None;
            *height = None;
            return Ok(());
        }
        boxes.push(SyncTexBox {
            page_index: page_value - 1,
            rect: SyncTexRect {
                x_pt: h_value,
                y_pt: v_value - height_value,
                width_pt: width_value,
                height_pt: height_value,
            },
        });
        *page = None;
        *h = None;
        *v = None;
        *width = None;
        *height = None;
        Ok(())
    };

    for raw_line in output.lines() {
        let Some((key, raw_value)) = raw_line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let value = raw_value.trim();
        match key {
            "Page" => {
                flush(
                    &mut boxes,
                    &mut page,
                    &mut h,
                    &mut v,
                    &mut width,
                    &mut height,
                )?;
                page = value.parse::<usize>().ok();
            }
            "h" => h = parse_number(value),
            "v" => v = parse_number(value),
            "W" => width = parse_number(value),
            "H" => height = parse_number(value),
            _ => {}
        }
    }
    flush(
        &mut boxes,
        &mut page,
        &mut h,
        &mut v,
        &mut width,
        &mut height,
    )?;
    if boxes.is_empty() {
        return Err(FidelityError(
            "SyncTeX returned no usable source boxes for this location".into(),
        ));
    }
    Ok(boxes)
}

fn parse_number(value: &str) -> Option<f64> {
    value
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sync_tex_boxes_and_converts_to_top_left_points() {
        let output = "This is SyncTeX command line utility, version 1.5\nSyncTeX result begin\nOutput:/tmp/a.pdf\nPage:1\nx:97.7\ny:81.9\nh:72.0\nv:84.0\nW:468.0\nH:9.2\nbefore:\noffset:-1\nmiddle:\nafter:\nOutput:/tmp/a.pdf\nPage:1\nx:288.9\ny:89.8\nh:283.2\nv:94.7\nW:45.6\nH:9.4\nSyncTeX result end";
        let boxes = parse_output(output).unwrap();
        assert_eq!(boxes.len(), 2);
        assert_eq!(boxes[0].page_index, 0);
        assert!((boxes[0].rect.x_pt - 72.0).abs() < 0.001);
        assert!((boxes[0].rect.y_pt - 74.8).abs() < 0.001);
        assert_eq!(boxes[0].rect.width_pt, 468.0);
        assert!((boxes[1].rect.y_pt - 85.3).abs() < 0.001);
    }

    #[test]
    fn drops_empty_boundary_boxes_and_rejects_unmapped_locations() {
        let output = "Page:1\nh:72\nv:84\nW:468\nH:0\n";
        assert!(parse_output(output).is_err());
    }
}
