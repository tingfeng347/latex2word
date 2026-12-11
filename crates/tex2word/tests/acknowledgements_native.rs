//! Current native edits must own the audited thuthesis acknowledgements page.
use std::path::PathBuf;
use tex2word_backend::{DocumentWriter, DocxPackage, WriterOptions};
use tex2word_frontend::{docx_reader::read_docx, parser::parse_document};
use tex2word_ir::{Block, ClassPage, ConversionReport, Document};
use tex2word_ooxml::{
    parse::fromstring,
    xml::{qn, serialize, Element},
};

fn parse(body: &str) -> Document {
    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    parse_document(
        &format!(
            r"\documentclass[degree=master]{{thuthesis}}\begin{{document}}{body}\end{{document}}"
        ),
        project.to_str().unwrap(),
        None,
    )
    .unwrap()
    .0
}
fn page<'a>(doc: &'a Document, command: &str) -> &'a ClassPage {
    doc.blocks
        .iter()
        .find_map(|block| match block {
            Block::ClassPage(page) if page.source_command == command => Some(page),
            _ => None,
        })
        .expect("fixture must reach its audited native class page")
}
fn native(doc: &Document) -> Vec<u8> {
    DocumentWriter::new(&mut ConversionReport::default(), WriterOptions::default())
        .build(doc)
        .unwrap()
}
fn package(xml: Vec<u8>, manifest: Option<&Document>) -> Vec<u8> {
    DocxPackage {
        document_xml: xml,
        styles_xml: tex2word_backend::templates::load_styles_xml(),
        manifest: manifest.map(tex2word::roundtrip::build_manifest),
        ..Default::default()
    }
    .to_bytes()
}
fn content<'a>(tree: &'a mut Element, command: &str) -> &'a mut Element {
    let profile = match command {
        "acknowledgements" => "thuthesis-graduate-acknowledgements-zh-v1",
        "statement" => "thuthesis-graduate-statement-v1",
        _ => panic!("unknown fixture command"),
    };
    let expected = format!("tex2word:class-page:1:{command}:{profile}");
    fn find<'a>(tree: &'a mut Element, expected: &str) -> Option<&'a mut Element> {
        if tree.is(&qn("w:sdt"))
            && tree
                .find(&qn("w:sdtPr"))
                .and_then(|pr| pr.find(&qn("w:tag")))
                .and_then(|tag| tag.get(&qn("w:val")))
                == Some(expected)
        {
            return tree.find_mut(&qn("w:sdtContent"));
        }
        tree.children
            .iter_mut()
            .find_map(|child| find(child, expected))
    }
    find(tree, &expected).expect("native page ownership must exist")
}
fn text(node: &Element) -> String {
    node.iter(Some(&qn("w:t")))
        .into_iter()
        .filter_map(|text| text.text.as_deref())
        .collect()
}
fn remove_break_before(node: &mut Element) {
    node.children
        .retain(|child| !child.is(&qn("w:pageBreakBefore")));
    for child in &mut node.children {
        remove_break_before(child);
    }
}
fn replace_text(node: &mut Element, before: &str, after: &str) {
    if node.is(&qn("w:t")) && node.text.as_deref() == Some(before) {
        node.text = Some(after.into());
    }
    for child in &mut node.children {
        replace_text(child, before, after);
    }
}

#[test]
fn authored_acknowledgements_remain_native_with_only_their_entry_break() {
    let original = parse(r"Before.\input{data/acknowledgements}After.");
    assert_eq!(page(&original, "acknowledgements").blocks.len(), 4);
    let xml = native(&original);
    let tree = fromstring(&xml).unwrap();
    let titles: Vec<_> = tree
        .iter(Some(&qn("w:p")))
        .into_iter()
        .filter(|paragraph| text(paragraph) == "致\u{2003}谢")
        .collect();
    assert_eq!(titles.len(), 1);
    let properties = titles[0].find(&qn("w:pPr")).unwrap();
    assert_eq!(
        properties
            .find(&qn("w:pStyle"))
            .and_then(|style| style.get(&qn("w:val"))),
        Some("Heading1")
    );
    assert_eq!(
        properties
            .find(&qn("w:numPr"))
            .and_then(|num| num.find(&qn("w:numId")))
            .and_then(|num| num.get(&qn("w:val"))),
        Some("0")
    );
    for manifest in [None, Some(&original)] {
        let bytes = package(xml.clone(), manifest);
        let recovered = read_docx(&bytes, None).unwrap();
        let ack = page(&recovered, "acknowledgements");
        assert!(ack.page_break_before && !ack.page_break_after);
        assert_eq!(ack.blocks.len(), 4);
        let latex = tex2word::roundtrip::to_latex(&bytes, true)
            .unwrap()
            .unwrap();
        assert!(
            latex.contains(r"致\hspace{1em}谢"),
            "the current em space must survive as explicit editable spacing: {latex}"
        );
        assert!(
            !latex.contains('\u{2003}') && !latex.contains(r"\begin{acknowledgements}"),
            "do not replay the original environment: {latex}"
        );
        assert!(
            latex.contains("本课题承蒙国家自然科学基金资助") && latex.contains("After."),
            "{latex}"
        );
    }
}

