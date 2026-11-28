//! Safe renderer-backed visual repair iterations.
//!
//! A model may only return a small typed patch. Applying that patch remains an
//! explicit callback owned by the caller; this module never edits a DOCX or
//! executes model-provided text. Candidates are accepted only when the
//! deterministic visual score improves.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::fs;
use std::path::Path;
use tex2word_vision::ComparisonReport;

pub const MAX_ACTIONS: usize = 16;
pub const MAX_ROUNDS: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BoundedAction {
    SetFontFamily {
        target: String,
        value: String,
    },
    SetFontSizePt {
        target: String,
        value: f64,
    },
    SetParagraphSpacingPt {
        target: String,
        before: f64,
        after: f64,
    },
    SetMarginPt {
        target: String,
        top: f64,
        right: f64,
        bottom: f64,
        left: f64,
    },
    SetImageScalePercent {
        target: String,
        value: f64,
    },
    SetFormulaSpacingPt {
        target: String,
        value: f64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RepairPatch {
    pub schema_version: u32,
    pub actions: Vec<BoundedAction>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct ComparisonScore {
    pub mean_absolute_error: f64,
    pub changed_ratio: f64,
    pub missing_pages: usize,
    pub weighted: f64,
}

impl ComparisonScore {
    pub fn from_report(report: &ComparisonReport) -> Result<Self, IterationError> {
        if [report.mean_absolute_error, report.changed_ratio]
            .iter()
            .any(|value| !value.is_finite() || *value < 0.0)
        {
            return Err(IterationError::InvalidScore);
        }
        let missing_pages =
            report.missing_reference_pages.len() + report.missing_candidate_pages.len();
        let weighted = report.mean_absolute_error * 0.7
            + report.changed_ratio * 0.3
            + missing_pages as f64 * 2.0;
        Ok(Self {
            mean_absolute_error: report.mean_absolute_error,
            changed_ratio: report.changed_ratio,
            missing_pages,
            weighted,
        })
    }

    pub fn strictly_improves(self, previous: Self) -> bool {
        self.weighted + 1e-9 < previous.weighted
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct IterationRound {
    pub round: usize,
    pub actions: Vec<BoundedAction>,
    pub before: ComparisonScore,
    pub after: Option<ComparisonScore>,
    pub accepted: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct IterationReport {
    pub schema_version: u32,
    pub output_docx: String,
    pub initial: ComparisonScore,
    pub final_score: ComparisonScore,
    pub rounds: Vec<IterationRound>,
}

#[derive(Debug)]
pub enum IterationError {
    InvalidPatch(String),
    InvalidScore,
    Io(std::io::Error),
    Model(String),
    Apply(String),
    Render(String),
    Compare(String),
}

impl fmt::Display for IterationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPatch(message) => write!(f, "invalid repair patch: {message}"),
            Self::InvalidScore => f.write_str("comparison score contains a non-finite value"),
            Self::Io(error) => write!(f, "iteration I/O error: {error}"),
            Self::Model(error) => write!(f, "repair model failed: {error}"),
            Self::Apply(error) => write!(f, "repair application failed: {error}"),
            Self::Render(error) => write!(f, "candidate rendering failed: {error}"),
            Self::Compare(error) => write!(f, "candidate comparison failed: {error}"),
        }
    }
}
impl std::error::Error for IterationError {}
impl From<std::io::Error> for IterationError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

pub fn parse_patch(value: &Value) -> Result<RepairPatch, IterationError> {
    let object = value
        .as_object()
        .ok_or_else(|| invalid_root("root must be an object"))?;
    if object.get("schema_version").and_then(Value::as_u64) != Some(1) {
        return Err(invalid_root("schema_version must be 1"));
    }
    let actions = object
        .get("actions")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid_root("actions must be an array"))?;
    if actions.len() > MAX_ACTIONS {
        return Err(invalid_root(&format!(
            "at most {MAX_ACTIONS} actions are allowed"
        )));
    }
    Ok(RepairPatch {
        schema_version: 1,
        actions: actions
            .iter()
            .enumerate()
            .map(|(i, a)| parse_action(a, i))
            .collect::<Result<_, _>>()?,
    })
}

fn invalid_root(message: &str) -> IterationError {
    IterationError::InvalidPatch(message.into())
}
fn invalid(index: usize, message: &str) -> IterationError {
    IterationError::InvalidPatch(format!("actions[{index}]: {message}"))
}

fn parse_action(value: &Value, index: usize) -> Result<BoundedAction, IterationError> {
    let object = value
        .as_object()
        .ok_or_else(|| invalid(index, "action must be an object"))?;
    let kind = object
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(index, "type must be a string"))?;
    let target = object
        .get("target")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(index, "target must be a string"))?;
    validate_text(target, "target", index, 96)?;
    match kind {
        "set_font_family" => Ok(BoundedAction::SetFontFamily {
            target: target.into(),
            value: text(object, "value", index, 96)?,
        }),
        "set_font_size_pt" => Ok(BoundedAction::SetFontSizePt {
            target: target.into(),
            value: number(object, "value", index, 6.0, 72.0)?,
        }),
        "set_paragraph_spacing_pt" => Ok(BoundedAction::SetParagraphSpacingPt {
            target: target.into(),
            before: number(object, "before", index, 0.0, 72.0)?,
            after: number(object, "after", index, 0.0, 72.0)?,
        }),
        "set_margin_pt" => Ok(BoundedAction::SetMarginPt {
            target: target.into(),
            top: number(object, "top", index, 0.0, 216.0)?,
            right: number(object, "right", index, 0.0, 216.0)?,
            bottom: number(object, "bottom", index, 0.0, 216.0)?,
            left: number(object, "left", index, 0.0, 216.0)?,
        }),
        "set_image_scale_percent" => Ok(BoundedAction::SetImageScalePercent {
            target: target.into(),
            value: number(object, "value", index, 50.0, 150.0)?,
        }),
        "set_formula_spacing_pt" => Ok(BoundedAction::SetFormulaSpacingPt {
            target: target.into(),
            value: number(object, "value", index, 0.0, 24.0)?,
        }),
        other => Err(invalid(
            index,
            &format!("unsupported action type {other:?}"),
        )),
    }
}

