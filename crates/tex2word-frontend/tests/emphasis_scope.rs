use tex2word_frontend::parser::parse_document;
use tex2word_ir::{Block, Inline, Paragraph};

fn parse(body: &str) -> Vec<Block> {
    let source = format!(r"\documentclass{{article}}\begin{{document}}{body}\end{{document}}");
    let (document, report) = parse_document(&source, ".", None).unwrap();
    assert!(
        report
            .entries
            .iter()
            .all(|entry| !entry.message.contains("unknown environment em:")),
        "{report:?}"
    );
    document.blocks
}

fn paragraph(block: &Block) -> &Paragraph {
    let Block::Paragraph(paragraph) = block else {
        panic!("expected paragraph, got {block:?}");
    };
    paragraph
}

fn text_with_shape(inlines: &[Inline], inherited: bool, italic: bool) -> String {
    let mut out = String::new();
    for inline in inlines {
        let shape = match inline {
            Inline::Emphasis(span) if span.kind == "italic" => true,
            Inline::Emphasis(span) if span.kind == "upright" => false,
            _ => inherited,
        };
        if let Inline::Text(text) = inline {
            if shape == italic {
                out.push_str(&text.value);
            }
        } else if let Some(children) = inline.inlines() {
            out.push_str(&text_with_shape(children, shape, italic));
        }
    }
    out
}

fn assert_shape(block: &Block, italic: &str, upright: &str) {
    let inlines = &paragraph(block).inlines;
    assert_eq!(
        text_with_shape(inlines, false, true).trim(),
        italic.trim(),
        "{block:?}"
    );
    assert_eq!(
        text_with_shape(inlines, false, false).trim(),
        upright.trim(),
        "{block:?}"
    );
}

#[test]
fn em_environment_preserves_paragraphs_and_nested_emphasis() {
    let blocks = parse(r"\begin{em}First \emph{upright} end.\par Second.\end{em}Plain.");
    assert_eq!(blocks.len(), 2, "{blocks:?}");
    assert_shape(&blocks[0], "First  end.", "upright");
    assert_shape(&blocks[1], "Second.", "Plain.");
}

#[test]
fn em_environment_inside_a_paragraph_does_not_create_paragraphs() {
    let blocks = parse(r"Before \begin{em}emphasized \emph{upright}\end{em} after.");
    assert_eq!(blocks.len(), 1, "{blocks:?}");
    assert_shape(&blocks[0], "emphasized ", "Before upright after.");
}

#[test]
fn nested_emph_toggles_while_textit_selects_italic() {
    let blocks = parse(r"\emph{Outer \emph{plain \emph{third}} \textit{fixed}}");
    assert_shape(&blocks[0], "Outer third fixed", "plain ");
    let blocks = parse(r"\textit{Outer \textit{fixed} \emph{plain}}");
    assert_shape(&blocks[0], "Outer fixed ", "plain");
}

#[test]
fn em_declarations_toggle_and_restore_the_enclosing_scope() {
    let blocks = parse(r"{\em First {\em plain} last.} Normal.");
    assert_shape(&blocks[0], "First  last.", "plain Normal.");
    let blocks = parse(r"{\em First \em plain \em last.} Normal.");
    assert_shape(&blocks[0], "First last.", "plain  Normal.");
}

#[test]
fn em_environment_reaches_nested_lists_and_restores_shape_afterwards() {
    let blocks = parse(
        r"\begin{em}Lead.
\begin{itemize}\item Outer \emph{plain}.
\begin{enumerate}\item Nested \textit{fixed}.\end{enumerate}
\end{itemize}Tail.\end{em} Normal.",
    );
    assert_shape(&blocks[0], "Lead.", "");
    let Block::ItemList(list) = &blocks[1] else {
        panic!("{blocks:?}")
    };
    assert_shape(&list.items[0].blocks[0], "Outer .", "plain");
    let Block::ItemList(nested) = &list.items[0].blocks[1] else {
        panic!("{list:?}")
    };
    assert_shape(&nested.items[0].blocks[0], "Nested fixed.", "");
    assert_shape(&blocks[2], "Tail.", " Normal.");
}

#[test]
fn explicit_upright_shape_inside_emphasis_keeps_inner_textit() {
    let blocks = parse(r"\emph{Outer \textup{plain \textit{fixed}} tail}");
    assert_shape(&blocks[0], "Outer fixed tail", "plain ");
}

#[test]
fn shape_declaration_resets_inside_emphasis_are_scoped() {
    for reset in ["upshape", "normalfont"] {
        let blocks = parse(&format!(
            r"\emph{{Outer {{\{reset} plain \emph{{again}}}} tail}}"
        ));
        assert_shape(&blocks[0], "Outer again tail", "plain ");
    }
}

#[test]
fn inline_em_environment_in_a_heading_respects_nested_emphasis() {
    let blocks = parse(r"\section{Before \begin{em}outer \emph{plain}\end{em} after}");
    let Block::Heading(heading) = &blocks[0] else {
        panic!("{blocks:?}")
    };
    assert_eq!(text_with_shape(&heading.inlines, false, true), "outer ");
    assert_eq!(
        text_with_shape(&heading.inlines, false, false),
        "Before plain after"
    );
}
