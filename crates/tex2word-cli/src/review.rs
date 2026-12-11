use crate::argparse::Parsed;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tex2word_llm::{LlmClient, LlmConfig, Provider, VisionImage};
use tex2word_vision::{compare_dirs, difference_heatmap_png, ComparisonReport};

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

    if !args.flag("no_llm") {
        let max_pages = args
            .get("max_pages")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(4)
            .clamp(1, 8);
        let images = match review_images(&report, max_pages) {
            Ok(images) => images,
            Err(error) => {
                eprintln!("error: cannot load review images: {error}");
                return 1;
            }
        };
        let provider_setting = args
            .get("provider")
            .map(str::to_string)
            .or_else(|| env::var("TEX2WORD_LLM_PROVIDER").ok())
            .unwrap_or_else(|| "compatible".into());
        let providers = if provider_setting.eq_ignore_ascii_case("both") {
            vec![Provider::DeepSeek, Provider::OpenAi]
        } else {
            vec![Provider::parse(&provider_setting)]
        };
        let both = providers.len() > 1;
        let prompt = build_prompt(&report, max_pages);
        let system = "You are a document-fidelity diagnostician. Compare rendered LaTeX/PDF pages with rendered Word/WPS pages. Return JSON only. Diagnose visual causes and propose bounded, deterministic changes. Do not claim pixel identity when editable Word rendering is the cause. Never rewrite the DOCX binary directly.";
        let mut model_results = serde_json::Map::new();
        for provider in providers {
            let (api_url, api_key, model) = match provider_settings(args, provider, both) {
                Ok(settings) => settings,
                Err(error) => {
                    eprintln!("error: {error}");
                    return 2;
                }
            };
            let mut config = LlmConfig::new(provider, api_url, api_key.clone(), model.clone());
            if let Some(value) = env::var("TEX2WORD_LLM_TIMEOUT_SECS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
            {
                config.timeout = std::time::Duration::from_secs(value.max(1));
            }
            let client = match LlmClient::new(config) {
                Ok(client) => client,
                Err(error) => {
                    eprintln!("error: cannot initialize LLM client: {error}");
                    return 1;
                }
            };
            match client.complete_json(system, &prompt, &images) {
                Ok(value) => {
                    let validation_error = validate_diagnosis(&value, &report).err();
                    let value = redact_json(value, &[api_key.as_str()]);
                    model_results.insert(
                        provider.as_str().into(),
                        serde_json::json!({
                            "model": model,
                            "schema_valid": validation_error.is_none(),
                            "validation_error": validation_error,
                            "result": value
                        }),
                    );
                }
                Err(error) => {
                    eprintln!("error: {} review failed: {error}", provider.as_str());
                    return 1;
                }
            }
        }
        result["llm"] = serde_json::Value::Object(model_results);
    } else {
        result["llm"] = serde_json::Value::Null;
    }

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

/// Validate model output before exposing it as a usable review diagnosis.
/// Suggestions remain advisory and are never applied to a DOCX automatically.
fn validate_diagnosis(value: &serde_json::Value, report: &ComparisonReport) -> Result<(), String> {
    let object = value
        .as_object()
        .ok_or_else(|| "response root must be a JSON object".to_string())?;
    let findings = object
        .get("global_findings")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "global_findings must be an array".to_string())?;
    if findings.len() > 32 {
        return Err("global_findings may contain at most 32 items".into());
    }
    for (index, finding) in findings.iter().enumerate() {
        let finding = finding
            .as_object()
            .ok_or_else(|| format!("global_findings[{index}] must be an object"))?;
        validate_text(
            finding.get("type"),
            &format!("global_findings[{index}].type"),
            128,
        )?;
        validate_text(
            finding.get("severity"),
            &format!("global_findings[{index}].severity"),
            32,
        )?;
        validate_text(
            finding.get("evidence"),
            &format!("global_findings[{index}].evidence"),
            1000,
        )?;
        validate_confidence(
            finding.get("confidence"),
            &format!("global_findings[{index}]"),
        )?;
    }

    let regions = object
        .get("regions")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "regions must be an array".to_string())?;
    if regions.len() > 64 {
        return Err("regions may contain at most 64 items".into());
    }
    for (index, region) in regions.iter().enumerate() {
        let region = region
            .as_object()
            .ok_or_else(|| format!("regions[{index}] must be an object"))?;
        let number = |field: &str| {
            region
                .get(field)
                .and_then(serde_json::Value::as_u64)
                .ok_or_else(|| format!("regions[{index}].{field} must be a nonnegative integer"))
        };
        let page = usize::try_from(number("page")?)
            .map_err(|_| format!("regions[{index}].page is too large"))?;
        let x = number("x")?;
        let y = number("y")?;
        let width = number("width")?;
        let height = number("height")?;
        if width == 0 || height == 0 {
            return Err(format!(
                "regions[{index}] width and height must be positive"
            ));
        }
        let page_diff = report
            .pages
            .iter()
            .find(|candidate| candidate.page == page)
            .ok_or_else(|| format!("regions[{index}].page {page} has no paired page"))?;
        if x.saturating_add(width) > page_diff.width as u64
            || y.saturating_add(height) > page_diff.height as u64
        {
            return Err(format!("regions[{index}] is outside page {page}"));
        }
        validate_text(region.get("cause"), &format!("regions[{index}].cause"), 500)?;
        validate_text(
            region.get("suggested_change"),
            &format!("regions[{index}].suggested_change"),
            1000,
        )?;
        validate_confidence(region.get("confidence"), &format!("regions[{index}]"))?;
    }

    let actions = object
        .get("next_actions")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "next_actions must be an array".to_string())?;
    if actions.len() > 12 {
        return Err("next_actions may contain at most 12 items".into());
    }
    for (index, action) in actions.iter().enumerate() {
        validate_text(Some(action), &format!("next_actions[{index}]"), 500)?;
    }
    Ok(())
}

