//! Evaluated TeX layout, bound to the files used by the reference build.
//!
//! This is a file-conversion input: accepting it for an unrelated in-memory
//! source would erase its provenance. Invalid metadata fails before output.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};

use tex2word_ir::json::{self, Value};

#[derive(Debug)]
pub(crate) struct ResolvedLayout {
    project_root: PathBuf,
    pub columns: i64,
    /// Executed state before body declarations, distinct from the dominant
    /// paragraph layout selected by the collector. Legacy sidecars can omit it.
    pub initial_columns: Option<i64>,
    pub column_gap_twips: i64,
    pub page_size: Vec<(String, String)>,
    pub margins: Vec<(String, String)>,
    /// Defer positional validity until this captured anchor is actually used
    /// for a generated plain PAGE footer; other page styles can omit it.
    pub plain_footer_distance_twips: Option<Result<i64, String>>,
    pub font_points: f64,
    pub leading_points: f64,
    pub paragraph_after_twips: Option<i64>,
    pub paragraph_indent_twips: Option<i64>,
    pub typography: Option<ResolvedTypography>,
    pub headings: Option<crate::source_heading_layout::Headings>,
    pub engine: String,
    pub capture: String,
    pub sidecar_sha256: String,
    pub input_count: usize,
    pub asymmetric_margins: bool,
    pub has_margin_notes: bool,
    pub has_layout_variations: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ResolvedFont {
    pub font_size_sp: i64,
    /// Executed East-Asian font size, when the engine can observe it without
    /// changing the reference PDF. Legacy sidecars omit this evidence.
    pub cjk_font_size_sp: Option<i64>,
    pub after_heading_indent: Option<bool>,
    pub baseline_skip_sp: i64,
    pub series: String,
    pub shape: String,
}

impl ResolvedFont {
    pub fn font_points(&self) -> f64 {
        word_points(self.font_size_sp)
    }

    pub fn leading_points(&self) -> Option<f64> {
        (self.baseline_skip_sp > 0).then(|| word_points(self.baseline_skip_sp))
    }
}

impl ResolvedTypography {
    /// Preserve only heading-level decisions on which all roles agree. The
    /// frontend maps paragraph/subparagraph to a shared Word heading level.
    pub fn after_heading_indents(&self, source: &str) -> HashMap<i64, bool> {
        let book = crate::typography::book_source(source);
        let level = |role: &str| {
            crate::typography::role_style(role, book)
                .and_then(|id| id.strip_prefix("Heading"))
                .and_then(|level| level.parse::<i64>().ok())
        };
        let mut values = HashMap::new();
        let mut blocked = HashSet::new();
        for role in self.mixed_roles.iter().chain(&self.incomplete_roles) {
            if let Some(level) = level(role) {
                blocked.insert(level);
            }
        }
        for (role, font) in &self.uniform_roles {
            let Some(level) = level(role) else { continue };
            match font.after_heading_indent {
                Some(indent) => {
                    if values
                        .insert(level, indent)
                        .is_some_and(|previous| previous != indent)
                    {
                        blocked.insert(level);
                    }
                }
                None => {
                    blocked.insert(level);
                }
            }
        }
        values.retain(|level, _| !blocked.contains(level));
        values
    }
}

#[derive(Debug)]
pub(crate) struct ResolvedTypography {
    pub uniform_roles: Vec<(String, ResolvedFont)>,
    pub mixed_roles: Vec<String>,
    pub incomplete_roles: Vec<String>,
}

fn exact_keys(value: &Value, expected: &[&str], label: &str) -> Result<(), String> {
    let fields = value
        .as_object()
        .ok_or_else(|| format!("{label} must be an object"))?;
    let mut seen = HashSet::new();
    if fields.len() != expected.len()
        || fields
            .iter()
            .any(|(name, _)| !expected.contains(&name.as_str()) || !seen.insert(name))
    {
        return Err(format!("invalid fields in {label}"));
    }
    Ok(())
}

fn resolved_font(value: &Value) -> Result<ResolvedFont, String> {
    let mut keys = vec!["font_size_sp", "baseline_skip_sp", "series", "shape"];
    if value.get("cjk_font_size_sp").is_some() {
        keys.push("cjk_font_size_sp");
    }
    if value.get("after_heading_indent").is_some() {
        keys.push("after_heading_indent");
    }
    exact_keys(value, &keys, "typography sample")?;
    let font_size_sp = integer(value, "font_size_sp")?;
    let baseline_skip_sp = integer(value, "baseline_skip_sp")?;
    if !(1..=1073741823).contains(&font_size_sp)
        || !(0..=1073741823).contains(&baseline_skip_sp)
        || !(1.0..=200.0).contains(&word_points(font_size_sp))
        || (baseline_skip_sp != 0 && !(1.0..=500.0).contains(&word_points(baseline_skip_sp)))
    {
        return Err("unusable typography font size or baseline skip".into());
    }
    let cjk_font_size_sp = value
        .get("cjk_font_size_sp")
        .map(|_| integer(value, "cjk_font_size_sp"))
        .transpose()?;
    if cjk_font_size_sp.is_some_and(|size| {
        !(1..=1073741823).contains(&size)
            || !(1.0..=200.0).contains(&word_points(size))
            || !(0.25..=4.0).contains(&(size as f64 / font_size_sp as f64))
    }) {
        return Err("unusable typography CJK font size or scale".into());
    }
    let token = |key| -> Result<String, String> {
        let text = string(value, key)?;
        if text.len() > 16 || !text.bytes().all(|b| b.is_ascii_alphabetic()) {
            return Err(format!("invalid typography {key}"));
        }
        Ok(text.to_string())
    };
    Ok(ResolvedFont {
        font_size_sp,
        cjk_font_size_sp,
        after_heading_indent: value
            .get("after_heading_indent")
            .map(|v| {
                v.as_bool()
                    .ok_or_else(|| "typography after_heading_indent must be boolean".to_string())
            })
            .transpose()?,
        baseline_skip_sp,
        series: token("series")?,
        shape: token("shape")?,
    })
}

fn resolved_typography(value: &Value) -> Result<ResolvedTypography, String> {
    let mut keys = vec!["method", "uniform_roles", "mixed_roles"];
    if value.get("incomplete_roles").is_some() {
        keys.push("incomplete_roles");
    }
    exact_keys(value, &keys, "typography")?;
    if string(value, "method")? != "executed-font-selection-with-pdf-noninterference" {
        return Err("unsupported typography capture method".into());
    }
    let mut seen = HashSet::new();
    let valid_role = |role: &str| {
        [
            "normal",
            "footnote",
            "title",
            "author",
            "date",
            "part",
            "chapter",
            "section",
            "subsection",
            "subsubsection",
            "paragraph",
            "subparagraph",
        ]
        .contains(&role)
    };
    let mut uniform_roles = Vec::new();
    let role_font = |role: &str, value: &Value| -> Result<ResolvedFont, String> {
        let font = resolved_font(value)?;
        if font.after_heading_indent.is_some()
            && !matches!(
                role,
                "section" | "subsection" | "subsubsection" | "paragraph" | "subparagraph"
            )
        {
            return Err("after_heading_indent requires a captured sectioning role".into());
        }
        Ok(font)
    };
    for (role, sample) in object(value, "uniform_roles")?.as_object().unwrap() {
        if !valid_role(role) || !seen.insert(role.clone()) {
            return Err(format!("invalid/duplicate typography role: {role}"));
        }
        uniform_roles.push((
            role.clone(),
            role_font(role, sample)
                .map_err(|e| format!("invalid typography sample for {role}: {e}"))?,
        ));
    }
    let mut mixed_roles = Vec::new();
    for (role, samples) in object(value, "mixed_roles")?.as_object().unwrap() {
        if !valid_role(role) || !seen.insert(role.clone()) {
            return Err(format!("invalid/duplicate typography role: {role}"));
        }
        let samples = samples
            .as_array()
            .ok_or("mixed typography samples must be an array")?;
        if !(2..=10000).contains(&samples.len()) {
            return Err("invalid mixed typography sample count".into());
        }
        let mut distinct = HashSet::new();
        for sample in samples {
            let sample = role_font(role, sample)
                .map_err(|e| format!("invalid typography sample for {role}: {e}"))?;
            distinct.insert(sample);
        }
        if distinct.len() < 2 {
            return Err("mixed typography role requires distinct samples".into());
        }
        mixed_roles.push(role.clone());
    }
    let mut incomplete_roles = Vec::new();
    if let Some(roles) = value.get("incomplete_roles") {
        for role in roles
            .as_array()
            .ok_or("incomplete typography roles must be an array")?
        {
            let role = role
                .as_str()
                .ok_or("incomplete typography role must be a string")?;
            if !valid_role(role) || incomplete_roles.iter().any(|s| s == role) {
                return Err(format!(
                    "invalid/duplicate incomplete typography role: {role}"
                ));
            }
            if uniform_roles.iter().any(|(name, _)| name == role) {
                return Err(format!(
                    "incomplete typography role cannot be uniform: {role}"
                ));
            }
            incomplete_roles.push(role.to_string());
        }
    }
    Ok(ResolvedTypography {
        uniform_roles,
        mixed_roles,
        incomplete_roles,
    })
}

fn object<'a>(v: &'a Value, key: &str) -> Result<&'a Value, String> {
    let value = v.get(key).ok_or_else(|| format!("missing {key}"))?;
    value
        .as_object()
        .ok_or_else(|| format!("{key} must be an object"))?;
    Ok(value)
}

