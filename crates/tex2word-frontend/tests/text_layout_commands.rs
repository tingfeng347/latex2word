use tex2word_frontend::parser::parse_document;
use tex2word_ir::{crossref::inline_text, Block, Inline};

#[test]
fn discretionary_line_breaks_do_not_print_commands_or_force_newlines() {
    let source = r"\documentclass{article}\begin{document}a\nolinebreak[4]b\linebreak[0]c\linebreak[3]d\end{document}";
    let (document, report) = parse_document(source, ".", None).unwrap();
    let Block::Paragraph(paragraph) = &document.blocks[0] else {
        panic!("expected paragraph")
    };
    assert_eq!(
        inline_text(&paragraph.inlines),
        "a\u{2060}b\u{200b}c\u{200b}d"
    );
    assert!(!paragraph
        .inlines
        .iter()
        .any(|x| matches!(x, Inline::LineBreak(_))));
    assert!(
        report
            .entries
            .iter()
            .all(|entry| entry.severity != "warning"),
        "{report:?}"
    );
}

#[test]
fn forced_line_breaks_are_native_breaks_and_consume_priority() {
    let source =
        r"\documentclass{article}\begin{document}a\linebreak b\linebreak[4]c\end{document}";
    let (document, _) = parse_document(source, ".", None).unwrap();
    let Block::Paragraph(paragraph) = &document.blocks[0] else {
        panic!("expected paragraph")
    };
    assert_eq!(
        paragraph
            .inlines
            .iter()
            .filter(|x| matches!(x, Inline::LineBreak(_)))
            .count(),
        2
    );
    assert!(!inline_text(&paragraph.inlines).contains("[4]"));
}

#[test]
fn tex_engine_names_render_as_text_in_prose_and_headings() {
    let source = r"\documentclass{article}\begin{document}\section{\XeLaTeX}\pLaTeX, \upLaTeX, \pdfLaTeX, \LuaLaTeX, \pTeX, \upTeX, \XeTeX, \LuaTeX, \BibTeX, \LaTeXe.\end{document}";
    let (document, report) = parse_document(source, ".", None).unwrap();
    let Block::Heading(heading) = &document.blocks[0] else {
        panic!("expected heading")
    };
    assert_eq!(inline_text(&heading.inlines), "XeLaTeX");
    let Block::Paragraph(paragraph) = &document.blocks[1] else {
        panic!("expected paragraph")
    };
    assert_eq!(
        inline_text(&paragraph.inlines),
        "pLaTeX, upLaTeX, pdfLaTeX, LuaLaTeX, pTeX, upTeX, XeTeX, LuaTeX, BibTeX, LATEX2ε."
    );
    assert!(
        report
            .entries
            .iter()
            .all(|entry| entry.severity != "warning"),
        "{report:?}"
    );
}

#[test]
fn shortverb_switches_do_not_leave_declarations_in_body_text() {
    let source = r"\documentclass{article}\MakeShortVerb{\|}\begin{document}Before |\appendix|.\DeleteShortVerb{\|}\MakeShortVerb{\+} After +\section+; +\MakeShortVerb+.\DeleteShortVerb{\+}\MakeShortVerb{\|} End.\end{document}";
    let (document, report) = parse_document(source, ".", None).unwrap();
    let text = document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Paragraph(paragraph) => Some(inline_text(&paragraph.inlines)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        text,
        r"Before \appendix. After \section; \MakeShortVerb. End."
    );
    assert!(
        report
            .entries
            .iter()
            .all(|entry| entry.severity != "warning"),
        "{report:?}"
    );
}

#[test]
fn documented_chapter_commands_do_not_change_section_hierarchy() {
    for example in [
        r"\verb|\chapter{Example}|",
        r"\begin{verbatim}\chapter{Example}\end{verbatim}",
    ] {
        let source = format!(
            r"\documentclass{{article}}\begin{{document}}{example}\section{{First}}\subsection{{Child}}\end{{document}}"
        );
        let (document, _) = parse_document(&source, ".", None).unwrap();
        let levels: Vec<_> = document
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Heading(heading) => Some(heading.level),
                _ => None,
            })
            .collect();
        assert_eq!(levels, vec![1, 2], "{example}");
    }
}

#[test]
fn documented_column_commands_do_not_change_page_columns() {
    for example in [
        r"\verb|\twocolumn|",
        r"\begin{verbatim}\documentclass[twocolumn]{article}\begin{multicols}{3}\end{multicols}\end{verbatim}",
    ] {
        let source =
            format!(r"\documentclass{{article}}\begin{{document}}{example} Body.\end{{document}}");
        let (document, _) = parse_document(&source, ".", None).unwrap();
        assert_eq!(document.meta.columns, 1, "{example}");
    }
}
