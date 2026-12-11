//! Native edits of audited thuthesis comments/resolution must own the result.
use std::path::PathBuf;
use tex2word_backend::{DocumentWriter, DocxPackage, WriterOptions};
use tex2word_frontend::{docx_reader::read_docx, parser::parse_document};
use tex2word_ir::{walk, Block, ClassPage, ConversionReport, Document, Inline};
use tex2word_ooxml::{
    parse::fromstring,
    xml::{qn, serialize, Element},
};

fn project() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example")
}
fn parse(body: &str) -> Document {
    parse_document(
        &format!(
            r"\documentclass[degree=master]{{thuthesis}}\begin{{document}}{body}\end{{document}}"
        ),
        project().to_str().unwrap(),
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
        .expect("fixture must reach audited native branch")
}
fn text(doc: &Document) -> String {
    let mut out = String::new();
    walk::for_each_node(&doc.blocks, |node| {
        if let walk::NodeRef::Inline(Inline::Text(t)) = node {
            out.push_str(&t.value);
        }
    });
    out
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
fn native(doc: &Document) -> Vec<u8> {
    DocumentWriter::new(&mut ConversionReport::default(), WriterOptions::default())
        .build(doc)
        .unwrap()
}
fn content<'a>(tree: &'a mut Element, command: &str) -> &'a mut Element {
    let tag = format!("tex2word:class-page:1:{command}:thuthesis-graduate-{command}-zh-v1");
    fn find<'a>(tree: &'a mut Element, tag: &str) -> Option<&'a mut Element> {
        if tree.is(&qn("w:sdt"))
            && tree
                .find(&qn("w:sdtPr"))
                .and_then(|pr| pr.find(&qn("w:tag")))
                .and_then(|t| t.get(&qn("w:val")))
                == Some(tag)
        {
            return tree.find_mut(&qn("w:sdtContent"));
        }
        tree.children.iter_mut().find_map(|child| find(child, tag))
    }
    find(tree, &tag).expect("audited native ownership must exist")
}
fn paragraph_text(node: &Element) -> String {
    node.iter(Some(&qn("w:t")))
        .into_iter()
        .filter_map(|t| t.text.as_deref())
        .collect()
}
fn remove_breaks(node: &mut Element) {
    node.children
        .retain(|child| !child.is(&qn("w:pageBreakBefore")));
    for child in &mut node.children {
        remove_breaks(child);
    }
}
fn edit_text(node: &mut Element) {
    if node.is(&qn("w:t")) {
        if node.text.as_deref() == Some("Original title") {
            node.text = Some("Current title".into());
        }
        if node.text.as_deref() == Some("First paragraph.") {
            node.text = Some("Edited paragraph.".into());
        }
    }
    for child in &mut node.children {
        edit_text(child);
    }
}
#[test]
fn real_authored_fixture_has_native_titles_prose_toc_and_boundaries() {
    let doc = parse(r"Before.\input{data/comments}\input{data/resolution}After.");
    for command in ["comments", "resolution"] {
        let expected = page(&doc, command);
        assert!(expected.page_break_before && expected.page_break_after);
        assert_eq!(expected.signature_start(), expected.blocks.len());
        assert!(!expected.blocks.is_empty());
    }
    let xml = native(&doc);
    let tree = fromstring(&xml).unwrap();
    for title in ["指导教师评语", "答辩委员会决议书"] {
        let titles: Vec<_> = tree
            .iter(Some(&qn("w:p")))
            .into_iter()
            .filter(|p| paragraph_text(p) == title)
            .collect();
        assert_eq!(titles.len(), 1);
        let properties = titles[0].find(&qn("w:pPr")).unwrap();
        assert_eq!(
            properties
                .find(&qn("w:pStyle"))
                .and_then(|s| s.get(&qn("w:val"))),
            Some("Heading1")
        );
        assert_eq!(
            properties
                .find(&qn("w:numPr"))
                .and_then(|pr| pr.find(&qn("w:numId")))
                .and_then(|n| n.get(&qn("w:val"))),
            Some("0")
        );
        assert!(properties.find(&qn("w:pageBreakBefore")).is_some());
        let spacing = properties.find(&qn("w:spacing")).unwrap();
        assert_eq!(spacing.get(&qn("w:line")), Some("416"));
        assert_eq!(spacing.get(&qn("w:before")), Some("540"));
        assert_eq!(spacing.get(&qn("w:after")), Some("540"));
    }
    let recovered = read_docx(&package(xml, None), None).unwrap();
    assert!(text(&recovered).contains("论文提出了"));
    for command in ["comments", "resolution"] {
        assert!(
            page(&recovered, command).page_break_before
                && page(&recovered, command).page_break_after
        );
    }
    let latex = tex2word_latex::write_latex(&recovered).unwrap();
    assert!(latex.contains(r"\addcontentsline{toc}"));
    assert!(!latex.contains(r"\begin{comments}") && !latex.contains(r"\begin{resolution}"));
    assert!(!latex.contains(r"\thispagestyle{empty}"));
}
#[test]
fn native_text_edits_and_paragraph_deletion_win_with_and_without_manifest() {
    let original = parse(
        r"Before.\begin{comments}[name={Original title}]First paragraph.

Delete this paragraph.

Retained paragraph.\end{comments}After.",
    );
    assert_eq!(page(&original, "comments").blocks.len(), 3);
    let mut tree = fromstring(&native(&original)).unwrap();
    let native = content(&mut tree, "comments");
    native
        .children
        .retain(|child| paragraph_text(child) != "Delete this paragraph.");
    edit_text(native);
    let xml = serialize(&tree).unwrap();
    for manifest in [None, Some(&original)] {
        let bytes = package(xml.clone(), manifest);
        let current = read_docx(&bytes, None).unwrap();
        assert_eq!(page(&current, "comments").blocks.len(), 2);
        let latex = tex2word::roundtrip::to_latex(&bytes, true)
            .unwrap()
            .unwrap();
        for retained in [
            "Current title",
            "Edited paragraph.",
            "Retained paragraph.",
            "After.",
        ] {
            assert!(latex.contains(retained), "{latex}");
        }
        for deleted in [
            "Original title",
            "First paragraph.",
            "Delete this paragraph.",
            "指导教师评语",
        ] {
            assert!(!latex.contains(deleted), "{latex}");
        }
        assert!(
            latex.contains(r"Edited paragraph.\par}")
                && latex.contains(r"Retained paragraph.\par}"),
            "native paragraph boundaries must remain independent: {latex}"
        );
    }
}
#[test]
fn deleting_title_and_native_boundaries_does_not_restore_class_defaults() {
    for command in ["comments", "resolution"] {
        let original = parse(&format!(
            r"Before.\begin{{{command}}}Retained body.\end{{{command}}}After."
        ));
        let mut tree = fromstring(&native(&original)).unwrap();
        let native = content(&mut tree, command);
        native.children[0]
            .find_mut(&qn("w:sdtContent"))
            .unwrap()
            .children
            .clear();
        remove_breaks(&mut tree);
        let xml = serialize(&tree).unwrap();
        for manifest in [None, Some(&original)] {
            let bytes = package(xml.clone(), manifest);
            let recovered = read_docx(&bytes, None).unwrap();
            let current = page(&recovered, command);
            assert!(current.title.is_empty());
            assert!(!current.page_break_before && !current.page_break_after);
            let latex = tex2word::roundtrip::to_latex(&bytes, true)
                .unwrap()
                .unwrap();
            assert!(latex.contains("Retained body.") && latex.contains("After."));
            assert!(!latex.contains("指导教师评语") && !latex.contains("答辩委员会决议书"));
            assert!(
                !latex.contains(r"\clearpage")
                    && !latex.contains(r"\newpage")
                    && !latex.contains(r"\chapter*"),
                "{latex}"
            );
        }
    }
}
#[test]
fn removing_each_native_boundary_is_independent_of_the_other() {
    for before in [true, false] {
        let original = parse(r"Before.\begin{resolution}Body.\end{resolution}After.");
        let mut tree = fromstring(&native(&original)).unwrap();
        if before {
            remove_breaks(content(&mut tree, "resolution"));
        } else {
            let body = tree.find_mut(&qn("w:body")).unwrap();
            let tail = body
                .children
                .iter_mut()
                .find(|child| {
                    child
                        .find(&qn("w:sdtPr"))
                        .and_then(|pr| pr.find(&qn("w:tag")))
                        .and_then(|t| t.get(&qn("w:val")))
                        .is_some_and(|tag| tag.contains("class-page-after"))
                })
                .unwrap();
            remove_breaks(tail);
        }
        for manifest in [None, Some(&original)] {
            let bytes = package(serialize(&tree).unwrap(), manifest);
            let doc = read_docx(&bytes, None).unwrap();
            assert_eq!(page(&doc, "resolution").page_break_before, !before);
            assert_eq!(page(&doc, "resolution").page_break_after, before);
            let latex = tex2word::roundtrip::to_latex(&bytes, true)
                .unwrap()
                .unwrap();
            assert_eq!(latex.matches(r"\clearpage").count(), 1, "{latex}");
        }
    }
}
#[test]
fn changed_ownership_or_unsupported_native_structure_cannot_revive_manifest() {
    let original = parse(r"Before.\begin{comments}Body.\end{comments}After.");
    let xml = String::from_utf8(native(&original)).unwrap();
    let changed = xml.replace("thuthesis-graduate-comments-zh-v1", "unknown-profile");
    for manifest in [None, Some(&original)] {
        assert!(read_docx(&package(changed.as_bytes().to_vec(), manifest), None).is_err());
    }
    assert!(
        tex2word::roundtrip::to_latex(&package(changed.into_bytes(), Some(&original)), true)
            .is_err()
    );
    let mut tree = fromstring(xml.as_bytes()).unwrap();
    content(&mut tree, "comments").children[1]
        .find_mut(&qn("w:sdtContent"))
        .unwrap()
        .children
        .push(Element::new(&qn("w:tbl")));
    assert!(tex2word::roundtrip::to_latex(
        &package(serialize(&tree).unwrap(), Some(&original)),
        true
    )
    .is_err());
}

