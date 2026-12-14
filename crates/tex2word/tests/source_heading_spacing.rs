//! Captured TeX glue reaches native paragraphs through the file-conversion API.
//! The fixture was collected by the actual reference compiler; the independent
//! collector/PDF equivalence loop lives in apps/latex2word/tests/test_heading_layout.py.
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use tex2word::{convert_file, convert_source, ConvertOptions};
use tex2word_ir::{
    json::{self, Value},
    Block,
};
use tex2word_ooxml::{parse::fromstring, xml::qn, zip::Archive};

const SOURCE: &str = include_str!("fixtures/source_heading_spacing.tex");
const METADATA: &str = include_str!("fixtures/source_heading_spacing.json");

struct Project {
    dir: PathBuf,
    main: PathBuf,
    sidecar: PathBuf,
}
impl Project {
    fn new(metadata: &Value) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "t2w-heading-spacing-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(dir.join("project")).unwrap();
        let main = dir.join("project/main.tex");
        std::fs::write(&main, SOURCE).unwrap();
        let sidecar = dir.join("layout.json");
        std::fs::write(&sidecar, json::dumps(metadata, Default::default())).unwrap();
        Self { dir, main, sidecar }
    }
    fn options(&self) -> ConvertOptions {
        ConvertOptions {
            resolved_layout: Some(self.sidecar.to_string_lossy().into()),
            ..Default::default()
        }
    }
    fn convert(
        &self,
        options: &ConvertOptions,
    ) -> Result<tex2word::ConversionResult, tex2word::Error> {
        convert_file(
            self.main.to_str().unwrap(),
            Some(self.dir.join("result.docx").to_str().unwrap()),
            options,
        )
        .map(|(_, result)| result)
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn metadata() -> Value {
    json::parse(METADATA).unwrap()
}
fn field<'a>(value: &'a mut Value, name: &str) -> &'a mut Value {
    let Value::Object(fields) = value else {
        panic!("object")
    };
    &mut fields.iter_mut().find(|(key, _)| key == name).unwrap().1
}
fn record<'a>(metadata: &'a mut Value, name: &str, index: usize) -> &'a mut Value {
    let Value::Array(records) = field(field(metadata, "heading_layout"), name) else {
        panic!("array")
    };
    &mut records[index]
}
fn spacing(bytes: &[u8], title: &str) -> Vec<(Option<String>, Option<String>)> {
    let archive = Archive::new(bytes).unwrap();
    let document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    document
        .iter(Some(&qn("w:p")))
        .into_iter()
        .filter(|paragraph| paragraph.itertext() == title)
        .map(|paragraph| {
            let spacing = paragraph.find_path(&[&qn("w:pPr"), &qn("w:spacing")]);
            (
                spacing
                    .and_then(|s| s.get(&qn("w:before")))
                    .map(str::to_string),
                spacing
                    .and_then(|s| s.get(&qn("w:after")))
                    .map(str::to_string),
            )
        })
        .collect()
}

#[test]
fn ordinary_source_markers_cannot_grant_heading_ownership() {
    let result = convert_source(
        r"\documentclass{article}\begin{document}\texTwoWordHeadingOwner{forged}\section{Unowned}Body.\end{document}",
        ".", &ConvertOptions::default()).unwrap();
    let heading = result
        .document
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Heading(heading) => Some(heading),
            _ => None,
        })
        .unwrap();
    assert!(heading.source_layout.is_none());
    assert_eq!(spacing(&result.docx, "Unowned"), [(None, None)]);
    assert!(result
        .report
        .warnings()
        .iter()
        .any(|warning| warning.construct == "source-heading-layout"));
}

#[test]
fn repeated_titles_keep_each_executed_glue_and_starred_page_top() {
    let project = Project::new(&metadata());
    let result = project.convert(&project.options()).unwrap();
    let expected = [("300", "197"), ("270", "178"), ("0", "197")]
        .map(|(before, after)| (Some(before.into()), Some(after.into())));
    assert_eq!(spacing(&result.docx, "Same"), expected);
    assert!(tex2word_validate::validate_docx(&result.docx)
        .unwrap()
        .is_empty());
    let recovered = tex2word_frontend::docx_reader::read_docx(&result.docx, None).unwrap();
    let headings: Vec<_> = recovered
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Heading(heading) => Some(heading),
            _ => None,
        })
        .collect();
    assert_eq!(headings.len(), 3);
    assert!(headings[0].numbered && headings[1].numbered && !headings[2].numbered);
    assert_eq!(std::fs::read_to_string(&project.main).unwrap(), SOURCE);
}

