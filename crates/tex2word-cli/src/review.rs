use crate::argparse::Parsed;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tex2word_vision::{compare_dirs, ComparisonReport};

static NEXT_REVIEW_TEMP: AtomicU64 = AtomicU64::new(0);

pub fn run(args: &Parsed) -> i32 {
    let reference_input = args.get("reference_pages").unwrap();
    let candidate_input = args.get("candidate_pages").unwrap();
    let render_dpi = args
        .get("render_dpi")
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(144);
    if !(72..=300).contains(&render_dpi) {
        eprintln!("error: --render-dpi must be between 72 and 300");
        return 2;
    }
    let inputs = match prepare_inputs(reference_input, candidate_input, render_dpi) {
        Ok(inputs) => inputs,
        Err(error) => {
            eprintln!("error: {error}");
            return 2;
        }
    };
    let max_regions = args
        .get("max_regions")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(12)
        .min(64);
    let report = match compare_dirs(&inputs.reference_dir, &inputs.candidate_dir, max_regions) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("error: visual comparison failed: {error}");
            return 1;
        }
    };
    let mut result = serde_json::json!({
        "schema_version": 1,
        "reference_pages": inputs.reference_source,
        "candidate_pages": inputs.candidate_source,
        "comparison": report,
    });

    inputs.rewrite_temporary_page_paths(&mut result, &report);

    let output = args.get("output").unwrap_or("review.json");
    match serde_json::to_string_pretty(&result) {
        Ok(text) => {
            if let Err(error) = fs::write(output, format!("{text}{}", '\n')) {
                eprintln!("error: {output}: {error}");
                return 1;
            }
        }
        Err(error) => {
            eprintln!("error: cannot serialize review: {error}");
            return 1;
        }
    }
    eprintln!("wrote {output}");
    eprintln!(
        "pages: {}, mean absolute error: {:.5}, changed pixels: {:.2}%",
        report.compared_pages,
        report.mean_absolute_error,
        report.changed_ratio * 100.0
    );
    0
}

struct PreparedInputs {
    reference_dir: PathBuf,
    candidate_dir: PathBuf,
    reference_source: String,
    candidate_source: String,
    reference_pdf: Option<PathBuf>,
    candidate_pdf: Option<PathBuf>,
    _temp: Option<ReviewTempDir>,
}

struct ReviewTempDir(PathBuf);

impl ReviewTempDir {
    fn create() -> Result<Self, String> {
        for _ in 0..100 {
            let sequence = NEXT_REVIEW_TEMP.fetch_add(1, Ordering::Relaxed);
            let path =
                env::temp_dir().join(format!("tex2word-review-{}-{sequence}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(format!(
                        "cannot create review workspace {}: {error}",
                        path.display()
                    ));
                }
            }
        }
        Err("cannot allocate a unique review workspace".into())
    }
}

impl Drop for ReviewTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn prepare_inputs(reference: &str, candidate: &str, dpi: u32) -> Result<PreparedInputs, String> {
    let reference_path = Path::new(reference);
    let candidate_path = Path::new(candidate);
    if reference_path.is_dir() && candidate_path.is_dir() {
        return Ok(PreparedInputs {
            reference_dir: reference_path.to_path_buf(),
            candidate_dir: candidate_path.to_path_buf(),
            reference_source: reference.to_string(),
            candidate_source: candidate.to_string(),
            reference_pdf: None,
            candidate_pdf: None,
            _temp: None,
        });
    }
    if !reference_path.is_file()
        || !candidate_path.is_file()
        || !is_pdf_path(reference_path)
        || !is_pdf_path(candidate_path)
    {
        return Err(
            "inputs must be two image directories or two PDF files (export the Word/WPS document to PDF first)".into(),
        );
    }

    let temp = ReviewTempDir::create()?;
    let reference_dir = temp.0.join("reference-pages");
    let candidate_dir = temp.0.join("candidate-pages");
    tex2word_fidelity::pdfkit::extract(reference_path, &reference_dir, dpi)
        .map_err(|error| format!("cannot render reference PDF: {error}"))?;
    tex2word_fidelity::pdfkit::extract(candidate_path, &candidate_dir, dpi)
        .map_err(|error| format!("cannot render candidate PDF: {error}"))?;
    Ok(PreparedInputs {
        reference_dir,
        candidate_dir,
        reference_source: reference.to_string(),
        candidate_source: candidate.to_string(),
        reference_pdf: Some(reference_path.to_path_buf()),
        candidate_pdf: Some(candidate_path.to_path_buf()),
        _temp: Some(temp),
    })
}

fn is_pdf_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
}

impl PreparedInputs {
    fn rewrite_temporary_page_paths(
        &self,
        result: &mut serde_json::Value,
        report: &ComparisonReport,
    ) {
        let (Some(reference_pdf), Some(candidate_pdf)) =
            (self.reference_pdf.as_ref(), self.candidate_pdf.as_ref())
        else {
            return;
        };
        let Some(pages) = result
            .get_mut("comparison")
            .and_then(|comparison| comparison.get_mut("pages"))
            .and_then(serde_json::Value::as_array_mut)
        else {
            return;
        };
        for (page_json, page) in pages.iter_mut().zip(&report.pages) {
            page_json["reference"] =
                serde_json::json!(format!("{}#page={}", reference_pdf.display(), page.page));
            page_json["candidate"] =
                serde_json::json!(format!("{}#page={}", candidate_pdf.display(), page.page));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_pdf_inputs_case_insensitively() {
        assert!(is_pdf_path(Path::new("reference.PDF")));
        assert!(!is_pdf_path(Path::new("pages")));
        assert!(!is_pdf_path(Path::new("pages.png")));
    }
}