fn validate_text(
    value: Option<&serde_json::Value>,
    location: &str,
    max_chars: usize,
) -> Result<(), String> {
    let text = value
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("{location} must be a string"))?;
    if text.trim().is_empty() {
        return Err(format!("{location} must not be empty"));
    }
    if text.chars().count() > max_chars {
        return Err(format!("{location} must be at most {max_chars} characters"));
    }
    Ok(())
}

fn validate_confidence(value: Option<&serde_json::Value>, location: &str) -> Result<(), String> {
    let confidence = value
        .and_then(serde_json::Value::as_f64)
        .ok_or_else(|| format!("{location}.confidence must be a number from 0 to 1"))?;
    if !(0.0..=1.0).contains(&confidence) {
        return Err(format!(
            "{location}.confidence must be a number from 0 to 1"
        ));
    }
    Ok(())
}

fn provider_settings(
    args: &Parsed,
    provider: Provider,
    both: bool,
) -> Result<(String, String, String), String> {
    provider_settings_with(args, provider, both, env_value)
}

fn provider_settings_with(
    args: &Parsed,
    provider: Provider,
    both: bool,
    env_value: impl Fn(&str) -> Option<String>,
) -> Result<(String, String, String), String> {
    let provider_key = match provider {
        Provider::DeepSeek => "DEEPSEEK_API_KEY",
        Provider::OpenAi => "OPENAI_API_KEY",
        Provider::Compatible => "XINGCHI_API_KEY",
    };
    let (provider_url, default_url) = match provider {
        Provider::DeepSeek => ("DEEPSEEK_BASE_URL", "https://api.xingchiapi.com"),
        Provider::OpenAi => ("OPENAI_BASE_URL", "https://api.xingchiapi.com"),
        Provider::Compatible => ("XINGCHI_BASE_URL", "https://api.xingchiapi.com"),
    };
    let shared_url = args
        .get("api_url")
        .map(str::to_string)
        .or_else(|| env_value("TEX2WORD_LLM_API_URL"))
        .or_else(|| env_value("XINGCHI_BASE_URL"));
    let provider_url = env_value(provider_url);
    let provider_endpoint = shared_url.is_none() && provider_url.is_some();

    let api_key = if let Some(name) = args.get("api_key_env") {
        env_value(name).ok_or_else(|| format!("missing API key in environment variable {name}"))?
    } else {
        select_api_key(
            env_value("TEX2WORD_LLM_API_KEY"),
            env_value("XINGCHI_API_KEY"),
            env_value(provider_key),
            provider_endpoint,
        )
        .ok_or_else(|| {
                format!(
                    "missing API key; set TEX2WORD_LLM_API_KEY, XINGCHI_API_KEY, or {provider_key} (use --no-llm for local diff only)"
                )
            })?
    };
    let api_url = shared_url
        .or(provider_url)
        .unwrap_or_else(|| default_url.to_string());

    let (provider_model, default_model) = match provider {
        Provider::DeepSeek => ("DEEPSEEK_MODEL", "deepseek-v4.1-flash"),
        Provider::OpenAi => ("OPENAI_MODEL", "gpt-6.1-sol"),
        Provider::Compatible => ("XINGCHI_MODEL", "gpt-6.1-sol"),
    };
    let model = args
        .get("model")
        .map(str::to_string)
        .or_else(|| env_value(provider_model))
        .or_else(|| (!both).then(|| env_value("TEX2WORD_LLM_MODEL")).flatten())
        .or_else(|| (!both).then(|| env_value("XINGCHI_MODEL")).flatten())
        .unwrap_or_else(|| default_model.to_string());
    Ok((api_url, api_key, model))
}

