use tex2word_frontend::parser::parse_document;
use tex2word_ir::{Block, Inline, Paragraph};

fn parse(body: &str) -> Vec<Block> {
    let source = format!(
        r"\documentclass{{article}}\usepackage{{xcolor,siunitx}}\begin{{document}}{body}\end{{document}}"
    );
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

fn text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        if let Inline::Text(value) = inline {
            out.push_str(&value.value);
        } else if let Some(children) = inline.inlines() {
            out.push_str(&text(children));
        }
    }
    out
}

fn styled_text(inlines: &[Inline], matches: &dyn Fn(&Inline) -> bool) -> String {
    fn visit(
        inlines: &[Inline],
        active: bool,
        matches: &dyn Fn(&Inline) -> bool,
        out: &mut String,
    ) {
        for inline in inlines {
            let active = active || matches(inline);
            if let Some(children) = inline.inlines() {
                visit(children, active, matches, out);
            } else if active {
                if let Inline::Text(value) = inline {
                    out.push_str(&value.value);
                }
            }
        }
    }
    let mut out = String::new();
    visit(inlines, false, matches, &mut out);
    out
}

fn emphasis(paragraph: &Paragraph, kind: &str) -> String {
    styled_text(
        &paragraph.inlines,
        &|inline| matches!(inline, Inline::Emphasis(span) if span.kind == kind),
    )
}

fn assert_text(paragraph: &Paragraph, text: &str) {
    assert_eq!(self::text(&paragraph.inlines).trim(), text, "{paragraph:?}");
}

#[test]
fn declarations_continue_across_source_paragraph_boundaries() {
    for separator in ["\n\n", r"\par "] {
        for grouped in [false, true] {
            let body = format!(r"\itshape First.{separator}Second.");
            let body = if grouped { format!("{{{body}}}") } else { body };
            let blocks = parse(&body);
            let ps = paragraphs(&blocks);
            assert_eq!(ps.len(), 2, "{body}");
            assert_text(ps[0], "First.");
            assert_text(ps[1], "Second.");
            assert_eq!(emphasis(ps[0], "italic"), "First.", "{body}");
            assert_eq!(emphasis(ps[1], "italic"), "Second.", "{body}");
        }
    }
}

#[test]
fn bare_group_boundaries_do_not_create_paragraphs() {
    let blocks = parse(
        r"[{\em First paragraph.

Second paragraph.}]",
    );
    let ps = paragraphs(&blocks);
    assert_eq!(ps.len(), 2);
    assert_text(ps[0], "[First paragraph.");
    assert_text(ps[1], "Second paragraph.]");
    assert_eq!(emphasis(ps[0], "italic"), "First paragraph.");
    assert_eq!(emphasis(ps[1], "italic"), "Second paragraph.");
}

#[test]
fn grouped_declaration_does_not_style_surrounding_text() {
    let blocks = parse(r"Before {\itshape First.\par Second.} after.\par Last.");
    let ps = paragraphs(&blocks);
    assert_eq!(ps.len(), 3);
    assert_text(ps[0], "Before First.");
    assert_text(ps[1], "Second. after.");
    assert_text(ps[2], "Last.");
    assert_eq!(emphasis(ps[0], "italic"), "First.");
    assert_eq!(emphasis(ps[1], "italic"), "Second.");
    assert!(emphasis(ps[2], "italic").is_empty());
}

#[test]
fn nested_group_restores_the_enclosing_declarations() {
    let blocks = parse(
        r"{\bfseries Outer {\itshape Inner.\par Inner again.} Outer again.\par Last.} Plain.",
    );
    let ps = paragraphs(&blocks);
    assert_eq!(ps.len(), 3);
    for (paragraph, text, italic, bold) in [
        (ps[0], "Outer Inner.", "Inner.", "Outer Inner."),
        (
            ps[1],
            "Inner again. Outer again.",
            "Inner again.",
            "Inner again. Outer again.",
        ),
        (ps[2], "Last. Plain.", "", "Last."),
    ] {
        assert_text(paragraph, text);
        assert_eq!(emphasis(paragraph, "italic"), italic);
        assert_eq!(emphasis(paragraph, "bold"), bold);
    }
}

#[test]
fn color_scope_survives_paragraphs_and_ends_at_the_closing_brace() {
    let blocks = parse(r"Before {\color{red}First.\par Second.} after.");
    let ps = paragraphs(&blocks);
    assert_eq!(ps.len(), 2);
    assert_text(ps[0], "Before First.");
    assert_text(ps[1], "Second. after.");
    let red = |inline: &Inline| matches!(inline, Inline::Colored(span) if span.fg.as_deref() == Some("FF0000"));
    assert_eq!(styled_text(&ps[0].inlines, &red), "First.");
    assert_eq!(styled_text(&ps[1].inlines, &red), "Second.");
}

