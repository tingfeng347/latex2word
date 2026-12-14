use super::*;
use tex2word_ir::{Figure, Image, TableCell, TableRow};
use tex2word_ooxml::parse::fromstring;

#[test]
fn booktabs_tables_use_horizontal_rules_without_a_grid() {
    let table = Table {
        booktabs: true,
        rows: vec![
            TableRow {
                cells: vec![TableCell::default(), TableCell::default()],
                rule_above: true,
                rule_below: true,
                ..TableRow::default()
            },
            TableRow {
                cells: vec![TableCell::default(), TableCell::default()],
                rule_below: true,
                ..TableRow::default()
            },
        ],
        ..Table::default()
    };
    let mut report = ConversionReport::default();
    let mut writer = DocumentWriter::new(&mut report, WriterOptions::default());
    let xml = writer
        .build(&Document {
            blocks: vec![Block::Table(table)],
            ..Document::default()
        })
        .unwrap();
    let tree = fromstring(&xml).unwrap();
    let table = tree.find_path(&[&qn("w:body"), &qn("w:tbl")]).unwrap();
    let table_borders = table
        .find_path(&[&qn("w:tblPr"), &qn("w:tblBorders")])
        .unwrap();
    for side in ["top", "bottom", "left", "right", "insideH", "insideV"] {
        assert_eq!(
            table_borders
                .find(&qn(&format!("w:{side}")))
                .unwrap()
                .get(&qn("w:val")),
            Some("nil")
        );
    }
    let rows = table.findall(&qn("w:tr"));
    assert_eq!(rows.len(), 2);
    let first_cells = rows[0].findall(&qn("w:tc"));
    let second_cells = rows[1].findall(&qn("w:tc"));
    for cell in &first_cells {
        let borders = cell
            .find_path(&[&qn("w:tcPr"), &qn("w:tcBorders")])
            .unwrap();
        assert_eq!(
            borders.find(&qn("w:top")).unwrap().get(&qn("w:sz")),
            Some("8")
        );
        assert_eq!(
            borders.find(&qn("w:bottom")).unwrap().get(&qn("w:sz")),
            Some("6")
        );
    }
    for cell in &second_cells {
        let borders = cell
            .find_path(&[&qn("w:tcPr"), &qn("w:tcBorders")])
            .unwrap();
        assert!(borders.find(&qn("w:top")).is_none());
        assert_eq!(
            borders.find(&qn("w:bottom")).unwrap().get(&qn("w:sz")),
            Some("6")
        );
    }
}

#[test]
fn automatic_columns_give_merged_headers_their_full_grid_width() {
    let table = Table {
        rows: vec![
            TableRow {
                cells: vec![
                    TableCell::default(),
                    TableCell {
                        colspan: 7,
                        ..TableCell::default()
                    },
                    TableCell {
                        colspan: 7,
                        ..TableCell::default()
                    },
                ],
                ..TableRow::default()
            },
            TableRow {
                cells: vec![TableCell::default(); 15],
                ..TableRow::default()
            },
        ],
        // A fixed first column must keep its source width while the
        // unmeasured columns share the remaining text width.
        colwidths: vec![Some(635_000.0)],
        ..Table::default()
    };
    let mut report = ConversionReport::default();
    let mut writer = DocumentWriter::new(&mut report, WriterOptions::default());
    let page_width = writer.text_width_emu / 635;
    let mut body = el("w:body", &[]);
    writer.table(&table, &mut body);
    let table = &body.children[0];
    let grid = table.find(&qn("w:tblGrid")).unwrap();
    let widths: Vec<i64> = grid
        .children
        .iter()
        .map(|column| {
            column
                .get(&qn("w:w"))
                .expect("merged tables need an explicit width for every grid column")
                .parse()
                .unwrap()
        })
        .collect();
    assert_eq!(widths.len(), 15);
    assert_eq!(widths[0], 1000);
    assert_eq!(widths.iter().sum::<i64>(), page_width);
    for row in table.findall(&qn("w:tr")) {
        let mut column = 0;
        for cell in row.findall(&qn("w:tc")) {
            let properties = cell.find(&qn("w:tcPr")).unwrap();
            let span: usize = properties
                .find(&qn("w:gridSpan"))
                .map(|span| span.get(&qn("w:val")).unwrap().parse().unwrap())
                .unwrap_or(1);
            let width: i64 = properties
                .find(&qn("w:tcW"))
                .expect("merged table cells need widths matching the shared grid")
                .get(&qn("w:w"))
                .unwrap()
                .parse()
                .unwrap();
            assert_eq!(width, widths[column..column + span].iter().sum::<i64>());
            column += span;
        }
    }
    let margins = table
        .find(&qn("w:tblPr"))
        .unwrap()
        .find(&qn("w:tblCellMar"))
        .expect("narrow columns need explicit margins to preserve content space");
    for side in ["w:left", "w:right"] {
        let margin: i64 = margins
            .find(&qn(side))
            .unwrap()
            .get(&qn("w:w"))
            .unwrap()
            .parse()
            .unwrap();
        assert!(margin * 20 <= *widths.iter().min().unwrap());
    }
}

#[test]
fn cell_images_fit_their_own_content_width_and_restore_page_width() {
    let path = std::env::temp_dir().join(format!("tex2word-cell-{}.png", std::process::id()));
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend_from_slice(&1000_u32.to_be_bytes());
    png.extend_from_slice(&500_u32.to_be_bytes());
    std::fs::write(&path, png).unwrap();
    let image = Image {
        path: path.to_string_lossy().into_owned(),
        rel_width: Some(0.5),
        ..Image::default()
    };
    let table = Table {
        rows: vec![TableRow {
            cells: vec![
                TableCell {
                    blocks: vec![Block::Paragraph(Paragraph {
                        inlines: vec![Inline::Image(image.clone())],
                        ..Paragraph::default()
                    })],
                    ..TableCell::default()
                },
                TableCell {
                    blocks: vec![Block::Figure(Figure {
                        image: Some(Image {
                            rel_width: None,
                            width: Some(9_000_000.0),
                            ..image
                        }),
                        ..Figure::default()
                    })],
                    ..TableCell::default()
                },
            ],
            ..TableRow::default()
        }],
        ..Table::default()
    };
    let mut report = ConversionReport::default();
    let mut writer = DocumentWriter::new(&mut report, WriterOptions::default());
    let page_width = writer.text_width_emu;
    let xml = writer
        .build(&Document {
            blocks: vec![Block::Table(table)],
            ..Document::default()
        })
        .unwrap();
    assert_eq!(writer.text_width_emu, page_width);
    let tree = fromstring(&xml).unwrap();
    let extents = tree.iter(Some(&qn("wp:extent")));
    assert_eq!(extents.len(), 2);
    let widths: Vec<i64> = extents
        .iter()
        .map(|e| e.get("cx").unwrap().parse().unwrap())
        .collect();
    let cell_content = page_width / 2 - 216 * 635;
    assert!(widths[0] <= cell_content / 2 + 635, "{widths:?}");
    assert!(widths[1] <= cell_content, "{widths:?}");
    for extent in extents {
        let width: i64 = extent.get("cx").unwrap().parse().unwrap();
        let height: i64 = extent.get("cy").unwrap().parse().unwrap();
        assert!((width - height * 2).abs() <= 2);
    }
    std::fs::remove_file(path).unwrap();
}