fn env_value(name: &str) -> Option<String> {
    env::var(name).ok().filter(|value| !value.trim().is_empty())
}

fn select_api_key(
    shared: Option<String>,
    gateway: Option<String>,
    provider: Option<String>,
    provider_endpoint: bool,
) -> Option<String> {
    shared.or_else(|| {
        if provider_endpoint {
            provider.or(gateway)
        } else {
            gateway.or(provider)
        }
    })
}

fn redact_json(mut value: serde_json::Value, secrets: &[&str]) -> serde_json::Value {
    match &mut value {
        serde_json::Value::String(text) => {
            for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
                *text = text.replace(secret, "[REDACTED]");
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                *item = redact_json(std::mem::take(item), secrets);
            }
        }
        serde_json::Value::Object(fields) => {
            for item in fields.values_mut() {
                *item = redact_json(std::mem::take(item), secrets);
            }
        }
        _ => {}
    }
    value
}

fn build_prompt(report: &ComparisonReport, max_pages: usize) -> String {
    let pages = selected_pages(report, max_pages);
    let summaries = pages
        .iter()
        .enumerate()
        .map(|(index, page)| {
            serde_json::json!({
                "page": page.page,
                "image_order": [
                    {"index": index * 3 + 1, "kind": "PDF reference"},
                    {"index": index * 3 + 2, "kind": "Word/WPS candidate"},
                    {"index": index * 3 + 3, "kind": "difference heatmap"}
                ],
                "reference_dimensions": [page.width, page.height],
                "candidate_dimensions": [page.candidate_width, page.candidate_height],
                "dimensions_match": page.dimensions_match,
                "mean_absolute_error": page.mean_absolute_error,
                "changed_ratio": page.changed_ratio,
                "regions": page.regions
            })
        })
        .collect::<Vec<_>>();
    format!(
        "Image order is explicit below. Each page uses three consecutive images: PDF reference, Word/WPS candidate, then difference heatmap.\n\nDeterministic comparison summary:\n{}\n\nReturn JSON with global_findings (type, severity, evidence, confidence), regions (page, x, y, width, height, cause, suggested_change, confidence), and next_actions. Coordinates are pixels in the PDF reference image. Only report changes that can be checked by rerendering. Do not include file paths or credentials.\n\nPages considered: {}",
        serde_json::to_string_pretty(&summaries).unwrap_or_else(|_| "[]".into()),
        pages.len()
    )
}

fn review_images(report: &ComparisonReport, max_pages: usize) -> Result<Vec<VisionImage>, String> {
    const MODEL_IMAGE_MAX_SIDE: u32 = 2048;
    let selected = selected_pages(report, max_pages);
    let mut images = Vec::with_capacity(selected.len() * 3);
    for page in selected {
        images.push(
            VisionImage::from_path_scaled(&page.reference, MODEL_IMAGE_MAX_SIDE)
                .map_err(|e| e.to_string())?,
        );
        images.push(
            VisionImage::from_path_scaled(&page.candidate, MODEL_IMAGE_MAX_SIDE)
                .map_err(|e| e.to_string())?,
        );
        let heatmap =
            difference_heatmap_png(&page.reference, &page.candidate).map_err(|e| e.to_string())?;
        images.push(
            VisionImage::from_bytes_scaled(&heatmap, "image/png", MODEL_IMAGE_MAX_SIDE)
                .map_err(|e| e.to_string())?,
        );
    }
    Ok(images)
}