fn string<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("missing/non-string {key}"))
}

fn integer(v: &Value, key: &str) -> Result<i64, String> {
    v.get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| format!("missing/non-integer {key}"))
}

fn safe_path(text: &str) -> Result<PathBuf, String> {
    let path = Path::new(text);
    if text.contains('\\')
        || path.components().count() == 0
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(format!("unsafe project-relative input path: {text}"));
    }
    Ok(path.to_path_buf())
}

fn hash_matches(bytes: &[u8], expected: &str) -> bool {
    expected.len() == 64
        && expected
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        && sha256_hex(bytes) == expected
}

/// Bind the whole project namespace, not just dependencies read on the old
/// build: a newly added local class/package can shadow a system dependency.
fn validate_project_files(source: &Value, root: &Path) -> Result<(), String> {
    const MAX_FILES: usize = 10000;
    const MAX_BYTES: u64 = 512 * 1024 * 1024;
    let files = source
        .get("project_files")
        .and_then(Value::as_array)
        .ok_or("missing source.project_files; rebuild layout metadata")?;
    if files.is_empty() || files.len() > MAX_FILES {
        return Err("invalid project inventory count".into());
    }
    let mut expected = HashMap::new();
    for item in files {
        let path = safe_path(string(item, "path")?)?;
        if expected.insert(path, string(item, "sha256")?).is_some() {
            return Err("duplicate project inventory path".into());
        }
    }
    let mut pending = vec![root.to_path_buf()];
    let mut seen = HashSet::new();
    let mut bytes = 0_u64;
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.file_name() == ".git" {
                continue;
            }
            let path = entry.path();
            let relative = path.strip_prefix(root).map_err(|e| e.to_string())?;
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            if kind.is_symlink() {
                return Err(format!("symlink in layout project: {}", relative.display()));
            }
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() {
                let size = entry.metadata().map_err(|e| e.to_string())?.len();
                bytes = bytes.saturating_add(size);
                if seen.len() >= MAX_FILES || bytes > MAX_BYTES {
                    return Err("layout project exceeds file/byte limit".into());
                }
                let hash = expected.get(relative).ok_or_else(|| {
                    format!(
                        "project file set changed; unexpected file: {}",
                        relative.display()
                    )
                })?;
                if !hash_matches(&std::fs::read(&path).map_err(|e| e.to_string())?, hash) {
                    return Err(format!(
                        "project file SHA-256 mismatch: {}",
                        relative.display()
                    ));
                }
                seen.insert(relative.to_path_buf());
            } else {
                return Err(format!(
                    "non-regular layout project entry: {}",
                    relative.display()
                ));
            }
        }
    }
    if let Some(missing) = expected.keys().find(|path| !seen.contains(*path)) {
        return Err(format!(
            "project file set changed; missing file: {}",
            missing.display()
        ));
    }
    Ok(())
}

// TeX sp = 1/65536 TeX point; Word twips use 1/72 inch points.
fn word_points(sp: i64) -> f64 {
    sp as f64 / 65536.0 * 72.0 / 72.27
}
fn twips(sp: i64) -> i64 {
    (word_points(sp) * 20.0).round() as i64
}

impl ResolvedLayout {
    /// Keep generated files outside the immutable project inventory, including
    /// when an output's parent or an existing filename is a symlink alias.
    pub fn validate_output_path(&self, output: &str) -> Result<(), String> {
        let mut path = PathBuf::from(output);
        for _ in 0..32 {
            if let Ok(actual) = std::fs::canonicalize(&path) {
                if actual.starts_with(&self.project_root) {
                    return Err("output must be outside the immutable layout project".into());
                }
                return Ok(());
            }
            if std::fs::symlink_metadata(&path)
                .is_ok_and(|metadata| metadata.file_type().is_symlink())
            {
                let target = std::fs::read_link(&path).map_err(|e| e.to_string())?;
                path = if target.is_absolute() {
                    target
                } else {
                    path.parent().unwrap_or_else(|| Path::new(".")).join(target)
                };
                continue;
            }
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let parent = std::fs::canonicalize(parent)
                .map_err(|e| format!("output parent directory: {e}"))?;
            if parent.starts_with(&self.project_root) {
                return Err("output must be outside the immutable layout project".into());
            }
            return Ok(());
        }
        Err("output symlink chain is cyclic or too deep".into())
    }

