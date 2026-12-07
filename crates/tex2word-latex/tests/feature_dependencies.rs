use tex2word_ir::*;
use tex2word_latex::write_latex;

fn formula() -> Vec<Inline> {
    vec![Inline::Math(Math {
        latex: r"\prescript{14}{6}{C}".into(),
    })]
}

fn paragraph(inlines: Vec<Inline>) -> Block {
    Block::Paragraph(Paragraph {
        inlines,
        ..Default::default()
    })
}

fn assert_math_dependencies(document: Document, location: &str) {
    let latex = write_latex(&document).unwrap();
    for content in [
        r"\prescript{14}{6}{C}",
        r"\usepackage{amsmath}",
        r"\usepackage{mathtools}",
    ] {
        assert!(
            latex.contains(content),
            "{location} lost {content}: {latex}"
        );
    }
}

#[test]
fn math_packages_are_discovered_in_nested_containers_and_titles() {
    let containers = [
        (
            "table cell",
            Block::Table(Table {
                colspec: vec!["left".into()],
                rows: vec![TableRow {
                    cells: vec![TableCell {
                        blocks: vec![paragraph(formula())],
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }),
        ),
        (
            "table caption",
            Block::Table(Table {
                caption: Some(formula()),
                colspec: vec!["left".into()],
                rows: vec![TableRow {
                    cells: vec![TableCell {
                        blocks: vec![paragraph(vec![])],
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }),
        ),
        (
            "figure body",
            Block::Figure(Figure {
                blocks: vec![paragraph(formula())],
                ..Default::default()
            }),
        ),
        (
            "quote title",
            Block::Quote(Quote {
                title: Some(formula()),
                ..Default::default()
            }),
        ),
        (
            "theorem title",
            Block::Theorem(Theorem {
                kind: "Example".into(),
                title: Some(formula()),
                ..Default::default()
            }),
        ),
        (
            "description term",
            Block::ItemList(ItemList {
                description: true,
                items: vec![ListItem {
                    term: Some(formula()),
                    ..Default::default()
                }],
                ..Default::default()
            }),
        ),
        (
            "algorithm line",
            Block::Algorithm(Algorithm {
                lines: vec![AlgLine {
                    inlines: formula(),
                    ..Default::default()
                }],
                ..Default::default()
            }),
        ),
        (
            "algorithm caption",
            Block::Algorithm(Algorithm {
                caption: Some(formula()),
                ..Default::default()
            }),
        ),
        (
            "block footnote",
            paragraph(vec![Inline::Footnote(Footnote {
                blocks: vec![paragraph(formula())],
                ..Default::default()
            })]),
        ),
    ];
    for (location, block) in containers {
        assert_math_dependencies(
            Document {
                blocks: vec![block],
                ..Default::default()
            },
            location,
        );
    }
}

#[test]
fn math_packages_are_discovered_in_exported_frontmatter() {
    for (location, meta) in [
        (
            "title",
            DocumentMeta {
                title: Some(formula()),
                ..Default::default()
            },
        ),
        (
            "author",
            DocumentMeta {
                authors: vec![formula()],
                ..Default::default()
            },
        ),
        (
            "date",
            DocumentMeta {
                date: Some(formula()),
                ..Default::default()
            },
        ),
    ] {
        assert_math_dependencies(
            Document {
                meta,
                ..Default::default()
            },
            location,
        );
    }
}

#[test]
fn nested_links_get_their_required_package() {
    let document = Document {
        blocks: vec![Block::Table(Table {
            colspec: vec!["left".into()],
            rows: vec![TableRow {
                cells: vec![TableCell {
                    blocks: vec![paragraph(vec![Inline::Link(Link {
                        inlines: vec![Inline::Text(Text {
                            value: "Example".into(),
                        })],
                        url: "https://example.test".into(),
                        ..Default::default()
                    })])],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        })],
        ..Default::default()
    };
    let latex = write_latex(&document).unwrap();
    assert!(
        latex.contains(r"\href{https://example.test}{Example}"),
        "{latex}"
    );
    assert!(latex.contains(r"\usepackage{hyperref}"), "{latex}");
}

#[test]
fn unrelated_command_prefix_does_not_load_mathtools() {
    let latex = write_latex(&Document {
        blocks: vec![paragraph(vec![Inline::Math(Math {
            latex: r"\prescription{x}".into(),
        })])],
        ..Default::default()
    })
    .unwrap();
    assert!(!latex.contains(r"\usepackage{mathtools}"), "{latex}");
}
