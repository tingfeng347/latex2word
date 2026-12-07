//! Page numbers require target-application pagination, never an invented zero.

use tex2word_backend::{DocumentWriter, WriterOptions};
use tex2word_ir::{Block, ConversionReport, Document, Heading, Inline, Paragraph, Ref};

#[test]
fn live_pageref_has_an_explicit_unknown_cache_until_layout() {
    let document = Document {
        blocks: vec![
            Block::Heading(Heading {
                level: 1,
                label: Some("sec:first".into()),
                numbered: true,
                inlines: vec![Inline::text("First")],
                ..Heading::default()
            }),
            Block::Paragraph(Paragraph {
                inlines: vec![Inline::Ref(Ref {
                    key: "sec:first".into(),
                    bookmark: Some("sec_first".into()),
                    ref_kind: "page".into(),
                    ..Ref::default()
                })],
                ..Paragraph::default()
            }),
        ],
        ..Document::default()
    };
    let mut report = ConversionReport::default();
    let xml = DocumentWriter::new(&mut report, WriterOptions::default())
        .build(&document)
        .unwrap();
    let xml = String::from_utf8(xml).unwrap();
    assert!(
        xml.contains("PAGEREF sec_first \\h"),
        "keep the live page field"
    );
    assert!(
        !xml.contains(">0</w:t>"),
        "a page number that has not been laid out is unknown, not page zero"
    );
    assert!(xml.contains(">?</w:t>"));
    assert!(report.entries.iter().any(|entry| {
        entry.construct == "\\pageref"
            && entry.severity == "warning"
            && entry.message.contains("unknown until")
    }));
}