fn text(
    object: &serde_json::Map<String, Value>,
    name: &str,
    index: usize,
    max: usize,
) -> Result<String, IterationError> {
    let value = object
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(index, &format!("{name} must be a string")))?;
    validate_text(value, name, index, max)?;
    Ok(value.into())
}
fn validate_text(value: &str, name: &str, index: usize, max: usize) -> Result<(), IterationError> {
    if value.trim().is_empty() {
        return Err(invalid(index, &format!("{name} must not be empty")));
    }
    if value.chars().count() > max {
        return Err(invalid(index, &format!("{name} is too long")));
    }
    if value.chars().any(char::is_control) {
        return Err(invalid(
            index,
            &format!("{name} contains a control character"),
        ));
    }
    Ok(())
}
fn number(
    object: &serde_json::Map<String, Value>,
    name: &str,
    index: usize,
    min: f64,
    max: f64,
) -> Result<f64, IterationError> {
    let value = object
        .get(name)
        .and_then(Value::as_f64)
        .ok_or_else(|| invalid(index, &format!("{name} must be a number")))?;
    if !value.is_finite() || !(min..=max).contains(&value) {
        return Err(invalid(
            index,
            &format!("{name} must be finite and between {min} and {max}"),
        ));
    }
    Ok(value)
}

