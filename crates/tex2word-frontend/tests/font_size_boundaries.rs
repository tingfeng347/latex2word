use tex2word_frontend::parser::parse_document;
use tex2word_ir::crossref::inline_text;
use tex2word_ir::{Block, Comment, Emphasis, FontSize, IndexEntry, Inline, Paragraph};

fn parse(body: &str) -> Vec<Block> {
    let source = format!(r"\documentclass{{article}}\begin{{document}}{body}\end{{document}}");
    parse_document(&source, ".", None).unwrap().0.blocks
}

fn paragraph(blocks: &[Block]) -> &Paragraph {
    let [Block::Paragraph(paragraph)] = blocks else {
        panic!("expected one paragraph, got {blocks:?}");
    };
    paragraph
}

fn small(inlines: Vec<Inline>) -> Inline {
    Inline::FontSize(FontSize {
        inlines,
        half_points: 18,
    })
}

#[test]
fn empty_small_group_does_not_leave_a_paragraph_tail() {
    let blocks = parse(r"A{\small{} }");
    assert_eq!(paragraph(&blocks).inlines, vec![Inline::text("A")]);
}

#[test]
fn empty_small_group_does_not_leave_a_paragraph_lead() {
    let blocks = parse(r"{\small{} }B");
    assert_eq!(paragraph(&blocks).inlines, vec![Inline::text("B")]);
}

#[test]
fn removing_empty_size_edges_also_trims_adjacent_ordinary_text() {
    for body in [r"A {\small{} }", r"{\small{} } B"] {
        let blocks = parse(body);
        let expected = if body.starts_with('A') { "A" } else { "B" };
        assert_eq!(paragraph(&blocks).inlines, vec![Inline::text(expected)]);
    }
}

#[test]
fn nested_empty_size_groups_do_not_leave_paragraph_edges() {
    for body in [
        r"A{\small{\footnotesize{} } }",
        r"{\small{\footnotesize{} } }B",
    ] {
        let blocks = parse(body);
        let expected = if body.starts_with('A') { "A" } else { "B" };
        assert_eq!(paragraph(&blocks).inlines, vec![Inline::text(expected)]);
    }
}

#[test]
fn interword_size_space_still_separates_visible_words() {
    let blocks = parse(r"A{\small{} }B");
    assert_eq!(
        paragraph(&blocks).inlines,
        vec![
            Inline::text("A"),
            small(vec![Inline::text(" ")]),
            Inline::text("B")
        ]
    );
}

#[test]
fn visible_small_text_keeps_its_size_and_interword_space() {
    let blocks = parse(r"A{\small X Y}B");
    assert_eq!(
        paragraph(&blocks).inlines,
        vec![
            Inline::text("A"),
            small(vec![Inline::text("X Y")]),
            Inline::text("B")
        ]
    );
    let blocks = parse(r"{\small X Y }");
    assert_eq!(
        paragraph(&blocks).inlines,
        vec![small(vec![Inline::text("X Y")])]
    );
}

#[test]
fn explicit_nonbreaking_and_typographic_space_at_size_edges_is_preserved() {
    for (space, text) in [("~", "\u{a0}"), (r"\,", "\u{202f}"), (r"\quad", "\u{2003}")] {
        let blocks = parse(&format!(r"A{{\small{space}}}"));
        assert_eq!(
            paragraph(&blocks).inlines,
            vec![Inline::text("A"), small(vec![Inline::text(text)])],
            "{space} at tail"
        );
        let blocks = parse(&format!(r"{{\small{space}}}B"));
        assert_eq!(
            paragraph(&blocks).inlines,
            vec![small(vec![Inline::text(text)]), Inline::text("B")],
            "{space} at lead"
        );
    }
}

#[test]
fn boundary_size_keeps_review_comments_and_index_markers() {
    for (command, expected) in [
        (
            r"\comment{Review}",
            Inline::Comment(Comment {
                text: "Review".into(),
                author: String::new(),
            }),
        ),
        (
            r"\index{Entry}",
            Inline::IndexEntry(IndexEntry {
                term: "Entry".into(),
            }),
        ),
    ] {
        let blocks = parse(&format!(r"A{{\small {command} }}"));
        assert_eq!(
            paragraph(&blocks).inlines,
            vec![Inline::text("A"), small(vec![expected])]
        );
    }
}

#[test]
fn size_boundary_trimming_does_not_descend_into_other_inline_styles() {
    let blocks = parse(r"A{\small\textbf{ }}");
    assert_eq!(
        paragraph(&blocks).inlines,
        vec![
            Inline::text("A"),
            small(vec![Inline::Emphasis(Emphasis {
                inlines: vec![Inline::text(" ")],
                kind: "bold".into(),
            })]),
        ]
    );
}

#[test]
fn size_boundaries_do_not_consume_text_around_ignored_hspace() {
    let blocks = parse(r"A{\small X\hspace{1em}Y}B");
    let paragraph = paragraph(&blocks);
    assert_eq!(inline_text(&paragraph.inlines), "AXYB");
    let Inline::FontSize(span) = &paragraph.inlines[1] else {
        panic!("small text lost its size: {paragraph:?}");
    };
    assert_eq!(span.half_points, 18);
    assert_eq!(inline_text(&span.inlines), "XY");
}

#[test]
fn bibliography_size_does_not_leak_empty_text_into_the_preceding_paragraph() {
    let blocks = parse(
        r"Before.
{\small
\begin{thebibliography}{1}
\bibitem{entry}Entry.
\end{thebibliography}
}",
    );
    let [Block::Paragraph(before), Block::Bibliography(bibliography)] = &blocks[..] else {
        panic!("expected paragraph and bibliography, got {blocks:?}");
    };
    assert_eq!(before.inlines, vec![Inline::text("Before.")]);
    assert_eq!(bibliography.font_size_half_points, Some(18));
}
