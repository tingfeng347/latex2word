use super::*;
use tex2word_ir::{Heading, TableCell, TableRow};
use tex2word_ooxml::parse::fromstring;

fn prose(text: &str, align: Option<&str>) -> Block {
    Block::Paragraph(Paragraph {
        inlines: vec![Inline::Text(Text { value: text.into() })],
        align: align.map(str::to_string),
        ..Default::default()
    })
}

fn heading(level: i64) -> Block {
    Block::Heading(Heading {
        level,
        inlines: vec![Inline::Text(Text {
            value: "Compiler Diagnostics".into(),
        })],
        numbered: false,
        label: Some("sec:diagnostics".into()),
        ..Heading::default()
    })
}

fn build(blocks: Vec<Block>, opts: WriterOptions) -> (Document, Vec<u8>) {
    let doc = Document {
        blocks,
        ..Document::default()
    };
    let mut report = ConversionReport::default();
    let bytes = DocumentWriter::new(&mut report, opts).build(&doc).unwrap();
    (doc, bytes)
}

#[test]
fn configured_run_in_heading_uses_a_style_separator_and_preserves_structure() {
    let blocks = vec![
        heading(4),
        prose("The diagnostics-based scoring function.", None),
    ];
    let original = blocks.clone();
    let (doc, bytes) = build(
        blocks,
        WriterOptions {
            run_in_heading_levels: vec![4],
            ..WriterOptions::default()
        },
    );
    assert_eq!(doc.blocks, original, "layout must not mutate the source IR");
    let tree = fromstring(&bytes).unwrap();
    let paragraphs = tree.find(&qn("w:body")).unwrap().findall(&qn("w:p"));
    assert_eq!(
        paragraphs.len(),
        2,
        "keep the heading/prose round-trip boundary"
    );
    let heading = paragraphs[0];
    assert!(heading
        .find_path(&[&qn("w:pPr"), &qn("w:rPr"), &qn("w:specVanish")])
        .is_some());
    assert!(heading
        .find_path(&[&qn("w:pPr"), &qn("w:rPr"), &qn("w:vanish")])
        .is_some());
    assert_eq!(
        heading
            .find_path(&[&qn("w:pPr"), &qn("w:pStyle")])
            .unwrap()
            .get(&qn("w:val")),
        Some("Heading4")
    );
    assert!(heading.find(&qn("w:bookmarkStart")).is_some());
    assert!(heading.find(&qn("w:bookmarkEnd")).is_some());
    assert_eq!(
        paragraphs[1].children[1]
            .find_path(&[&qn("w:sdtContent"), &qn("w:r"), &qn("w:t")])
            .unwrap()
            .text
            .as_deref(),
        Some("\u{2003}")
    );
    assert!(paragraphs[1]
        .find_path(&[&qn("w:pPr"), &qn("w:rPr")])
        .is_none());
}

#[test]
fn run_in_heading_only_joins_an_immediately_following_plain_paragraph() {
    for next in [
        Block::MathBlock(MathBlock::default()),
        Block::Table(Table::default()),
    ] {
        let (_, bytes) = build(
            vec![heading(4), next, prose("Later prose.", None)],
            WriterOptions {
                run_in_heading_levels: vec![4],
                ..WriterOptions::default()
            },
        );
        let tree = fromstring(&bytes).unwrap();
        let body = tree.find(&qn("w:body")).unwrap();
        let h = body.find(&qn("w:p")).unwrap();
        assert!(h
            .find_path(&[&qn("w:pPr"), &qn("w:rPr"), &qn("w:specVanish")])
            .is_none());
    }
    let (_, bytes) = build(
        vec![heading(3), prose("Separate subsection prose.", None)],
        WriterOptions {
            run_in_heading_levels: vec![4],
            ..WriterOptions::default()
        },
    );
    let tree = fromstring(&bytes).unwrap();
    assert!(tree.iter(Some(&qn("w:specVanish"))).is_empty());
}

#[test]
fn source_body_alignment_is_scoped_and_explicit_alignment_wins() {
    let table = Table {
        rows: vec![TableRow {
            cells: vec![TableCell {
                blocks: vec![prose("A table cell.", None)],
                align: "left".into(),
                ..TableCell::default()
            }],
            ..TableRow::default()
        }],
        ..Table::default()
    };
    let (_, bytes) = build(
        vec![
            prose("Source body.", None),
            prose("Explicitly left.", Some("left")),
            prose("Explicitly centered.", Some("center")),
            Block::Table(table),
        ],
        WriterOptions {
            body_alignment: Some("justify".into()),
            ..WriterOptions::default()
        },
    );
    let tree = fromstring(&bytes).unwrap();
    let body = tree.find(&qn("w:body")).unwrap();
    let paragraphs = body.findall(&qn("w:p"));
    assert_eq!(
        paragraphs[0]
            .find_path(&[&qn("w:pPr"), &qn("w:jc")])
            .unwrap()
            .get(&qn("w:val")),
        Some("both")
    );
    assert!(paragraphs[1]
        .find_path(&[&qn("w:pPr"), &qn("w:jc")])
        .is_none());
    assert_eq!(
        paragraphs[2]
            .find_path(&[&qn("w:pPr"), &qn("w:jc")])
            .unwrap()
            .get(&qn("w:val")),
        Some("center")
    );
    let table = body.find(&qn("w:tbl")).unwrap();
    assert!(table.iter(Some(&qn("w:jc"))).is_empty());
}

#[test]
fn empty_source_paragraph_options_preserve_existing_output() {
    let blocks = vec![
        heading(4),
        prose("The diagnostics-based scoring function.", None),
    ];
    let (_, bytes) = build(blocks.clone(), WriterOptions::default());
    let (_, explicit_defaults) = build(
        blocks,
        WriterOptions {
            run_in_heading_levels: Vec::new(),
            body_alignment: None,
            ..WriterOptions::default()
        },
    );
    assert_eq!(bytes, explicit_defaults);
    let tree = fromstring(&bytes).unwrap();
    assert!(tree.iter(Some(&qn("w:specVanish"))).is_empty());
    assert!(tree.iter(Some(&qn("w:jc"))).is_empty());
}