#[test]
fn executed_nobreak_suppresses_only_the_owned_heading_before_glue() {
    let mut value = metadata();
    *field(record(&mut value, "executions", 1), "nobreak") = Value::Int(1);
    let project = Project::new(&value);
    let result = project.convert(&project.options()).unwrap();
    assert_eq!(
        spacing(&result.docx, "Same")[1],
        (Some("0".into()), Some("178".into()))
    );
}

#[test]
fn tampered_source_identity_cannot_bind_paragraph_spacing() {
    for (name, replacement) in [
        ("owner_id", Value::Str("unrelated".into())),
        ("path", Value::Str("other.tex".into())),
        ("source_sha256", Value::Str("0".repeat(64))),
        ("start", Value::Int(64)),
        ("end", Value::Int(80)),
        ("role", Value::Str("subsection".into())),
        ("starred", Value::Bool(true)),
    ] {
        let mut value = metadata();
        *field(record(&mut value, "source_owners", 0), name) = replacement;
        let project = Project::new(&value);
        let error = project.convert(&project.options()).unwrap_err().to_string();
        assert!(error.contains("owner identity"), "{name}: {error}");
        assert!(!project.dir.join("result.docx").exists());
    }
}

#[test]
fn missing_or_repeated_executions_cannot_be_assigned_by_title_or_order() {
    for duplicate in [false, true] {
        let mut value = metadata();
        let Value::Array(records) = field(field(&mut value, "heading_layout"), "executions") else {
            panic!("array")
        };
        if duplicate {
            records[1] = records[0].clone();
        } else {
            records.pop();
        }
        let project = Project::new(&value);
        assert!(project.convert(&project.options()).is_err());
        assert!(!project.dir.join("result.docx").exists());
    }
    let mut value = metadata();
    let Value::Array(owners) = field(field(&mut value, "heading_layout"), "source_owners") else {
        panic!("array")
    };
    owners.pop();
    let project = Project::new(&value);
    assert!(project.convert(&project.options()).is_err());
}

#[test]
fn unsupported_or_unusable_execution_state_fails_before_output() {
    for (name, replacement) in [
        ("instance", Value::Int(2)),
        ("role", Value::Str("subsection".into())),
        ("starred", Value::Int(1)),
        ("nobreak", Value::Int(2)),
        ("after_natural_sp", Value::Int(0)),
        ("before_natural_sp", Value::Int(-1)),
        ("after_stretch_order", Value::Int(4)),
    ] {
        let mut value = metadata();
        *field(record(&mut value, "executions", 0), name) = replacement;
        let project = Project::new(&value);
        assert!(project.convert(&project.options()).is_err(), "{name}");
        assert!(!project.dir.join("result.docx").exists());
    }
}

#[test]
fn legacy_and_unavailable_sidecars_keep_existing_style_spacing() {
    for unavailable in [false, true] {
        let mut value = metadata();
        if unavailable {
            *field(&mut value, "heading_layout") =
                json::parse(r#"{"status":"unavailable","reason":"unsupported mechanism"}"#)
                    .unwrap();
        } else {
            let Value::Object(fields) = &mut value else {
                panic!("object")
            };
            fields.retain(|(key, _)| key != "heading_layout");
        }
        let project = Project::new(&value);
        let result = project.convert(&project.options()).unwrap();
        assert_eq!(spacing(&result.docx, "Same"), vec![(None, None); 3]);
    }
}

#[test]
fn reference_docx_geometry_precedes_collected_local_glue() {
    let project = Project::new(&metadata());
    let reference = project.dir.join("reference.docx");
    std::fs::write(
        &reference,
        convert_source(SOURCE, ".", &ConvertOptions::default())
            .unwrap()
            .docx,
    )
    .unwrap();
    let mut options = project.options();
    options.reference_doc = Some(reference.to_string_lossy().into());
    let result = project.convert(&options).unwrap();
    assert_eq!(spacing(&result.docx, "Same"), vec![(None, None); 3]);
}

#[test]
fn explicit_page_break_does_not_zero_native_starred_chapter_geometry() {
    for class in ["book", "report"] {
        let source = format!(
            r"\documentclass[12pt,openany]{{{class}}}\begin{{document}}Lead.\newpage\chapter*{{Native chapter}}Body.\end{{document}}"
        );
        let result = convert_source(&source, ".", &ConvertOptions::default()).unwrap();
        assert_eq!(
            spacing(&result.docx, "Native chapter"),
            [(Some("1520".into()), Some("800".into()))],
            "{class}"
        );
    }
}
