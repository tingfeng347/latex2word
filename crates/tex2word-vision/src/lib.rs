//! Deterministic visual comparison for rendered PDF and Word pages.
//!
//! The comparison is intentionally independent of an LLM: it supplies stable
//! metrics and bounded regions to the model, and can be used as a gate before
//! accepting any model-proposed change.

use image::{imageops::FilterType, DynamicImage, GenericImageView};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum VisionError {
    Io(std::io::Error),
    Image(image::ImageError),
    Invalid(String),
}

impl fmt::Display for VisionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "I/O error: {e}"),
            Self::Image(e) => write!(f, "image error: {e}"),
            Self::Invalid(e) => f.write_str(e),
        }
    }
}
impl std::error::Error for VisionError {}
impl From<std::io::Error> for VisionError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<image::ImageError> for VisionError {
    fn from(e: image::ImageError) -> Self {
        Self::Image(e)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffRegion {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub score: f64,
    pub changed_ratio: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageDiff {
    pub page: usize,
    pub reference: String,
    pub candidate: String,
    pub width: u32,
    pub height: u32,
    pub candidate_width: u32,
    pub candidate_height: u32,
    pub dimensions_match: bool,
    pub mean_absolute_error: f64,
    pub changed_ratio: f64,
    pub regions: Vec<DiffRegion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComparisonReport {
    pub schema_version: u32,
    pub page_count: usize,
    pub compared_pages: usize,
    pub missing_reference_pages: Vec<String>,
    pub missing_candidate_pages: Vec<String>,
    pub mean_absolute_error: f64,
    pub changed_ratio: f64,
    pub pages: Vec<PageDiff>,
}

impl ComparisonReport {
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
}

/// Compare two directories of rendered page images. Consistently numbered
/// files are paired by page number, so `page-1.png` and `page-01.png` compare
/// correctly and missing middle pages are reported. Arbitrary names fall back
/// to their natural sorted position with sequential page identifiers. Duplicate
/// page numbers are rejected when numeric pairing applies, as are two empty
/// inputs. A single empty input is reported as missing pages.
///
/// For pages with different dimensions, both error metrics are at least
/// `1 - min(w1, w2) * min(h1, h2) / (max(w1, w2) * max(h1, h2))`:
/// the fraction outside the shared rectangle in their bounding rectangle.
/// This structural penalty is symmetric and prevents resizing from hiding a
/// page-size change. The metrics therefore include more than pixel differences;
/// regions and heatmaps continue to describe differences after resizing.
pub fn compare_dirs(
    reference_dir: impl AsRef<Path>,
    candidate_dir: impl AsRef<Path>,
    max_regions: usize,
) -> Result<ComparisonReport, VisionError> {
    let reference = image_paths(reference_dir.as_ref())?;
    let candidate = image_paths(candidate_dir.as_ref())?;
    if reference.is_empty() && candidate.is_empty() {
        return Err(VisionError::Invalid(
            "no page images found in either comparison directory".into(),
        ));
    }
    let pairs = pair_page_paths(&reference, &candidate)?;
    let page_count = pairs.len();
    let mut pages = Vec::new();
    let mut missing_reference_pages = Vec::new();
    let mut missing_candidate_pages = Vec::new();
    let mut error_sum = 0.0;
    let mut changed_sum = 0.0;
    let mut pixel_count = 0.0;

    for (page, reference_path, candidate_path) in pairs {
        let (Some(reference_path), Some(candidate_path)) = (reference_path, candidate_path) else {
            if let Some(reference_path) = reference_path {
                missing_candidate_pages.push(reference_path.display().to_string());
            }
            if let Some(candidate_path) = candidate_path {
                missing_reference_pages.push(candidate_path.display().to_string());
            }
            continue;
        };
        let reference_image = image::open(reference_path)?;
        let candidate_image = image::open(candidate_path)?;
        let page = compare_page(
            page,
            reference_path,
            candidate_path,
            &reference_image,
            &candidate_image,
            max_regions,
        );
        let pixels = (page.width as f64) * (page.height as f64);
        error_sum += page.mean_absolute_error * pixels;
        changed_sum += page.changed_ratio * pixels;
        pixel_count += pixels;
        pages.push(page);
    }

    let missing_page_count = missing_reference_pages.len() + missing_candidate_pages.len();
    let missing_penalty = missing_page_count as f64 / page_count as f64;
    Ok(ComparisonReport {
        schema_version: 1,
        page_count,
        compared_pages: pages.len(),
        missing_reference_pages,
        missing_candidate_pages,
        mean_absolute_error: if pixel_count == 0.0 {
            missing_penalty
        } else {
            (error_sum / pixel_count).max(missing_penalty)
        },
        changed_ratio: if pixel_count == 0.0 {
            missing_penalty
        } else {
            (changed_sum / pixel_count).max(missing_penalty)
        },
        pages,
    })
}

pub fn image_paths(dir: impl AsRef<Path>) -> Result<Vec<PathBuf>, VisionError> {
    let dir = dir.as_ref();
    let mut paths = fs::read_dir(dir)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            matches!(
                path.extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "gif"
            )
        })
        .collect::<Vec<_>>();
    paths.sort_by_key(|path| natural_page_key(path));
    Ok(paths)
}

/// Create an alpha-red difference overlay at the reference page dimensions.
/// It is intended for visual triage, not as the fidelity score itself.
pub fn difference_heatmap(
    reference_path: impl AsRef<Path>,
    candidate_path: impl AsRef<Path>,
) -> Result<DynamicImage, VisionError> {
    let reference = image::open(reference_path)?;
    let candidate = image::open(candidate_path)?;
    let (width, height) = reference.dimensions();
    let reference = reference.to_rgb8();
    let candidate = if candidate.dimensions() == (width, height) {
        candidate.to_rgb8()
    } else {
        candidate
            .resize_exact(width, height, FilterType::Lanczos3)
            .to_rgb8()
    };
    let mut overlay = image::RgbImage::new(width, height);
    for y in 0..height {
        for x in 0..width {
            let a = reference.get_pixel(x, y);
            let b = candidate.get_pixel(x, y);
            let difference = ((a[0] as i16 - b[0] as i16).unsigned_abs()
                + (a[1] as i16 - b[1] as i16).unsigned_abs()
                + (a[2] as i16 - b[2] as i16).unsigned_abs()) as u32;
            let strength = (difference / 3) as f32 / 255.0;
            let gray = ((a[0] as f32 + a[1] as f32 + a[2] as f32) / 3.0) * 0.65;
            let red = (gray * (1.0 - strength) + 255.0 * strength).round() as u8;
            let green_blue = (gray * (1.0 - strength)).round() as u8;
            overlay.put_pixel(x, y, image::Rgb([red, green_blue, green_blue]));
        }
    }
    Ok(DynamicImage::ImageRgb8(overlay))
}

pub fn difference_heatmap_png(
    reference_path: impl AsRef<Path>,
    candidate_path: impl AsRef<Path>,
) -> Result<Vec<u8>, VisionError> {
    let image = difference_heatmap(reference_path, candidate_path)?;
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png)?;
    Ok(bytes.into_inner())
}

fn natural_page_key(path: &Path) -> (u64, String) {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let number = stem
        .split(|c: char| !c.is_ascii_digit())
        .rfind(|part| !part.is_empty())
        .and_then(|part| part.parse::<u64>().ok())
        .unwrap_or(u64::MAX);
    (number, stem.to_ascii_lowercase())
}

fn page_number(path: &Path) -> Option<u64> {
    let number = natural_page_key(path).0;
    (number > 0 && number != u64::MAX).then_some(number)
}

type PagePair<'a> = (usize, Option<&'a PathBuf>, Option<&'a PathBuf>);

fn pair_page_paths<'a>(
    reference: &'a [PathBuf],
    candidate: &'a [PathBuf],
) -> Result<Vec<PagePair<'a>>, VisionError> {
    // Numeric page names are authoritative only when both inputs use them
    // consistently. Otherwise preserve the documented sorted-position
    // behavior for arbitrary image directory names.
    let use_page_numbers = !reference.is_empty()
        && !candidate.is_empty()
        && reference.iter().all(|path| page_number(path).is_some())
        && candidate.iter().all(|path| page_number(path).is_some());
    if use_page_numbers {
        for (label, paths) in [("reference", reference), ("candidate", candidate)] {
            let mut numbered_paths = std::collections::BTreeMap::new();
            for path in paths {
                let number = page_number(path).unwrap();
                if let Some(previous) = numbered_paths.insert(number, path) {
                    return Err(VisionError::Invalid(format!(
                        "duplicate page number {number} in {label} images: {} and {}",
                        previous.display(),
                        path.display()
                    )));
                }
            }
        }
    }
    let mut used_candidates = vec![false; candidate.len()];
    let mut pairs = Vec::with_capacity(reference.len().max(candidate.len()));

    for (reference_index, reference_path) in reference.iter().enumerate() {
        let reference_number = page_number(reference_path);
        let candidate_index = if use_page_numbers {
            candidate
                .iter()
                .enumerate()
                .find(|(index, candidate_path)| {
                    !used_candidates[*index] && page_number(candidate_path) == reference_number
                })
                .map(|(index, _)| index)
        } else {
            candidate
                .get(reference_index)
                .map(|_| reference_index)
                .filter(|index| !used_candidates[*index])
        };

        let page = if use_page_numbers {
            reference_number
                .and_then(|number| usize::try_from(number).ok())
                .unwrap_or(reference_index + 1)
        } else {
            reference_index + 1
        };
        if let Some(candidate_index) = candidate_index {
            used_candidates[candidate_index] = true;
            pairs.push((
                page,
                Some(reference_path),
                Some(&candidate[candidate_index]),
            ));
        } else {
            pairs.push((page, Some(reference_path), None));
        }
    }

    for (candidate_index, candidate_path) in candidate.iter().enumerate() {
        if used_candidates[candidate_index] {
            continue;
        }
        let page = if use_page_numbers {
            page_number(candidate_path)
                .and_then(|number| usize::try_from(number).ok())
                .unwrap_or(candidate_index + 1)
        } else {
            candidate_index + 1
        };
        pairs.push((page, None, Some(candidate_path)));
    }

    pairs.sort_by_key(|(page, _, _)| *page);
    Ok(pairs)
}