    pub fn load(sidecar: &str, input: &str) -> Result<Self, String> {
        let bytes = std::fs::read(sidecar).map_err(|e| format!("{sidecar}: {e}"))?;
        if bytes.len() > 8 * 1024 * 1024 {
            return Err("layout sidecar exceeds 8 MiB".into());
        }
        let text = std::str::from_utf8(&bytes).map_err(|e| e.to_string())?;
        let v = json::parse(text).map_err(|e| e.to_string())?;
        let capture = string(&v, "capture")?.to_string();
        if integer(&v, "schema_version")? != 1
            || string(&v, "kind")? != "tex-resolved-layout"
            || !["begindocument/end", "cmd/maketitle/after", "para/begin"]
                .contains(&capture.as_str())
        {
            return Err("unsupported layout schema, kind or capture point".into());
        }
        let engine = string(&v, "engine")?.to_string();
        if !["pdflatex", "xelatex", "lualatex"].contains(&engine.as_str()) {
            return Err("unsupported layout engine".into());
        }
        let source = object(&v, "source")?;
        let relative_main = safe_path(string(source, "main_relative")?)?;
        let actual_main = std::fs::canonicalize(input).map_err(|e| e.to_string())?;
        let mut root = actual_main.clone();
        for _ in relative_main.components() {
            root = root
                .parent()
                .ok_or("main_relative is deeper than input path")?
                .to_path_buf();
        }
        if std::fs::canonicalize(root.join(&relative_main)).map_err(|e| e.to_string())?
            != actual_main
        {
            return Err("main_relative does not identify the conversion input".into());
        }
        if std::fs::canonicalize(sidecar)
            .map_err(|e| e.to_string())?
            .starts_with(&root)
        {
            return Err("layout metadata must be outside the immutable project".into());
        }
        let main_hash = string(source, "main_sha256")?;
        if !hash_matches(
            &std::fs::read(&actual_main).map_err(|e| e.to_string())?,
            main_hash,
        ) {
            return Err("main source SHA-256 mismatch; rebuild layout metadata".into());
        }
        let inputs = source
            .get("inputs")
            .and_then(Value::as_array)
            .ok_or("missing source.inputs")?;
        if inputs.is_empty() || inputs.len() > 10000 {
            return Err("invalid layout dependency count".into());
        }
        let mut seen = HashSet::new();
        let mut includes_main = false;
        for item in inputs {
            let path = safe_path(string(item, "path")?)?;
            if !seen.insert(path.clone()) {
                return Err("duplicate layout dependency".into());
            }
            let actual = std::fs::canonicalize(root.join(&path))
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if !actual.starts_with(&root) {
                return Err("layout dependency escapes project root".into());
            }
            let hash = string(item, "sha256")?;
            if !hash_matches(&std::fs::read(&actual).map_err(|e| e.to_string())?, hash) {
                return Err(format!(
                    "layout dependency SHA-256 mismatch: {}",
                    path.display()
                ));
            }
            includes_main |= path == relative_main && hash == main_hash;
        }
        if !includes_main {
            return Err("layout dependencies must include the bound main source".into());
        }
        validate_project_files(source, &root)?;
        let layout = object(&v, "layout")?;
        let positive = |key| -> Result<i64, String> {
            let n = integer(layout, key)?;
            if n <= 0 || n > 1073741823 {
                return Err(format!("invalid TeX dimension: {key}"));
            }
            Ok(n)
        };
        let nonnegative = |key| -> Result<i64, String> {
            let n = integer(layout, key)?;
            if !(0..=1073741823).contains(&n) {
                return Err(format!("invalid nonnegative TeX dimension: {key}"));
            }
            Ok(n)
        };
        let paper_w = positive("paper_width_sp")?;
        let paper_h = positive("paper_height_sp")?;
        let text_w = positive("text_width_sp")?;
        let text_h = positive("text_height_sp")?;
        let left = nonnegative("left_sp")?;
        let right = nonnegative("right_sp")?;
        let top = nonnegative("top_sp")?;
        let bottom = nonnegative("bottom_sp")?;
        let even_left = nonnegative("even_left_sp")?;
        // Legacy metadata did not observe whether the even-page margin was
        // active. Retain its conservative warning; only executed false proves
        // that differing odd/even registers do not affect page placement.
        let two_sided = layout
            .get("two_sided")
            .map(|value| {
                value
                    .as_bool()
                    .ok_or("invalid executed page-side flag: two_sided")
            })
            .transpose()?;
        if (paper_w - text_w - left - right).abs() > 8
            || (paper_h - text_h - top - bottom).abs() > 8
        {
            return Err("inconsistent paper/text dimensions and margins".into());
        }
        let footskip_sp = layout
            .get("footskip_sp")
            .map(|_| integer(layout, "footskip_sp"))
            .transpose()?;
        if footskip_sp.is_some_and(|skip| !(-1073741823..=1073741823).contains(&skip)) {
            return Err("invalid TeX dimension: footskip_sp".into());
        }
        let plain_footer_distance_twips = footskip_sp
            .map(|footskip| -> Result<i64, String> {
                let distance = paper_h - top - text_h - footskip;
                let footer = twips(distance);
                // Validate both the source position and the native rounded
                // geometry. A tiny positive skip can round onto the body.
                if footskip <= 0
                    || distance <= 0
                    || footer <= 0
                    || footer >= twips(bottom)
                    || twips(paper_h) - footer <= twips(top) + twips(text_h)
                {
                    return Err("unusable footskip_sp: footer must lie below the body and above the page bottom".into());
                }
                Ok(footer)
            });
        let columns = integer(layout, "columns")?;
        let gap = nonnegative("column_sep_sp")?;
        if !(1..=8).contains(&columns) || text_w - gap * (columns - 1) < columns * 65536 {
            return Err("invalid column count or unusable column width".into());
        }
        let initial_columns = if let Some(snapshots) = v.get("snapshots") {
            let snapshots = snapshots
                .as_array()
                .ok_or("invalid initial column snapshots: expected array")?;
            let mut initial = None;
            for snapshot in snapshots {
                let point = string(snapshot, "capture")
                    .map_err(|e| format!("invalid initial column snapshot: {e}"))?;
                if point != "begindocument/end" {
                    continue;
                }
                if initial.is_some() {
                    return Err("ambiguous initial column snapshots".into());
                }
                let count = object(snapshot, "layout")
                    .and_then(|layout| integer(layout, "columns"))
                    .map_err(|e| format!("invalid initial column snapshot: {e}"))?;
                if !(1..=8).contains(&count) {
                    return Err("invalid initial column count".into());
                }
                initial = Some(count);
            }
            if capture == "begindocument/end" && initial.is_some_and(|count| count != columns) {
                return Err("conflicting initial column snapshots".into());
            }
            initial
        } else {
            (capture == "begindocument/end").then_some(columns)
        };
        if twips(paper_w) > 31680 || twips(paper_h) > 31680 {
            return Err("page exceeds Word's 22-inch supported size".into());
        }
        let font_points = word_points(positive("font_size_sp")?);
        let leading_points = word_points(positive("baseline_skip_sp")?);
        if !(1.0..=200.0).contains(&font_points) || !(1.0..=500.0).contains(&leading_points) {
            return Err("unusable normal font size or baseline skip".into());
        }
        let marginpar_width = nonnegative("marginpar_width_sp")?;
        nonnegative("marginpar_sep_sp")?;
        let paragraph_after_twips = layout
            .get("parskip_sp")
            .map(|_| nonnegative("parskip_sp").map(twips))
            .transpose()?;
        let paragraph_indent_twips = layout
            .get("parindent_sp")
            .map(|_| nonnegative("parindent_sp").map(twips))
            .transpose()?;
        let attrs = |items: &[(&str, i64)]| {
            items
                .iter()
                .map(|(k, n)| (format!("w:{k}"), twips(*n).to_string()))
                .collect()
        };
        Ok(Self {
            headings: if v.get("heading_layout").is_some_and(|value| {
                value.get("status").and_then(Value::as_str) != Some("unavailable")
            }) {
                crate::source_heading_layout::Headings::load(
                    v.get("heading_layout"),
                    std::str::from_utf8(&std::fs::read(&actual_main).map_err(|e| e.to_string())?)
                        .map_err(|e| e.to_string())?,
                    &relative_main.to_string_lossy(),
                    string(source, "main_sha256")?,
                )?
            } else {
                None
            },
            project_root: root,
            columns,
            initial_columns,
            column_gap_twips: twips(gap),
            page_size: attrs(&[("w", paper_w), ("h", paper_h)]),
            margins: attrs(&[
                ("top", top),
                ("right", right),
                ("bottom", bottom),
                ("left", left),
            ]),
            plain_footer_distance_twips,
            font_points,
            leading_points,
            paragraph_after_twips,
            paragraph_indent_twips,
            typography: v.get("typography").map(resolved_typography).transpose()?,
            engine,
            capture,
            sidecar_sha256: sha256_hex(&bytes),
            input_count: inputs.len(),
            asymmetric_margins: two_sided != Some(false) && (left - even_left).abs() > 8,
            has_margin_notes: marginpar_width > 0,
            has_layout_variations: v
                .get("layout_variations")
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty()),
        })
    }
}

