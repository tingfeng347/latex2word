//! Audited class-generated prose must be native, owned, and editable.
use tex2word_backend::{DocumentWriter, DocxPackage, WriterOptions};
use tex2word_frontend::docx_reader::read_docx;
use tex2word_ir::{
    json, walk, Block, ConversionReport, Document, FromJson, Inline, Paragraph, ToJson, Value,
};

fn paragraph(text: &str) -> Block {
    Block::Paragraph(Paragraph {
        inlines: vec![Inline::text(text)],
        ..Default::default()
    })
}

fn page() -> Block {
    let value = json::parse(r#"{"@type":"ClassPage","source_command":"copyrightpage","profile":"thuthesis-graduate-copyright-v1","title":[{"@type":"Text","value":"Old authority title"}],"blocks":[{"@type":"Paragraph","inlines":[{"@type":"Text","value":"Old authority body."}],"align":null}],"page_break_before":true,"page_break_after":true}"#).unwrap();
    Block::from_json(&value).expect("audited class page needs an explicit typed IR block")
}

fn native(document: &Document) -> (Vec<u8>, String) {
    let mut report = ConversionReport::default();
    let mut writer = DocumentWriter::new(&mut report, WriterOptions::default());
    let xml = writer.build(document).unwrap();
    let package = DocxPackage {
        document_xml: xml.clone(),
        styles_xml: tex2word_backend::templates::load_styles_xml(),
        numbering_xml: writer.numbering_xml(),
        manifest: None,
        ..Default::default()
    };
    (package.to_bytes(), String::from_utf8(xml).unwrap())
}

fn pages(document: &Document) -> Vec<Value> {
    document
        .blocks
        .iter()
        .map(ToJson::to_json)
        .filter(|value| value.get("@type").and_then(Value::as_str) == Some("ClassPage"))
        .collect()
}

fn read_xml(xml: &str) -> Document {
    let bytes = DocxPackage {
        document_xml: xml.as_bytes().to_vec(),
        ..Default::default()
    }
    .to_bytes();
    read_docx(&bytes, None).unwrap()
}

#[test]
fn class_page_json_native_ownership_and_order_survive_without_manifest() {
    let document = Document {
        blocks: vec![paragraph("Before."), page(), paragraph("After.")],
        ..Default::default()
    };
    assert_eq!(Document::from_json(&document.to_json()).unwrap(), document);
    let (bytes, xml) = native(&document);
    assert!(xml.contains("Old authority title") && xml.contains("Old authority body."));
    assert!(!xml.contains("\\copyrightpage"));
    assert!(
        !xml.contains("w:numPr"),
        "class-generated title must not advance section counters"
    );
    let recovered = read_docx(&bytes, None).unwrap();
    let owned = pages(&recovered);
    assert_eq!(owned.len(), 1);
    assert_eq!(
        owned[0].get("source_command").and_then(Value::as_str),
        Some("copyrightpage")
    );
    assert_eq!(
        owned[0].get("profile").and_then(Value::as_str),
        Some("thuthesis-graduate-copyright-v1")
    );
    assert_eq!(
        owned[0].get("page_break_before").and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        owned[0].get("page_break_after").and_then(Value::as_bool),
        Some(true)
    );
    let latex = tex2word_latex::write_latex(&recovered).unwrap();
    let order = [
        "Before.",
        "Old authority title",
        "Old authority body.",
        "After.",
    ]
    .map(|text| latex.find(text).unwrap());
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{latex}");
}

#[test]
fn native_class_page_title_and_body_edits_survive_reconciliation() {
    for (command, profile, default_indent) in [
        ("copyrightpage", "thuthesis-graduate-copyright-v1", "560"),
        ("statement", "thuthesis-graduate-statement-v1", "480"),
    ] {
        let mut owned = page();
        let Block::ClassPage(class_page) = &mut owned else {
            unreachable!()
        };
        class_page.source_command = command.into();
        class_page.profile = profile.into();
        let original = Document {
            blocks: vec![owned, paragraph("After.")],
            ..Default::default()
        };
        let (_, xml) = native(&original);
        let edited_xml = xml
            .replace("Old authority title", "Edited authority title")
            .replace("Old authority body.", "Edited authority body.");
        assert_ne!(edited_xml, xml);
        let native_indent = format!("<w:ind w:firstLine=\"{default_indent}\"/>");
        assert!(
            edited_xml.contains(&native_indent),
            "{command} must emit its actual first-line indent"
        );
        for (label, changed, expected) in [
            ("default", edited_xml.clone(), None),
            (
                "zero",
                edited_xml.replace(&native_indent, "<w:ind w:firstLine=\"0\"/>"),
                Some(false),
            ),
            (
                "deleted",
                edited_xml.replace(&native_indent, ""),
                Some(false),
            ),
        ] {
            if label != "default" {
                assert_ne!(
                    changed, edited_xml,
                    "the test must edit the native indentation"
                );
            }
            let current = read_xml(&changed);
            let body = current
                .blocks
                .iter()
                .find_map(|block| match block {
                    Block::ClassPage(page) => page.blocks.iter().find_map(|block| match block {
                        Block::Paragraph(body) => Some(body),
                        _ => None,
                    }),
                    _ => None,
                })
                .expect("the current editable body paragraph must survive");
            assert_eq!(body.indent, expected, "{command}/{label}");
            let merged = tex2word::roundtrip::reconcile_blocks(&original.blocks, &current.blocks);
            let recovered = Document {
                blocks: merged,
                ..Default::default()
            };
            let latex = tex2word_latex::write_latex(&recovered).unwrap();
            assert!(
                latex.contains("Edited authority title")
                    && latex.contains("Edited authority body."),
                "{latex}"
            );
            assert!(
                !latex.contains("Old authority title") && !latex.contains("Old authority body.")
            );
            assert!(
                !latex.contains(r"\copyrightpage") && !latex.contains(r"\statement"),
                "an opaque source call must not revive old class prose"
            );
            let (_, exported) = native(&recovered);
            if expected == Some(false) {
                assert!(
                    !exported.contains(&native_indent),
                    "{command}/{label}: the manifest restored the old indent"
                );
                assert!(
                    latex.contains(r"\noindent Edited authority body."),
                    "{command}/{label}: the reverse export restored the old indent: {latex}"
                );
            } else {
                assert!(
                    exported.contains(&native_indent),
                    "{command}: an unchanged native indent must survive"
                );
            }
        }
        let unsupported = DocxPackage {
            document_xml: edited_xml
                .replace(&native_indent, "<w:ind w:firstLine=\"1\"/>")
                .into_bytes(),
            ..Default::default()
        }
        .to_bytes();
        assert!(
            read_docx(&unsupported, None).is_err(),
            "{command}: an unrepresentable native indent must fail explicitly"
        );
    }
}

#[test]
fn class_page_walk_visits_title_and_body_in_reading_order() {
    let mut values = Vec::new();
    walk::for_each_node(&[page()], |node| {
        if let walk::NodeRef::Inline(Inline::Text(text)) = node {
            values.push(text.value.clone());
        }
    });
    assert_eq!(values, ["Old authority title", "Old authority body."]);
}

#[test]
fn unknown_native_class_page_profile_is_rejected() {
    let document = Document {
        blocks: vec![page()],
        ..Default::default()
    };
    let (_, xml) = native(&document);
    let changed = xml.replace("thuthesis-graduate-copyright-v1", "unknown-class-page-v1");
    assert_ne!(
        changed, xml,
        "native ownership needs the supported source profile"
    );
    let bytes = DocxPackage {
        document_xml: changed.into_bytes(),
        ..Default::default()
    }
    .to_bytes();
    assert!(
        read_docx(&bytes, None).is_err(),
        "unknown native profile cannot recover old class semantics"
    );
}

#[test]
fn deleted_native_page_prose_is_not_restored_from_the_original() {
    let original = Document {
        blocks: vec![page(), paragraph("After.")],
        ..Default::default()
    };
    let (_, xml) = native(&original);
    let changed = xml
        .replace("Old authority title", "")
        .replace("Old authority body.", "");
    let current = read_xml(&changed);
    let merged = tex2word::roundtrip::reconcile_blocks(&original.blocks, &current.blocks);
    let latex = tex2word_latex::write_latex(&Document {
        blocks: merged,
        ..Default::default()
    })
    .unwrap();
    assert!(!latex.contains("Old authority"), "{latex}");
    assert!(
        latex.contains("After."),
        "deleting class prose must preserve following content: {latex}"
    );
}

#[test]
fn deleting_native_page_controls_disables_both_owned_breaks() {
    let original = Document {
        blocks: vec![paragraph("Before."), page(), paragraph("After.")],
        ..Default::default()
    };
    let (_, xml) = native(&original);
    let changed = xml
        .replace("<w:pageBreakBefore w:val=\"1\"/>", "")
        .replace("<w:pageBreakBefore/>", "");
    assert_ne!(changed, xml, "page controls must be native and editable");
    let current = read_xml(&changed);
    let owned = pages(&current);
    assert_eq!(owned.len(), 1);
    for property in ["page_break_before", "page_break_after"] {
        assert_eq!(
            owned[0].get(property).and_then(Value::as_bool),
            Some(false),
            "{property}"
        );
    }
    let merged = tex2word::roundtrip::reconcile_blocks(&original.blocks, &current.blocks);
    let latex = tex2word_latex::write_latex(&Document {
        blocks: merged,
        ..Default::default()
    })
    .unwrap();
    assert!(
        !latex.contains(r"\clearpage") && !latex.contains(r"\newpage"),
        "{latex}"
    );
}

#[test]
fn invalid_native_class_page_cannot_fall_back_to_the_old_manifest() {
    let original = Document {
        blocks: vec![page()],
        ..Default::default()
    };
    let (_, xml) = native(&original);
    let changed = xml.replace("thuthesis-graduate-copyright-v1", "unknown-class-page-v1");
    assert_ne!(changed, xml);
    let bytes = DocxPackage {
        document_xml: changed.into_bytes(),
        manifest: Some(tex2word::roundtrip::build_manifest(&original)),
        ..Default::default()
    }
    .to_bytes();
    assert!(
        tex2word::roundtrip::to_latex(&bytes, true).is_err(),
        "reconciliation must report an unknown native profile instead of reviving old prose"
    );
}

#[test]
fn unsupported_class_page_body_wrappers_cannot_silently_delete_prose() {
    use tex2word_ooxml::{
        parse::fromstring,
        xml::{qn, serialize, Element},
    };
    for (command, profile) in [
        ("copyrightpage", "thuthesis-graduate-copyright-v1"),
        ("statement", "thuthesis-graduate-statement-v1"),
    ] {
        let mut owned = page();
        let Block::ClassPage(class_page) = &mut owned else {
            unreachable!()
        };
        class_page.source_command = command.into();
        class_page.profile = profile.into();
        let original = Document {
            blocks: vec![owned, paragraph("After.")],
            ..Default::default()
        };
        let (_, xml) = native(&original);
        let mut tree = fromstring(xml.as_bytes()).unwrap();
        let body = tree.find_mut(&qn("w:body")).unwrap();
        let content = body
            .children
            .iter_mut()
            .find_map(|child| {
                child
                    .find(&qn("w:sdtPr"))
                    .and_then(|properties| properties.find(&qn("w:tag")))
                    .and_then(|tag| tag.get(&qn("w:val")))
                    .is_some_and(|tag| tag.starts_with("tex2word:class-page:1:"))
                    .then(|| child.find_mut(&qn("w:sdtContent")))
                    .flatten()
            })
            .unwrap();
        let owned = content.children.remove(1);
        let mut wrapper = Element::new(&qn("w:customXml"));
        wrapper.set(&qn("w:element"), "edited-prose");
        wrapper.append(owned);
        content.children.insert(1, wrapper);
        let changed = serialize(&tree).unwrap();
        for manifest in [None, Some(tex2word::roundtrip::build_manifest(&original))] {
            let has_manifest = manifest.is_some();
            let bytes = DocxPackage {
                document_xml: changed.clone(),
                manifest,
                ..Default::default()
            }
            .to_bytes();
            assert!(read_docx(&bytes, None).is_err(), "{command}: unsupported ownership wrapper must be rejected before it loses current prose");
            let result = tex2word::roundtrip::to_latex(&bytes, true);
            if has_manifest {
                assert!(
                    result.is_err(),
                    "{command}: an unsupported wrapper cannot revive the manifest"
                );
            } else {
                assert!(
                    matches!(result, Ok(None)),
                    "{command}: unreadable native content must not become a successful export"
                );
            }
        }
    }
}

#[test]
fn clearing_the_first_real_copyright_paragraph_preserves_later_prose_and_signatures() {
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    let (original, _) = tex2word_frontend::parser::parse_document(
        r"\documentclass[degree=master]{thuthesis}\begin{document}\copyrightpage After.\end{document}",
        directory.to_str().unwrap(), None,
    ).unwrap();
    assert_eq!(pages(&original).len(), 1);
    let (_, xml) = native(&original);
    let deleted = "本人完全了解清华大学有关保留、使用学位论文的规定，即：";
    assert!(xml.contains(deleted));
    let current = read_xml(&xml.replace(deleted, ""));
    let merged = tex2word::roundtrip::reconcile_blocks(&original.blocks, &current.blocks);
    let latex = tex2word_latex::write_latex(&Document {
        blocks: merged,
        ..Default::default()
    })
    .unwrap();
    assert!(!latex.contains(deleted), "{latex}");
    for retained in [
        "清华大学拥有",
        "本人保证遵守上述规定。",
        "作者签名：",
        "导师签名：",
        "After.",
    ] {
        assert!(latex.contains(retained), "lost {retained}: {latex}");
    }
}

#[test]
fn detached_empty_after_marker_cannot_restore_a_deleted_native_break() {
    use tex2word_ooxml::{
        parse::fromstring,
        xml::{qn, serialize, Element},
    };
    fn remove_breaks(node: &mut Element) {
        node.children
            .retain(|child| !child.is(&qn("w:pageBreakBefore")));
        for child in &mut node.children {
            remove_breaks(child);
        }
    }
    let original = Document {
        blocks: vec![page(), paragraph("After.")],
        ..Default::default()
    };
    let (_, xml) = native(&original);
    let mut tree = fromstring(xml.as_bytes()).unwrap();
    let body = tree.find_mut(&qn("w:body")).unwrap();
    let index = body
        .children
        .iter()
        .position(|child| {
            child
                .find(&qn("w:sdtPr"))
                .and_then(|pr| pr.find(&qn("w:tag")))
                .and_then(|tag| tag.get(&qn("w:val")))
                .is_some_and(|tag| tag.contains("class-page-after"))
        })
        .expect("page-after must bind the following real paragraph");
    let mut moved = std::mem::take(
        &mut body.children[index]
            .find_mut(&qn("w:sdtContent"))
            .unwrap()
            .children,
    );
    assert!(!moved.is_empty());
    for node in &mut moved {
        remove_breaks(node);
    }
    for (offset, node) in moved.into_iter().enumerate() {
        body.children.insert(index + 1 + offset, node);
    }
    let bytes = DocxPackage {
        document_xml: serialize(&tree).unwrap(),
        manifest: Some(tex2word::roundtrip::build_manifest(&original)),
        ..Default::default()
    }
    .to_bytes();
    match read_docx(&bytes, None) {
        Ok(document) => {
            assert_eq!(
                pages(&document)[0]
                    .get("page_break_after")
                    .and_then(Value::as_bool),
                Some(false)
            );
            let latex = tex2word::roundtrip::to_latex(&bytes, true)
                .unwrap()
                .unwrap();
            assert_eq!(
                latex.matches(r"\clearpage").count(),
                1,
                "only the untouched page-before may remain: {latex}"
            );
        }
        Err(_) => assert!(
            tex2word::roundtrip::to_latex(&bytes, true).is_err(),
            "a detached native binding must not fall back to cached source pagination"
        ),
    }
}

#[test]
fn native_inline_line_break_edits_are_preserved_or_explicitly_rejected() {
    let original = Document {
        blocks: vec![page()],
        ..Default::default()
    };
    let (_, xml) = native(&original);
    let changed = xml.replace(
        "Old authority body.",
        "Old</w:t><w:br/><w:t> authority body.",
    );
    assert_ne!(changed, xml);
    let bytes = DocxPackage {
        document_xml: changed.into_bytes(),
        manifest: Some(tex2word::roundtrip::build_manifest(&original)),
        ..Default::default()
    }
    .to_bytes();
    match read_docx(&bytes, None) {
        Ok(document) => {
            let json = format!("{:?}", document.to_json());
            assert!(
                json.contains("LineBreak"),
                "native Shift+Enter was silently discarded: {json}"
            );
        }
        Err(_) => assert!(
            tex2word::roundtrip::to_latex(&bytes, true).is_err(),
            "unsupported current inline edits must not fall back to cached source"
        ),
    }
}

#[test]
fn copyright_after_and_next_abstract_keep_their_shared_native_control() {
    let original = Document {
        blocks: vec![
            page(),
            Block::AbstractSection(tex2word_ir::AbstractSection {
                source_environment: "abstract".into(),
                title: Some(vec![Inline::text("Next summary")]),
                blocks: vec![paragraph("Summary body.")],
                page_break_before: true,
            }),
        ],
        ..Default::default()
    };
    let (bytes, xml) = native(&original);
    let tree = tex2word_ooxml::parse::fromstring(xml.as_bytes()).unwrap();
    assert_eq!(
        tree.iter(Some(&tex2word_ooxml::xml::qn("w:pageBreakBefore")))
            .len(),
        2,
        "the next abstract shares one control with the preceding page-after"
    );
    let current = read_docx(&bytes, None).unwrap();
    assert_eq!(
        pages(&current)[0]
            .get("page_break_after")
            .and_then(Value::as_bool),
        Some(true)
    );
    let summary = current
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::AbstractSection(summary) => Some(summary),
            _ => None,
        })
        .expect("following native abstract was lost");
    assert!(
        summary.page_break_before,
        "consuming copyright.after must not disable the abstract's owner"
    );
}

