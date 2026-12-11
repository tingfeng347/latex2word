use tex2word::{roundtrip, ConvertOptions};
use tex2word_backend::{DocumentWriter, DocxPackage, WriterOptions};
use tex2word_frontend::docx_reader::read_docx;
use tex2word_ir::{
    crossref::inline_text, Block, ConversionReport, Document, Emphasis, FromJson, Inline,
    Paragraph, RawInline, Value,
};

fn fallback() -> Inline {
    Inline::RawInline(
        RawInline::from_json(&Value::Object(vec![
            ("latex".into(), Value::Str(r"\char92 ".into())),
            ("reason".into(), Value::Str("unproven font slot".into())),
            ("display_fallback".into(), Value::Str("\\".into())),
        ]))
        .unwrap(),
    )
}

fn document() -> Document {
    Document {
        blocks: vec![Block::Paragraph(Paragraph {
            inlines: vec![
                Inline::text("LEFT "),
                Inline::Emphasis(Emphasis {
                    inlines: vec![fallback(), Inline::text("increment")],
                    kind: "typewriter".into(),
                }),
                Inline::text(" RIGHT"),
            ],
            ..Default::default()
        })],
        ..Default::default()
    }
}

fn native(document: &Document) -> String {
    let mut report = ConversionReport::default();
    let mut writer = DocumentWriter::new(&mut report, WriterOptions::default());
    String::from_utf8(writer.build(document).unwrap()).unwrap()
}

fn package(xml: &str, manifest: Option<&Document>) -> Vec<u8> {
    DocxPackage {
        document_xml: xml.as_bytes().to_vec(),
        styles_xml: tex2word_backend::templates::load_styles_xml(),
        manifest: manifest.map(roundtrip::build_manifest),
        ..Default::default()
    }
    .to_bytes()
}

#[test]
fn display_is_readable_but_manifest_and_both_reverse_paths_keep_the_raw_latex() {
    let document = document();
    let xml = native(&document);
    assert!(!xml.contains(r"\char92"), "{xml}");
    assert!(xml.contains(">\\</w:t>"), "{xml}");
    let bytes = package(&xml, Some(&document));
    assert_eq!(roundtrip::recover_ir(&bytes).unwrap().unwrap(), document);
    for reconcile in [false, true] {
        let latex = roundtrip::to_latex(&bytes, reconcile).unwrap().unwrap();
        assert!(latex.contains(r"\char92 increment"), "{reconcile}: {latex}");
    }
    let current = read_docx(&package(&xml, None), None).unwrap();
    let Block::Paragraph(paragraph) = &current.blocks[0] else {
        panic!("paragraph");
    };
    assert_eq!(inline_text(&paragraph.inlines), r"LEFT \increment RIGHT");
}

#[test]
fn an_unedited_plain_citation_beside_a_fallback_keeps_both_source_nodes() {
    let mut document = document();
    let Block::Paragraph(paragraph) = &mut document.blocks[0] else {
        panic!("paragraph");
    };
    paragraph.inlines.extend([
        Inline::text(" see "),
        Inline::Cite(tex2word_ir::Cite {
            keys: vec!["source".into()],
            rendered: Some("[1]".into()),
            ..Default::default()
        }),
    ]);
    let xml = native(&document);
    let bytes = package(&xml, Some(&document));
    let current = read_docx(&bytes, None).unwrap();
    let Block::Paragraph(paragraph) = &current.blocks[0] else {
        panic!("paragraph");
    };
    assert!(
        inline_text(&paragraph.inlines).ends_with("see [1]"),
        "{current:?}"
    );
    assert_eq!(
        roundtrip::reconcile_blocks(&document.blocks, &current.blocks),
        document.blocks
    );
    for reconcile in [false, true] {
        let latex = roundtrip::to_latex(&bytes, reconcile).unwrap().unwrap();
        assert!(latex.contains(r"\char92 increment"), "{reconcile}: {latex}");
        assert!(latex.contains(r"\citep{source}"), "{reconcile}: {latex}");
    }
}