// SHA-256 implementation shared in form with the existing golden harness.
fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    let bitlen = (data.len() as u64) * 8;
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bitlen.to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[4 * i],
                chunk[4 * i + 1],
                chunk[4 * i + 2],
                chunk[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [
                t1.wrapping_add(t2),
                v[0],
                v[1],
                v[2],
                v[3].wrapping_add(t1),
                v[4],
                v[5],
                v[6],
            ];
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    }
    h.iter().fold(String::new(), |mut out, x| {
        let _ = write!(out, "{x:08x}");
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{convert_file, convert_source, ConvertOptions};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tex2word_ooxml::{parse::fromstring, xml::qn, zip::Archive};

    static NEXT: AtomicUsize = AtomicUsize::new(0);
    struct Fixture {
        dir: PathBuf,
        project: PathBuf,
        main: PathBuf,
        sidecar: PathBuf,
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
    impl Fixture {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "t2w-layout-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let project = dir.join("project");
            std::fs::create_dir_all(project.join("nested")).unwrap();
            let main = project.join("nested/main.tex");
            let source = r"\documentclass{article}\begin{document}\begin{equation}x=1\end{equation}\end{document}";
            std::fs::write(&main, source).unwrap();
            std::fs::write(project.join("style.def"), b"% local style\n").unwrap();
            std::fs::write(project.join("unused.custom"), b"% not a dependency\n").unwrap();
            let hash = sha256_hex(source.as_bytes());
            let style = sha256_hex(b"% local style\n");
            let unused = sha256_hex(b"% not a dependency\n");
            let sidecar = dir.join("layout.json");
            std::fs::write(&sidecar, format!(r#"{{
                "schema_version":1,"kind":"tex-resolved-layout","capture":"begindocument/end","engine":"pdflatex",
                "source":{{"main_relative":"nested/main.tex","main_sha256":"{hash}","inputs":[
                    {{"path":"nested/main.tex","sha256":"{hash}"}},{{"path":"style.def","sha256":"{style}"}}],
                    "project_files":[{{"path":"nested/main.tex","sha256":"{hash}"}},
                    {{"path":"style.def","sha256":"{style}"}},{{"path":"unused.custom","sha256":"{unused}"}}]}},
                "layout":{{"paper_width_sp":40258437,"paper_height_sp":52101120,
                    "text_width_sp":30785847,"text_height_sp":42628530,
                    "left_sp":4736295,"right_sp":4736295,"top_sp":4736295,"bottom_sp":4736295,
                    "even_left_sp":4736295,"columns":2,"column_sep_sp":1184074,
                    "font_size_sp":655360,"baseline_skip_sp":786432,"marginpar_width_sp":0,"marginpar_sep_sp":0}}
            }}"#)).unwrap();
            Self {
                dir,
                project,
                main,
                sidecar,
            }
        }
        fn opts(&self) -> ConvertOptions {
            ConvertOptions {
                resolved_layout: Some(self.sidecar.to_string_lossy().into()),
                ..ConvertOptions::default()
            }
        }
        fn change(&self, from: &str, to: &str) {
            let text = std::fs::read_to_string(&self.sidecar).unwrap();
            assert!(text.contains(from));
            std::fs::write(&self.sidecar, text.replace(from, to)).unwrap();
        }
        fn source(&self, source: &str) {
            let old = std::fs::read(&self.main).unwrap();
            std::fs::write(&self.main, source).unwrap();
            self.change(&sha256_hex(&old), &sha256_hex(source.as_bytes()));
        }
        fn typography(&self, uniform: &str, mixed: &str) {
            self.change(
                "\"layout\":{",
                &format!(r#""typography":{{"method":"executed-font-selection-with-pdf-noninterference","uniform_roles":{{{uniform}}},"mixed_roles":{{{mixed}}}}},"layout":{{"#),
            );
        }
    }

    fn style<'a>(
        styles: &'a tex2word_ooxml::xml::Element,
        id: &str,
    ) -> &'a tex2word_ooxml::xml::Element {
        styles
            .children
            .iter()
            .find(|e| e.get(&qn("w:styleId")) == Some(id))
            .unwrap()
    }

    #[test]
    fn cjk_font_size_is_optional_and_preserves_legacy_typography_samples() {
        let legacy = json::parse(
            r#"{"font_size_sp":655360,"baseline_skip_sp":786432,"series":"m","shape":"n"}"#,
        )
        .unwrap();
        let font = resolved_font(&legacy).unwrap();
        assert_eq!(font.cjk_font_size_sp, None);
        for cjk in [163840, 606349, 2621440] {
            let sample = json::parse(&format!(r#"{{"font_size_sp":655360,"cjk_font_size_sp":{cjk},"baseline_skip_sp":786432,"series":"m","shape":"n"}}"#)).unwrap();
            assert_eq!(resolved_font(&sample).unwrap().cjk_font_size_sp, Some(cjk));
        }
    }

    #[test]
    fn after_heading_indent_requires_a_boolean_and_keeps_legacy_samples_valid() {
        let sample = |suffix: &str| {
            json::parse(&format!(r#"{{"font_size_sp":655360,"baseline_skip_sp":786432,"series":"m","shape":"n"{suffix}}}"#)).unwrap()
        };
        assert_eq!(
            resolved_font(&sample("")).unwrap().after_heading_indent,
            None
        );
        for (literal, expected) in [("true", true), ("false", false)] {
            assert_eq!(
                resolved_font(&sample(&format!(r#","after_heading_indent":{literal}"#)))
                    .unwrap()
                    .after_heading_indent,
                Some(expected)
            );
        }
        for literal in ["0", "1", "null", r#""false""#, "[]"] {
            assert!(
                resolved_font(&sample(&format!(r#","after_heading_indent":{literal}"#))).is_err(),
                "{literal}"
            );
        }
    }

    #[test]
    fn heading_indent_mapping_rejects_ambiguous_or_unobserved_shared_levels() {
        let font = |indent| ResolvedFont {
            font_size_sp: 655360,
            cjk_font_size_sp: None,
            baseline_skip_sp: 786432,
            after_heading_indent: indent,
            series: "m".into(),
            shape: "n".into(),
        };
        let mut typography = ResolvedTypography {
            uniform_roles: vec![
                ("section".into(), font(Some(false))),
                ("paragraph".into(), font(Some(true))),
                ("subparagraph".into(), font(Some(true))),
            ],
            mixed_roles: vec![],
            incomplete_roles: vec![],
        };
        let article = r"\documentclass{article}";
        assert_eq!(
            typography.after_heading_indents(article),
            HashMap::from([(1, false), (4, true)])
        );
        assert_eq!(
            typography.after_heading_indents(r"\documentclass{book}"),
            HashMap::from([(2, false), (5, true)])
        );
        typography.uniform_roles[2].1.after_heading_indent = Some(false);
        assert_eq!(
            typography.after_heading_indents(article),
            HashMap::from([(1, false)])
        );
        typography.uniform_roles[2].1.after_heading_indent = None;
        assert_eq!(
            typography.after_heading_indents(article),
            HashMap::from([(1, false)])
        );
        typography.uniform_roles.pop();
        typography.mixed_roles.push("subparagraph".into());
        assert_eq!(
            typography.after_heading_indents(article),
            HashMap::from([(1, false)])
        );
        typography.mixed_roles.clear();
        typography.incomplete_roles.push("subparagraph".into());
        assert_eq!(
            typography.after_heading_indents(article),
            HashMap::from([(1, false)])
        );
    }

    #[test]
    fn heading_indent_evidence_is_restricted_to_observed_sectioning_roles() {
        for role in [
            "normal",
            "footnote",
            "title",
            "author",
            "date",
            "part",
            "chapter",
            "section",
            "subsection",
            "subsubsection",
            "paragraph",
            "subparagraph",
        ] {
            let f = Fixture::new();
            f.typography(&format!(r#""{role}":{{"font_size_sp":655360,"baseline_skip_sp":786432,"series":"m","shape":"n","after_heading_indent":false}}"#), "");
            let result =
                ResolvedLayout::load(f.sidecar.to_str().unwrap(), f.main.to_str().unwrap());
            assert_eq!(
                result.is_ok(),
                matches!(
                    role,
                    "section" | "subsection" | "subsubsection" | "paragraph" | "subparagraph"
                ),
                "{role}: {result:?}"
            );
        }
    }

    #[test]
    fn captured_positive_indent_and_heading_exceptions_reach_docx() {
        for decision in [None, Some(false), Some(true)] {
            let f = Fixture::new();
            f.source(r"\documentclass{article}\begin{document}\section{Heading}First.\par Second.\par\noindent Explicit zero.\par Default again.\end{document}");
            f.change(
                r#""marginpar_width_sp":0"#,
                r#""parindent_sp":789381,"marginpar_width_sp":0"#,
            );
            if let Some(decision) = decision {
                f.typography(&format!(r#""section":{{"font_size_sp":655360,"baseline_skip_sp":786432,"series":"m","shape":"n","after_heading_indent":{decision}}}"#), "");
            }
            let (_, result) = convert_file(
                f.main.to_str().unwrap(),
                Some(f.dir.join("indent.docx").to_str().unwrap()),
                &f.opts(),
            )
            .unwrap();
            let archive = Archive::new(&result.docx).unwrap();
            let document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
            let indents: Vec<_> = document
                .find(&qn("w:body"))
                .unwrap()
                .findall(&qn("w:p"))
                .into_iter()
                .skip(1)
                .map(|p| {
                    p.find_path(&[&qn("w:pPr"), &qn("w:ind")])
                        .and_then(|ind| ind.get(&qn("w:firstLine")))
                })
                .collect();
            assert_eq!(
                indents,
                vec![
                    decision.map(|apply| if apply { "240" } else { "0" }),
                    Some("240"),
                    Some("0"),
                    Some("240")
                ]
            );
            assert_eq!(
                result
                    .report
                    .entries
                    .iter()
                    .any(|entry| entry.construct == "resolved-layout"
                        && entry.message.contains("lack executed indentation evidence")),
                decision.is_none()
            );
        }
    }

    #[test]
    fn unusable_cjk_font_sizes_are_rejected_before_output() {
        for cjk in [
            "null",
            "0",
            "-1",
            "606349.0",
            "163839",
            "2621441",
            "1073741824",
            "\"606349\"",
        ] {
            let f = Fixture::new();
            f.typography(&format!(r#""normal":{{"font_size_sp":655360,"cjk_font_size_sp":{cjk},"baseline_skip_sp":786432,"series":"m","shape":"n"}}"#), "");
            let out = f.dir.join("invalid-cjk.docx");
            let error = convert_file(
                f.main.to_str().unwrap(),
                Some(out.to_str().unwrap()),
                &f.opts(),
            )
            .unwrap_err();
            assert!(error.to_string().contains("typography"), "{cjk}: {error}");
            assert!(!out.exists(), "{cjk}");
        }
    }

    #[test]
    fn executed_footnote_typography_reaches_its_style_and_normal_is_only_evidence() {
        let f = Fixture::new();
        f.source(r"\documentclass{article}\begin{document}Body.\footnote{Footnote.}\section{Heading}More body.\end{document}");
        f.typography(r#"
            "normal":{"font_size_sp":786432,"cjk_font_size_sp":727619,"baseline_skip_sp":1114112,"series":"bx","shape":"it"},
            "footnote":{"font_size_sp":458752,"cjk_font_size_sp":424444,"baseline_skip_sp":655360,"series":"m","shape":"n"}
        "#, "");
        let (_, result) = convert_file(
            f.main.to_str().unwrap(),
            Some(f.dir.join("footnote-font.docx").to_str().unwrap()),
            &f.opts(),
        )
        .unwrap();
        let zip = Archive::new(&result.docx).unwrap();
        let styles = fromstring(&zip.read("word/styles.xml").unwrap()).unwrap();
        let defaults = fromstring(&tex2word_backend::templates::load_styles_xml()).unwrap();
        let note_style = style(&styles, "FootnoteText");
        for (property, expected) in [("sz", "14"), ("szCs", "14"), ("b", "0"), ("i", "0")] {
            assert_eq!(
                note_style
                    .find_path(&[&qn("w:rPr"), &qn(&format!("w:{property}"))])
                    .unwrap()
                    .get(&qn("w:val")),
                Some(expected)
            );
        }
        assert_eq!(
            note_style
                .find_path(&[&qn("w:pPr"), &qn("w:spacing")])
                .unwrap()
                .get(&qn("w:line")),
            Some("199")
        );
        for unchanged in [
            "Normal",
            "Title",
            "Subtitle",
            "Heading1",
            "Heading2",
            "SourceCode",
        ] {
            assert_eq!(
                style(&styles, unchanged),
                style(&defaults, unchanged),
                "normal sample must not rewrite {unchanged}"
            );
        }
        let notes = fromstring(&zip.read("word/footnotes.xml").unwrap()).unwrap();
        assert!(notes
            .iter(Some(&qn("w:pStyle")))
            .iter()
            .any(|s| s.get(&qn("w:val")) == Some("FootnoteText")));
        assert!(tex2word_validate::validate_docx(&result.docx)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn different_cjk_sizes_make_shared_heading_typography_ambiguous() {
        let f = Fixture::new();
        f.typography(r#""paragraph":{"font_size_sp":655360,"cjk_font_size_sp":606349,"baseline_skip_sp":786432,"series":"m","shape":"n"},"subparagraph":{"font_size_sp":655360,"cjk_font_size_sp":655360,"baseline_skip_sp":786432,"series":"m","shape":"n"}"#, "");
        let (_, result) = convert_file(
            f.main.to_str().unwrap(),
            Some(f.dir.join("cjk-conflict.docx").to_str().unwrap()),
            &f.opts(),
        )
        .unwrap();
        let zip = Archive::new(&result.docx).unwrap();
        let styles = fromstring(&zip.read("word/styles.xml").unwrap()).unwrap();
        let defaults = fromstring(&tex2word_backend::templates::load_styles_xml()).unwrap();
        assert_eq!(style(&styles, "Heading4"), style(&defaults, "Heading4"));
        assert!(result
            .report
            .entries
            .iter()
            .any(|e| e.construct == "resolved-typography"
                && e.message.contains("roles sharing Heading4")));
    }

    #[test]
    fn executed_role_typography_reaches_real_conversion_without_changing_font_families() {
        let f = Fixture::new();
        f.source(r"\documentclass{article}\title{Title}\author{Author}\date{Date}\begin{document}\maketitle\section{One}\subsection{Two}\subsubsection{Three}\paragraph{Four}Text.\subparagraph{Five}Text.\end{document}");
        f.typography(r#"
            "title":{"font_size_sp":1114112,"baseline_skip_sp":1310720,"series":"m","shape":"n"},
            "author":{"font_size_sp":720896,"baseline_skip_sp":0,"series":"b","shape":"it"},
            "section":{"font_size_sp":943718,"baseline_skip_sp":1376256,"series":"bx","shape":"n"},
            "subsection":{"font_size_sp":786432,"baseline_skip_sp":1114112,"series":"m","shape":"sl"},
            "subsubsection":{"font_size_sp":655360,"baseline_skip_sp":1048576,"series":"m","shape":"n"},
            "paragraph":{"font_size_sp":589824,"baseline_skip_sp":917504,"series":"m","shape":"n"},
            "subparagraph":{"font_size_sp":589824,"baseline_skip_sp":917504,"series":"m","shape":"n"}
        "#, "");
        let (_, result) = convert_file(
            f.main.to_str().unwrap(),
            Some(f.dir.join("roles.docx").to_str().unwrap()),
            &f.opts(),
        )
        .unwrap();
        let zip = Archive::new(&result.docx).unwrap();
        let styles = fromstring(&zip.read("word/styles.xml").unwrap()).unwrap();
        let defaults = fromstring(&tex2word_backend::templates::load_styles_xml()).unwrap();
        for (id, size, leading, bold, italic) in [
            ("Title", "34", Some("399"), "0", "0"),
            ("Subtitle", "22", None, "1", "1"),
            ("Heading1", "29", Some("418"), "1", "0"),
            ("Heading2", "24", Some("339"), "0", "1"),
            ("Heading3", "20", Some("319"), "0", "0"),
            ("Heading4", "18", Some("279"), "0", "0"),
        ] {
            let actual = style(&styles, id);
            assert_eq!(
                actual
                    .find_path(&[&qn("w:rPr"), &qn("w:sz")])
                    .unwrap()
                    .get(&qn("w:val")),
                Some(size),
                "{id} size"
            );
            for (property, value) in [("w:b", bold), ("w:i", italic)] {
                assert_eq!(
                    actual
                        .find_path(&[&qn("w:rPr"), &qn(property)])
                        .unwrap()
                        .get(&qn("w:val")),
                    Some(value),
                    "{id} {property}"
                );
            }
            let spacing = actual.find_path(&[&qn("w:pPr"), &qn("w:spacing")]);
            if let Some(leading) = leading {
                assert_eq!(
                    spacing.unwrap().get(&qn("w:line")),
                    Some(leading),
                    "{id} leading"
                );
            } else {
                assert_eq!(
                    spacing,
                    style(&defaults, id).find_path(&[&qn("w:pPr"), &qn("w:spacing")])
                );
            }
            assert_eq!(
                actual.find_path(&[&qn("w:rPr"), &qn("w:rFonts")]),
                style(&defaults, id).find_path(&[&qn("w:rPr"), &qn("w:rFonts")])
            );
        }
        assert_eq!(style(&styles, "Heading5"), style(&defaults, "Heading5"));
        assert!(tex2word_validate::validate_docx(&result.docx)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn mixed_and_unmapped_executed_typography_preserve_ambiguous_properties_and_warn() {
        let f = Fixture::new();
        f.source(r"\documentclass{article}\title{Title}\author{Author}\date{Date}\begin{document}\maketitle\section{One}Text.\end{document}");
        f.typography(r#"
            "section":{"font_size_sp":943718,"baseline_skip_sp":1376256,"series":"sbc","shape":"sc"},
            "author":{"font_size_sp":786432,"baseline_skip_sp":0,"series":"m","shape":"n"},
            "date":{"font_size_sp":786432,"baseline_skip_sp":1114112,"series":"m","shape":"n"}
        "#, r#""title":[{"font_size_sp":1114112,"baseline_skip_sp":1310720,"series":"m","shape":"n"},{"font_size_sp":1310720,"baseline_skip_sp":1572864,"series":"m","shape":"n"}]"#);
        let (_, result) = convert_file(
            f.main.to_str().unwrap(),
            Some(f.dir.join("mixed.docx").to_str().unwrap()),
            &f.opts(),
        )
        .unwrap();
        let zip = Archive::new(&result.docx).unwrap();
        let styles = fromstring(&zip.read("word/styles.xml").unwrap()).unwrap();
        let defaults = fromstring(&tex2word_backend::templates::load_styles_xml()).unwrap();
        assert_eq!(style(&styles, "Title"), style(&defaults, "Title"));
        for property in ["w:b", "w:i"] {
            assert_eq!(
                style(&styles, "Heading1").find_path(&[&qn("w:rPr"), &qn(property)]),
                style(&defaults, "Heading1").find_path(&[&qn("w:rPr"), &qn(property)])
            );
        }
        let messages: Vec<_> = result
            .report
            .entries
            .iter()
            .filter(|e| e.construct == "resolved-typography")
            .map(|e| e.message.as_str())
            .collect();
        for expected in [
            "mixed executed font samples for title",
            "unmapped executed font series sbc",
            "unmapped executed font shape sc",
        ] {
            assert!(
                messages.iter().any(|m| m.contains(expected)),
                "{messages:?}"
            );
        }
        assert!(
            !messages.iter().any(|m| m.contains("date and author")),
            "a zero baseline is missing leading, not evidence of a different font"
        );
    }

    #[test]
    fn incomplete_executed_roles_do_not_change_styles_and_actual_date_difference_warns() {
        let f = Fixture::new();
        f.source(r"\documentclass{article}\author{Author}\date{Date}\begin{document}\maketitle\section{One}Text.\end{document}");
        f.typography(r#""author":{"font_size_sp":786432,"baseline_skip_sp":0,"series":"m","shape":"n"},"date":{"font_size_sp":655360,"baseline_skip_sp":1114112,"series":"m","shape":"n"}"#, "");
        f.change(
            "\"mixed_roles\":{}",
            "\"mixed_roles\":{},\"incomplete_roles\":[\"section\"]",
        );
        let (_, result) = convert_file(
            f.main.to_str().unwrap(),
            Some(f.dir.join("incomplete.docx").to_str().unwrap()),
            &f.opts(),
        )
        .unwrap();
        let zip = Archive::new(&result.docx).unwrap();
        let styles = fromstring(&zip.read("word/styles.xml").unwrap()).unwrap();
        let defaults = fromstring(&tex2word_backend::templates::load_styles_xml()).unwrap();
        assert_eq!(style(&styles, "Heading1"), style(&defaults, "Heading1"));
        for expected in [
            "incomplete executed font observation for section",
            "date and author typography differ",
        ] {
            assert!(
                result
                    .report
                    .entries
                    .iter()
                    .any(|e| e.construct == "resolved-typography" && e.message.contains(expected)),
                "{expected}"
            );
        }
    }

    #[test]
    fn conflicting_executed_roles_sharing_a_book_heading_are_not_guessed() {
        let f = Fixture::new();
        f.source(r"\documentclass{book}\begin{document}\chapter{Chapter}\paragraph{Four}Text.\subparagraph{Five}Text.\end{document}");
        f.typography(r#""paragraph":{"font_size_sp":786432,"baseline_skip_sp":1114112,"series":"m","shape":"n"},"subparagraph":{"font_size_sp":655360,"baseline_skip_sp":1048576,"series":"m","shape":"n"}"#, "");
        let (_, result) = convert_file(
            f.main.to_str().unwrap(),
            Some(f.dir.join("conflict.docx").to_str().unwrap()),
            &f.opts(),
        )
        .unwrap();
        let zip = Archive::new(&result.docx).unwrap();
        let styles = fromstring(&zip.read("word/styles.xml").unwrap()).unwrap();
        let defaults = fromstring(&tex2word_backend::templates::load_styles_xml()).unwrap();
        assert_eq!(style(&styles, "Heading5"), style(&defaults, "Heading5"));
        assert!(result
            .report
            .entries
            .iter()
            .any(|e| e.construct == "resolved-typography"
                && e.message.contains("roles sharing Heading5")));
    }

    #[test]
    fn malformed_executed_typography_is_rejected_before_output() {
        const SAMPLE: &str = r#""title":{"font_size_sp":1114112,"baseline_skip_sp":1310720,"series":"m","shape":"n"}"#;
        for (from, to) in [
            (
                "executed-font-selection-with-pdf-noninterference",
                "guessed",
            ),
            ("\"font_size_sp\":1114112", "\"font_size_sp\":0"),
            ("\"font_size_sp\":1114112", "\"font_size_sp\":1073741824"),
            ("\"font_size_sp\":1114112", "\"font_size_sp\":1114112.0"),
            ("\"baseline_skip_sp\":1310720", "\"baseline_skip_sp\":-1"),
            ("\"series\":\"m\"", "\"series\":\"m2\""),
            ("\"shape\":\"n\"", "\"shape\":\"\""),
            ("\"shape\":\"n\"", "\"shape\":\"n\",\"family\":\"guessed\""),
            ("\"title\":", "\"unknown\":"),
            ("\"mixed_roles\":{}", "\"mixed_roles\":{\"title\":[]}"),
            (
                "\"mixed_roles\":{}",
                "\"mixed_roles\":{},\"incomplete_roles\":[\"title\"]",
            ),
        ] {
            let f = Fixture::new();
            f.typography(SAMPLE, "");
            f.change(from, to);
            let out = f.dir.join("must-not-exist.docx");
            let error = convert_file(
                f.main.to_str().unwrap(),
                Some(out.to_str().unwrap()),
                &f.opts(),
            )
            .unwrap_err();
            assert!(error.to_string().contains("typography"), "{from}: {error}");
            assert!(!out.exists());
        }
    }

    #[test]
    fn mixed_typography_allows_repeated_executions_but_requires_distinct_fonts() {
        let sample =
            r#"{"font_size_sp":1114112,"baseline_skip_sp":1310720,"series":"m","shape":"n"}"#;
        let other = sample.replace("1114112", "1310720");
        for (samples, valid) in [
            (format!("{sample},{sample},{other}"), true),
            (format!("{sample},{sample}"), false),
        ] {
            let value = json::parse(&format!(r#"{{"method":"executed-font-selection-with-pdf-noninterference","uniform_roles":{{}},"mixed_roles":{{"section":[{samples}]}}}}"#)).unwrap();
            assert_eq!(resolved_typography(&value).is_ok(), valid);
        }
    }

    #[test]
    fn executed_heading_roles_match_actual_article_and_book_paragraph_levels() {
        for (class, role, expected_style) in [
            ("article", "paragraph", "Heading4"),
            ("article", "subparagraph", "Heading4"),
            ("book", "paragraph", "Heading5"),
            ("book", "subparagraph", "Heading5"),
        ] {
            let f = Fixture::new();
            f.source(&format!(r"\documentclass{{{class}}}\begin{{document}}\{role}{{Actual heading}}Text.\end{{document}}"));
            f.typography(&format!(r#""{role}":{{"font_size_sp":458752,"baseline_skip_sp":655360,"series":"m","shape":"n"}}"#), "");
            let (_, result) = convert_file(
                f.main.to_str().unwrap(),
                Some(f.dir.join("heading-level.docx").to_str().unwrap()),
                &f.opts(),
            )
            .unwrap();
            let zip = Archive::new(&result.docx).unwrap();
            let document = fromstring(&zip.read("word/document.xml").unwrap()).unwrap();
            assert!(
                document
                    .iter(Some(&qn("w:pStyle")))
                    .iter()
                    .any(|n| n.get(&qn("w:val")) == Some(expected_style)),
                "{class}/{role} actual paragraph style"
            );
            let styles = fromstring(&zip.read("word/styles.xml").unwrap()).unwrap();
            assert_eq!(
                style(&styles, expected_style)
                    .find_path(&[&qn("w:rPr"), &qn("w:sz")])
                    .unwrap()
                    .get(&qn("w:val")),
                Some("14"),
                "{class}/{role} sampled size must reach the style the parser actually emits"
            );
        }
    }

    #[test]
    fn executed_heading_roles_ignore_chapter_examples_in_declared_shortverbs() {
        let f = Fixture::new();
        f.source(r"\documentclass{article}\MakeShortVerb{\|}\begin{document}|\chapter|\section{Observed section}Body.\subsection{Observed subsection}Body.\end{document}");
        f.typography(r#""section":{"font_size_sp":943718,"baseline_skip_sp":1376256,"series":"sbc","shape":"n"},"subsection":{"font_size_sp":786432,"baseline_skip_sp":1114112,"series":"sbc","shape":"n"}"#, "");
        let (_, result) = convert_file(
            f.main.to_str().unwrap(),
            Some(f.dir.join("shortverb.docx").to_str().unwrap()),
            &f.opts(),
        )
        .unwrap();
        let zip = Archive::new(&result.docx).unwrap();
        let document = fromstring(&zip.read("word/document.xml").unwrap()).unwrap();
        let styles = fromstring(&zip.read("word/styles.xml").unwrap()).unwrap();
        for (heading, id, size) in [
            ("Observed section", "Heading1", "29"),
            ("Observed subsection", "Heading2", "24"),
        ] {
            assert!(
                document.iter(Some(&qn("w:p"))).iter().any(|p| p
                    .find_path(&[&qn("w:pPr"), &qn("w:pStyle")])
                    .and_then(|n| n.get(&qn("w:val")))
                    == Some(id)
                    && p.iter(Some(&qn("w:t")))
                        .iter()
                        .filter_map(|n| n.text.as_deref())
                        .collect::<String>()
                        .contains(heading)),
                "{heading} actual frontend level"
            );
            assert_eq!(
                style(&styles, id)
                    .find_path(&[&qn("w:rPr"), &qn("w:sz")])
                    .unwrap()
                    .get(&qn("w:val")),
                Some(size),
                "{heading} must receive its own executed typography"
            );
        }
    }
    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(&vec![b'a'; 1000000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }
    #[test]
    fn evaluated_nonstandard_paper_size_is_not_replaced_with_the_letter_default() {
        let f = Fixture::new();
        let width = 40000000;
        let height = 50000000;
        f.change(
            "\"paper_width_sp\":40258437",
            &format!("\"paper_width_sp\":{width}"),
        );
        f.change(
            "\"paper_height_sp\":52101120",
            &format!("\"paper_height_sp\":{height}"),
        );
        f.change("\"text_width_sp\":30785847", "\"text_width_sp\":30527410");
        f.change("\"text_height_sp\":42628530", "\"text_height_sp\":40527410");
        let out = f.dir.join("nonstandard.docx");
        let (_, result) = convert_file(
            f.main.to_str().unwrap(),
            Some(out.to_str().unwrap()),
            &f.opts(),
        )
        .unwrap();
        let zip = Archive::new(&result.docx).unwrap();
        let document = fromstring(&zip.read("word/document.xml").unwrap()).unwrap();
        let sizes = document.iter(Some(&qn("w:pgSz")));
        assert!(!sizes.is_empty());
        for size in sizes {
            assert_eq!(
                size.get(&qn("w:w")),
                Some(twips(width).to_string().as_str())
            );
            assert_eq!(
                size.get(&qn("w:h")),
                Some(twips(height).to_string().as_str())
            );
        }
        assert!(result.report.entries.iter().any(|entry| {
            entry.construct == "resolved-layout"
                && entry.message.contains("used validated TeX layout")
        }));
    }

    #[test]
    fn evaluated_geometry_columns_and_normal_typography_reach_docx() {
        let f = Fixture::new();
        let out = f.dir.join("result.docx");
        let (_, result) = convert_file(
            f.main.to_str().unwrap(),
            Some(out.to_str().unwrap()),
            &f.opts(),
        )
        .unwrap();
        let zip = Archive::new(&result.docx).unwrap();
        let doc = fromstring(&zip.read("word/document.xml").unwrap()).unwrap();
        let cols = doc.iter(Some(&qn("w:cols")));
        assert_eq!(cols[0].get(&qn("w:num")), Some("2"));
        assert_eq!(cols[0].get(&qn("w:space")), Some("360"));
        let size = doc.iter(Some(&qn("w:pgSz")))[0];
        assert_eq!(size.get(&qn("w:w")), Some("12240"));
        let margins = doc.iter(Some(&qn("w:pgMar")))[0];
        assert_eq!(margins.get(&qn("w:left")), Some("1440"));
        let tabs: Vec<_> = doc
            .iter(Some(&qn("w:tab")))
            .into_iter()
            .filter_map(|n| n.get(&qn("w:pos")))
            .collect();
        assert_eq!(tabs, vec!["2250", "4500"]);
        let styles = fromstring(&zip.read("word/styles.xml").unwrap()).unwrap();
        let defaults = styles
            .find_path(&[&qn("w:docDefaults"), &qn("w:rPrDefault"), &qn("w:rPr")])
            .unwrap();
        assert_eq!(
            defaults.find(&qn("w:sz")).unwrap().get(&qn("w:val")),
            Some("20")
        );
        let spacing = styles
            .find_path(&[
                &qn("w:docDefaults"),
                &qn("w:pPrDefault"),
                &qn("w:pPr"),
                &qn("w:spacing"),
            ])
            .unwrap();
        assert_eq!(spacing.get(&qn("w:line")), Some("239"));
        assert!(result
            .report
            .entries
            .iter()
            .any(|e| e.construct == "resolved-layout"
                && e.message.starts_with("used validated TeX layout")));
        assert!(tex2word_validate::validate_docx(&result.docx)
            .unwrap()
            .is_empty());
    }
    #[test]
    fn inactive_even_margin_is_only_ignored_with_executed_one_sided_evidence() {
        for (evidence, warning) in [(None, true), (Some("true"), true), (Some("false"), false)] {
            let f = Fixture::new();
            f.change("\"even_left_sp\":4736295", "\"even_left_sp\":4801831");
            if let Some(value) = evidence {
                f.change(
                    "\"layout\":{",
                    &format!("\"layout\":{{\"two_sided\":{value},"),
                );
            }
            let (_, result) = convert_file(
                f.main.to_str().unwrap(),
                Some(f.dir.join("sides.docx").to_str().unwrap()),
                &f.opts(),
            )
            .unwrap();
            assert_eq!(
                result
                    .report
                    .warnings()
                    .iter()
                    .any(|entry| entry.message.contains("two-sided margins degraded")),
                warning,
                "{evidence:?}"
            );
        }
    }
    #[test]
    fn invalid_executed_page_side_flag_is_rejected_before_output() {
        for value in ["0", "1", "null", "\"false\"", "[]"] {
            let f = Fixture::new();
            f.change(
                "\"layout\":{",
                &format!("\"layout\":{{\"two_sided\":{value},"),
            );
            let output = f.dir.join("invalid-side.docx");
            let error = convert_file(
                f.main.to_str().unwrap(),
                Some(output.to_str().unwrap()),
                &f.opts(),
            )
            .unwrap_err();
            assert!(error.to_string().contains("two_sided"), "{error}");
            assert!(!output.exists());
        }
    }
    #[test]
    fn explicit_single_column_beats_evaluated_two_columns() {
        let f = Fixture::new();
        let mut opts = f.opts();
        opts.columns_override = Some(1);
        let (_, result) = convert_file(
            f.main.to_str().unwrap(),
            Some(f.dir.join("one.docx").to_str().unwrap()),
            &opts,
        )
        .unwrap();
        let zip = Archive::new(&result.docx).unwrap();
        let doc = fromstring(&zip.read("word/document.xml").unwrap()).unwrap();
        assert!(doc.iter(Some(&qn("w:cols"))).is_empty());
        assert_eq!(result.document.meta.columns, 1);
    }
    #[test]
    fn dynamic_columns_use_initial_execution_not_dominant_body_layout() {
        for (capture, snapshots, expected) in [
            ("para/begin", None, 1),
            ("begindocument/end", None, 2),
            (
                "para/begin",
                Some(
                    r#"[{"capture":"begindocument/end","layout":{"columns":1}},{"capture":"para/begin","layout":{"columns":2}}]"#,
                ),
                1,
            ),
            (
                "para/begin",
                Some(r#"[{"capture":"begindocument/end","layout":{"columns":2}}]"#),
                2,
            ),
        ] {
            let f = Fixture::new();
            f.source(r"\documentclass{article}\begin{document}Initial.\twocolumn Two columns.\onecolumn Final.\end{document}");
            f.change(
                r#""capture":"begindocument/end""#,
                &format!(r#""capture":"{capture}""#),
            );
            if let Some(snapshots) = snapshots {
                f.change(
                    r#""source":{"#,
                    &format!(r#""snapshots":{snapshots},"source":{{"#),
                );
            }
            let (_, result) = convert_file(
                f.main.to_str().unwrap(),
                Some(f.dir.join("dynamic-columns.docx").to_str().unwrap()),
                &f.opts(),
            )
            .unwrap();
            assert_eq!(result.document.meta.columns, expected, "{snapshots:?}");
            let zip = Archive::new(&result.docx).unwrap();
            let doc = fromstring(&zip.read("word/document.xml").unwrap()).unwrap();
            let sections = doc.iter(Some(&qn("w:sectPr")));
            assert_eq!(
                sections[0]
                    .find(&qn("w:cols"))
                    .and_then(|c| c.get(&qn("w:num")))
                    .unwrap_or("1"),
                expected.to_string()
            );
        }
    }
    #[test]
    fn initial_column_snapshot_must_be_unique_and_have_a_valid_integer_count() {
        for snapshots in [
            "null",
            r#"[{"capture":"begindocument/end","layout":{"columns":0}}]"#,
            r#"[{"capture":"begindocument/end","layout":{"columns":9}}]"#,
            r#"[{"capture":"begindocument/end","layout":{"columns":2.0}}]"#,
            r#"[{"capture":"begindocument/end","layout":{"columns":"2"}}]"#,
            r#"[{"capture":"begindocument/end","layout":{"columns":true}}]"#,
            r#"[{"capture":"begindocument/end","layout":{}}]"#,
            r#"[{"capture":"begindocument/end","layout":{"columns":1}}]"#,
            r#"[{"capture":"begindocument/end","layout":{"columns":1}},{"capture":"begindocument/end","layout":{"columns":1}}]"#,
        ] {
            let f = Fixture::new();
            f.source(
                r"\documentclass{article}\begin{document}Initial.\twocolumn Body.\end{document}",
            );
            f.change(
                r#""source":{"#,
                &format!(r#""snapshots":{snapshots},"source":{{"#),
            );
            let out = f.dir.join("invalid-initial-columns.docx");
            let error = convert_file(
                f.main.to_str().unwrap(),
                Some(out.to_str().unwrap()),
                &f.opts(),
            )
            .unwrap_err();
            assert!(
                error.to_string().contains("initial column"),
                "{snapshots}: {error}"
            );
            assert!(!out.exists());
        }
    }
    #[test]
    fn initial_execution_preserves_optional_title_then_body_column_switch() {
        for body in [
            r"\twocolumn[\maketitle]Body below title.\onecolumn Appendix.",
            r"\twocolumn[\maketitle]Body below title.{\onecolumn Appendix.}",
            r"{\twocolumn[\maketitle]Body below title.}\onecolumn Appendix.",
        ] {
            let f = Fixture::new();
            f.source(&format!(r"\documentclass{{article}}\title{{Wide title}}\begin{{document}}{body}\end{{document}}"));
            f.change(
                r#""capture":"begindocument/end""#,
                r#""capture":"para/begin""#,
            );
            f.change(r#""source":{"#, r#""snapshots":[{"capture":"begindocument/end","layout":{"columns":1}}],"source":{"#);
            let (_, result) = convert_file(
                f.main.to_str().unwrap(),
                Some(f.dir.join("optional-title-columns.docx").to_str().unwrap()),
                &f.opts(),
            )
            .unwrap();
            let changes: Vec<_> = result
                .document
                .blocks
                .iter()
                .filter_map(|block| match block {
                    tex2word_ir::Block::ColumnChange(change) => Some(change.columns),
                    _ => None,
                })
                .collect();
            assert_eq!(changes, [2, 1]);
            assert_eq!(result.document.meta.columns, 1);
            let zip = Archive::new(&result.docx).unwrap();
            let doc = fromstring(&zip.read("word/document.xml").unwrap()).unwrap();
            let columns: Vec<_> = doc
                .iter(Some(&qn("w:sectPr")))
                .iter()
                .map(|section| {
                    section
                        .find(&qn("w:cols"))
                        .and_then(|c| c.get(&qn("w:num")))
                        .unwrap_or("1")
                })
                .collect();
            assert_eq!(columns, ["1", "2", "1"]);
        }
    }
    #[test]
    fn explicit_columns_still_override_dynamic_initial_execution() {
        for (explicit, legacy, expected) in [(Some(1), 1, 1), (Some(2), 1, 2), (None, 2, 2)] {
            let f = Fixture::new();
            f.source(r"\documentclass{article}\begin{document}Initial.\twocolumn Body.\onecolumn Final.\end{document}");
            f.change(
                r#""capture":"begindocument/end""#,
                r#""capture":"para/begin""#,
            );
            f.change(r#""source":{"#, r#""snapshots":[{"capture":"begindocument/end","layout":{"columns":1}}],"source":{"#);
            let mut opts = f.opts();
            opts.columns_override = explicit;
            opts.columns = legacy;
            let (_, result) = convert_file(
                f.main.to_str().unwrap(),
                Some(f.dir.join("explicit-columns.docx").to_str().unwrap()),
                &opts,
            )
            .unwrap();
            assert_eq!(result.document.meta.columns, expected);
        }
    }
    #[test]
    fn stale_source_and_dependency_fail_before_output() {
        for dependency in [false, true] {
            let f = Fixture::new();
            std::fs::write(
                if dependency {
                    f.project.join("style.def")
                } else {
                    f.main.clone()
                },
                b"changed",
            )
            .unwrap();
            let out = f.dir.join("not-written.docx");
            let error = convert_file(
                f.main.to_str().unwrap(),
                Some(out.to_str().unwrap()),
                &f.opts(),
            )
            .unwrap_err();
            assert!(error.to_string().contains("SHA-256 mismatch"), "{error}");
            assert!(!out.exists());
        }
    }

    #[test]
    fn project_inventory_rejects_added_shadow_and_changed_or_deleted_non_dependencies() {
        for change in ["shadow", "changed-unused", "deleted-unused"] {
            let f = Fixture::new();
            match change {
                "shadow" => std::fs::write(
                    f.project.join("article.cls"),
                    br"\NeedsTeXFormat{LaTeX2e}\ProvidesClass{article}\LoadClass[twocolumn]{report}",
                )
                .unwrap(),
                "changed-unused" => {
                    std::fs::write(f.project.join("unused.custom"), b"changed").unwrap()
                }
                "deleted-unused" => {
                    std::fs::remove_file(f.project.join("unused.custom")).unwrap()
                }
                _ => unreachable!(),
            }
            let out = f.dir.join("must-not-be-written.docx");
            let error = convert_file(
                f.main.to_str().unwrap(),
                Some(out.to_str().unwrap()),
                &f.opts(),
            )
            .unwrap_err();
            assert!(
                error.to_string().contains("project file"),
                "{change}: {error}"
            );
            assert!(!out.exists());
        }
    }

    #[test]
    fn nested_project_root_inventory_ignores_git_and_outputs_outside_project() {
        let f = Fixture::new();
        std::fs::create_dir_all(f.project.join(".git/objects")).unwrap();
        std::fs::write(f.project.join(".git/objects/irrelevant"), b"git state").unwrap();
        std::fs::write(f.dir.join("outside.txt"), b"not part of project").unwrap();
        for name in ["first.docx", "second.docx"] {
            convert_file(
                f.main.to_str().unwrap(),
                Some(f.dir.join(name).to_str().unwrap()),
                &f.opts(),
            )
            .unwrap();
        }
    }

    #[test]
    fn output_validation_keeps_generated_files_outside_the_bound_project() {
        let f = Fixture::new();
        let layout =
            ResolvedLayout::load(f.sidecar.to_str().unwrap(), f.main.to_str().unwrap()).unwrap();
        for output in [
            f.project.join("out.docx"),
            f.project.join("nested/out.docx"),
        ] {
            let error = layout
                .validate_output_path(output.to_str().unwrap())
                .unwrap_err();
            assert!(error.contains("outside the immutable"), "{error}");
        }
        layout
            .validate_output_path(f.dir.join("outside.docx").to_str().unwrap())
            .unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn output_validation_resolves_parent_aliases_and_dangling_file_symlinks() {
        let f = Fixture::new();
        let layout =
            ResolvedLayout::load(f.sidecar.to_str().unwrap(), f.main.to_str().unwrap()).unwrap();
        let alias = f.dir.join("project-alias");
        std::os::unix::fs::symlink(&f.project, &alias).unwrap();
        let filename = f.dir.join("file-alias.docx");
        std::os::unix::fs::symlink(f.project.join("not-yet-created.docx"), &filename).unwrap();
        for output in [alias.join("out.docx"), filename] {
            let error = layout
                .validate_output_path(output.to_str().unwrap())
                .unwrap_err();
            assert!(error.contains("outside the immutable"), "{error}");
        }
    }

    #[test]
    fn metadata_inside_project_is_rejected_before_self_referential_inventory() {
        let f = Fixture::new();
        let inside = f.project.join("layout.json");
        std::fs::copy(&f.sidecar, &inside).unwrap();
        let error =
            ResolvedLayout::load(inside.to_str().unwrap(), f.main.to_str().unwrap()).unwrap_err();
        assert!(error.contains("metadata must be outside"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn project_inventory_rejects_symlinks_even_when_not_old_dependencies() {
        let f = Fixture::new();
        std::os::unix::fs::symlink("unused.custom", f.project.join("shadow.sty")).unwrap();
        let error = ResolvedLayout::load(f.sidecar.to_str().unwrap(), f.main.to_str().unwrap())
            .unwrap_err();
        assert!(error.contains("symlink"), "{error}");
    }

    #[test]
    fn project_inventory_is_mandatory_and_cannot_have_duplicate_paths() {
        let f = Fixture::new();
        f.change("\"project_files\"", "\"omitted_project_files\"");
        let error = ResolvedLayout::load(f.sidecar.to_str().unwrap(), f.main.to_str().unwrap())
            .unwrap_err();
        assert!(error.contains("missing source.project_files"), "{error}");
        let f = Fixture::new();
        // Keep old actual-input validation unchanged; only corrupt the
        // independently supplied complete project inventory.
        let text = std::fs::read_to_string(&f.sidecar).unwrap();
        let marker = text.find("\"project_files\"").unwrap();
        let (prefix, inventory) = text.split_at(marker);
        std::fs::write(
            &f.sidecar,
            format!(
                "{prefix}{}",
                inventory.replace("unused.custom", "style.def")
            ),
        )
        .unwrap();
        let error = ResolvedLayout::load(f.sidecar.to_str().unwrap(), f.main.to_str().unwrap())
            .unwrap_err();
        assert!(
            error.contains("duplicate project inventory path"),
            "{error}"
        );
    }
    #[test]
    fn invalid_layout_and_unbound_in_memory_source_are_rejected() {
        for (from, to) in [
            ("\"schema_version\":1", "\"schema_version\":2"),
            ("\"columns\":2", "\"columns\":0"),
            ("\"text_width_sp\":30785847", "\"text_width_sp\":99999999"),
            ("\"path\":\"style.def\"", "\"path\":\"../style.def\""),
            ("\"font_size_sp\":655360", "\"font_size_sp\":0"),
        ] {
            let f = Fixture::new();
            f.change(from, to);
            assert!(
                ResolvedLayout::load(f.sidecar.to_str().unwrap(), f.main.to_str().unwrap())
                    .is_err()
            );
        }
        let f = Fixture::new();
        assert!(convert_source("text", ".", &f.opts())
            .unwrap_err()
            .to_string()
            .contains("use convert_file"));
    }
    #[test]
    fn reference_docx_styles_and_geometry_keep_precedence() {
        let f = Fixture::new();
        f.source(r"\documentclass{article}\begin{document}\section{Heading}First.\par Second.\end{document}");
        f.change(
            r#""marginpar_width_sp":0"#,
            r#""parindent_sp":789381,"marginpar_width_sp":0"#,
        );
        f.typography(r#""title":{"font_size_sp":1114112,"baseline_skip_sp":1310720,"series":"b","shape":"it"},"section":{"font_size_sp":943718,"baseline_skip_sp":1376256,"series":"m","shape":"n"}"#, "");
        let reference = convert_source(r"\documentclass{article}\usepackage[letterpaper,textwidth=6in]{geometry}\renewcommand{\normalsize}{\@setfontsize\normalsize{14}{18}}\begin{document}Ref.\end{document}", ".", &ConvertOptions::default()).unwrap();
        let reference_path = f.dir.join("reference.docx");
        std::fs::write(&reference_path, &reference.docx).unwrap();
        let mut opts = f.opts();
        opts.reference_doc = Some(reference_path.to_string_lossy().into());
        let (_, result) = convert_file(
            f.main.to_str().unwrap(),
            Some(f.dir.join("with-reference.docx").to_str().unwrap()),
            &opts,
        )
        .unwrap();
        let zip = Archive::new(&result.docx).unwrap();
        let doc = fromstring(&zip.read("word/document.xml").unwrap()).unwrap();
        assert!(
            doc.iter(Some(&qn("w:ind"))).is_empty(),
            "the source indent must not override the reference DOCX"
        );
        assert_eq!(
            doc.iter(Some(&qn("w:pgMar")))[0].get(&qn("w:left")),
            Some("1800")
        );
        let reference_zip = Archive::new(&reference.docx).unwrap();
        assert_eq!(
            zip.read("word/styles.xml").unwrap(),
            reference_zip.read("word/styles.xml").unwrap()
        );
    }
}