#[test]
fn empty_paragraphs_do_not_end_a_declaration_scope() {
    let blocks = parse(r"{\bfseries\par\par First.\par Second.} Plain.");
    let ps = paragraphs(&blocks);
    assert_eq!(ps.len(), 2);
    assert_text(ps[0], "First.");
    assert_text(ps[1], "Second. Plain.");
    assert_eq!(emphasis(ps[0], "bold"), "First.");
    assert_eq!(emphasis(ps[1], "bold"), "Second.");
}

#[test]
fn bare_groups_share_paragraph_start_but_real_paragraphs_reset_it() {
    let blocks = parse(r"{\noindent First.\par Second.} tail.\par Last.");
    let ps = paragraphs(&blocks);
    assert_eq!(ps.len(), 3);
    assert_text(ps[0], "First.");
    assert_text(ps[1], "Second. tail.");
    assert_text(ps[2], "Last.");
    assert_eq!(
        ps.iter().map(|p| p.indent).collect::<Vec<_>>(),
        [Some(false), None, None]
    );

    let blocks = parse(r"Before {\noindent First.\par Second.} tail.");
    let ps = paragraphs(&blocks);
    assert_eq!(ps.len(), 2);
    assert!(ps.iter().all(|p| p.indent.is_none()));
}

#[test]
fn quote_declarations_continue_locally_without_leaking_to_body() {
    let blocks = parse(r"Before.\begin{quote}\bfseries First.\par Second.\end{quote}After.");
    let outer = paragraphs(&blocks);
    assert_eq!(outer.len(), 2);
    assert!(outer.iter().all(|p| emphasis(p, "bold").is_empty()));
    let Block::Quote(quote) = &blocks[1] else {
        panic!("expected quote")
    };
    let quoted = paragraphs(&quote.blocks);
    assert_eq!(quoted.len(), 2);
    assert_eq!(emphasis(quoted[0], "bold"), "First.");
    assert_eq!(emphasis(quoted[1], "bold"), "Second.");
}

#[test]
fn grouped_list_item_declarations_do_not_leak_into_other_items() {
    let blocks = parse(
        r"\begin{itemize}\item{\bfseries First.\par Continuation.}\item Plain.\end{itemize}After.",
    );
    let Block::ItemList(list) = &blocks[0] else {
        panic!("expected list")
    };
    assert_eq!(list.items.len(), 2);
    let first = paragraphs(&list.items[0].blocks);
    assert_eq!(first.len(), 2);
    assert_eq!(emphasis(first[0], "bold"), "First.");
    assert_eq!(emphasis(first[1], "bold"), "Continuation.");
    let second = paragraphs(&list.items[1].blocks);
    assert_eq!(second.len(), 1);
    assert!(emphasis(second[0], "bold").is_empty());
    assert!(emphasis(paragraphs(&blocks)[0], "bold").is_empty());
}

#[test]
fn table_cell_declarations_do_not_leak_into_other_cells() {
    let blocks = parse(
        r"\begin{tabular}{p{3cm}p{3cm}}\bfseries First.\par Second.&Plain.\\\end{tabular}After.",
    );
    let Block::Table(table) = &blocks[0] else {
        panic!("expected table")
    };
    let first = paragraphs(&table.rows[0].cells[0].blocks);
    assert_eq!(first.len(), 2);
    assert_eq!(emphasis(first[0], "bold"), "First.");
    assert_eq!(emphasis(first[1], "bold"), "Second.");
    let second = paragraphs(&table.rows[0].cells[1].blocks);
    assert_eq!(second.len(), 1);
    assert!(emphasis(second[0], "bold").is_empty());
    assert!(emphasis(paragraphs(&blocks)[0], "bold").is_empty());
}

#[test]
fn block_group_keeps_siunitx_settings_local() {
    let blocks = parse(
        r"Before {\sisetup{range-units=single}\SIrange{1}{2}{m}\par\SIrange{3}{4}{m}} after \SIrange{5}{6}{m}",
    );
    let ps = paragraphs(&blocks);
    assert_eq!(ps.len(), 2);
    assert_text(ps[0], "Before 1 to 2\u{2009}m");
    assert_text(ps[1], "3 to 4\u{2009}m after 5\u{2009}m to 6\u{2009}m");
}

