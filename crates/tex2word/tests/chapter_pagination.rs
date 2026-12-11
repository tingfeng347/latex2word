//! Only source-owned, proven chapter commands request a native new page.
use std::sync::atomic::{AtomicUsize, Ordering};
use tex2word_frontend::parser::parse_document;
use tex2word_ir::{Document, ToJson, Value};

fn headings(document: &Document) -> Vec<Value> {
    document
        .blocks
        .iter()
        .map(ToJson::to_json)
        .filter(|value| value.get("@type").and_then(Value::as_str) == Some("Heading"))
        .collect()
}

fn page_before(heading: &Value) -> bool {
    heading
        .get("page_break_before")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

#[test]
fn proven_book_and_report_chapters_keep_source_identity_and_request_pages() {
    for class in ["book", "report"] {
        let source = format!(
            r"\documentclass[openany]{{{class}}}\begin{{document}}Before.\chapter{{First}}Body.\section{{Local}}Text.\chapter*{{Second}}After.\end{{document}}"
        );
        let (document, report) = parse_document(&source, ".", None).unwrap();
        let headings = headings(&document);
        assert_eq!(headings.len(), 3);
        assert_eq!(
            headings[0].get("source_command").and_then(Value::as_str),
            Some("chapter")
        );
        assert!(page_before(&headings[0]), "{class}: {:?}", headings[0]);
        assert!(!page_before(&headings[1]), "section is not a chapter");
        assert_eq!(
            headings[2].get("source_command").and_then(Value::as_str),
            Some("chapter")
        );
        assert!(
            page_before(&headings[2]),
            "starred chapters also start a page"
        );
        assert!(!report
            .warnings()
            .iter()
            .any(|warning| warning.construct == "chapter-pagination"));
    }
}

#[test]
fn default_report_chapter_is_proven_without_inventing_parity() {
    let (document, report) = parse_document(
        r"\documentclass{report}\begin{document}Before.\chapter{First}After.\end{document}",
        ".",
        None,
    )
    .unwrap();
    assert!(page_before(&headings(&document)[0]));
    assert!(!report
        .warnings()
        .iter()
        .any(|warning| warning.construct == "chapter-pagination"));
}

#[test]
fn default_book_keeps_the_required_start_and_discloses_unimplemented_parity() {
    let (document, report) = parse_document(
        r"\documentclass{book}\begin{document}Before.\chapter{First}After.\end{document}",
        ".",
        None,
    )
    .unwrap();
    assert!(page_before(&headings(&document)[0]));
    assert!(report
        .warnings()
        .iter()
        .any(|warning| warning.construct == "chapter-pagination"
            && warning.message.contains("right-page")
            && warning.message.contains("blank pages")));
}

#[test]
fn article_sections_parts_and_synthetic_titles_do_not_inherit_chapter_pagination() {
    for source in [
        r"\documentclass{article}\begin{document}\section{Section}\part{Part}\end{document}",
        r"\documentclass[openany]{book}\begin{document}\section{Section}\part{Part}\end{document}",
    ] {
        let (document, _) = parse_document(source, ".", None).unwrap();
        assert!(headings(&document)
            .iter()
            .all(|heading| !page_before(heading)));
        assert!(headings(&document)
            .iter()
            .all(|heading| heading.get("source_command").is_none_or(Value::is_null)));
    }
}

#[test]
fn redefinitions_unknown_classes_and_uncertain_options_keep_content_and_warn() {
    for preamble in [
        r"\documentclass[openany]{book}\renewcommand{\chapter}{\section}",
        r"\documentclass[openany]{book}\def\chapter#1{\section{#1}}",
        r"\documentclass[openany]{report}\ctexset{chapter={break={}}}",
        r"\documentclass{unknown-thesis}",
        r"\documentclass[unknown=\dynamic]{book}",
    ] {
        let source = format!(
            r"{preamble}\begin{{document}}Before.\chapter{{Chapter}}After.\end{{document}}"
        );
        let (document, report) = parse_document(&source, ".", None).unwrap();
        let headings = headings(&document);
        assert_eq!(headings.len(), 1);
        assert!(!page_before(&headings[0]), "{source}");
        assert!(format!("{:?}", document.blocks).contains("Chapter"));
        assert!(
            report
                .warnings()
                .iter()
                .any(|warning| warning.construct == "chapter-pagination"),
            "{source}: {:?}",
            report.entries
        );
    }
}

#[test]
fn local_book_class_shadow_cannot_authorize_builtin_chapter_semantics() {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let directory = std::env::temp_dir().join(format!(
        "tex2word-chapter-shadow-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("book.cls"),
        r"\ProvidesClass{book}\LoadClass{article}",
    )
    .unwrap();
    let parsed = parse_document(
        r"\documentclass[openany]{book}\begin{document}\chapter{Local}After.\end{document}",
        directory.to_str().unwrap(),
        None,
    );
    std::fs::remove_dir_all(directory).unwrap();
    let (document, report) = parsed.unwrap();
    assert!(!page_before(&headings(&document)[0]));
    assert!(report
        .warnings()
        .iter()
        .any(|warning| warning.construct == "chapter-pagination"));
}

#[test]
#[ignore = "requires the optional holdout-v5 thuthesis source project"]
fn audited_real_thuthesis_chapters_retain_required_page_starts() {
    let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    let source = std::fs::read_to_string(project.join("thuthesis-example.tex")).unwrap();
    let (document, report) = parse_document(&source, project.to_str().unwrap(), None).unwrap();
    let headings = headings(&document);
    let chapters: Vec<_> = headings
        .iter()
        .filter(|heading| heading.get("source_command").and_then(Value::as_str) == Some("chapter"))
        .collect();
    assert!(chapters.len() >= 4);
    assert!(
        chapters.iter().all(|chapter| page_before(chapter)),
        "{:?}",
        report
            .warnings()
            .iter()
            .filter(|warning| warning.construct == "chapter-pagination")
            .collect::<Vec<_>>()
    );
    assert!(headings
        .iter()
        .filter(|heading| heading.get("source_command").is_none_or(Value::is_null))
        .all(|heading| !page_before(heading)));
}

#[test]
#[ignore = "requires the optional holdout-v5 thuthesis source project"]
fn thuthesis_page_control_overrides_veto_chapter_page_proof() {
    let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    for override_ in [r"\renewcommand{\clearpage}{}", r"\def\cleardoublepage{}"] {
        let source = format!(
            r"\documentclass[degree=master]{{thuthesis}}{override_}\begin{{document}}Before.\chapter{{Chapter}}After.\end{{document}}"
        );
        let (document, report) = parse_document(&source, project.to_str().unwrap(), None).unwrap();
        assert!(!page_before(&headings(&document)[0]), "{override_}");
        assert!(report
            .warnings()
            .iter()
            .any(|warning| warning.construct == "chapter-pagination"));
    }
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let directory = std::env::temp_dir().join(format!(
        "tex2word-thuthesis-page-override-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let class = std::fs::read_to_string(project.join("thuthesis.cls")).unwrap();
    std::fs::write(
        directory.join("thuthesis.cls"),
        format!("{class}\n\\renewcommand{{\\clearpage}}{{}}"),
    )
    .unwrap();
    let parsed = parse_document(
        r"\documentclass[degree=master]{thuthesis}\begin{document}\chapter{Chapter}After.\end{document}",
        directory.to_str().unwrap(),
        None,
    );
    std::fs::remove_dir_all(directory).unwrap();
    let (document, report) = parsed.unwrap();
    assert!(!page_before(&headings(&document)[0]));
    assert!(report
        .warnings()
        .iter()
        .any(|warning| warning.construct == "chapter-pagination"));
}

#[test]
#[ignore = "requires the optional holdout-v5 thuthesis source project"]
fn audited_thuthesis_contents_preserves_its_explicit_class_page_boundary() {
    let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    let source = r"\documentclass[degree=master]{thuthesis}\begin{document}Before.\tableofcontents After.\end{document}";
    let (document, report) = parse_document(source, project.to_str().unwrap(), None).unwrap();
    let contents = document
        .blocks
        .iter()
        .map(ToJson::to_json)
        .find(|value| value.get("@type").and_then(Value::as_str) == Some("TableOfContents"))
        .unwrap();
    assert!(page_before(&contents), "{:?}", report.entries);
    assert!(!report
        .warnings()
        .iter()
        .any(|warning| warning.construct == "toc-pagination"));
}

#[test]
#[ignore = "requires the optional holdout-v5 thuthesis source project"]
fn thuthesis_contents_redefinitions_do_not_gain_page_proof() {
    let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    for override_ in [
        r"\renewcommand{\tableofcontents}{\section{Local}}",
        r"\def\tableofcontents{\section{Local}}",
        r"\let\tableofcontents\relax",
    ] {
        let source = format!(
            r"\documentclass[degree=master]{{thuthesis}}{override_}\begin{{document}}Before.\tableofcontents After.\end{{document}}"
        );
        let (document, report) = parse_document(&source, project.to_str().unwrap(), None).unwrap();
        assert!(document
            .blocks
            .iter()
            .map(ToJson::to_json)
            .all(|block| !page_before(&block)));
        assert!(
            report
                .warnings()
                .iter()
                .any(|warning| warning.construct == "toc-pagination"),
            "{override_}: {:?}",
            report.entries
        );
    }
    for environment in ["survey", "translation"] {
        let source = format!(
            r"\documentclass[degree=master]{{thuthesis}}\begin{{document}}\begin{{{environment}}}\tableofcontents\end{{{environment}}}\end{{document}}"
        );
        let (document, report) = parse_document(&source, project.to_str().unwrap(), None).unwrap();
        assert!(document
            .blocks
            .iter()
            .map(ToJson::to_json)
            .filter(|block| block.get("@type").and_then(Value::as_str) == Some("TableOfContents"))
            .all(|block| !page_before(&block)));
        assert!(
            report
                .warnings()
                .iter()
                .any(|warning| warning.construct == "toc-pagination"),
            "{environment}: {:?}",
            report.entries
        );
    }
}

#[test]
fn article_contents_does_not_receive_a_thesis_page_start() {
    let (document, report) = parse_document(
        r"\documentclass{article}\begin{document}Before.\tableofcontents After.\end{document}",
        ".",
        None,
    )
    .unwrap();
    let contents = document
        .blocks
        .iter()
        .map(ToJson::to_json)
        .find(|value| value.get("@type").and_then(Value::as_str) == Some("TableOfContents"))
        .unwrap();
    assert!(!page_before(&contents));
    assert!(!report
        .warnings()
        .iter()
        .any(|warning| warning.construct == "toc-pagination"));
}