fn compare_page(
    page: usize,
    reference_path: &Path,
    candidate_path: &Path,
    reference: &DynamicImage,
    candidate: &DynamicImage,
    max_regions: usize,
) -> PageDiff {
    let (width, height) = reference.dimensions();
    let (candidate_width, candidate_height) = candidate.dimensions();
    let dimensions_match = (candidate_width, candidate_height) == (width, height);
    let shared_area = (width.min(candidate_width) as f64) * (height.min(candidate_height) as f64);
    let bounding_area = (width.max(candidate_width) as f64) * (height.max(candidate_height) as f64);
    let dimension_penalty = 1.0 - shared_area / bounding_area;
    let reference = reference.to_rgb8();
    let candidate = if dimensions_match {
        candidate.to_rgb8()
    } else {
        candidate
            .resize_exact(width, height, FilterType::Lanczos3)
            .to_rgb8()
    };
    let tile = 32u32;
    let mut tiles = Vec::new();
    let mut mae = 0.0;
    let mut changed = 0.0;
    let mut pixels = 0.0;
    let threshold = 18.0 / 255.0;
    for y0 in (0..height).step_by(tile as usize) {
        for x0 in (0..width).step_by(tile as usize) {
            let x1 = (x0 + tile).min(width);
            let y1 = (y0 + tile).min(height);
            let mut tile_error = 0.0;
            let mut tile_changed = 0.0;
            let mut tile_pixels = 0.0;
            for y in y0..y1 {
                for x in x0..x1 {
                    let a = reference.get_pixel(x, y);
                    let b = candidate.get_pixel(x, y);
                    let d = ((a[0] as f64 - b[0] as f64).abs()
                        + (a[1] as f64 - b[1] as f64).abs()
                        + (a[2] as f64 - b[2] as f64).abs())
                        / (3.0 * 255.0);
                    tile_error += d;
                    tile_changed += f64::from(d > threshold);
                    tile_pixels += 1.0;
                }
            }
            mae += tile_error;
            changed += tile_changed;
            pixels += tile_pixels;
            if tile_error > 0.0 {
                tiles.push((
                    tile_error / tile_pixels,
                    tile_changed / tile_pixels,
                    x0,
                    y0,
                    x1 - x0,
                    y1 - y0,
                ));
            }
        }
    }
    tiles.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let regions = tiles
        .into_iter()
        .take(max_regions)
        .map(|(score, changed_ratio, x, y, width, height)| DiffRegion {
            x,
            y,
            width,
            height,
            score,
            changed_ratio,
        })
        .collect();
    PageDiff {
        page,
        reference: reference_path.display().to_string(),
        candidate: candidate_path.display().to_string(),
        width,
        height,
        candidate_width,
        candidate_height,
        dimensions_match,
        mean_absolute_error: (if pixels == 0.0 { 0.0 } else { mae / pixels })
            .max(dimension_penalty),
        changed_ratio: (if pixels == 0.0 { 0.0 } else { changed / pixels }).max(dimension_penalty),
        regions,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TestDirs {
        root: PathBuf,
        reference: PathBuf,
        candidate: PathBuf,
    }

    impl TestDirs {
        fn new() -> Self {
            static NEXT_TEST_DIR: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(0);
            let sequence = NEXT_TEST_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "tex2word-vision-regression-{}-{sequence}",
                std::process::id()
            ));
            fs::create_dir(&root).unwrap();
            let reference = root.join("reference");
            let candidate = root.join("candidate");
            fs::create_dir(&reference).unwrap();
            fs::create_dir(&candidate).unwrap();
            Self {
                root,
                reference,
                candidate,
            }
        }
    }

    impl Drop for TestDirs {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn rejects_empty_comparison_instead_of_reporting_perfect_match() {
        let dirs = TestDirs::new();
        let error = compare_dirs(&dirs.reference, &dirs.candidate, 4).unwrap_err();
        assert!(matches!(error, VisionError::Invalid(_)));
        assert!(error.to_string().contains("no page images"));
    }

    #[test]
    fn rejects_duplicate_numeric_page_numbers_in_either_input() {
        for duplicate_reference in [true, false] {
            let dirs = TestDirs::new();
            let image = RgbImage::from_pixel(4, 4, Rgb([255, 255, 255]));
            for dir in [&dirs.reference, &dirs.candidate] {
                image.save(dir.join("page-1.png")).unwrap();
            }
            let duplicate_dir = if duplicate_reference {
                &dirs.reference
            } else {
                &dirs.candidate
            };
            image.save(duplicate_dir.join("page-01.png")).unwrap();
            let error = compare_dirs(&dirs.reference, &dirs.candidate, 4).unwrap_err();
            assert!(matches!(error, VisionError::Invalid(_)));
            let message = error.to_string();
            assert!(message.contains("duplicate page number 1"), "{message}");
            assert!(message.contains("page-1.png"), "{message}");
            assert!(message.contains("page-01.png"), "{message}");
        }
    }

    #[test]
    fn penalizes_dimensions_even_when_resized_pixels_match() {
        let dirs = TestDirs::new();
        RgbImage::from_pixel(4, 4, Rgb([255, 255, 255]))
            .save(dirs.reference.join("page-1.png"))
            .unwrap();
        RgbImage::from_pixel(8, 4, Rgb([255, 255, 255]))
            .save(dirs.candidate.join("page-1.png"))
            .unwrap();

        for (reference, candidate) in [
            (&dirs.reference, &dirs.candidate),
            (&dirs.candidate, &dirs.reference),
        ] {
            let report = compare_dirs(reference, candidate, 4).unwrap();
            assert_eq!(report.compared_pages, 1);
            assert!(!report.pages[0].dimensions_match);
            assert_eq!(report.pages[0].mean_absolute_error, 0.5);
            assert_eq!(report.pages[0].changed_ratio, 0.5);
            assert_eq!(report.mean_absolute_error, 0.5);
            assert_eq!(report.changed_ratio, 0.5);
        }
    }

    #[test]
    fn assigns_unique_sequential_pages_when_names_require_position_pairing() {
        let dirs = TestDirs::new();
        let image = RgbImage::new(4, 4);
        for name in ["chapter-1.png", "section-1.png", "cover.png"] {
            image.save(dirs.reference.join(name)).unwrap();
        }
        for name in ["a.png", "b.png", "c.png"] {
            image.save(dirs.candidate.join(name)).unwrap();
        }
        let report = compare_dirs(&dirs.reference, &dirs.candidate, 4).unwrap();
        assert_eq!(
            report
                .pages
                .iter()
                .map(|page| page.page)
                .collect::<Vec<_>>(),
            [1, 2, 3]
        );
        assert_eq!(report.changed_ratio, 0.0);
    }

    #[test]
    fn preserves_missing_page_penalty_when_only_one_input_is_empty() {
        let dirs = TestDirs::new();
        RgbImage::new(4, 4)
            .save(dirs.reference.join("page-1.png"))
            .unwrap();
        for (reference, candidate, missing_reference, missing_candidate) in [
            (&dirs.reference, &dirs.candidate, 0, 1),
            (&dirs.candidate, &dirs.reference, 1, 0),
        ] {
            let report = compare_dirs(reference, candidate, 4).unwrap();
            assert_eq!(report.page_count, 1);
            assert_eq!(report.compared_pages, 0);
            assert_eq!(report.missing_reference_pages.len(), missing_reference);
            assert_eq!(report.missing_candidate_pages.len(), missing_candidate);
            assert_eq!(report.mean_absolute_error, 1.0);
            assert_eq!(report.changed_ratio, 1.0);
        }
    }

    #[test]
    fn compares_identical_pages_as_zero() {
        let root = std::env::temp_dir().join(format!(
            "tex2word-vision-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let mut image = RgbImage::new(4, 4);
        image.put_pixel(1, 1, Rgb([255, 0, 0]));
        image.save(a.join("page-1.png")).unwrap();
        image.save(b.join("page-01.png")).unwrap();
        let report = compare_dirs(&a, &b, 4).unwrap();
        assert_eq!(report.compared_pages, 1);
        assert_eq!(report.changed_ratio, 0.0);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn reports_changed_pixels_and_red_heatmap() {
        let root = std::env::temp_dir().join(format!(
            "tex2word-vision-diff-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let reference = RgbImage::from_pixel(64, 64, Rgb([255, 255, 255]));
        let mut candidate = reference.clone();
        for y in 16..32 {
            for x in 16..32 {
                candidate.put_pixel(x, y, Rgb([0, 0, 0]));
            }
        }
        reference.save(a.join("page-1.png")).unwrap();
        candidate.save(b.join("page-1.png")).unwrap();
        let report = compare_dirs(&a, &b, 4).unwrap();
        assert!(report.changed_ratio > 0.0);
        assert!(!report.pages[0].regions.is_empty());
        let heatmap = difference_heatmap(a.join("page-1.png"), b.join("page-1.png"))
            .unwrap()
            .to_rgb8();
        let diff = heatmap.get_pixel(20, 20);
        let same = heatmap.get_pixel(2, 2);
        assert!(diff[0] > diff[1]);
        assert!(same[0] >= same[1]);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn penalizes_unpaired_pages() {
        let root = std::env::temp_dir().join(format!(
            "tex2word-vision-pages-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        RgbImage::new(2, 2).save(a.join("page-1.png")).unwrap();
        RgbImage::new(2, 2).save(a.join("page-2.png")).unwrap();
        RgbImage::new(2, 2).save(b.join("page-1.png")).unwrap();
        let report = compare_dirs(&a, &b, 4).unwrap();
        assert_eq!(report.compared_pages, 1);
        assert_eq!(report.missing_candidate_pages.len(), 1);
        assert!(report.changed_ratio > 0.0);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn matches_pages_by_numeric_name_instead_of_directory_position() {
        let root = std::env::temp_dir().join(format!(
            "tex2word-vision-page-names-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let reference = root.join("reference");
        let candidate = root.join("candidate");
        fs::create_dir_all(&reference).unwrap();
        fs::create_dir_all(&candidate).unwrap();
        RgbImage::from_pixel(2, 2, Rgb([255, 255, 255]))
            .save(reference.join("page-1.png"))
            .unwrap();
        RgbImage::from_pixel(2, 2, Rgb([255, 255, 255]))
            .save(reference.join("page-2.png"))
            .unwrap();
        RgbImage::from_pixel(2, 2, Rgb([255, 255, 255]))
            .save(candidate.join("page-1.png"))
            .unwrap();
        RgbImage::from_pixel(2, 2, Rgb([255, 255, 255]))
            .save(candidate.join("page-3.png"))
            .unwrap();

        let report = compare_dirs(&reference, &candidate, 4).unwrap();
        assert_eq!(report.compared_pages, 1);
        assert_eq!(report.missing_candidate_pages.len(), 1);
        assert_eq!(report.missing_reference_pages.len(), 1);
        assert!(report.missing_candidate_pages[0].ends_with("page-2.png"));
        assert!(report.missing_reference_pages[0].ends_with("page-3.png"));
        let _ = fs::remove_dir_all(root);
    }
}