#[test]
fn edited_native_signature_exports_rules_and_rejects_unknown_tab_structure() {
    use tex2word_ooxml::{parse::fromstring, xml::qn};
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    let (original, _) = tex2word_frontend::parser::parse_document(
        r"\documentclass[degree=master]{thuthesis}\begin{document}\copyrightpage\statement\end{document}",
        directory.to_str().unwrap(), None,
    ).unwrap();
    let (_, xml) = native(&original);
    let tree = fromstring(xml.as_bytes()).unwrap();
    let signatures: Vec<_> = tree
        .iter(Some(&qn("w:sdt")))
        .into_iter()
        .filter(|control| {
            control
                .find(&qn("w:sdtPr"))
                .and_then(|properties| properties.find(&qn("w:tag")))
                .and_then(|tag| tag.get(&qn("w:val")))
                .is_some_and(|tag| {
                    matches!(
                        tag,
                        "tex2word:class-page-paragraph:1:signature"
                            | "tex2word:class-page-paragraph:1:date"
                    )
                })
        })
        .collect();
    assert_eq!(
        signatures.len(),
        3,
        "both copyright rows and the statement row need native signatures"
    );
    for signature in signatures {
        let paragraph = signature
            .find(&qn("w:sdtContent"))
            .unwrap()
            .find(&qn("w:p"))
            .unwrap();
        let stops = paragraph
            .find(&qn("w:pPr"))
            .unwrap()
            .find(&qn("w:tabs"))
            .unwrap();
        assert!(
            !stops.children.is_empty(),
            "signature positions must remain native tab stops"
        );
        assert!(
            stops
                .children
                .iter()
                .all(|tab| tab.get(&qn("w:leader")) == Some("none")),
            "underscore leaders export spurious underscore glyphs in WPS"
        );
        let underlined_tabs = paragraph
            .iter(Some(&qn("w:r")))
            .into_iter()
            .filter(|run| {
                run.find(&qn("w:tab")).is_some()
                    && run
                        .find(&qn("w:rPr"))
                        .and_then(|properties| properties.find(&qn("w:u")))
                        .is_some()
            })
            .count();
        assert_eq!(
            underlined_tabs, 2,
            "each signature row must retain two real underlined tab runs"
        );
    }
    let edited = xml.replace("签</w:t>", "Edited signature</w:t>");
    assert_ne!(
        edited, xml,
        "the test must edit the current native signature text"
    );
    let package = |document_xml: &str| {
        DocxPackage {
            document_xml: document_xml.as_bytes().to_vec(),
            manifest: Some(tex2word::roundtrip::build_manifest(&original)),
            ..Default::default()
        }
        .to_bytes()
    };
    let latex = tex2word::roundtrip::to_latex(&package(&edited), true)
        .unwrap()
        .expect("the native package has a manifest");
    assert!(
        latex.contains("Edited signature"),
        "native signature edits were lost: {latex}"
    );
    assert!(
        !latex.contains('\t'),
        "literal tabs become collapsible TeX whitespace: {latex}"
    );
    assert_eq!(
        latex.matches(r"\rule[-0.3ex]").count(),
        6,
        "all native signature lines need visible rules: {latex}"
    );
    assert!(
        latex.contains(r"\hspace*{\dimen0}"),
        "native tab boundaries need explicit spacing: {latex}"
    );
    assert!(
        !latex.contains(r"\statement"),
        "the original class command must not revive old signature text"
    );

    let unsupported = edited.replacen("<w:tab/>", "", 1);
    assert_ne!(unsupported, edited, "the test must remove one native tab");
    let bytes = package(&unsupported);
    let current = read_docx(&bytes, None).expect("removing a run tab leaves editable native prose");
    assert!(
        tex2word_latex::write_latex(&current).is_err(),
        "unknown tab structure cannot silently lose signature layout"
    );
    assert!(
        tex2word::roundtrip::to_latex(&bytes, true).is_err(),
        "the manifest cannot restore old signature layout"
    );
}