#[test]
fn native_body_wrappers_cannot_silently_delete_owned_prose() {
    let original = parse(r"Before.\begin{comments}Native body must survive.\end{comments}After.");
    let mut tree = fromstring(&native(&original)).unwrap();
    let native = content(&mut tree, "comments");
    // customXml is a block container permitted inside sdtContent. Retain the
    // complete paragraph SDT, so adding this wrapper never deletes its text.
    let owned = native.children.remove(1);
    let mut wrapper = Element::new(&qn("w:customXml"));
    wrapper.set(&qn("w:element"), "edited-prose");
    wrapper.append(owned);
    native.children.insert(1, wrapper);
    for manifest in [None, Some(&original)] {
        let bytes = package(serialize(&tree).unwrap(), manifest);
        assert!(
            read_docx(&bytes, None).is_err(),
            "an unsupported wrapper cannot silently delete its owned native prose"
        );
        let result = tex2word::roundtrip::to_latex(&bytes, true);
        if manifest.is_some() {
            assert!(
                result.is_err(),
                "the old manifest cannot replace unreadable native prose"
            );
        } else {
            // The public foreign-DOCX API represents an unreadable document
            // as Ok(None), whereas read_docx above reports the actual error.
            assert!(
                matches!(result, Ok(None)),
                "unreadable native content must not become a successful export: {result:?}"
            );
        }
    }
}