#[test]
fn deleting_title_spacing_or_prose_does_not_restore_the_original_acknowledgements() {
    let original = parse(
        r"Before.\begin{acknowledgements}First paragraph.

Delete this paragraph.

Retained paragraph.\end{acknowledgements}After.",
    );
    for (replacement, empty_title) in [("当前致谢", false), ("致谢", false), ("当前致谢", true)]
    {
        let mut tree = fromstring(&native(&original)).unwrap();
        let ack = content(&mut tree, "acknowledgements");
        ack.children
            .retain(|child| text(child) != "Delete this paragraph.");
        replace_text(ack, "致\u{2003}谢", replacement);
        replace_text(ack, "First paragraph.", "Edited paragraph.");
        if empty_title {
            ack.children[0]
                .find_mut(&qn("w:sdtContent"))
                .unwrap()
                .children
                .clear();
        }
        for manifest in [None, Some(&original)] {
            let bytes = package(serialize(&tree).unwrap(), manifest);
            let current = read_docx(&bytes, None).unwrap();
            assert_eq!(page(&current, "acknowledgements").blocks.len(), 2);
            assert_eq!(
                page(&current, "acknowledgements").title.is_empty(),
                empty_title
            );
            let latex = tex2word::roundtrip::to_latex(&bytes, true)
                .unwrap()
                .unwrap();
            for retained in [
                "Edited paragraph.",
                "Retained paragraph.",
                "Before.",
                "After.",
            ] {
                assert!(latex.contains(retained), "{latex}");
            }
            for deleted in [
                "First paragraph.",
                "Delete this paragraph.",
                r"致\hspace{1em}谢",
                r"\begin{acknowledgements}",
            ] {
                assert!(!latex.contains(deleted), "{latex}");
            }
            assert_eq!(latex.contains(replacement), !empty_title, "{latex}");
        }
    }
}

#[test]
fn acknowledgements_and_statement_keep_independent_current_entry_boundaries() {
    let original = parse(
        r"Before.\begin{acknowledgements}Thanks.\end{acknowledgements}\statement[page-style=empty]After.",
    );
    for removed in ["acknowledgements", "statement"] {
        let mut tree = fromstring(&native(&original)).unwrap();
        remove_break_before(content(&mut tree, removed));
        for manifest in [None, Some(&original)] {
            let bytes = package(serialize(&tree).unwrap(), manifest);
            let current = read_docx(&bytes, None).unwrap();
            assert_eq!(
                page(&current, "acknowledgements").page_break_before,
                removed != "acknowledgements"
            );
            assert!(
                !page(&current, "acknowledgements").page_break_after,
                "statement owns its entry break"
            );
            assert_eq!(
                page(&current, "statement").page_break_before,
                removed != "statement"
            );
            let latex = tex2word::roundtrip::to_latex(&bytes, true)
                .unwrap()
                .unwrap();
            assert!(
                latex.contains("Thanks.") && latex.contains("After."),
                "{latex}"
            );
        }
    }
}

#[test]
fn unknown_native_body_container_is_rejected_without_losing_acknowledgements() {
    let original = parse(r"\begin{acknowledgements}Owned authored prose.\end{acknowledgements}");
    let mut tree = fromstring(&native(&original)).unwrap();
    let ack = content(&mut tree, "acknowledgements");
    let body = ack.children.remove(1);
    let mut wrapper = Element::new(&qn("w:customXml"));
    wrapper.set(&qn("w:element"), "edited-prose");
    wrapper.append(body);
    ack.children.insert(1, wrapper);
    for manifest in [None, Some(&original)] {
        let bytes = package(serialize(&tree).unwrap(), manifest);
        assert!(read_docx(&bytes, None).is_err());
        let recovered = tex2word::roundtrip::to_latex(&bytes, true);
        if manifest.is_some() {
            assert!(
                recovered.is_err(),
                "an owned page must not recover stale source: {recovered:?}"
            );
        } else {
            assert!(
                matches!(recovered, Ok(None)),
                "foreign unreadable content must not become successful empty prose: {recovered:?}"
            );
        }
    }
}
