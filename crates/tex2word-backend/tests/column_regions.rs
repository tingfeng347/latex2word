//! Width-sensitive content follows its current native Word section.

use tex2word_backend::{DocumentWriter, WriterOptions};
use tex2word_ir::{
    Block, ConversionReport, Document, DocumentMeta, Figure, Image, Inline, MathBlock, Paragraph,
    Table, TableCell, TableRow,
};
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::{qn, Element};

const TEXT_WIDTH: i64 = 9360; // Letter minus one-inch left/right margins.
const GAP: i64 = 360;
const COLUMN_WIDTH: i64 = (TEXT_WIDTH - GAP) / 2;

fn options() -> WriterOptions {
    WriterOptions {
        columns: 2,
        column_gap_twips: Some(GAP),
        ..WriterOptions::default()
    }
}

fn build(doc: Document, opts: WriterOptions) -> Element {
    let mut report = ConversionReport::default();
    let bytes = DocumentWriter::new(&mut report, opts).build(&doc).unwrap();
    fromstring(&bytes).unwrap()
}

fn equation() -> Block {
    Block::MathBlock(MathBlock {
        latex: "x=1".into(),
        numbered: true,
        env: "equation".into(),
        ..MathBlock::default()
    })
}

#[test]
fn numbered_equations_use_column_width_then_spanning_width_then_column_width() {
    let tree = build(
        Document {
            blocks: vec![
                equation(),
                Block::Figure(Figure {
                    spanning: true,
                    blocks: vec![equation()],
                    ..Figure::default()
                }),
                equation(),
            ],
            ..Document::default()
        },
        options(),
    );
    let tabs: Vec<Vec<i64>> = tree
        .iter(Some(&qn("w:tabs")))
        .iter()
        .map(|tabs| {
            tabs.findall(&qn("w:tab"))
                .iter()
                .map(|tab| tab.get(&qn("w:pos")).unwrap().parse().unwrap())
                .collect()
        })
        .collect();
    assert_eq!(
        tabs,
        vec![
            vec![COLUMN_WIDTH / 2, COLUMN_WIDTH],
            vec![TEXT_WIDTH / 2, TEXT_WIDTH],
            vec![COLUMN_WIDTH / 2, COLUMN_WIDTH],
        ]
    );
    assert_eq!(tree.iter(Some(&qn("m:oMath"))).len(), 3);
    let columns = tree.iter(Some(&qn("w:cols")));
    assert_eq!(columns.len(), 2);
    for columns in columns {
        assert_eq!(columns.get(&qn("w:num")), Some("2"));
        assert_eq!(columns.get(&qn("w:space")), Some("360"));
    }
}

#[test]
fn title_and_spanning_images_use_full_width_and_following_images_restore_column_width() {
    let path = std::env::temp_dir().join(format!(
        "tex2word-column-regions-{}.png",
        std::process::id()
    ));
    // The image reader only needs the dimensions for this native drawing test.
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend_from_slice(&1000_u32.to_be_bytes());
    png.extend_from_slice(&500_u32.to_be_bytes());
    std::fs::write(&path, png).unwrap();
    let image = Image {
        path: path.to_string_lossy().into_owned(),
        rel_width: Some(1.0),
        ..Image::default()
    };
    let figure = |spanning| {
        Block::Figure(Figure {
            image: Some(image.clone()),
            spanning,
            ..Figure::default()
        })
    };
    let tree = build(
        Document {
            meta: DocumentMeta {
                title: Some(vec![Inline::Image(image.clone())]),
                ..DocumentMeta::default()
            },
            blocks: vec![figure(false), figure(true), figure(false)],
            ..Document::default()
        },
        options(),
    );
    std::fs::remove_file(path).unwrap();
    let extents: Vec<i64> = tree
        .iter(Some(&qn("wp:extent")))
        .iter()
        .map(|extent| extent.get("cx").unwrap().parse().unwrap())
        .collect();
    assert_eq!(
        extents,
        vec![TEXT_WIDTH, COLUMN_WIDTH, TEXT_WIDTH, COLUMN_WIDTH]
            .into_iter()
            .map(|twips| twips * 635)
            .collect::<Vec<_>>()
    );
}

