use tex2word_frontend::parser::parse_document;
use tex2word_ir::{crossref::inline_text, Block, Paragraph, ToJson, Value};

fn parse(body: &str) -> Vec<Block> {
    let source = format!(r"\documentclass{{article}}\begin{{document}}{body}\end{{document}}");
    parse_document(&source, ".", None).unwrap().0.blocks
}

fn paragraphs(blocks: &[Block]) -> Vec<&Paragraph> {
    blocks
        .iter()
        .filter_map(|block| match block {
            Block::Paragraph(paragraph) => Some(paragraph),
            _ => None,
        })
        .collect()
}

fn assert_paragraph(paragraph: &Paragraph, text: &str, indent: Option<bool>) {
    assert_eq!(inline_text(&paragraph.inlines), text);
    assert_eq!(
        paragraph.to_json().get("indent").and_then(Value::as_bool),
        indent,
        "{paragraph:?}"
    );
}

#[test]
fn explicit_paragraph_indentation_does_not_change_source_default() {
    let blocks = parse(r"\noindent First.\par\indent Second.\par Third.");
    let paragraphs = paragraphs(&blocks);
    assert_eq!(paragraphs.len(), 3);
    assert_paragraph(paragraphs[0], "First.", Some(false));
    assert_paragraph(paragraphs[1], "Second.", Some(true));
    assert_paragraph(paragraphs[2], "Third.", None);
}

#[test]
fn explicit_indent_on_first_paragraph_after_heading_is_retained() {
    let blocks = parse(r"\section{Heading}\indent First.\par Default.");
    assert!(matches!(blocks.first(), Some(Block::Heading(_))));
    let paragraphs = paragraphs(&blocks);
    assert_eq!(paragraphs.len(), 2);
    assert_paragraph(paragraphs[0], "First.", Some(true));
    assert_paragraph(paragraphs[1], "Default.", None);
}

#[test]
fn mid_paragraph_commands_do_not_change_current_or_following_indent() {
    let blocks = parse(r"First \noindent middle \indent end.\par Next.");
    let paragraphs = paragraphs(&blocks);
    assert_eq!(paragraphs.len(), 2);
    assert_paragraph(paragraphs[0], "First middle end.", None);
    assert_paragraph(paragraphs[1], "Next.", None);
}

#[test]
fn grouped_leading_commands_keep_text_and_formatting() {
    let blocks =
        parse(r"{\bfseries {\noindent Bold} text} tail.\par {\itshape {\indent Italic}} tail.");
    let paragraphs = paragraphs(&blocks);
    assert_eq!(paragraphs.len(), 2);
    assert_paragraph(paragraphs[0], "Bold text tail.", Some(false));
    assert_paragraph(paragraphs[1], "Italic tail.", Some(true));
    assert!(paragraphs[0]
        .inlines
        .iter()
        .any(|inline| matches!(inline, tex2word_ir::Inline::Emphasis(_))));
}

#[test]
fn grouped_mid_paragraph_commands_do_not_escape_their_paragraph() {
    let blocks = parse(r"First {\noindent middle}.\par Next {\indent middle}.\par Last.");
    let paragraphs = paragraphs(&blocks);
    assert_eq!(paragraphs.len(), 3);
    assert_paragraph(paragraphs[0], "First middle.", None);
    assert_paragraph(paragraphs[1], "Next middle.", None);
    assert_paragraph(paragraphs[2], "Last.", None);
}

#[test]
fn nested_block_indentation_does_not_leak_into_surrounding_body() {
    let blocks =
        parse(r"\noindent Outer.\begin{quote}\indent Quoted.\par Quote default.\end{quote}After.");
    let outer = paragraphs(&blocks);
    assert_eq!(outer.len(), 2);
    assert_paragraph(outer[0], "Outer.", Some(false));
    assert_paragraph(outer[1], "After.", None);
    let Block::Quote(quote) = &blocks[1] else {
        panic!("expected quote")
    };
    let quoted = paragraphs(&quote.blocks);
    assert_eq!(quoted.len(), 2);
    assert_paragraph(quoted[0], "Quoted.", Some(true));
    assert_paragraph(quoted[1], "Quote default.", None);
}

#[test]
fn list_items_keep_independent_explicit_indentation() {
    let blocks = parse(
        r"\begin{itemize}\item\noindent First.\par\indent Continuation.\item Second.\end{itemize}After.",
    );
    let Block::ItemList(list) = &blocks[0] else {
        panic!("expected list")
    };
    assert_eq!(list.items.len(), 2);
    let first = paragraphs(&list.items[0].blocks);
    assert_eq!(first.len(), 2);
    assert_paragraph(first[0], "First.", Some(false));
    assert_paragraph(first[1], "Continuation.", Some(true));
    let second = paragraphs(&list.items[1].blocks);
    assert_paragraph(second[0], "Second.", None);
    assert_paragraph(paragraphs(&blocks)[0], "After.", None);
}

#[test]
fn empty_command_paragraphs_do_not_create_blocks_or_leak_indentation() {
    let blocks = parse(r"\noindent\par\indent\par Body.");
    let paragraphs = paragraphs(&blocks);
    assert_eq!(paragraphs.len(), 1);
    assert_paragraph(paragraphs[0], "Body.", None);
}

#[test]
fn inline_argument_commands_cannot_change_body_paragraph_indentation() {
    let blocks = parse(r"\textbf{\noindent Bold} tail.\par Next.");
    let paragraphs = paragraphs(&blocks);
    assert_eq!(paragraphs.len(), 2);
    assert_paragraph(paragraphs[0], "Bold tail.", None);
    assert_paragraph(paragraphs[1], "Next.", None);
}

#[test]
fn display_math_continuation_does_not_restart_first_line_indentation() {
    for display in [r"\[a=b\]", r"\begin{equation}a=b\end{equation}"] {
        let blocks = parse(&format!(r"Before.{display}After.\par Next."));
        let paragraphs = paragraphs(&blocks);
        assert_eq!(paragraphs.len(), 3, "{display}");
        assert_paragraph(paragraphs[0], "Before.", None);
        assert_paragraph(paragraphs[1], "After.", Some(false));
        assert_paragraph(paragraphs[2], "Next.", None);
    }
}

#[test]
fn blank_line_after_display_math_starts_a_default_paragraph() {
    for display in [r"\[a=b\]", r"\begin{equation}a=b\end{equation}"] {
        for blank in ["\n\n", "\n \t\n"] {
            let blocks = parse(&format!("Before.{display}{blank}After."));
            let paragraphs = paragraphs(&blocks);
            assert_eq!(paragraphs.len(), 2, "{display}");
            assert_paragraph(paragraphs[1], "After.", None);
        }
    }
}

#[test]
fn explicit_par_after_display_math_starts_a_default_paragraph() {
    let blocks = parse(r"Before.\[a=b\]\par After.");
    let paragraphs = paragraphs(&blocks);
    assert_eq!(paragraphs.len(), 2);
    assert_paragraph(paragraphs[1], "After.", None);
}
