use tex2word_frontend::parser::parse_document;
use tex2word_ir::{crossref::inline_text, Block};

fn paragraphs(source: &str) -> String {
    let (doc, _) = parse_document(source, ".", None).unwrap();
    doc.blocks
        .iter()
        .filter_map(|block| match block {
            Block::Paragraph(p) => Some(inline_text(&p.inlines)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn fancyvrb_inline_commands_preserve_literal_content_without_wrappers() {
    let source = r"\documentclass{article}\usepackage{fancyvrb}
\begin{document}Use \Verb|figure*| and \Verb|\section| here.\end{document}";
    assert_eq!(paragraphs(source), r"Use figure* and \section here.");
}

#[test]
fn fancyvrb_blocks_keep_literal_commands_and_percent_signs() {
    let source = r"\documentclass{article}\usepackage{fancyvrb}
\newcommand{\sample}{SHOULD NOT EXPAND}
\begin{document}
\begin{Verbatim}
\begin{marginfigure}
\sample 100% literal
\end{marginfigure}
\end{Verbatim}
\end{document}";
    let (doc, _) = parse_document(source, ".", None).unwrap();
    let blocks = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::CodeBlock(code) => Some(code.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        blocks,
        vec!["\\begin{marginfigure}\n\\sample 100% literal\n\\end{marginfigure}"]
    );
}

#[test]
fn units_package_optional_value_preserves_mixed_fraction() {
    let source = r"\documentclass{article}\usepackage{units}
\begin{document}Width: \unit[8\nicefrac{1}{2}]{inches}. Height: \unit[11]{inches}.\end{document}";
    let text = paragraphs(source);
    assert_eq!(text, "Width: 8 1/2 inches. Height: 11 inches.");
}

#[test]
fn siunitx_optional_options_are_not_rendered_as_a_quantity() {
    let source = r"\documentclass{article}\usepackage{siunitx}
\begin{document}Unit: \unit[per-mode=symbol]{\metre\per\second}.\end{document}";
    let text = paragraphs(source);
    assert!(!text.contains("per-mode"), "{text}");
    assert!(text.contains("m/s"), "{text}");
}

#[test]
fn fancyvrb_inline_percent_and_user_macros_are_literal() {
    let source = r"\documentclass{article}\usepackage{fancyvrb}
\newcommand{\sample}{SHOULD NOT EXPAND}
\begin{document}Literal \Verb|\sample 100%| remains.\end{document}";
    assert_eq!(paragraphs(source), r"Literal \sample 100% remains.");
}

#[test]
fn macro_arguments_cannot_glue_text_to_a_preceding_control_word() {
    let source = r"\documentclass{article}
\newcommand{\doccmd}[1]{\texttt{\textbackslash#1}}
\begin{document}Use \doccmd{begin} and \doccmd{end}.\end{document}";
    assert_eq!(paragraphs(source), r"Use \begin and \end.");
}

#[test]
fn exposed_tufte_project_preserves_code_wrappers_and_all_five_lengths() {
    // This project has already been used for debugging and is a regression
    // fixture. Passing this assertion must never be counted as a blind pass.
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v2/projects/tufte-handout");
    let source = std::fs::read_to_string(base.join("sample-handout.tex")).unwrap();
    let (doc, report) = parse_document(&source, base.to_str().unwrap(), None).unwrap();
    let text = doc
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Paragraph(p) => Some(inline_text(&p.inlines)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("figure* environment"), "{text}");
    assert!(
        !report.entries.iter().any(|e| e.construct == "\\Verb"),
        "{:?}",
        report.entries
    );
    let lengths = doc
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Table(table) => Some(table),
            _ => None,
        })
        .flat_map(|table| &table.rows)
        .filter_map(|row| row.cells.get(1))
        .map(|cell| {
            cell.blocks
                .iter()
                .filter_map(|block| match block {
                    Block::Paragraph(p) => Some(inline_text(&p.inlines)),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>();
    for expected in [
        "8 1/2 inches",
        "11 inches",
        "6 1/2 inches",
        "3/8 inches",
        "2 inches",
    ] {
        assert!(
            lengths.iter().any(|s| s == expected),
            "missing {expected}: {lengths:?}"
        );
    }
}
