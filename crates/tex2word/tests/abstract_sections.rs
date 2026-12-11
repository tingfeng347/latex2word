//! Source-owned thesis abstracts must remain distinct native blocks.
use tex2word_frontend::parser::parse_document;
use tex2word_ir::{Document, ToJson, Value};

fn types(document: &Document) -> Vec<String> {
    document
        .blocks
        .iter()
        .map(|block| {
            block
                .to_json()
                .get("@type")
                .unwrap()
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

fn sections(document: &Document) -> Vec<Value> {
    document
        .blocks
        .iter()
        .map(ToJson::to_json)
        .filter(|value| value.get("@type").and_then(Value::as_str) == Some("AbstractSection"))
        .collect()
}

#[test]
fn thesis_abstracts_keep_source_order_boundaries_and_keyword_ownership() {
    let source = r"\documentclass{thuthesis}
\begin{document}Committee before.
\begin{abstract}中文摘要。\thusetup{keywords={甲,乙}}\end{abstract}
\begin{abstract*}English summary.\thusetup{keywords*={one,two}}\end{abstract*}
After abstracts.\end{document}";
    let (document, _) = parse_document(source, ".", None).unwrap();
    assert_eq!(
        types(&document),
        [
            "Paragraph",
            "AbstractSection",
            "AbstractSection",
            "Paragraph"
        ]
    );
    assert!(
        document.meta.abstract_.is_none(),
        "body abstracts must not render again in title metadata"
    );
    assert!(document.meta.keywords.is_none());
    let abstracts = sections(&document);
    assert_eq!(
        abstracts[0]
            .get("source_environment")
            .and_then(Value::as_str),
        Some("abstract")
    );
    assert_eq!(
        abstracts[1]
            .get("source_environment")
            .and_then(Value::as_str),
        Some("abstract*")
    );
    let chinese = format!("{:?}", abstracts[0]);
    let english = format!("{:?}", abstracts[1]);
    assert!(
        chinese.contains("中文摘要。")
            && chinese.contains("关键词：")
            && !chinese.contains("English summary.")
    );
    assert!(
        english.contains("English summary.")
            && english.contains("Keywords:")
            && !english.contains("中文摘要。")
    );
}

#[test]
fn single_thesis_abstract_stays_between_its_source_neighbors() {
    let (document, _) = parse_document(r"\documentclass{thuthesis}\begin{document}Before.\begin{abstract}Summary.\end{abstract}After.\end{document}", ".", None).unwrap();
    assert_eq!(
        types(&document),
        ["Paragraph", "AbstractSection", "Paragraph"]
    );
    assert!(document.meta.abstract_.is_none());
}

#[test]
fn article_and_journal_abstract_metadata_remains_compatible() {
    for source in [
        r"\documentclass{article}\begin{document}\begin{abstract}Summary.\end{abstract}Body.\end{document}",
        r"\documentclass{sn-jnl}\begin{document}\abstract{Summary.}Body.\end{document}",
    ] {
        let (document, _) = parse_document(source, ".", None).unwrap();
        assert_eq!(types(&document), ["Paragraph"]);
        assert!(document.meta.abstract_.is_some());
    }
}

#[test]
fn unproven_translation_redefinitions_and_options_do_not_invent_titles_or_pagination() {
    for (preamble, body) in [
        (
            "",
            r"\begin{translation}\begin{abstract}Translated summary.\end{abstract}\end{translation}",
        ),
        (
            r"\renewenvironment{abstract}{\section{Local}}{}",
            r"\begin{abstract}Local summary.\end{abstract}",
        ),
        (
            "",
            r"\begin{abstract}Unverified class summary.\end{abstract}",
        ),
    ] {
        let source = format!(
            r"\documentclass[unknown-option=\dynamic]{{thuthesis}}{preamble}\begin{{document}}Before.{body}After.\end{{document}}"
        );
        let (document, report) = parse_document(&source, ".", None).unwrap();
        let abstracts = sections(&document);
        assert_eq!(abstracts.len(), 1, "{source}: {:?}", document.blocks);
        assert!(abstracts[0].get("title").is_some_and(Value::is_null));
        assert_eq!(
            abstracts[0]
                .get("page_break_before")
                .and_then(Value::as_bool),
            Some(false)
        );
        assert!(
            report
                .warnings()
                .iter()
                .any(|entry| entry.construct == "thuthesis-abstract-semantics"),
            "{:?}",
            report.entries
        );
    }
}

#[test]
fn thesis_starred_redefinition_keeps_its_boundary_and_reports_uncertain_semantics() {
    let source = r"\documentclass{thuthesis}\renewenvironment{abstract*}{\section{Local}}{}
\begin{document}Before.\begin{abstract*}Summary.\end{abstract*}After.\end{document}";
    let (document, report) = parse_document(source, ".", None).unwrap();
    assert_eq!(
        types(&document),
        ["Paragraph", "AbstractSection", "Paragraph"]
    );
    let summaries = sections(&document);
    assert_eq!(
        summaries[0]
            .get("source_environment")
            .and_then(Value::as_str),
        Some("abstract*")
    );
    assert!(summaries[0].get("title").is_some_and(Value::is_null));
    assert_eq!(
        summaries[0]
            .get("page_break_before")
            .and_then(Value::as_bool),
        Some(false)
    );
    assert!(report
        .warnings()
        .iter()
        .any(|entry| entry.construct == "thuthesis-abstract-semantics"));
}

#[test]
fn other_classes_keep_their_custom_starred_environment_expansion() {
    let source = r"\documentclass{article}\newenvironment{abstract*}{Prefix.}{Suffix.}
\begin{document}\begin{abstract*}Custom summary.\end{abstract*}\end{document}";
    let (document, _) = parse_document(source, ".", None).unwrap();
    assert!(document.meta.abstract_.is_none());
    assert_eq!(types(&document), ["Paragraph"]);
    let body = format!("{:?}", document.blocks);
    assert!(
        body.contains("Prefix.") && body.contains("Custom summary.") && body.contains("Suffix."),
        "{body}"
    );
}
