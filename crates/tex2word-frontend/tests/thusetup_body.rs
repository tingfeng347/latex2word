use tex2word_frontend::parser::parse_document;
use tex2word_ir::{Block, Inline};

fn text(inlines: &[Inline]) -> String {
    inlines
        .iter()
        .map(|inline| match inline {
            Inline::Text(text) => text.value.clone(),
            Inline::Emphasis(emphasis) => text(&emphasis.inlines),
            _ => format!("{inline:?}"),
        })
        .collect()
}

fn abstract_blocks(document: &tex2word_ir::Document) -> Vec<&Block> {
    document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::AbstractSection(section) => Some(section.blocks.iter()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn outside_abstracts(document: &tex2word_ir::Document) -> String {
    format!(
        "{:?}",
        document
            .blocks
            .iter()
            .filter(|block| !matches!(block, Block::AbstractSection(_)))
            .collect::<Vec<_>>()
    )
}

fn abstract_paragraphs(source: &str) -> (Vec<String>, tex2word_ir::Document) {
    let (document, _) = parse_document(source, ".", None).unwrap();
    let paragraphs = abstract_blocks(&document)
        .into_iter()
        .filter_map(|block| match block {
            Block::Paragraph(paragraph) => Some(text(&paragraph.inlines)),
            _ => None,
        })
        .collect();
    (paragraphs, document)
}

#[test]
fn body_thusetup_static_keywords_are_rendered_at_the_abstract_end_once() {
    // thuthesis.cls:2898-2964 stores two comma lists and emits them at each
    // abstract's end, using different labels and separators.
    let source = r"\documentclass{thuthesis}
\begin{document}
\begin{abstract}
中文摘要。
\thusetup{keywords={词一, 词二}}
\end{abstract}
\begin{abstract*}
English summary.
\thusetup{keywords*={one, two}}
\end{abstract*}
\end{document}";
    let (paragraphs, document) = abstract_paragraphs(source);
    assert_eq!(
        paragraphs,
        [
            "中文摘要。",
            "关键词：词一；词二",
            "English summary.",
            "Keywords: one; two"
        ]
    );
    assert!(
        document.meta.keywords.is_none(),
        "already-rendered keyword lists must not also render through global metadata"
    );
    assert!(document.meta.abstract_.is_none());
    assert_eq!(document.blocks.len(), 2);
    assert!(document
        .blocks
        .iter()
        .all(|block| matches!(block, Block::AbstractSection(_))));
}

#[test]
fn later_literal_settings_replace_earlier_values_without_leaking_into_the_body() {
    let source = r"\documentclass{thuthesis}\begin{document}
Before.
\begin{abstract}
摘要。
\thusetup{keywords={old}}
\thusetup{keywords={middle}, keywords={新词, 末词}}
\end{abstract}
After.
\end{document}";
    let (paragraphs, document) = abstract_paragraphs(source);
    assert_eq!(paragraphs, ["摘要。", "关键词：新词；末词"]);
    let body = outside_abstracts(&document);
    assert!(
        body.contains("Before.") && body.contains("After."),
        "{body}"
    );
    assert!(!body.contains("新词") && !body.contains("old"), "{body}");
    assert!(document.meta.keywords.is_none());
}

#[test]
fn unresolved_payloads_preserve_the_entire_call_and_warn() {
    for payload in [
        r"keywords={known}, future-key={keep me}",
        r"keywords=\dynamicwords",
        r"\dynamicname={keep me}",
        r"keywords*={wrong abstract}",
    ] {
        let call = format!(r"\thusetup{{{payload}}}");
        let source = format!(
            r"\documentclass{{thuthesis}}\begin{{document}}\begin{{abstract}}Summary.{call}\end{{abstract}}\end{{document}}"
        );
        let (document, report) = parse_document(&source, ".", None).unwrap();
        let abstract_ = format!("{:?}", abstract_blocks(&document));
        assert!(abstract_.contains("RawInline"), "{payload}: {abstract_}");
        assert!(
            abstract_.contains(&call.replace('\\', "\\\\")),
            "{payload}: {abstract_}"
        );
        assert!(!abstract_.contains("关键词："), "{payload}: {abstract_}");
        assert!(
            !report.warnings().is_empty(),
            "{payload}: {:?}",
            report.entries
        );
    }
}

#[test]
fn outside_or_nested_scope_and_other_classes_keep_their_setup_calls() {
    for (class, body) in [
        ("thuthesis", r"\thusetup{keywords={outside}}Body."),
        (
            "thuthesis",
            r"\begin{abstract}Summary.\begin{quote}\thusetup{keywords={nested}}\end{quote}\end{abstract}",
        ),
        (
            "article",
            r"\begin{abstract}Summary.\thusetup{keywords={foreign}}\end{abstract}",
        ),
    ] {
        let source = format!(r"\documentclass{{{class}}}\begin{{document}}{body}\end{{document}}");
        let (document, report) = parse_document(&source, ".", None).unwrap();
        let all = format!("{:?} {:?}", document.meta.abstract_, document.blocks);
        assert!(
            all.contains("RawInline") && all.contains("thusetup"),
            "{class}: {all}"
        );
        assert!(!all.contains("关键词："), "{class}: {all}");
        assert!(
            !report.warnings().is_empty(),
            "{class}: {:?}",
            report.entries
        );
    }
}

#[test]
fn an_unresolved_setting_cannot_make_an_earlier_literal_value_look_final() {
    let source = r"\documentclass{thuthesis}\begin{document}
\begin{abstract}Summary.\thusetup{keywords={earlier}}\thusetup{\dynamicsettings}\end{abstract}
\end{document}";
    let (document, report) = parse_document(source, ".", None).unwrap();
    let abstract_ = format!("{:?}", abstract_blocks(&document));
    assert!(
        abstract_.contains("earlier") && abstract_.contains("dynamicsettings"),
        "{abstract_}"
    );
    assert!(!abstract_.contains("关键词："), "{abstract_}");
    assert!(!report.warnings().is_empty());
}

#[test]
fn explicit_and_dynamic_grouping_cannot_make_local_keywords_look_final() {
    for (open, close) in [
        (r"\begingroup", r"\endgroup"),
        (r"\bgroup", r"\egroup"),
        (
            r"\csname begingroup\endcsname",
            r"\csname endgroup\endcsname",
        ),
        (r"\ifunknownswitch", r"\fi"),
    ] {
        let source = format!(
            r"\documentclass{{thuthesis}}\begin{{document}}
\begin{{abstract}}Summary.\thusetup{{keywords={{outer}}}}{open}\thusetup{{keywords={{local}}}}{close}\end{{abstract}}
\end{{document}}"
        );
        let (document, report) = parse_document(&source, ".", None).unwrap();
        let abstract_ = format!("{:?}", abstract_blocks(&document));
        assert!(!abstract_.contains("关键词："), "{open}: {abstract_}");
        assert!(
            abstract_.contains("outer")
                && abstract_.contains("local")
                && abstract_.contains("thusetup"),
            "{open}: {abstract_}"
        );
        assert!(
            report
                .warnings()
                .iter()
                .any(|entry| entry.construct == "thusetup"),
            "{open}: {:?}",
            report.entries
        );
    }
}

#[test]
fn unknown_class_group_aliases_cannot_make_local_keywords_look_final() {
    let directory = std::env::temp_dir().join(format!(
        "tex2word-thusetup-group-alias-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("thuthesis.cls"),
        r"
\DeclareRobustCommand\beginlocal{\begingroup}
\DeclareRobustCommand\endlocal{\endgroup}
",
    )
    .unwrap();
    let source = r"\documentclass{thuthesis}\begin{document}
\begin{abstract}Summary.\thusetup{keywords={outer}}\beginlocal\thusetup{keywords={local}}\endlocal\end{abstract}
\end{document}";
    let parsed = parse_document(source, directory.to_str().unwrap(), None);
    std::fs::remove_dir_all(directory).unwrap();
    let (document, report) = parsed.unwrap();
    let abstract_ = format!("{:?}", abstract_blocks(&document));
    assert!(!abstract_.contains("关键词："), "{abstract_}");
    assert!(
        abstract_.contains("outer")
            && abstract_.contains("local")
            && abstract_.contains("thusetup"),
        "{abstract_}"
    );
    assert!(
        report
            .warnings()
            .iter()
            .any(|entry| entry.construct == "thusetup"),
        "{:?}",
        report.entries
    );
}

#[test]
#[ignore = "requires the optional holdout-v5 thuthesis source project"]
fn real_class_and_project_keep_the_two_keyword_lists_in_their_own_abstracts() {
    let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    let source = std::fs::read_to_string(project.join("thuthesis-example.tex")).unwrap();
    let (document, report) = parse_document(&source, project.to_str().unwrap(), None).unwrap();
    let sections: Vec<_> = document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::AbstractSection(section) => Some(section),
            _ => None,
        })
        .collect();
    assert_eq!(sections.len(), 2);
    let committee_index = document
        .blocks
        .iter()
        .position(|block| format!("{block:?}").contains("指导小组名单"))
        .unwrap();
    let first_abstract_index = document
        .blocks
        .iter()
        .position(|block| matches!(block, Block::AbstractSection(_)))
        .unwrap();
    assert!(
        committee_index < first_abstract_index,
        "abstracts moved before the committee source block"
    );
    assert_eq!(sections[0].source_environment, "abstract");
    assert_eq!(sections[1].source_environment, "abstract*");
    assert!(
        sections
            .iter()
            .all(|section| section.title.is_some() && section.page_break_before),
        "{:?}",
        report
            .warnings()
            .iter()
            .filter(|w| w.construct == "thuthesis-abstract-semantics")
            .collect::<Vec<_>>()
    );
    assert!(document.meta.abstract_.is_none());
    let abstract_ = abstract_blocks(&document);
    let paragraphs: Vec<_> = abstract_
        .iter()
        .filter_map(|block| match block {
            Block::Paragraph(paragraph) => Some(text(&paragraph.inlines)),
            _ => None,
        })
        .collect();
    let chinese = "关键词：关键词 1；关键词 2；关键词 3；关键词 4；关键词 5";
    let english = "Keywords: keyword 1; keyword 2; keyword 3; keyword 4; keyword 5";
    assert_eq!(
        paragraphs.iter().filter(|p| p.as_str() == chinese).count(),
        1,
        "{paragraphs:?}"
    );
    assert_eq!(
        paragraphs.iter().filter(|p| p.as_str() == english).count(),
        1,
        "{paragraphs:?}"
    );
    let chinese_index = paragraphs.iter().position(|p| p == chinese).unwrap();
    let english_index = paragraphs.iter().position(|p| p == english).unwrap();
    assert!(chinese_index < english_index);
    assert!(paragraphs[chinese_index + 1].starts_with("An abstract of a dissertation"));
    assert!(
        !format!("{abstract_:?}").contains("thusetup"),
        "{abstract_:?}"
    );
    assert!(document.meta.keywords.is_none());
    let body = outside_abstracts(&document);
    assert!(
        !body.contains("关键词 1") && !body.contains("keyword 1"),
        "keyword list leaked into the body"
    );
}