fn selected_pages(report: &ComparisonReport, max_pages: usize) -> Vec<&tex2word_vision::PageDiff> {
    let mut pages = report.pages.iter().collect::<Vec<_>>();
    pages.sort_by(|a, b| {
        let score_a = a.mean_absolute_error + if a.dimensions_match { 0.0 } else { 1.0 };
        let score_b = b.mean_absolute_error + if b.dimensions_match { 0.0 } else { 1.0 };
        score_b
            .total_cmp(&score_a)
            .then_with(|| b.changed_ratio.total_cmp(&a.changed_ratio))
    });
    pages.truncate(max_pages);
    pages.sort_by_key(|page| page.page);
    pages
}

#[cfg(test)]
mod tests {
    use super::*;
    use tex2word_vision::PageDiff;

    #[test]
    fn sends_the_worst_pages_first_then_restores_page_order() {
        let page = |page, error| PageDiff {
            page,
            reference: format!("pdf-{page}.png"),
            candidate: format!("word-{page}.png"),
            width: 100,
            height: 100,
            candidate_width: 100,
            candidate_height: 100,
            dimensions_match: true,
            mean_absolute_error: error,
            changed_ratio: error,
            regions: Vec::new(),
        };
        let report = ComparisonReport {
            schema_version: 1,
            page_count: 3,
            compared_pages: 3,
            missing_reference_pages: Vec::new(),
            missing_candidate_pages: Vec::new(),
            mean_absolute_error: 0.2,
            changed_ratio: 0.2,
            pages: vec![page(1, 0.1), page(2, 0.8), page(3, 0.3)],
        };
        let selected = selected_pages(&report, 2);
        assert_eq!(
            selected.iter().map(|page| page.page).collect::<Vec<_>>(),
            [2, 3]
        );
    }

    #[test]
    fn validates_model_regions_against_reference_page_bounds() {
        let report = ComparisonReport {
            schema_version: 1,
            page_count: 1,
            compared_pages: 1,
            missing_reference_pages: Vec::new(),
            missing_candidate_pages: Vec::new(),
            mean_absolute_error: 0.2,
            changed_ratio: 0.2,
            pages: vec![PageDiff {
                page: 1,
                reference: "pdf-1.png".into(),
                candidate: "word-1.png".into(),
                width: 100,
                height: 80,
                candidate_width: 100,
                candidate_height: 80,
                dimensions_match: true,
                mean_absolute_error: 0.2,
                changed_ratio: 0.2,
                regions: Vec::new(),
            }],
        };
        let mut diagnosis = serde_json::json!({
            "global_findings": [{
                "type": "font",
                "severity": "medium",
                "evidence": "glyphs are wider",
                "confidence": 0.8
            }],
            "regions": [{
                "page": 1,
                "x": 90,
                "y": 10,
                "width": 11,
                "height": 20,
                "cause": "font metrics",
                "suggested_change": "check the selected font",
                "confidence": 0.7
            }],
            "next_actions": ["render with the target Word application"]
        });

        assert!(validate_diagnosis(&diagnosis, &report).is_err());
        diagnosis["regions"][0]["width"] = serde_json::json!(10);
        assert!(validate_diagnosis(&diagnosis, &report).is_ok());
    }

    #[test]
    fn bounds_model_action_lists_and_text() {
        let report = ComparisonReport {
            schema_version: 1,
            page_count: 0,
            compared_pages: 0,
            missing_reference_pages: Vec::new(),
            missing_candidate_pages: Vec::new(),
            mean_absolute_error: 0.0,
            changed_ratio: 0.0,
            pages: Vec::new(),
        };
        let mut diagnosis = serde_json::json!({
            "global_findings": [],
            "regions": [],
            "next_actions": ["rerender and compare"]
        });
        assert!(validate_diagnosis(&diagnosis, &report).is_ok());
        diagnosis["next_actions"] = serde_json::json!([" "]);
        assert!(validate_diagnosis(&diagnosis, &report).is_err());
        diagnosis["next_actions"] = serde_json::json!(["x".repeat(501)]);
        assert!(validate_diagnosis(&diagnosis, &report).is_err());
        diagnosis["next_actions"] = serde_json::json!(vec!["action"; 13]);
        assert!(validate_diagnosis(&diagnosis, &report).is_err());
    }

