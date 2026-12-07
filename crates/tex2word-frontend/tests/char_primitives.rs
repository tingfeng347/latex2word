use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use tex2word_frontend::parser::{build_context, parse_document};
use tex2word_ir::{
    crossref::inline_text,
    walk::{for_each_node, NodeRef},
    Block, Inline,
};
use tex2word_latexwalker::LatexWalker;

fn parsed(body: &str) -> (tex2word_ir::Document, tex2word_ir::ConversionReport) {
    parse_document(
        &format!(r"\documentclass{{article}}\begin{{document}}{body}\end{{document}}"),
        ".",
        None,
    )
    .unwrap()
}

fn text(document: &tex2word_ir::Document) -> String {
    document
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Paragraph(p) => Some(inline_text(&p.inlines)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn raw(document: &tex2word_ir::Document) -> Vec<String> {
    let mut result = Vec::new();
    for_each_node(&document.blocks, |node| {
        if let NodeRef::Inline(Inline::RawInline(value)) = node {
            result.push(value.latex.clone());
        }
    });
    result
}

#[test]
fn static_char_backslash_is_text_in_a_proven_typewriter_scope() {
    for operand in [r"`\\", "92 ", "'134 ", "\"5C ", "+92 ", "--92 "] {
        let (document, report) = parsed(&format!(r"LEFT \texttt{{\char{operand}alpha}} RIGHT"));
        assert_eq!(text(&document), r"LEFT \alpha RIGHT", "{operand}");
        assert!(raw(&document).is_empty(), "{operand}: {report:?}");
        let mut breaks = 0;
        for_each_node(&document.blocks, |node| {
            if matches!(node, NodeRef::Inline(Inline::LineBreak(_))) {
                breaks += 1;
            }
        });
        assert_eq!(breaks, 0, "{operand}");
        assert!(report.warnings().is_empty(), "{operand}: {report:?}");
    }
}

#[test]
fn typewriter_proof_is_scoped_and_survives_bold_only() {
    let (document, _) =
        parsed(r"\texttt{\textbf{\char`\\bold}\textrm{\char92 roman}} \char92 body");
    assert!(text(&document).contains(r"\bold"));
    assert_eq!(raw(&document), vec![r"\char92 ", r"\char92 "]);
    for declaration in ["rmfamily", "sffamily", "normalfont"] {
        let (document, _) = parsed(&format!(
            r"\texttt{{{{\{declaration}\char92 roman}}\char92 mono}}"
        ));
        assert_eq!(raw(&document), vec![r"\char92 "], "{declaration}");
        assert!(text(&document).ends_with(r"\mono"), "{declaration}");
    }
}

#[test]
fn legacy_font_declarations_reset_the_typewriter_family_proof() {
    for declaration in ["bf", "it", "sl", "sc"] {
        let (document, report) = parsed(&format!(
            r"\texttt{{{{\{declaration}\char92 roman}}\char92 mono}}"
        ));
        assert_eq!(
            raw(&document),
            vec![r"\char92 "],
            "{declaration}: {report:?}"
        );
        assert!(text(&document).ends_with(r"\mono"), "{declaration}");
    }
}

#[test]
fn unproven_font_slots_and_explicit_font_overrides_remain_raw() {
    for body in [
        r"\char92 suffix",
        r"\texttt{\char65 suffix}",
        r"\texttt{\char255 suffix}",
        r"\fontencoding{U}\selectfont\texttt{\char92 suffix}",
        r"\texttt{\fontfamily{pzd}\selectfont\char92 suffix}",
        r"\setmonofont{Symbol}\texttt{\char92 suffix}",
    ] {
        let (document, report) = parsed(body);
        assert!(
            raw(&document).iter().any(|x| x.starts_with(r"\char")),
            "{body}: {document:?}"
        );
        assert!(text(&document).contains("suffix"), "{body}");
        assert!(
            report.warnings().iter().any(|x| x.construct == r"\char"),
            "{body}: {report:?}"
        );
    }
}

#[test]
fn dynamic_char_operands_and_numeric_macro_tails_are_not_consumed() {
    for operand in [
        r"\unknownslot{KEEP}",
        r"\numexpr60+5\relax{KEEP}",
        r"6\unknownslot{KEEP}",
    ] {
        let (document, report) = parsed(&format!(r"A\texttt{{\char{operand}}}Z"));
        let raws = raw(&document);
        assert!(raws.iter().any(|x| x == r"\char"), "{operand}: {raws:?}");
        assert!(
            raws.iter()
                .any(|x| x.starts_with(r"\unknownslot") || x.starts_with(r"\numexpr")),
            "{operand}: {raws:?}"
        );
        assert!(text(&document).contains("KEEP"), "{operand}");
        assert!(text(&document).ends_with('Z'), "{operand}");
        assert!(report.warnings().iter().any(|x| x.construct == r"\char"));
    }
}

#[test]
fn static_char_scanner_preserves_the_exact_operand_span_and_suffix() {
    let context = std::sync::Arc::new(build_context(&[], &[]));
    for (source, expected) in [
        (r"\char`\\alpha", r"\char`\\"),
        (r"\char92 alpha", r"\char92 "),
        (r"\char92suffix", r"\char92"),
        (r"\char'134 suffix", r"\char'134 "),
        ("\\char\"5Csuffix", "\\char\"5C"),
    ] {
        let nodes = LatexWalker::new(source, context.clone()).get_latex_nodes_all();
        assert_eq!(nodes[0].latex_verbatim(), expected, "{source}");
        assert_eq!(
            nodes.iter().map(|n| n.latex_verbatim()).collect::<String>(),
            source
        );
    }
    for operand in [
        r"\unknownslot{KEEP}",
        r"6\unknownslot{KEEP}",
        r"`\alpha{KEEP}",
        "\"",
        "'8{KEEP}",
        "999999999999999999999{KEEP}",
        "{65}{KEEP}",
    ] {
        let source = format!(r"\char{operand}");
        let nodes = LatexWalker::new(source.as_str(), context.clone()).get_latex_nodes_all();
        assert_eq!(nodes[0].latex_verbatim(), r"\char", "{source}");
    }
}

#[test]
fn literal_char_examples_are_not_executed() {
    let (document, _) = parsed(r"\verb|\char`\\| \texttt{\charlie{KEEP}}");
    assert!(text(&document).contains(r"\char`\\"));
    assert!(raw(&document).iter().any(|x| x == r"\charlie"));
    let (document, report) = parsed(r"\verb|\fontfamily{pzd}| \texttt{\char`\\alpha}");
    assert!(text(&document).ends_with(r"\alpha"));
    assert!(report.warnings().is_empty(), "{report:?}");
}

static NEXT_CLASS: AtomicUsize = AtomicUsize::new(0);

#[test]
fn local_class_or_package_font_programs_cannot_claim_default_typewriter_slots() {
    for (class, style) in [
        (r"\renewcommand{\ttdefault}{pzd}", ""),
        (r"\renewcommand\texttt[1]{#1}", ""),
        (
            r"\RequirePackage{localfont}",
            r"\renewcommand{\ttdefault}{pzd}",
        ),
    ] {
        let base = std::env::temp_dir().join(format!(
            "tex2word-char-unsafe-{}-{}",
            std::process::id(),
            NEXT_CLASS.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("localdocs.cls"), class).unwrap();
        std::fs::write(base.join("localfont.sty"), style).unwrap();
        let parsed = parse_document(
            r"\documentclass{localdocs}\begin{document}\texttt{\char92 suffix}\end{document}",
            base.to_str().unwrap(),
            None,
        );
        std::fs::remove_dir_all(base).unwrap();
        let (document, report) = parsed.unwrap();
        assert!(
            raw(&document).iter().any(|x| x.starts_with(r"\char")),
            "{class}: {document:?}"
        );
        assert!(report.warnings().iter().any(|x| x.construct == r"\char"));
    }
}

#[test]
fn an_arbitrarily_named_local_class_macro_can_emit_the_primitive() {
    let base = std::env::temp_dir().join(format!(
        "tex2word-char-class-{}-{}",
        std::process::id(),
        NEXT_CLASS.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&base).unwrap();
    std::fs::write(
        base.join("localdocs.cls"),
        r"\DeclareRobustCommand\documented[1]{\texttt{\char`\\#1}}",
    )
    .unwrap();
    let parsed = parse_document(
        r"\documentclass{localdocs}\begin{document}\documented{increment}\end{document}",
        base.to_str().unwrap(),
        None,
    );
    std::fs::remove_dir_all(base).unwrap();
    let (document, report) = parsed.unwrap();
    assert_eq!(text(&document), r"\increment");
    assert!(raw(&document).is_empty(), "{report:?}");
}

#[test]
#[ignore = "requires optional holdout-v5 thuthesis-example corpus"]
fn the_real_thuthesis_font_program_requires_evaluated_font_evidence() {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    let (document, report) = parse_document(
        r"\documentclass[degree=master]{thuthesis}\begin{document}\cs{increment}\end{document}",
        base.to_str().unwrap(),
        None,
    )
    .unwrap();
    assert_eq!(raw(&document), vec![r"\char`\\"]);
    assert!(report.warnings().iter().any(|x| x.construct == r"\char"));
    for_each_node(&document.blocks, |node| {
        assert!(!matches!(node, NodeRef::Inline(Inline::LineBreak(_))));
    });
}

#[test]
#[ignore = "requires optional holdout-v5 thuthesis-example corpus"]
fn all_nine_real_thuthesis_operands_stay_intact_without_a_font_proof() {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    let source = std::fs::read_to_string(base.join("thuthesis-example.tex")).unwrap();
    let (document, report) = parse_document(&source, base.to_str().unwrap(), None).unwrap();
    let operands: Vec<_> = raw(&document)
        .into_iter()
        .filter(|x| x.starts_with(r"\char"))
        .collect();
    assert_eq!(operands, vec![r"\char`\\"; 9]);
    assert_eq!(
        report
            .warnings()
            .iter()
            .filter(|x| x.construct == r"\char")
            .count(),
        9,
        "{report:?}"
    );
    let mut intact_commands = 0;
    for_each_node(&document.blocks, |node| {
        if let NodeRef::Inline(Inline::Emphasis(value)) = node {
            if value.kind == "typewriter"
                && value.inlines.iter().any(|inline| {
                    matches!(inline, Inline::RawInline(raw) if raw.latex.starts_with(r"\char"))
                })
            {
                assert!(!value.inlines.iter().any(|inline| matches!(inline, Inline::LineBreak(_))));
                intact_commands += 1;
            }
        }
    });
    assert_eq!(intact_commands, 9);
}
