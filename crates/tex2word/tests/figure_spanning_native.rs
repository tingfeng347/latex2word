//! A source-less figure keeps its known `figure*` declaration in editable DOCX.
use tex2word_backend::{DocumentWriter, DocxPackage, WriterOptions};
use tex2word_frontend::docx_reader::read_docx;
use tex2word_ir::{Block, ConversionReport, Document, Figure, Inline, Paragraph};
use tex2word_ooxml::{
    parse::fromstring,
    xml::{qn, serialize},
    zip::Archive,
};

const SPANNING_TAG: &str = "tex2word:figure:1:spanning";

fn paragraph(text: &str) -> Block {
    Block::Paragraph(Paragraph {
        inlines: vec![Inline::text(text)],
        ..Default::default()
    })
}

fn fixture(source: &str) -> Document {
    Document {
        blocks: vec![Block::Figure(Figure {
            source: source.into(),
            spanning: true,
            caption: Some(vec![Inline::text("Original caption.")]),
            blocks: vec![paragraph("Original graphic-less body.")],
            ..Default::default()
        })],
        ..Default::default()
    }
}

fn native(document: &Document, with_manifest: bool) -> Vec<u8> {
    let mut report = ConversionReport::default();
    let mut writer = DocumentWriter::new(
        &mut report,
        WriterOptions {
            columns: 2,
            ..Default::default()
        },
    );
    let xml = writer.build(document).unwrap();
    DocxPackage {
        document_xml: xml,
        styles_xml: tex2word_backend::templates::load_styles_xml(),
        numbering_xml: writer.numbering_xml(),
        manifest: with_manifest.then(|| tex2word::roundtrip::build_manifest(document)),
        ..Default::default()
    }
    .to_bytes()
}

fn document_xml(docx: &[u8]) -> Vec<u8> {
    Archive::new(docx)
        .unwrap()
        .read("word/document.xml")
        .unwrap()
}

fn package(xml: &[u8], manifest: Option<&Document>) -> Vec<u8> {
    DocxPackage {
        document_xml: xml.to_vec(),
        styles_xml: tex2word_backend::templates::load_styles_xml(),
        manifest: manifest.map(tex2word::roundtrip::build_manifest),
        ..Default::default()
    }
    .to_bytes()
}

fn find_sdt_mut(
    element: &mut tex2word_ooxml::xml::Element,
    matches: impl Fn(&tex2word_ooxml::xml::Element) -> bool + Copy,
) -> Option<&mut tex2word_ooxml::xml::Element> {
    if element.is(&qn("w:sdt")) && matches(element) {
        return Some(element);
    }
    element
        .children
        .iter_mut()
        .find_map(|child| find_sdt_mut(child, matches))
}

fn set_figure_tag(xml: &[u8], value: &str) -> Vec<u8> {
    let mut root = fromstring(xml).unwrap();
    let sdt = find_sdt_mut(&mut root, |sdt| {
        sdt.find(&qn("w:sdtPr"))
            .and_then(|pr| pr.find(&qn("w:tag")))
            .and_then(|tag| tag.get(&qn("w:val")))
            .is_some_and(|tag| tag.starts_with("tex2word:figure"))
    })
    .unwrap();
    sdt.find_mut(&qn("w:sdtPr"))
        .unwrap()
        .find_mut(&qn("w:tag"))
        .unwrap()
        .set(&qn("w:val"), value);
    serialize(&root).unwrap()
}

#[test]
fn source_less_spanning_figure_writes_and_reads_native_span_metadata() {
    let original = fixture("");
    let bytes = native(&original, false);
    let xml = document_xml(&bytes);
    let xml_text = String::from_utf8(xml.clone()).unwrap();
    assert!(
        xml_text.contains(SPANNING_TAG),
        "figure* needs a versioned native owner tag: {xml_text}"
    );

    let recovered = read_docx(&bytes, None).unwrap();
    let Block::Figure(figure) = &recovered.blocks[0] else {
        panic!("{recovered:?}")
    };
    assert!(
        figure.spanning,
        "native tag must recover the full-width declaration"
    );
    assert!(
        matches!(figure.blocks.first(), Some(Block::Paragraph(p)) if tex2word_ir::crossref::inline_text(&p.inlines) == "Original graphic-less body.")
    );
    let latex = tex2word_latex::write_latex(&recovered).unwrap();
    assert!(
        latex.contains(r"\begin{figure*}") && latex.contains(r"\end{figure*}"),
        "{latex}"
    );
}

#[test]
fn unknown_or_incomplete_versioned_figure_owner_is_rejected() {
    let original = fixture("");
    let bytes = native(&original, false);
    let xml = document_xml(&bytes);
    let unknown = set_figure_tag(&xml, "tex2word:figure:9:future");
    let error = read_docx(&package(&unknown, None), None)
        .expect_err("unknown native figure metadata must fail closed");
    assert_eq!(error.type_name, "NativeFigureError");

    let mut root = fromstring(&xml).unwrap();
    let sdt = find_sdt_mut(&mut root, |sdt| {
        sdt.find(&qn("w:sdtPr"))
            .and_then(|pr| pr.find(&qn("w:tag")))
            .and_then(|tag| tag.get(&qn("w:val")))
            == Some(SPANNING_TAG)
    })
    .unwrap();
    sdt.children.retain(|child| !child.is(&qn("w:sdtContent")));
    let missing_content = serialize(&root).unwrap();
    let error = read_docx(&package(&missing_content, None), None)
        .expect_err("tagged figure without its editable content must fail");
    assert_eq!(error.type_name, "NativeFigureError");
}

#[test]
fn manifest_reconciliation_rejects_lost_spanning_owner_and_prefers_native_edits() {
    let original = fixture("");
    let bytes = native(&original, true);
    let xml = document_xml(&bytes);
    let legacy = set_figure_tag(&xml, "tex2word:figure");
    let error = tex2word::roundtrip::to_latex(&package(&legacy, Some(&original)), true)
        .expect_err("removing the source-span owner must not revive the manifest");
    assert!(error.to_string().contains("native figure"), "{error}");

    let mut root = fromstring(&xml).unwrap();
    fn edit_text(element: &mut tex2word_ooxml::xml::Element) {
        if element.is(&qn("w:t")) {
            if element.text.as_deref() == Some("Original graphic-less body.") {
                element.text = Some("Edited body.".into());
            }
            if element.text.as_deref() == Some("Original caption.") {
                element.text = Some("Edited caption.".into());
            }
        }
        for child in &mut element.children {
            edit_text(child);
        }
    }
    edit_text(&mut root);
    let edited = serialize(&root).unwrap();
    let latex = tex2word::roundtrip::to_latex(&package(&edited, Some(&original)), true)
        .unwrap()
        .unwrap();
    assert!(
        latex.contains("Edited body.") && latex.contains("Edited caption."),
        "native figure edits must win: {latex}"
    );
    assert!(
        !latex.contains("Original graphic-less body.") && !latex.contains("Original caption."),
        "stale manifest figure data must not return: {latex}"
    );
}
