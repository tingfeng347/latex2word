use tex2word_backend::{DocumentWriter, WriterOptions};
use tex2word_ir::{
    Block, ConversionReport, Document, DocumentMeta, Figure, Heading, Inline, ItemList, ListItem,
    Paragraph, Quote, Table, TableCell, TableRow, Text,
};
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::{qn, Element};

fn prose(text: &str, alignment: Option<&str>) -> Block {
    Block::Paragraph(Paragraph {
        inlines: vec![Inline::Text(Text { value: text.into() })],
        align: alignment.map(str::to_string),
        ..Default::default()
    })
}

fn build(doc: Document, indent: Option<i64>) -> Element {
    let mut report = ConversionReport::default();
    let bytes = DocumentWriter::new(
        &mut report,
        WriterOptions {
            body_first_line_indent_twips: indent,
            body_alignment: Some("justify".into()),
            ..WriterOptions::default()
        },
    )
    .build(&doc)
    .unwrap();
    fromstring(&bytes).unwrap()
}

#[test]
fn zero_indent_is_direct_and_scoped_to_plain_top_level_body_paragraphs() {
    let tree = build(
        Document {
            meta: DocumentMeta {
                title: Some(vec![Inline::Text(Text {
                    value: "Title".into(),
                })]),
                abstract_: Some(vec![prose("Abstract.", None)]),
                ..DocumentMeta::default()
            },
            blocks: vec![
                Block::Heading(Heading::default()),
                prose("Plain body.", None),
                prose("Centered.", Some("center")),
                prose("Explicit left.", Some("left")),
                Block::Figure(Figure {
                    blocks: vec![prose("Figure body.", None)],
                    ..Figure::default()
                }),
                Block::Table(Table {
                    rows: vec![TableRow {
                        cells: vec![TableCell {
                            blocks: vec![prose("Cell.", None)],
                            ..TableCell::default()
                        }],
                        ..TableRow::default()
                    }],
                    ..Table::default()
                }),
                Block::Quote(Quote {
                    blocks: vec![prose("Quote.", None)],
                    ..Quote::default()
                }),
            ],
            ..Document::default()
        },
        Some(0),
    );
    let indents = tree.iter(Some(&qn("w:ind")));
    assert_eq!(indents.len(), 1);
    assert_eq!(indents[0].get(&qn("w:firstLine")), Some("0"));
    let body = tree.find(&qn("w:body")).unwrap();
    let plain = body
        .findall(&qn("w:p"))
        .into_iter()
        .find(|p| {
            p.iter(Some(&qn("w:t")))
                .iter()
                .any(|text| text.text.as_deref() == Some("Plain body."))
        })
        .unwrap();
    let properties = plain.find(&qn("w:pPr")).unwrap();
    assert_eq!(properties.children[1].tag(), qn("w:ind"));
    assert_eq!(properties.children[2].tag(), qn("w:jc"));
}

#[test]
fn absent_indent_does_not_add_paragraph_properties() {
    let tree = build(
        Document {
            blocks: vec![prose("Untouched body.", None)],
            ..Document::default()
        },
        None,
    );
    assert!(tree.iter(Some(&qn("w:ind"))).is_empty());
}

fn explicit_prose(text: &str, indent: bool) -> Block {
    Block::Paragraph(Paragraph {
        inlines: vec![Inline::text(text)],
        indent: Some(indent),
        ..Default::default()
    })
}

fn paragraph<'a>(root: &'a Element, text: &str) -> &'a Element {
    root.iter(Some(&qn("w:p")))
        .into_iter()
        .find(|p| {
            p.iter(Some(&qn("w:t")))
                .iter()
                .any(|run| run.text.as_deref() == Some(text))
        })
        .unwrap()
}

fn first_line<'a>(root: &'a Element, text: &str) -> Option<&'a str> {
    paragraph(root, text)
        .find_path(&[&qn("w:pPr"), &qn("w:ind")])
        .and_then(|indent| indent.get(&qn("w:firstLine")))
}