    #[test]
    fn removes_credentials_from_nested_model_output() {
        let response = serde_json::json!({
            "evidence": "echoed token secret-value",
            "nested": ["secret-value", 12]
        });
        let redacted = redact_json(response, &["secret-value"]);
        assert_eq!(redacted["evidence"], "echoed token [REDACTED]");
        assert_eq!(redacted["nested"][0], "[REDACTED]");
    }

    #[test]
    fn prompt_maps_each_page_to_its_image_triplet_without_local_paths() {
        let report = ComparisonReport {
            schema_version: 1,
            page_count: 1,
            compared_pages: 1,
            missing_reference_pages: Vec::new(),
            missing_candidate_pages: Vec::new(),
            mean_absolute_error: 0.2,
            changed_ratio: 0.2,
            pages: vec![PageDiff {
                page: 1,
                reference: "/Users/private/source.pdf.png".into(),
                candidate: "/Users/private/output.docx.png".into(),
                width: 100,
                height: 80,
                candidate_width: 100,
                candidate_height: 80,
                dimensions_match: true,
                mean_absolute_error: 0.2,
                changed_ratio: 0.2,
                regions: Vec::new(),
            }],
        };
        let prompt = build_prompt(&report, 1);
        assert!(prompt.contains("PDF reference"));
        assert!(prompt.contains("Word/WPS candidate"));
        assert!(prompt.contains("difference heatmap"));
        assert!(!prompt.contains("/Users/private"));
    }

    #[test]
    fn recognizes_pdf_inputs_case_insensitively() {
        assert!(is_pdf_path(Path::new("reference.PDF")));
        assert!(!is_pdf_path(Path::new("pages")));
        assert!(!is_pdf_path(Path::new("pages.png")));
    }

    #[test]
    fn selects_credentials_that_match_the_selected_endpoint() {
        assert_eq!(
            select_api_key(
                None,
                Some("gateway-key".into()),
                Some("deepseek-key".into()),
                true
            ),
            Some("deepseek-key".into())
        );
        assert_eq!(
            select_api_key(
                None,
                Some("gateway-key".into()),
                Some("openai-key".into()),
                false
            ),
            Some("gateway-key".into())
        );
    }

    #[test]
    fn both_mode_uses_each_providers_endpoint_key_and_model() {
        let env = std::collections::HashMap::from([
            ("DEEPSEEK_BASE_URL", "https://deepseek.example/v1"),
            ("OPENAI_BASE_URL", "https://openai.example/v1"),
            ("DEEPSEEK_API_KEY", "deepseek-secret"),
            ("OPENAI_API_KEY", "openai-secret"),
            ("DEEPSEEK_MODEL", "deepseek-vision-test"),
            ("OPENAI_MODEL", "openai-vision-test"),
        ]);
        let lookup = |name: &str| env.get(name).map(|value| (*value).to_string());
        let args = Parsed::default();

        assert_eq!(
            provider_settings_with(&args, Provider::DeepSeek, true, lookup).unwrap(),
            (
                "https://deepseek.example/v1".into(),
                "deepseek-secret".into(),
                "deepseek-vision-test".into()
            )
        );
        assert_eq!(
            provider_settings_with(&args, Provider::OpenAi, true, lookup).unwrap(),
            (
                "https://openai.example/v1".into(),
                "openai-secret".into(),
                "openai-vision-test".into()
            )
        );
    }

    #[test]
    fn compatible_provider_uses_gateway_settings() {
        let env = std::collections::HashMap::from([
            ("XINGCHI_BASE_URL", "https://gateway.example/v1"),
            ("XINGCHI_API_KEY", "gateway-secret"),
            ("XINGCHI_MODEL", "gateway-vision-test"),
        ]);
        let lookup = |name: &str| env.get(name).map(|value| (*value).to_string());
        assert_eq!(
            provider_settings_with(&Parsed::default(), Provider::Compatible, false, lookup)
                .unwrap(),
            (
                "https://gateway.example/v1".into(),
                "gateway-secret".into(),
                "gateway-vision-test".into()
            )
        );
    }
}