#[test]
fn a_plain_citation_does_not_hide_an_edited_or_deleted_fallback() {
    let mut document = document();
    let Block::Paragraph(paragraph) = &mut document.blocks[0] else {
        panic!("paragraph");
    };
    paragraph.inlines.push(Inline::Cite(tex2word_ir::Cite {
        keys: vec!["source".into()],
        rendered: Some("[1]".into()),
        ..Default::default()
    }));
    let xml = native(&document);
    for replacement in [">X</w:t>", "></w:t>"] {
        let changed = xml.replace(">\\</w:t>", replacement);
        assert_ne!(changed, xml);
        let latex = roundtrip::to_latex(&package(&changed, Some(&document)), true)
            .unwrap()
            .unwrap();
        assert!(!latex.contains(r"\char92"), "{replacement}: {latex}");
        assert!(latex.contains("[1]"), "{latex}");
    }
}

#[test]
fn edited_or_deleted_display_fallback_is_not_revived_from_the_manifest() {
    let document = document();
    let xml = native(&document);
    for (replacement, prefix) in [(">X</w:t>", "X"), ("></w:t>", ""), (">/</w:t>", "/")] {
        let changed = xml.replace(">\\</w:t>", replacement);
        assert_ne!(changed, xml, "must edit the visible fallback");
        let latex = roundtrip::to_latex(&package(&changed, Some(&document)), true)
            .unwrap()
            .unwrap();
        assert!(!latex.contains(r"\char92"), "{replacement}: {latex}");
        assert!(latex.contains("increment"), "{latex}");
        let (read_back, _) = tex2word_frontend::parser::parse_document(&latex, ".", None).unwrap();
        let Block::Paragraph(paragraph) = &read_back.blocks[0] else {
            panic!("paragraph");
        };
        let visible = inline_text(&paragraph.inlines);
        assert_eq!(visible, format!("LEFT {prefix}increment RIGHT"), "{latex}");
    }
}

#[test]
fn a_whole_deleted_fallback_paragraph_stays_deleted() {
    assert!(roundtrip::reconcile_blocks(&document().blocks, &[]).is_empty());
}

#[test]
fn normalization_does_not_hide_native_edits_beside_a_fallback() {
    let document = document();
    let xml = native(&document);
    let changed = xml.replace("LEFT ", "Left ");
    assert_ne!(changed, xml);
    let latex = roundtrip::to_latex(&package(&changed, Some(&document)), true)
        .unwrap()
        .unwrap();
    assert!(latex.contains("Left "), "{latex}");
    assert!(!latex.contains("LEFT "), "{latex}");
}

#[test]
fn editing_a_fallback_beside_an_opaque_reference_keeps_the_current_native_nodes() {
    let reference = Inline::Ref(tex2word_ir::Ref {
        key: "figure".into(),
        ..Default::default()
    });
    let original = Block::Paragraph(Paragraph {
        inlines: vec![fallback(), reference.clone()],
        ..Default::default()
    });
    let current = Block::Paragraph(Paragraph {
        inlines: vec![Inline::text("X"), reference],
        ..Default::default()
    });
    assert_eq!(
        roundtrip::reconcile_blocks(&[original], std::slice::from_ref(&current)),
        vec![current]
    );
}

#[test]
fn deleting_a_fallback_with_neighboring_math_does_not_revive_either() {
    let original = Block::Paragraph(Paragraph {
        inlines: vec![
            fallback(),
            Inline::Math(tex2word_ir::Math { latex: "x".into() }),
        ],
        ..Default::default()
    });
    let current = Block::Paragraph(Paragraph {
        inlines: vec![Inline::text("X")],
        ..Default::default()
    });
    assert_eq!(
        roundtrip::reconcile_blocks(&[original], std::slice::from_ref(&current)),
        vec![current]
    );
}

#[test]
fn unknown_font_conversion_keeps_the_degradation_warning() {
    let converted = tex2word::convert_source(
        r"\documentclass{article}\begin{document}\setmonofont{Symbol}\texttt{\char92 increment}\end{document}",
        ".", &ConvertOptions::default()).unwrap();
    assert!(converted
        .report
        .warnings()
        .iter()
        .any(|warning| warning.construct == r"\char"));
    let archive = tex2word_ooxml::zip::Archive::new(&converted.docx).unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap()).unwrap();
    assert!(!xml.contains(r"\char92"), "{xml}");
    assert!(roundtrip::to_latex(&converted.docx, false)
        .unwrap()
        .unwrap()
        .contains(r"\char92 "));
}