#[test]
fn executed_heading_indent_and_explicit_overrides_are_paragraph_local() {
    for after_heading in [None, Some(false), Some(true)] {
        let mut report = ConversionReport::default();
        let tree = fromstring(
            &DocumentWriter::new(
                &mut report,
                WriterOptions {
                    body_first_line_indent_twips: Some(240),
                    after_heading_indents: after_heading
                        .into_iter()
                        .map(|value| (1, value))
                        .collect(),
                    ..Default::default()
                },
            )
            .build(&Document {
                blocks: vec![
                    Block::Heading(Heading {
                        level: 1,
                        ..Default::default()
                    }),
                    prose("First.", None),
                    prose("Second.", None),
                    explicit_prose("No indent.", false),
                    prose("Default restored.", None),
                    Block::Heading(Heading {
                        level: 1,
                        ..Default::default()
                    }),
                    explicit_prose("Force indent.", true),
                    prose("Centered.", Some("center")),
                ],
                ..Default::default()
            })
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            first_line(&tree, "First."),
            after_heading.map(|value| if value { "240" } else { "0" })
        );
        for text in ["Second.", "Default restored."] {
            assert_eq!(first_line(&tree, text), Some("240"));
        }
        assert_eq!(
            first_line(&tree, "Force indent."),
            after_heading.map(|value| if value { "240" } else { "0" })
        );
        assert_eq!(first_line(&tree, "No indent."), Some("0"));
        assert_eq!(first_line(&tree, "Centered."), None);
    }
}

#[test]
fn explicit_noindent_reaches_nested_prose_without_changing_list_markers() {
    let tree = build(
        Document {
            blocks: vec![
                Block::Quote(Quote {
                    blocks: vec![
                        explicit_prose("Quote noindent.", false),
                        prose("Quote default.", None),
                    ],
                    ..Default::default()
                }),
                Block::ItemList(ItemList {
                    items: vec![ListItem {
                        blocks: vec![
                            explicit_prose("Item marker.", false),
                            explicit_prose("Item continuation.", false),
                        ],
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                Block::Table(Table {
                    rows: vec![TableRow {
                        cells: vec![TableCell {
                            blocks: vec![explicit_prose("Cell noindent.", false)],
                            ..Default::default()
                        }],
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
            ],
            ..Default::default()
        },
        Some(240),
    );
    for text in ["Quote noindent.", "Item continuation.", "Cell noindent."] {
        assert_eq!(first_line(&tree, text), Some("0"), "{text}");
    }
    assert_eq!(first_line(&tree, "Quote default."), None);
    let marker = paragraph(&tree, "Item marker.");
    assert!(marker.find_path(&[&qn("w:pPr"), &qn("w:numPr")]).is_some());
    assert_eq!(
        first_line(&tree, "Item marker."),
        None,
        "numbering keeps its hanging layout"
    );
    assert_eq!(
        paragraph(&tree, "Item continuation.")
            .find_path(&[&qn("w:pPr"), &qn("w:ind")])
            .unwrap()
            .get(&qn("w:left")),
        Some("360")
    );
}

#[test]
fn run_in_heading_cancels_even_an_explicit_indentation_box() {
    for indent in [-240, 0, 240] {
        let mut report = ConversionReport::default();
        let tree = fromstring(
            &DocumentWriter::new(
                &mut report,
                WriterOptions {
                    body_first_line_indent_twips: Some(indent),
                    after_heading_indents: [(4, true)].into_iter().collect(),
                    run_in_heading_levels: vec![4],
                    ..Default::default()
                },
            )
            .build(&Document {
                blocks: vec![
                    Block::Heading(Heading {
                        level: 4,
                        ..Default::default()
                    }),
                    explicit_prose("Run in text.", true),
                ],
                ..Default::default()
            })
            .unwrap(),
        )
        .unwrap();
        assert_eq!(first_line(&tree, "Run in text."), Some("0"));
        assert_eq!(tree.iter(Some(&qn("w:specVanish"))).len(), 1);
    }
}
