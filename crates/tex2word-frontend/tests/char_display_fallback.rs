use tex2word_frontend::parser::parse_document;
use tex2word_ir::{
    crossref::inline_text,
    walk::{for_each_node, NodeRef},
    Block, Inline, RawInline, ToJson, Value,
};

fn parsed(body: &str) -> (tex2word_ir::Document, tex2word_ir::ConversionReport) {
    parse_document(
        &format!(r"\documentclass{{article}}\begin{{document}}{body}\end{{document}}"),
        ".",
        None,
    )
    .unwrap()
}

fn chars(document: &tex2word_ir::Document) -> Vec<RawInline> {
    let mut chars = Vec::new();
    for_each_node(&document.blocks, |node| {
        if let NodeRef::Inline(Inline::RawInline(raw)) = node {
            if raw.latex.starts_with(r"\char") {
                chars.push(raw.clone());
            }
        }
    });
    chars
}

#[test]
fn unproven_typewriter_slot_92_gets_only_an_explicit_display_fallback() {
    for body in [
        r"\setmonofont{Symbol}\texttt{\char92 increment}",
        r"\fontencoding{U}\selectfont\texttt{\char92 increment}",
        r"\texttt{\fontfamily{pzd}\selectfont\char92 increment}",
    ] {
        let (document, report) = parsed(body);
        let chars = chars(&document);
        assert_eq!(chars.len(), 1, "{body}: {document:?}");
        assert_eq!(chars[0].latex, r"\char92 ");
        assert_eq!(
            chars[0].to_json().get("display_fallback"),
            Some(&Value::Str("\\".into())),
            "{body}"
        );
        assert!(report
            .warnings()
            .iter()
            .any(|warning| warning.construct == r"\char"));
        let text = document
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Paragraph(p) => Some(inline_text(&p.inlines)),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert!(text.contains(r"\increment"), "{body}: {text}");
    }
}

#[test]
fn other_slots_non_typewriter_and_dynamic_operands_do_not_get_guesses() {
    for body in [
        r"\char92 suffix",
        r"\texttt{\char65 suffix}",
        r"\texttt{\char255 suffix}",
        r"\texttt{\char\unknown suffix}",
        r"\texttt{\textrm{\char92 suffix}}",
    ] {
        let (document, report) = parsed(body);
        let chars = chars(&document);
        assert!(!chars.is_empty(), "{body}: {document:?}");
        assert!(
            chars
                .iter()
                .all(|raw| raw.to_json().get("display_fallback").is_none()),
            "{body}"
        );
        assert!(report
            .warnings()
            .iter()
            .any(|warning| warning.construct == r"\char"));
    }
}

#[test]
fn proven_font_path_remains_plain_text_without_warning() {
    let (document, report) = parsed(r"\texttt{\char92 increment}");
    assert!(chars(&document).is_empty());
    assert!(report.warnings().is_empty());
    let Block::Paragraph(paragraph) = &document.blocks[0] else {
        panic!("paragraph");
    };
    assert_eq!(inline_text(&paragraph.inlines), r"\increment");
}

#[test]
#[ignore = "requires optional holdout-v5 thuthesis-example corpus"]
fn all_nine_real_thuthesis_commands_have_unproven_display_fallbacks() {
    let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    let source = std::fs::read_to_string(base.join("thuthesis-example.tex")).unwrap();
    let (document, report) = parse_document(&source, base.to_str().unwrap(), None).unwrap();
    let chars = chars(&document);
    assert_eq!(chars.len(), 9);
    assert!(chars
        .iter()
        .all(|raw| raw.to_json().get("display_fallback") == Some(&Value::Str("\\".into()))));
    assert_eq!(
        report
            .warnings()
            .iter()
            .filter(|warning| warning.construct == r"\char")
            .count(),
        9
    );
}
