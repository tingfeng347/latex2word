//! Verify page-flow hints in the document part emitted by the native writer.

use tex2word_backend::{DocumentWriter, WriterOptions};
use tex2word_ir::{Block, ConversionReport, Document, Figure, Image, Inline, Paragraph, SubFigure};
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::{qn, Element};

fn render(blocks: Vec<Block>, columns: i64) -> Element {
    let mut report = ConversionReport::default();
    let options = WriterOptions {
        columns,
        ..WriterOptions::default()
    };
    let bytes = DocumentWriter::new(&mut report, options)
        .build(&Document {
            blocks,
            ..Document::default()
        })
        .unwrap();
    fromstring(&bytes).unwrap()
}

fn image() -> Image {
    Image {
        path: concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/holdout-v3/projects/elsarticle-num/example-image-a.png"
        )
        .into(),
        ..Image::default()
    }
}

fn prose() -> Block {
    Block::Paragraph(Paragraph {
        inlines: vec![Inline::text("Body text flows independently.")],
        ..Paragraph::default()
    })
}

fn has(paragraph: &Element, property: &str) -> bool {
    paragraph
        .find_path(&[&qn("w:pPr"), &qn(property)])
        .is_some()
}

#[test]
fn drawing_stays_with_its_editable_caption_but_not_the_next_paragraph() {
    let figure = Figure {
        image: Some(image()),
        caption: Some(vec![Inline::text("The result.")]),
        label: Some("fig:result".into()),
        ..Figure::default()
    };
    let doc = render(vec![Block::Figure(figure), prose()], 1);
    let paragraphs = doc.iter(Some(&qn("w:p")));
    assert_eq!(paragraphs.len(), 3);
    let (drawing, caption, body) = (paragraphs[0], paragraphs[1], paragraphs[2]);
    assert_eq!(drawing.iter(Some(&qn("wp:inline"))).len(), 1);
    assert!(has(drawing, "w:keepNext"));
    assert!(has(caption, "w:keepLines"));
    assert!(!has(caption, "w:keepNext"));
    assert!(!has(body, "w:keepLines") && !has(body, "w:keepNext"));
    assert_eq!(caption.iter(Some(&qn("w:bookmarkStart"))).len(), 1);
    assert!(!caption.iter(Some(&qn("w:instrText"))).is_empty());
}

#[test]
fn subfigure_row_stays_intact_and_only_links_to_a_present_group_caption() {
    for with_caption in [true, false] {
        let figure = Figure {
            subfigures: vec![
                SubFigure {
                    image: Some(image()),
                    caption: Some(vec![Inline::text("Panel")]),
                    ..SubFigure::default()
                };
                2
            ],
            caption: with_caption.then(|| vec![Inline::text("Both panels.")]),
            caption_numbered: false,
            ..Figure::default()
        };
        let doc = render(vec![Block::Figure(figure), prose()], 1);
        let rows = doc.iter(Some(&qn("w:tr")));
        assert_eq!(rows.len(), 1);
        assert!(rows[0]
            .find_path(&[&qn("w:trPr"), &qn("w:cantSplit")])
            .is_some());
        let cells = rows[0].findall(&qn("w:tc"));
        assert_eq!(cells.len(), 2);
        for cell in cells {
            let parts = cell.findall(&qn("w:p"));
            assert_eq!(parts.len(), 2);
            assert!(has(parts[0], "w:keepNext"));
            assert!(has(parts[1], "w:keepLines"));
            assert_eq!(has(parts[1], "w:keepNext"), with_caption);
        }
        let group = doc.iter(Some(&qn("w:sdtContent")))[0];
        let captions = group.findall(&qn("w:p"));
        assert_eq!(captions.len(), usize::from(with_caption));
        if with_caption {
            assert!(has(captions[0], "w:keepLines"));
            assert!(!has(captions[0], "w:keepNext"));
        }
    }
}
