use tex2word_backend::{DocumentWriter, WriterOptions};
use tex2word_ir::{
    Bibliography, Block, CSLItem, Cite, ConversionReport, Dict, Document, Inline, Paragraph, Value,
};

#[test]
fn numeric_bibliography_keeps_explicit_independent_unit_labels() {
    let mut fields = Dict::new();
    fields.insert("note", Value::Str("An appendix reference.".into()));
    fields.insert("_label", Value::Str("A.1".into()));
    let doc = Document {
        blocks: vec![Block::Bibliography(Bibliography {
            entries: vec![CSLItem {
                id: "appendix-a:paper".into(),
                item_type: "document".into(),
                csl_fields: fields,
                ..CSLItem::default()
            }],
            style: "numeric".into(),
            ..Bibliography::default()
        })],
        ..Document::default()
    };
    let mut report = ConversionReport::default();
    let xml = DocumentWriter::new(&mut report, WriterOptions::default())
        .build(&doc)
        .unwrap();
    let xml = String::from_utf8(xml).unwrap();
    assert!(xml.contains("[A.1]"), "{xml}");
    assert!(
        !xml.contains("[1]"),
        "a local bibliography must not lose its A. prefix"
    );
}

#[test]
fn zotero_citations_keep_metadata_from_every_independent_bibliography() {
    let item = |id: &str, note: &str| {
        let mut fields = Dict::new();
        fields.insert("note", Value::Str(note.into()));
        CSLItem {
            id: id.into(),
            item_type: "document".into(),
            csl_fields: fields,
            ..CSLItem::default()
        }
    };
    let cite = |id: &str| {
        Inline::Cite(Cite {
            keys: vec![id.into()],
            rendered: Some("[1]".into()),
            ..Cite::default()
        })
    };
    let doc = Document {
        blocks: vec![
            Block::Paragraph(Paragraph {
                inlines: vec![cite("main")],
                ..Paragraph::default()
            }),
            Block::Bibliography(Bibliography {
                entries: vec![item("main", "Main record.")],
                ..Bibliography::default()
            }),
            Block::Paragraph(Paragraph {
                inlines: vec![cite("local")],
                ..Paragraph::default()
            }),
            Block::Bibliography(Bibliography {
                entries: vec![item("local", "Local record.")],
                ..Bibliography::default()
            }),
        ],
        ..Document::default()
    };
    let mut report = ConversionReport::default();
    let xml = DocumentWriter::new(
        &mut report,
        WriterOptions {
            citation_mode: "zotero".into(),
            ..WriterOptions::default()
        },
    )
    .build(&doc)
    .unwrap();
    let xml = String::from_utf8(xml).unwrap();
    assert!(
        xml.contains(r#""note":"Main record.""#),
        "main citation lost itemData: {xml}"
    );
    assert!(
        xml.contains(r#""note":"Local record.""#),
        "local citation lost itemData: {xml}"
    );
}

#[test]
fn invalid_rich_reference_never_replaces_authoritative_text() {
    let mut fields = Dict::new();
    fields.insert("note", Value::Str("The authoritative reference.".into()));
    let doc = Document {
        blocks: vec![Block::Bibliography(Bibliography {
            entries: vec![CSLItem {
                id: "manual".into(),
                csl_fields: fields,
                formatted_inlines: Some(vec![Inline::text("Unproven replacement.")]),
                ..Default::default()
            }],
            font_size_half_points: Some(18),
            ..Default::default()
        })],
        ..Default::default()
    };
    let mut report = ConversionReport::default();
    let xml = DocumentWriter::new(&mut report, WriterOptions::default())
        .build(&doc)
        .unwrap();
    let xml = String::from_utf8(xml).unwrap();
    assert!(xml.contains("The authoritative reference."), "{xml}");
    assert!(!xml.contains("Unproven replacement."), "{xml}");
    assert!(report.warnings().iter().any(|entry| entry
        .message
        .contains("does not match the authoritative plain reference")));
}