#[test]
fn title_and_body_ownership_cannot_hide_additional_native_content() {
    let original = parse(r"\begin{comments}Owned body.\end{comments}");
    for index in [0, 1] {
        let mut tree = fromstring(&native(&original)).unwrap();
        let wrapper = &mut content(&mut tree, "comments").children[index];
        let extra = wrapper.find(&qn("w:sdtContent")).unwrap().clone();
        wrapper.append(extra);
        for manifest in [None, Some(&original)] {
            let bytes = package(serialize(&tree).unwrap(), manifest);
            assert!(
                read_docx(&bytes, None).is_err(),
                "duplicate native content cannot be silently ignored"
            );
            let result = tex2word::roundtrip::to_latex(&bytes, true);
            if manifest.is_some() {
                assert!(result.is_err());
            } else {
                assert!(matches!(result, Ok(None)));
            }
        }
    }
}

#[test]
fn unowned_break_children_require_a_proven_native_break_shape() {
    let original = parse(r"\begin{comments}Retained body.\end{comments}");
    for (marker, active) in [(false, true), (true, true), (true, false)] {
        let mut tree = fromstring(&native(&original)).unwrap();
        let mut paragraph = Element::new(&qn("w:p"));
        if active {
            let mut run = Element::new(&qn("w:r"));
            let mut page_break = Element::new(&qn("w:br"));
            page_break.set(&qn("w:type"), "page");
            run.append(page_break);
            paragraph.append(run);
        }
        let child = if marker {
            let mut wrapper = Element::new(&qn("w:sdt"));
            let mut properties = Element::new(&qn("w:sdtPr"));
            let mut tag = Element::new(&qn("w:tag"));
            tag.set(&qn("w:val"), "tex2word:page-break:newpage");
            properties.append(tag);
            wrapper.append(properties);
            let mut native = Element::new(&qn("w:sdtContent"));
            native.append(paragraph);
            wrapper.append(native);
            wrapper
        } else {
            paragraph
        };
        content(&mut tree, "comments").append(child);
        for manifest in [None, Some(&original)] {
            let bytes = package(serialize(&tree).unwrap(), manifest);
            let current = read_docx(&bytes, None).unwrap();
            assert_eq!(
                page(&current, "comments")
                    .blocks
                    .iter()
                    .filter(|block| matches!(block, Block::PageBreak(_)))
                    .count(),
                usize::from(active)
            );
            let latex = tex2word::roundtrip::to_latex(&bytes, true)
                .unwrap()
                .unwrap();
            assert!(latex.contains("Retained body."));
            assert_eq!(
                latex.contains(r"\newpage"),
                active,
                "removed native breaks cannot be restored by their marker: {latex}"
            );
        }
    }
}

