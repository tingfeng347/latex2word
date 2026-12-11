use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use tex2word::{convert_file, convert_source, ConvertOptions};
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::qn;
use tex2word_ooxml::zip::Archive;

static NEXT: AtomicUsize = AtomicUsize::new(0);
const SOURCE: &str = r"\documentclass{ltjsarticle}\begin{document}Body.\end{document}";
const SOURCE_SHA: &str = "5ec706611c13609d10e89e6bad52dc7cb4d819245ab51d8d927765a9a8c73c6f";
const REPORT_SOURCE: &str = r"\documentclass[12pt,openany]{report}\begin{document}\chapter{Alpha}ALPHA BODY 1.\newpage\chapter{Beta}BETA BODY 2.\chapter*{Gamma}GAMMA BODY 3.\end{document}";
const REPORT_SOURCE_SHA: &str = "48f355d5f3be1c24255ffa115334ad24a1a19deb8503ed761049d4f87d3bb88a";

struct Project {
    dir: PathBuf,
    main: PathBuf,
    sidecar: PathBuf,
}
impl Project {
    fn new() -> Self {
        Self::with_source(SOURCE, SOURCE_SHA)
    }
    fn with_source(source: &str, source_sha: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "t2w-page-footer-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let project = dir.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let main = project.join("main.tex");
        std::fs::write(&main, source).unwrap();
        let sidecar = dir.join("layout.json");
        std::fs::write(&sidecar, format!(r#"{{
          "schema_version":1,"kind":"tex-resolved-layout","capture":"begindocument/end","engine":"lualatex",
          "source":{{"main_relative":"main.tex","main_sha256":"{source_sha}",
            "inputs":[{{"path":"main.tex","sha256":"{source_sha}"}}],
            "project_files":[{{"path":"main.tex","sha256":"{source_sha}"}}]}},
          "layout":{{"paper_width_sp":40258437,"paper_height_sp":52101120,
            "text_width_sp":30785847,"text_height_sp":42628530,
            "left_sp":4736295,"right_sp":4736295,"top_sp":4736295,"bottom_sp":4736295,
            "even_left_sp":4736295,"columns":1,"column_sep_sp":1184074,
            "font_size_sp":655360,"baseline_skip_sp":786432,"marginpar_width_sp":0,"marginpar_sep_sp":0}}
        }}"#)).unwrap();
        Self { dir, main, sidecar }
    }
    fn opts(&self) -> ConvertOptions {
        ConvertOptions {
            resolved_layout: Some(self.sidecar.to_string_lossy().into()),
            ..Default::default()
        }
    }
    fn footskip(&self, literal: &str) {
        let text = std::fs::read_to_string(&self.sidecar).unwrap();
        std::fs::write(
            &self.sidecar,
            text.replace(
                "\"layout\":{",
                &format!("\"layout\":{{\"footskip_sp\":{literal},"),
            ),
        )
        .unwrap();
    }
    fn convert(&self, opts: &ConvertOptions) -> Vec<u8> {
        convert_file(
            self.main.to_str().unwrap(),
            Some(self.dir.join("result.docx").to_str().unwrap()),
            opts,
        )
        .unwrap()
        .1
        .docx
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn footer_distances(bytes: &[u8]) -> Vec<Option<String>> {
    let archive = Archive::new(bytes).unwrap();
    let document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    document
        .iter(Some(&qn("w:pgMar")))
        .iter()
        .map(|margins| margins.get(&qn("w:footer")).map(str::to_owned))
        .collect()
}

#[test]
fn captured_footskip_positions_the_generated_plain_page_footer() {
    let project = Project::new();
    project.footskip("1966080"); // 30 TeX points, captured as scaled points.
    let bytes = project.convert(&project.opts());
    // (paper height - top - text height - footskip), converted once to twips.
    assert_eq!(footer_distances(&bytes), vec![Some("842".into())]);
    let archive = Archive::new(&bytes).unwrap();
    let document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    for margins in document.iter(Some(&qn("w:pgMar"))) {
        for edge in ["top", "right", "bottom", "left"] {
            assert_eq!(margins.get(&qn(&format!("w:{edge}"))), Some("1440"));
        }
    }
    assert!(tex2word_validate::validate_docx(&bytes).unwrap().is_empty());
}

#[test]
fn missing_footskip_preserves_the_legacy_plain_footer_distance() {
    let project = Project::new();
    let bytes = project.convert(&project.opts());
    assert_eq!(footer_distances(&bytes), vec![None]);
}

#[test]
fn invalid_optional_footskip_fails_before_writing_output() {
    for literal in [
        "0",
        "-1",
        "null",
        "true",
        "\"1966080\"",
        "1",
        "4736294",
        "4736295",
        "4736296",
        "1073741824",
        "-1073741824",
    ] {
        let project = Project::new();
        project.footskip(literal);
        let output = project.dir.join("invalid.docx");
        let result = convert_file(
            project.main.to_str().unwrap(),
            Some(output.to_str().unwrap()),
            &project.opts(),
        );
        assert!(result.is_err(), "invalid footskip {literal} accepted");
        assert!(result.unwrap_err().to_string().contains("footskip"));
        assert!(!output.exists(), "invalid metadata wrote an output");
    }
}

#[test]
fn captured_footskip_does_not_change_a_running_head_footer() {
    for literal in ["1966080", "0", "-1"] {
        let project = Project::with_source(
            r"\documentclass{ltjsarticle}\title[Running]{Long Title}\begin{document}Body.\end{document}",
            "c02b3b3250e71bf9e2620ed853f6211ad4fe44b9f80b24b3570b2f8eea80c17d",
        );
        let original = project.convert(&project.opts());
        project.footskip(literal);
        let positioned = project.convert(&project.opts());
        assert_eq!(footer_distances(&positioned), footer_distances(&original));
        let archive = Archive::new(&positioned).unwrap();
        assert!(archive.names().contains(&"word/footer_rh.xml"));
    }
}

#[test]
fn captured_footskip_does_not_change_reference_template_footer_geometry() {
    for literal in ["1966080", "0", "-1"] {
        let project = Project::new();
        project.footskip(literal);
        let template = convert_source(SOURCE, "", &ConvertOptions::default()).unwrap();
        let reference = project.dir.join("reference.docx");
        std::fs::write(&reference, &template.docx).unwrap();
        let mut opts = project.opts();
        opts.reference_doc = Some(reference.to_string_lossy().into());
        let bytes = project.convert(&opts);
        assert_eq!(footer_distances(&bytes), footer_distances(&template.docx));
    }
}

#[test]
fn evaluated_plain_layout_adds_one_native_page_footer_and_no_header() {
    let project = Project::new();
    let bytes = project.convert(&project.opts());
    let zip = Archive::new(&bytes).unwrap();
    let footers: Vec<_> = zip
        .names()
        .into_iter()
        .filter(|n| n.starts_with("word/footer") && n.ends_with(".xml"))
        .collect();
    assert_eq!(footers.len(), 1, "missing native page footer");
    assert!(!zip.names().iter().any(|n| n.starts_with("word/header")));
    let footer = String::from_utf8(zip.read(footers[0]).unwrap()).unwrap();
    assert!(footer.contains("> PAGE <"), "{footer}");
    assert!(footer.contains("fldCharType=\"begin\""));
    let document = String::from_utf8(zip.read("word/document.xml").unwrap()).unwrap();
    assert!(document.contains("footerReference"));
    assert!(tex2word_validate::validate_docx(&bytes).unwrap().is_empty());
}

#[test]
fn evaluated_report_chapter_layout_adds_one_native_page_footer_and_no_header() {
    let project = Project::with_source(REPORT_SOURCE, REPORT_SOURCE_SHA);
    let bytes = project.convert(&project.opts());
    let zip = Archive::new(&bytes).unwrap();
    let footers: Vec<_> = zip
        .names()
        .into_iter()
        .filter(|n| n.starts_with("word/footer") && n.ends_with(".xml"))
        .collect();
    assert_eq!(footers.len(), 1, "missing native report page footer");
    assert!(!zip.names().iter().any(|n| n.starts_with("word/header")));
    let footer = String::from_utf8(zip.read(footers[0]).unwrap()).unwrap();
    assert!(footer.contains("> PAGE <"), "{footer}");
    assert!(footer.contains("w:jc w:val=\"center\""), "{footer}");
    assert!(footer.contains("fldCharType=\"begin\""));
    let document = String::from_utf8(zip.read("word/document.xml").unwrap()).unwrap();
    assert_eq!(document.matches("<w:footerReference").count(), 1);
    assert!(tex2word_validate::validate_docx(&bytes).unwrap().is_empty());
}

#[test]
fn conversion_without_validated_layout_keeps_legacy_footer_behavior() {
    let result = convert_source(SOURCE, "", &ConvertOptions::default()).unwrap();
    assert!(!Archive::new(&result.docx)
        .unwrap()
        .names()
        .iter()
        .any(|n| n.starts_with("word/footer")));
    let report = convert_source(REPORT_SOURCE, "", &ConvertOptions::default()).unwrap();
    assert!(!Archive::new(&report.docx)
        .unwrap()
        .names()
        .iter()
        .any(|n| n.starts_with("word/footer")));
}

#[test]
fn existing_reference_header_and_footer_are_preserved_without_an_extra_page_field() {
    let project = Project::new();
    let template = convert_source(
        r"\documentclass{article}\title[Template Head]{Long Title}\begin{document}Template.\end{document}",
        "", &ConvertOptions::default()
    ).unwrap();
    let reference = project.dir.join("reference.docx");
    std::fs::write(&reference, &template.docx).unwrap();
    let mut opts = project.opts();
    opts.reference_doc = Some(reference.to_string_lossy().into());
    let bytes = project.convert(&opts);
    let zip = Archive::new(&bytes).unwrap();
    let original = Archive::new(&template.docx).unwrap();
    let footers: Vec<_> = zip
        .names()
        .into_iter()
        .filter(|n| n.starts_with("word/footer") && n.ends_with(".xml"))
        .collect();
    assert_eq!(footers.len(), 1);
    let original_footer = original
        .names()
        .into_iter()
        .find(|n| n.starts_with("word/footer") && n.ends_with(".xml"))
        .unwrap();
    assert_eq!(
        zip.read(footers[0]).unwrap(),
        original.read(original_footer).unwrap()
    );
    let header = zip
        .names()
        .into_iter()
        .find(|n| n.starts_with("word/header") && n.ends_with(".xml"))
        .unwrap();
    assert!(String::from_utf8(zip.read(header).unwrap())
        .unwrap()
        .contains("Template Head"));
}