#[test]
fn native_layout_tables_follow_table_star_regions_without_double_dividing() {
    let table = |spanning| {
        Block::Table(Table {
            layout: true,
            spanning,
            rows: vec![TableRow {
                cells: vec![TableCell::default(), TableCell::default()],
                ..TableRow::default()
            }],
            ..Table::default()
        })
    };
    let tree = build(
        Document {
            blocks: vec![table(false), table(true), table(false)],
            ..Document::default()
        },
        options(),
    );
    let widths: Vec<i64> = tree
        .iter(Some(&qn("w:tblGrid")))
        .iter()
        .map(|grid| {
            grid.findall(&qn("w:gridCol"))
                .iter()
                .map(|column| column.get(&qn("w:w")).unwrap().parse::<i64>().unwrap())
                .sum()
        })
        .collect();
    assert_eq!(widths, vec![COLUMN_WIDTH, TEXT_WIDTH, COLUMN_WIDTH]);
}

#[test]
fn default_gap_and_single_column_keep_their_documented_widths() {
    let mut report = ConversionReport::default();
    let writer = DocumentWriter::new(
        &mut report,
        WriterOptions {
            columns: 2,
            ..WriterOptions::default()
        },
    );
    assert_eq!(writer.text_width_emu / 635, (TEXT_WIDTH - 720) / 2);
    let writer = DocumentWriter::new(&mut report, WriterOptions::default());
    assert_eq!(writer.text_width_emu / 635, TEXT_WIDTH);
}

#[test]
fn body_after_a_full_width_title_starts_continuously_on_the_title_page() {
    let tree = build(
        Document {
            meta: DocumentMeta {
                title: Some(vec![Inline::text("A compact two-column paper")]),
                abstract_: Some(vec![Block::Paragraph(Paragraph {
                    inlines: vec![Inline::text("A short abstract.")],
                    ..Paragraph::default()
                })]),
                ..DocumentMeta::default()
            },
            blocks: vec![Block::Paragraph(Paragraph {
                inlines: vec![Inline::text("The body fits below the abstract.")],
                ..Paragraph::default()
            })],
            ..Document::default()
        },
        options(),
    );
    let sections = tree.iter(Some(&qn("w:sectPr")));
    assert_eq!(sections.len(), 2);
    assert_eq!(
        sections[0]
            .find(&qn("w:cols"))
            .and_then(|cols| cols.get(&qn("w:num")))
            .unwrap_or("1"),
        "1",
        "the title and abstract need a real page-wide section"
    );
    let body_section = sections[1];
    assert_eq!(
        body_section
            .find(&qn("w:cols"))
            .and_then(|cols| cols.get(&qn("w:num"))),
        Some("2"),
        "ordinary body text must restore two columns below the title"
    );
    assert!(
        tree.iter(Some(&qn("w:tbl"))).is_empty(),
        "a table wider than the active column clips the title in WPS"
    );
    assert!(
        sections.iter().all(|section| section
            .find(&qn("w:type"))
            .and_then(|kind| kind.get(&qn("w:val")))
            == Some("continuous")),
        "both adjacent section starts must be continuous"
    );
    let body = tree.find(&qn("w:body")).unwrap();
    let paragraphs = body.findall(&qn("w:p"));
    let texts: Vec<String> = paragraphs
        .iter()
        .map(|paragraph| {
            paragraph
                .iter(Some(&qn("w:t")))
                .into_iter()
                .filter_map(|node| node.text.as_deref())
                .collect()
        })
        .collect();
    assert_eq!(
        texts,
        [
            "A compact two-column paper",
            "A short abstract.",
            "The body fits below the abstract."
        ]
    );
    assert!(
        paragraphs[1]
            .find_path(&[&qn("w:pPr"), &qn("w:sectPr")])
            .is_some(),
        "close the title section on its final native paragraph, without an extra empty paragraph"
    );
}

#[test]
fn final_column_region_preserves_a_continuous_start_after_a_spanning_float() {
    let tree = build(
        Document {
            blocks: vec![
                equation(),
                Block::Figure(Figure {
                    spanning: true,
                    blocks: vec![equation()],
                    ..Figure::default()
                }),
                equation(),
            ],
            ..Document::default()
        },
        options(),
    );
    let sections = tree.iter(Some(&qn("w:sectPr")));
    assert_eq!(sections.len(), 3);
    for section in sections.iter().skip(1) {
        assert_eq!(
            section
                .find(&qn("w:type"))
                .and_then(|kind| kind.get(&qn("w:val"))),
            Some("continuous")
        );
    }
}

#[test]
fn single_region_keeps_its_original_section_start() {
    let tree = build(
        Document {
            blocks: vec![equation()],
            ..Document::default()
        },
        options(),
    );
    let sections = tree.iter(Some(&qn("w:sectPr")));
    assert_eq!(sections.len(), 1);
    assert!(sections[0].find(&qn("w:type")).is_none());
}
