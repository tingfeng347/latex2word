use tex2word_frontend::parser::parse_document;
use tex2word_ir::{Document, ToJson, Value};

fn headings(document: &Document) -> Vec<Value> {
    document
        .blocks
        .iter()
        .map(ToJson::to_json)
        .filter(|value| {
            value.get("@type").and_then(Value::as_str) == Some("Heading")
                && value.get("source_command").and_then(Value::as_str) == Some("chapter")
        })
        .collect()
}

#[test]
fn base_report_chapter_label_and_size_are_explicit_native_text_metadata() {
    let source = r"\documentclass[12pt]{report}\begin{document}\chapter{Alpha}Body.\end{document}";
    let (document, report) = parse_document(source, ".", None).unwrap();
    let chapters = headings(&document);
    assert_eq!(chapters.len(), 1);
    assert_eq!(
        chapters[0].get("chapter_profile").and_then(Value::as_str),
        Some("latex-base-book-report-v2")
    );
    assert_eq!(
        chapters[0].get("chapter_label").and_then(Value::as_str),
        Some("Chapter 1")
    );
    assert_eq!(
        chapters[0]
            .get("chapter_class_size")
            .and_then(Value::as_i64),
        Some(12)
    );
    assert!(!report
        .warnings()
        .iter()
        .any(|entry| entry.construct == "chapter-heading-style"));
}

#[test]
fn appendix_counter_and_starred_chapters_keep_their_source_numbering_semantics() {
    let source = r"\documentclass[11pt]{report}\begin{document}\chapter{First}\appendix\chapter{Appendix One}\chapter*{Unnumbered}\end{document}";
    let (document, _) = parse_document(source, ".", None).unwrap();
    let chapters = headings(&document);
    assert_eq!(chapters.len(), 3);
    assert_eq!(
        chapters[0].get("chapter_label").and_then(Value::as_str),
        Some("Chapter 1")
    );
    assert_eq!(
        chapters[1].get("chapter_label").and_then(Value::as_str),
        Some("Appendix A")
    );
    assert!(chapters[2].get("chapter_label").is_none());
    assert!(chapters
        .iter()
        .all(|heading| heading.get("chapter_class_size").and_then(Value::as_i64) == Some(11)));
}

#[test]
fn changed_heading_programs_keep_title_without_claiming_the_base_profile() {
    for preamble in [
        r"\documentclass{report}\usepackage{titlesec}",
        r"\documentclass{report}\setcounter{chapter}{4}",
        r"\documentclass{report}\renewcommand{\thechapter}{\Roman{chapter}}",
        r"\documentclass{report}\frontmatter",
    ] {
        let source = format!(r"{preamble}\begin{{document}}\chapter{{Kept Title}}\end{{document}}");
        let (document, report) = parse_document(&source, ".", None).unwrap();
        let chapters = headings(&document);
        assert_eq!(chapters.len(), 1);
        assert!(
            chapters[0].get("chapter_profile").is_none(),
            "{preamble}: {:?}",
            chapters[0]
        );
        assert!(
            chapters[0].get("chapter_label").is_none(),
            "{preamble}: {:?}",
            chapters[0]
        );
        assert!(format!("{:?}", chapters[0]).contains("Kept Title"));
        assert!(
            report
                .warnings()
                .iter()
                .any(|entry| entry.construct == "chapter-heading-style"),
            "{preamble}: {:?}",
            report.entries
        );
    }
}
