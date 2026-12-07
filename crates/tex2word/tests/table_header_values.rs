use std::path::PathBuf;
use tex2word_backend::{DocumentWriter, DocxPackage, WriterOptions};
use tex2word_frontend::{docx_reader::read_docx, parser::parse_document};
use tex2word_ir::{Block, ConversionReport, Document, Table};
use tex2word_ooxml::{
    parse::fromstring,
    xml::{qn, serialize, Element},
};

fn original(committee: bool) -> Document {
    let (class, body, directory) = if committee {
        (
            r"\documentclass[degree=master]{thuthesis}",
            r"\begin{committee}\begin{tabular}{lc}Member & University \\ Other & Elsewhere\end{tabular}\end{committee}",
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../corpus/holdout-v5/projects/thuthesis-example"),
        )
    } else {
        (
            r"\documentclass{article}",
            r"\begin{tabular}{lc}Member & University \\ Other & Elsewhere\end{tabular}",
            PathBuf::from("."),
        )
    };
    parse_document(
        &format!(r"{class}\begin{{document}}{body}\end{{document}}"),
        directory.to_str().unwrap(),
        None,
    )
    .unwrap()
    .0
}

fn first_row(element: &mut Element) -> Option<&mut Element> {
    if element.is(&qn("w:tr")) {
        return Some(element);
    }
    element.children.iter_mut().find_map(first_row)
}

fn first_table(blocks: &[Block]) -> &Table {
    blocks
        .iter()
        .find_map(|block| match block {
            Block::Table(table) => Some(table),
            Block::ClassPage(page) => Some(first_table(&page.blocks)),
            _ => None,
        })
        .expect("the authored native table must survive")
}

fn check_current_header_values(committee: bool) {
    let original = original(committee);
    let xml = DocumentWriter::new(&mut ConversionReport::default(), WriterOptions::default())
        .build(&original)
        .unwrap();
    // None is an absent property; Some(None) is the implicit on form.
    for (value, expected) in [
        (None, false),
        (Some(None), true),
        (Some(Some("1")), true),
        (Some(Some("true")), true),
        (Some(Some("on")), true),
        (Some(Some("0")), false),
        (Some(Some("false")), false),
        (Some(Some("off")), false),
    ] {
        let mut tree = fromstring(&xml).unwrap();
        let row = first_row(&mut tree).unwrap();
        if row.find(&qn("w:trPr")).is_none() {
            row.insert(0, Element::new(&qn("w:trPr")));
        }
        let properties = row.find_mut(&qn("w:trPr")).unwrap();
        properties
            .children
            .retain(|child| !child.is(&qn("w:tblHeader")));
        if let Some(value) = value {
            let mut header = Element::new(&qn("w:tblHeader"));
            if let Some(value) = value {
                header.set(&qn("w:val"), value);
            }
            properties.append(header);
        }
        let edited = serialize(&tree).unwrap();
        for with_manifest in [false, true] {
            let bytes = DocxPackage {
                document_xml: edited.clone(),
                styles_xml: tex2word_backend::templates::load_styles_xml(),
                manifest: with_manifest.then(|| tex2word::roundtrip::build_manifest(&original)),
                ..Default::default()
            }
            .to_bytes();
            let current = read_docx(&bytes, None).unwrap();
            assert_eq!(
                first_table(&current.blocks).rows[0].is_header,
                expected,
                "committee={committee}, value={value:?}, manifest={with_manifest}"
            );
            assert!(
                !first_table(&current.blocks).rows[1].is_header,
                "the following row must not inherit the header toggle"
            );
        }
    }
}

#[test]
fn generic_table_header_reads_native_on_off_values() {
    check_current_header_values(false);
}

#[test]
fn committee_table_header_reads_native_on_off_values() {
    check_current_header_values(true);
}