#[test]
fn font_resets_cancel_only_the_requested_axes_across_paragraphs() {
    let blocks = parse(
        r"{\bfseries\itshape First.\par\mdseries Medium.\par\bfseries\upshape Upright.\par\normalfont Normal.} Plain.",
    );
    let ps = paragraphs(&blocks);
    assert_eq!(ps.len(), 4);
    for (paragraph, text, bold, italic) in [
        (ps[0], "First.", "First.", "First."),
        (ps[1], "Medium.", "", "Medium."),
        (ps[2], "Upright.", "Upright.", ""),
        (ps[3], "Normal. Plain.", "", ""),
    ] {
        assert_text(paragraph, text);
        assert_eq!(emphasis(paragraph, "bold"), bold);
        assert_eq!(emphasis(paragraph, "italic"), italic);
    }
}

#[test]
fn short_reset_groups_restore_the_enclosing_style_on_their_tail() {
    for (declaration, reset, kind) in [
        ("bfseries", "normalfont", "bold"),
        ("bfseries", "mdseries", "bold"),
        ("itshape", "upshape", "italic"),
        ("ttfamily", "normalfont", "typewriter"),
    ] {
        let blocks = parse(&format!(
            r"{{\{declaration} Before.\par{{\{reset} Plain.}} Styled.}} Outside."
        ));
        let ps = paragraphs(&blocks);
        assert_eq!(ps.len(), 2, "{declaration}/{reset}");
        assert_text(ps[0], "Before.");
        assert_text(ps[1], "Plain. Styled. Outside.");
        assert_eq!(emphasis(ps[0], kind), "Before.");
        assert_eq!(emphasis(ps[1], kind), " Styled.", "{declaration}/{reset}");
    }
}

#[test]
fn normalcolor_cancels_persistent_color_and_a_local_reset_restores_it() {
    let blocks = parse(
        r"\color{red}First.\par\normalcolor Plain.\par{\color{blue}Blue {\normalcolor Normal} blue.} Plain.",
    );
    let ps = paragraphs(&blocks);
    assert_eq!(ps.len(), 3);
    let colored = |paragraph: &Paragraph, fg: &str| {
        styled_text(
            &paragraph.inlines,
            &|inline| matches!(inline, Inline::Colored(span) if span.fg.as_deref() == Some(fg)),
        )
    };
    assert_eq!(colored(ps[0], "FF0000"), "First.");
    assert_eq!(colored(ps[1], "FF0000"), "");
    assert_eq!(colored(ps[2], "0000FF"), "Blue  blue.");
    assert_text(ps[2], "Blue Normal blue. Plain.");
}

#[test]
fn short_reset_groups_preserve_enclosing_size_and_do_not_reset_following_body() {
    let blocks = parse(r"{\small\bfseries First.\par{\normalfont Plain.} Bold.} Outside.");
    let ps = paragraphs(&blocks);
    assert_eq!(ps.len(), 2);
    assert_eq!(emphasis(ps[1], "bold"), " Bold.");
    let small =
        |inline: &Inline| matches!(inline, Inline::FontSize(span) if span.half_points == 18);
    assert_eq!(styled_text(&ps[0].inlines, &small), "First.");
    assert_eq!(styled_text(&ps[1].inlines, &small), "Plain. Bold.");
    assert_text(ps[1], "Plain. Bold. Outside.");
}

#[test]
fn legacy_font_declarations_reset_the_previous_font_before_switching() {
    for (command, bold, italic, smallcaps, typewriter) in [
        ("bf", true, false, false, false),
        ("it", false, true, false, false),
        ("sl", false, true, false, false),
        ("sc", false, false, true, false),
        ("tt", false, false, false, true),
        ("rm", false, false, false, false),
        ("sf", false, false, false, false),
    ] {
        for grouped in [false, true] {
            let declaration = format!(r"\{command} After.");
            let declaration = if grouped {
                format!("{{{declaration}}}")
            } else {
                declaration
            };
            let blocks = parse(&format!(
                r"{{\bfseries\itshape Before.\par{declaration}}} Outside."
            ));
            let ps = paragraphs(&blocks);
            assert_eq!(ps.len(), 2, "{command}/{grouped}");
            assert_text(ps[0], "Before.");
            assert_text(ps[1], "After. Outside.");
            for (kind, active) in [
                ("bold", bold),
                ("italic", italic),
                ("smallcaps", smallcaps),
                ("typewriter", typewriter),
            ] {
                assert_eq!(
                    emphasis(ps[1], kind),
                    if active { "After." } else { "" },
                    "{command}/{kind}/{grouped}"
                );
            }
        }
    }
}