// Keep the four independently fallible operations injectable for offline tests.
#[allow(clippy::too_many_arguments)]
pub fn run_iterations<M, A, R, C>(
    initial_docx: &Path,
    reference_pdf: &Path,
    workdir: &Path,
    output_docx: &Path,
    initial_report: ComparisonReport,
    max_rounds: usize,
    mut suggest: M,
    mut apply: A,
    mut render: R,
    mut compare: C,
) -> Result<IterationReport, IterationError>
where
    M: FnMut(&ComparisonReport) -> Result<Value, String>,
    A: FnMut(&Path, &[BoundedAction], &Path) -> Result<(), String>,
    R: FnMut(&Path, &Path) -> Result<(), String>,
    C: FnMut(&Path, &Path) -> Result<ComparisonReport, String>,
{
    if !initial_docx.is_file() {
        return Err(IterationError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("input DOCX not found: {}", initial_docx.display()),
        )));
    }
    if !reference_pdf.is_file() {
        return Err(IterationError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("reference PDF not found: {}", reference_pdf.display()),
        )));
    }
    fs::create_dir_all(workdir)?;
    let current_docx = workdir.join("current.docx");
    fs::copy(initial_docx, &current_docx)?;
    let mut current_report = initial_report;
    let initial = ComparisonScore::from_report(&current_report)?;
    let mut current_score = initial;
    let mut rounds = Vec::new();
    for round in 1..=max_rounds.min(MAX_ROUNDS) {
        let patch = parse_patch(&suggest(&current_report).map_err(IterationError::Model)?)?;
        if patch.actions.is_empty() {
            rounds.push(IterationRound {
                round,
                actions: Vec::new(),
                before: current_score,
                after: None,
                accepted: false,
                reason: "model returned no actions".into(),
            });
            break;
        }
        let candidate_docx = workdir.join(format!("candidate-{round}.docx"));
        let candidate_pdf = workdir.join(format!("candidate-{round}.pdf"));
        let _ = fs::remove_file(&candidate_docx);
        let _ = fs::remove_file(&candidate_pdf);
        apply(&current_docx, &patch.actions, &candidate_docx).map_err(IterationError::Apply)?;
        render(&candidate_docx, &candidate_pdf).map_err(IterationError::Render)?;
        let candidate_report =
            compare(reference_pdf, &candidate_pdf).map_err(IterationError::Compare)?;
        let candidate_score = ComparisonScore::from_report(&candidate_report)?;
        let accepted = candidate_score.strictly_improves(current_score);
        rounds.push(IterationRound {
            round,
            actions: patch.actions.clone(),
            before: current_score,
            after: Some(candidate_score),
            accepted,
            reason: if accepted {
                "candidate score improved"
            } else {
                "candidate score did not improve; rolled back"
            }
            .into(),
        });
        if !accepted {
            let _ = fs::remove_file(&candidate_docx);
            let _ = fs::remove_file(&candidate_pdf);
            break;
        }
        fs::rename(&candidate_docx, &current_docx)?;
        let _ = fs::remove_file(&candidate_pdf);
        current_report = candidate_report;
        current_score = candidate_score;
    }
    if let Some(parent) = output_docx
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    fs::copy(&current_docx, output_docx)?;
    Ok(IterationReport {
        schema_version: 1,
        output_docx: output_docx.display().to_string(),
        initial,
        final_score: current_score,
        rounds,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEST_DIR: AtomicU64 = AtomicU64::new(0);

    fn report(mae: f64) -> ComparisonReport {
        ComparisonReport {
            schema_version: 1,
            page_count: 1,
            compared_pages: 1,
            missing_reference_pages: Vec::new(),
            missing_candidate_pages: Vec::new(),
            mean_absolute_error: mae,
            changed_ratio: mae,
            pages: Vec::new(),
        }
    }

    #[test]
    fn parses_and_bounds_actions() {
        let patch = parse_patch(&serde_json::json!({"schema_version": 1, "actions": [{"type": "set_font_size_pt", "target": "body", "value": 10.5}]})).unwrap();
        assert_eq!(patch.actions.len(), 1);
        assert!(parse_patch(&serde_json::json!({"schema_version": 1, "actions": [{"type": "set_font_size_pt", "target": "body", "value": 100.0}]})).is_err());
    }

    #[test]
    fn rejects_unknown_or_oversized_actions() {
        assert!(parse_patch(&serde_json::json!({"schema_version": 1, "actions": [{"type": "rewrite_xml", "target": "body", "value": "x"}]})).is_err());
        let actions = (0..=MAX_ACTIONS).map(|_| serde_json::json!({"type": "set_font_size_pt", "target": "body", "value": 10.0})).collect::<Vec<_>>();
        assert!(
            parse_patch(&serde_json::json!({"schema_version": 1, "actions": actions})).is_err()
        );
    }

    #[test]
    fn rejects_non_improving_candidate_and_keeps_last_accepted_docx() {
        let dir = std::env::temp_dir().join(format!(
            "tex2word-iterate-test-{}-{}",
            std::process::id(),
            NEXT_TEST_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let input = dir.join("input.docx");
        let output = dir.join("output.docx");
        let reference = dir.join("reference.pdf");
        fs::write(&input, b"base").unwrap();
        fs::write(&reference, b"pdf").unwrap();
        let calls = Rc::new(Cell::new(0));
        let compare_calls = calls.clone();
        let result = run_iterations(&input, &reference, &dir.join("work"), &output, report(1.0), 3,
            |_| Ok(serde_json::json!({"schema_version": 1, "actions": [{"type": "set_font_size_pt", "target": "body", "value": 10.0}]})),
            |source, _, destination| fs::copy(source, destination).map(|_| ()).map_err(|e| e.to_string()),
            |_, pdf| fs::write(pdf, b"candidate").map_err(|e| e.to_string()),
            move |_, _| { let n = compare_calls.get(); compare_calls.set(n + 1); Ok(report(if n == 0 { 0.5 } else { 0.75 })) },
        ).unwrap();
        assert_eq!(result.rounds.len(), 2);
        assert!(result.rounds[0].accepted);
        assert!(!result.rounds[1].accepted);
        assert_eq!(fs::read(output).unwrap(), b"base");
        fs::remove_dir_all(dir).unwrap();
    }
}
