use tex2word_frontend::parser::parse_document;
use tex2word_ir::{Block, Inline};

#[test]
fn margin_notes_report_placement_degradation_and_preserve_note_text() {
    for command in ["sidenote", "marginpar", "marginnote"] {
        let source = format!(
            r"\documentclass{{article}}\begin{{document}}Body\footnote{{Ordinary note}} \{command}{{Margin note}}.\end{{document}}"
        );
        let (doc, report) = parse_document(&source, ".", None).unwrap();
        let notes: Vec<_> = doc
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Paragraph(paragraph) => Some(&paragraph.inlines),
                _ => None,
            })
            .flatten()
            .filter_map(|inline| match inline {
                Inline::Footnote(note) => Some(note),
                _ => None,
            })
            .collect();
        assert_eq!(notes.len(), 2, "{command}: {:?}", doc.blocks);
        for (note, expected) in notes.iter().zip(["Ordinary note", "Margin note"]) {
            assert!(
                matches!(note.inlines.as_slice(), [Inline::Text(text)] if text.value == expected),
                "{command}: {note:?}"
            );
        }
        let warnings = report.warnings();
        assert_eq!(warnings.len(), 1, "{command}: {:?}", report.entries);
        assert_eq!(warnings[0].construct, format!(r"\{command}"));
        assert_eq!(
            warnings[0].message,
            "margin note placement degraded to a page-bottom footnote; note text is preserved"
        );
    }
}
