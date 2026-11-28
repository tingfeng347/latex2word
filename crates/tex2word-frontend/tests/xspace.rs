use tex2word_frontend::parser::parse_document;
use tex2word_ir::{Block, Inline};

fn text(inlines: &[Inline]) -> String {
    inlines
        .iter()
        .map(|inline| match inline {
            Inline::Text(value) => value.value.clone(),
            _ => inline
                .inlines()
                .map_or_else(String::new, |inner| text(inner)),
        })
        .collect()
}

fn parse(title: &str, body: &str) -> tex2word_ir::Document {
    let source = format!(
        r"\documentclass{{article}}
\newcommand{{\tikzname}}{{Ti\emph{{k}}Z\xspace}}
\newcommand{{\acronym}}{{\textsc{{MCTS}}\xspace}}
\title{{{title}}}
\begin{{document}}{body}\end{{document}}"
    );
    parse_document(&source, ".", None).unwrap().0
}

fn paragraph_text(document: &tex2word_ir::Document) -> String {
    document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Paragraph(paragraph) => Some(text(&paragraph.inlines)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn empty_group_keeps_a_styled_macro_joined_to_its_suffix() {
    let document = parse(r"De\tikzname{}ify", r"De\tikzname{}ify.");
    assert_eq!(text(document.meta.title.as_ref().unwrap()), "DeTikZify");
    assert_eq!(paragraph_text(&document), "DeTikZify.");
}

#[test]
fn xspace_does_not_separate_a_macro_from_hyphens_or_punctuation() {
    let document = parse(
        "Spacing",
        r"\acronym-based; \acronym/UCT, \acronym's. \textbf{\acronym}, end.",
    );
    assert_eq!(
        paragraph_text(&document),
        "MCTS-based; MCTS/UCT, MCTS's. MCTS, end."
    );
}

#[test]
fn xspace_keeps_word_boundaries_after_expanded_macros() {
    let document = parse(
        "Spacing",
        r"\acronym algorithm; \tikzname diagrams; \acronym \emph{search}; \acronym{}word.",
    );
    assert_eq!(
        paragraph_text(&document),
        "MCTS algorithm; TikZ diagrams; MCTS search; MCTSword."
    );
}