#[test]
fn current_native_prose_formatting_wins_with_and_without_manifest() {
    let original = parse(r"\begin{comments}Editable prose.\end{comments}");
    let mut tree = fromstring(&native(&original)).unwrap();
    let paragraph = &mut content(&mut tree, "comments").children[1]
        .find_mut(&qn("w:sdtContent"))
        .unwrap()
        .children[0];
    let properties = paragraph.find_mut(&qn("w:pPr")).unwrap();
    properties
        .find_mut(&qn("w:ind"))
        .unwrap()
        .set(&qn("w:firstLine"), "0");
    let mut alignment = Element::new(&qn("w:jc"));
    alignment.set(&qn("w:val"), "right");
    properties.append(alignment);
    let run = paragraph
        .children
        .iter_mut()
        .find(|child| child.is(&qn("w:r")))
        .unwrap();
    let properties = run.find_mut(&qn("w:rPr")).unwrap();
    properties
        .find_mut(&qn("w:sz"))
        .unwrap()
        .set(&qn("w:val"), "30");
    properties
        .find_mut(&qn("w:szCs"))
        .unwrap()
        .set(&qn("w:val"), "30");
    properties.append(Element::new(&qn("w:b")));
    let mut color = Element::new(&qn("w:color"));
    color.set(&qn("w:val"), "336699");
    properties.append(color);
    for manifest in [None, Some(&original)] {
        let bytes = package(serialize(&tree).unwrap(), manifest);
        let current = read_docx(&bytes, None).unwrap();
        let Block::Paragraph(paragraph) = &page(&current, "comments").blocks[0] else {
            panic!("native prose lost")
        };
        assert_eq!(paragraph.align.as_deref(), Some("right"));
        assert_eq!(paragraph.indent, Some(false));
        let (mut bold, mut size, mut colored) = (false, false, false);
        walk::for_each_node(&current.blocks, |node| match node {
            walk::NodeRef::Inline(Inline::Emphasis(value)) if value.kind == "bold" => bold = true,
            walk::NodeRef::Inline(Inline::FontSize(value)) if value.half_points == 30 => {
                size = true
            }
            walk::NodeRef::Inline(Inline::Colored(_)) => colored = true,
            _ => {}
        });
        assert!(bold && size && colored, "{current:?}");
        let latex = tex2word::roundtrip::to_latex(&bytes, true)
            .unwrap()
            .unwrap();
        assert!(
            latex.contains("Editable prose.") && latex.contains("336699"),
            "{latex}"
        );
        assert!(
            latex.contains(r"\textbf") && latex.contains(r"\fontsize{15"),
            "{latex}"
        );
        assert!(
            latex.contains(r"\usepackage{xcolor}"),
            "native color must have its required preamble support: {latex}"
        );
    }
}
