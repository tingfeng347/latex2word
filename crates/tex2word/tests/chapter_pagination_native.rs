//! Source-owned chapters retain native pagination and Word edits without guessing.
use tex2word_backend::{DocumentWriter, DocxPackage, WriterOptions};
use tex2word_frontend::docx_reader::read_docx;
use tex2word_ir::{
    Block, ConversionReport, Document, FromJson, Heading, Inline, LineBreak, Math, PageBreak,
    Paragraph, ToJson, Value,
};
use tex2word_ooxml::{parse::fromstring, xml::qn};

fn paragraph(text: &str) -> Block {
    Block::Paragraph(Paragraph {
        inlines: vec![Inline::text(text)],
        ..Default::default()
    })
}

fn chapter(text: &str, numbered: bool, page: bool) -> Block {
    Block::Heading(Heading {
        level: 1,
        inlines: vec![Inline::text(text)],
        label: Some("chapteranchor".into()),
        numbered,
        source_command: Some("chapter".into()),
        page_break_before: page,
        ..Default::default()
    })
}

fn profiled_chapter(text: &str, label: Option<&str>, class_size: i64) -> Block {
    Block::Heading(Heading {
        level: 1,
        inlines: vec![Inline::text(text)],
        numbered: label.is_some(),
        source_command: Some("chapter".into()),
        page_break_before: true,
        chapter_profile: Some("latex-base-book-report-v2".into()),
        chapter_label: label.map(str::to_string),
        chapter_class_size: Some(class_size),
        ..Default::default()
    })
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

fn package(xml: &str, manifest: Option<&Document>) -> Vec<u8> {
    DocxPackage {
        document_xml: xml.as_bytes().to_vec(),
        styles_xml: tex2word_backend::templates::load_styles_xml(),
        manifest: manifest.map(tex2word::roundtrip::build_manifest),
        ..Default::default()
    }
    .to_bytes()
}

fn headings(document: &Document) -> Vec<&Heading> {
    document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Heading(heading) => Some(heading),
            _ => None,
        })
        .collect()
}

fn body(latex: &str) -> &str {
    latex.split_once("\\begin{document}").unwrap().1
}

fn disable_controls(xml: &str, false_value: bool) -> String {
    let replacement = if false_value {
        "<w:pageBreakBefore w:val=\"0\"/>"
    } else {
        ""
    };
    let changed = xml
        .replace("<w:pageBreakBefore w:val=\"1\"/>", replacement)
        .replace("<w:pageBreakBefore/>", replacement);
    assert_ne!(
        changed, xml,
        "the test must actually edit the native control"
    );
    changed
}

#[test]
fn heading_json_keeps_legacy_defaults_and_explicit_source_fields() {
    let legacy = Heading::default().to_json();
    assert!(legacy.get("source_command").is_none());
    assert!(legacy.get("page_break_before").is_none());
    let read = Heading::from_json(&Value::Object(vec![
        ("@type".into(), Value::Str("Heading".into())),
        ("level".into(), Value::Int(1)),
    ]))
    .unwrap();
    assert_eq!(read.source_command, None);
    assert!(!read.page_break_before);
    let document = Document {
        blocks: vec![
            chapter("First", true, true),
            chapter("Second", false, false),
        ],
        ..Default::default()
    };
    assert_eq!(Document::from_json(&document.to_json()).unwrap(), document);
}

#[test]
fn native_chapters_keep_styles_numbering_bookmarks_and_manifestless_identity() {
    let document = Document {
        blocks: vec![
            paragraph("Before."),
            chapter("Numbered", true, true),
            paragraph("Body."),
            chapter("Starred", false, true),
        ],
        ..Default::default()
    };
    let (bytes, xml) = native(&document);
    let root = fromstring(xml.as_bytes()).unwrap();
    assert_eq!(
        root.iter(Some(&qn("w:p"))).len(),
        4,
        "no blank pagination paragraphs"
    );
    assert_eq!(root.iter(Some(&qn("w:pageBreakBefore"))).len(), 2);
    assert_eq!(root.iter(Some(&qn("w:br"))).len(), 0);
    assert_eq!(
        xml.matches("w:val=\"tex2word:heading:1:chapter:page-break-before\"")
            .count(),
        2
    );
    let paragraphs = root.iter(Some(&qn("w:p")));
    let numbered = paragraphs
        .iter()
        .find(|p| p.itertext().contains("Numbered"))
        .unwrap();
    let starred = paragraphs
        .iter()
        .find(|p| p.itertext().contains("Starred"))
        .unwrap();
    assert_eq!(
        numbered
            .find(&qn("w:pPr"))
            .unwrap()
            .find(&qn("w:pStyle"))
            .unwrap()
            .get(&qn("w:val")),
        Some("Heading1")
    );
    assert!(numbered
        .find(&qn("w:pPr"))
        .unwrap()
        .find(&qn("w:numPr"))
        .is_some());
    assert_eq!(
        starred
            .find(&qn("w:pPr"))
            .unwrap()
            .find(&qn("w:pStyle"))
            .unwrap()
            .get(&qn("w:val")),
        Some("UnnumberedHeading1")
    );
    assert!(starred
        .find(&qn("w:pPr"))
        .unwrap()
        .find(&qn("w:numPr"))
        .is_none());
    assert!(numbered.find(&qn("w:bookmarkStart")).is_some());
    assert!(numbered.find(&qn("w:bookmarkEnd")).is_some());
    let recovered = read_docx(&bytes, None).unwrap();
    assert!(
        recovered.book,
        "a trusted source chapter must select a compilable report class"
    );
    assert_eq!(recovered.blocks.len(), 4);
    let recovered = headings(&recovered);
    assert_eq!(recovered.len(), 2);
    assert!(recovered[0].numbered);
    assert!(!recovered[1].numbered);
    assert!(recovered.iter().all(
        |heading| heading.source_command.as_deref() == Some("chapter") && heading.page_break_before
    ));
    assert!(recovered
        .iter()
        .all(|heading| heading.label.as_deref() == Some("chapteranchor")));
}

#[test]
fn proven_base_chapters_emit_searchable_split_title_without_word_auto_numbering() {
    let document = Document {
        blocks: vec![
            profiled_chapter("Alpha", Some("Chapter 1"), 12),
            profiled_chapter("Starred", None, 11),
        ],
        ..Default::default()
    };
    let (bytes, xml) = native(&document);
    let root = fromstring(xml.as_bytes()).unwrap();
    let paragraphs = root.iter(Some(&qn("w:p")));
    assert_eq!(paragraphs.len(), 3);
    let label = paragraphs[0];
    assert_eq!(label.itertext(), "Chapter 1");
    let label_ppr = label.find(&qn("w:pPr")).unwrap();
    assert_eq!(
        label_ppr.find(&qn("w:pStyle")).unwrap().get(&qn("w:val")),
        Some("Normal")
    );
    assert!(
        label_ppr.find(&qn("w:numPr")).is_none(),
        "chapter label must be actual searchable text"
    );
    let label_spacing = label_ppr.find(&qn("w:spacing")).unwrap();
    assert_eq!(label_spacing.get(&qn("w:before")), Some("1520"));
    assert_eq!(label_spacing.get(&qn("w:after")), Some("400"));
    assert_eq!(label_spacing.get(&qn("w:line")), Some("600"));
    assert_eq!(
        label
            .iter(Some(&qn("w:sz")))
            .into_iter()
            .filter_map(|node| node.get(&qn("w:val")).map(str::to_string))
            .collect::<Vec<_>>(),
        ["50"]
    );

    let title = paragraphs[1];
    assert_eq!(title.itertext(), "Alpha");
    let title_ppr = title.find(&qn("w:pPr")).unwrap();
    assert_eq!(
        title_ppr.find(&qn("w:pStyle")).unwrap().get(&qn("w:val")),
        Some("Heading1")
    );
    let title_spacing = title_ppr.find(&qn("w:spacing")).unwrap();
    assert_eq!(title_spacing.get(&qn("w:before")), Some("0"));
    assert_eq!(title_spacing.get(&qn("w:after")), Some("800"));
    assert_eq!(title_spacing.get(&qn("w:line")), Some("600"));
    assert_eq!(
        title
            .iter(Some(&qn("w:sz")))
            .into_iter()
            .filter_map(|node| node.get(&qn("w:val")).map(str::to_string))
            .collect::<Vec<_>>(),
        ["50"]
    );

    let starred = paragraphs[2];
    assert_eq!(starred.itertext(), "Starred");
    assert_eq!(
        starred.iter(Some(&qn("w:br"))).len(),
        0,
        "starred chapters have no synthesized chapter label"
    );
    assert_eq!(
        starred
            .find(&qn("w:pPr"))
            .unwrap()
            .find(&qn("w:spacing"))
            .unwrap()
            .get(&qn("w:before")),
        Some("1520")
    );
    assert_eq!(
        starred
            .find(&qn("w:pPr"))
            .unwrap()
            .find(&qn("w:spacing"))
            .unwrap()
            .get(&qn("w:line")),
        Some("600")
    );
    assert_eq!(
        starred
            .iter(Some(&qn("w:sz")))
            .into_iter()
            .filter_map(|node| node.get(&qn("w:val")).map(str::to_string))
            .collect::<Vec<_>>(),
        ["50"]
    );

    let recovered = read_docx(&bytes, None).unwrap();
    let recovered = headings(&recovered);
    assert_eq!(recovered.len(), 2);
    assert!(recovered
        .iter()
        .all(|heading| heading.source_command.as_deref() == Some("chapter")));
    assert_eq!(recovered[0].chapter_label.as_deref(), Some("Chapter 1"));
    assert_eq!(
        recovered[0].inlines,
        vec![Inline::text("Alpha")],
        "profile-generated bold and size must not leak into source title IR"
    );
    assert_eq!(recovered[1].chapter_label, None);
    assert_eq!(recovered[1].inlines, vec![Inline::text("Starred")]);
}

#[test]
fn legacy_v1_chapter_layout_reads_and_reexports_without_recalibration() {
    for size in [10, 11, 12] {
        for label in [Some("Chapter 1"), None] {
            let mut block = profiled_chapter("Legacy title", label, size);
            let Block::Heading(heading) = &mut block else {
                unreachable!()
            };
            heading.chapter_profile = Some("latex-base-book-report-v1".into());
            let document = Document {
                blocks: vec![block],
                ..Default::default()
            };
            let (_, xml) = native(&document);
            // Reproduce the exact v1 layout shipped in 023, independent of
            // the current writer's default: numbered label before=1000;
            // starred title before=0. The numbered title also remains 0.
            let before = if label.is_some() { "1000" } else { "0" };
            let legacy_xml = xml.replace("w:before=\"1520\"", &format!("w:before=\"{before}\""));
            assert!(legacy_xml.contains(&format!("w:before=\"{before}\"")));
            let recovered = read_docx(&package(&legacy_xml, None), None).unwrap();
            let recovered_heading = headings(&recovered)[0];
            assert_eq!(
                recovered_heading.chapter_profile.as_deref(),
                Some("latex-base-book-report-v1")
            );
            assert_eq!(recovered_heading.chapter_class_size, Some(size));
            assert_eq!(recovered_heading.chapter_label.as_deref(), label);
            assert_eq!(
                recovered_heading.inlines,
                vec![Inline::text("Legacy title")]
            );
            let (_, reexported) = native(&recovered);
            let root = fromstring(reexported.as_bytes()).unwrap();
            let first = root.iter(Some(&qn("w:p")))[0];
            assert_eq!(
                first
                    .find(&qn("w:pPr"))
                    .unwrap()
                    .find(&qn("w:spacing"))
                    .unwrap()
                    .get(&qn("w:before")),
                Some(before)
            );
            assert!(reexported.contains("chapter:latex-base-book-report-v1:"));
        }
    }
}

#[test]
fn chapter_layout_versions_reject_each_others_spacing_and_partial_migrations() {
    for profile in ["latex-base-book-report-v1", "latex-base-book-report-v2"] {
        let mut numbered = profiled_chapter("Numbered", Some("Chapter 1"), 12);
        let mut starred = profiled_chapter("Starred", None, 12);
        for block in [&mut numbered, &mut starred] {
            let Block::Heading(heading) = block else {
                unreachable!()
            };
            heading.chapter_profile = Some(profile.into());
        }
        let document = Document {
            blocks: vec![numbered, starred],
            ..Default::default()
        };
        let (bytes, xml) = native(&document);
        assert!(read_docx(&bytes, None).is_ok());
        let legacy = profile.ends_with("-v1");
        let (label_before, wrong_label) = if legacy {
            ("1000", "1520")
        } else {
            ("1520", "1000")
        };
        let changed_label = xml.replacen(
            &format!("w:before=\"{label_before}\""),
            &format!("w:before=\"{wrong_label}\""),
            1,
        );
        assert_ne!(changed_label, xml, "the native label must be edited");
        assert!(
            read_docx(&package(&changed_label, None), None).is_err(),
            "{profile} must reject a partially migrated label"
        );
        let (star_before, wrong_star) = if legacy { ("0", "1520") } else { ("1520", "0") };
        let star_spacing = format!("w:before=\"{star_before}\"");
        let star_offset = xml.rfind(&star_spacing).unwrap();
        let changed_star = format!(
            "{}{}",
            &xml[..star_offset],
            xml[star_offset..].replacen(&star_spacing, &format!("w:before=\"{wrong_star}\""), 1)
        );
        assert_ne!(changed_star, xml, "the native starred title must be edited");
        assert!(
            read_docx(&package(&changed_star, None), None).is_err(),
            "{profile} must reject a partially migrated starred title"
        );
        let changed_tag = xml.replace(
            profile,
            if legacy {
                "latex-base-book-report-v2"
            } else {
                "latex-base-book-report-v1"
            },
        );
        assert!(
            read_docx(&package(&changed_tag, None), None).is_err(),
            "{profile} spacing must not be accepted under the other tag"
        );
    }
}

#[test]
fn profiled_chapter_title_soft_break_is_not_confused_with_its_label() {
    let mut title = profiled_chapter("First line", Some("Chapter 2"), 10);
    let Block::Heading(heading) = &mut title else {
        unreachable!()
    };
    heading.inlines = vec![
        Inline::text("First line"),
        Inline::LineBreak(LineBreak::default()),
        Inline::text("Second line"),
    ];
    let document = Document {
        blocks: vec![title],
        ..Default::default()
    };
    let (bytes, xml) = native(&document);
    let root = fromstring(xml.as_bytes()).unwrap();
    let paragraphs = root.iter(Some(&qn("w:p")));
    assert_eq!(paragraphs.len(), 2);
    assert_eq!(paragraphs[0].itertext(), "Chapter 2");
    assert_eq!(paragraphs[1].itertext(), "First lineSecond line");
    assert_eq!(paragraphs[1].iter(Some(&qn("w:br"))).len(), 1);

    let recovered = read_docx(&bytes, None).unwrap();
    let heading = headings(&recovered)[0];
    assert_eq!(heading.chapter_label.as_deref(), Some("Chapter 2"));
    assert_eq!(
        heading.inlines,
        vec![
            Inline::text("First line"),
            Inline::LineBreak(LineBreak::default()),
            Inline::text("Second line")
        ]
    );
}

#[test]
fn unpaged_source_chapter_does_not_gain_a_native_or_implicit_latex_break() {
    let document = Document {
        blocks: vec![paragraph("Before."), chapter("Same page", false, false)],
        ..Default::default()
    };
    let (bytes, xml) = native(&document);
    assert!(!xml.contains("pageBreakBefore"));
    assert!(xml.contains("w:val=\"tex2word:heading:1:chapter\""));
    let recovered = read_docx(&bytes, None).unwrap();
    assert_eq!(
        headings(&recovered)[0].source_command.as_deref(),
        Some("chapter")
    );
    assert!(!headings(&recovered)[0].page_break_before);
    let latex = tex2word_latex::write_latex(&recovered).unwrap();
    assert!(latex.contains("\\documentclass{report}"));
    assert!(body(&latex).contains("\\tex2wordchapterstart\n\\chapter*{Same page}\\label{chapteranchor}\n\\tex2wordchapterfinish"));
    assert!(!body(&latex).contains("\\clearpage"));
    assert!(latex.contains("\\let\\clearpage\\relax"));
    assert!(latex.contains("\\let\\cleardoublepage\\relax"));
    assert!(latex.contains("\\let\\clearpage\\tex2wordsavedclearpage"));
    assert!(latex.contains("\\let\\cleardoublepage\\tex2wordsavedcleardoublepage"));
}

#[test]
fn source_chapter_latex_keeps_numbered_starred_and_page_boundaries() {
    let document = Document {
        blocks: vec![
            paragraph("Before."),
            chapter("Numbered", true, true),
            paragraph("Middle."),
            chapter("Starred", false, false),
            paragraph("After."),
        ],
        ..Default::default()
    };
    let latex = tex2word_latex::write_latex(&document).unwrap();
    assert_eq!(body(&latex).matches("\\clearpage").count(), 1);
    assert!(body(&latex).contains(
        "\\clearpage\n\\tex2wordchapterstart\n\\chapter{Numbered}\\label{chapteranchor}"
    ));
    assert!(body(&latex).contains("\\chapter*{Starred}\\label{chapteranchor}"));
    assert_eq!(body(&latex).matches("\\tex2wordchapterstart").count(), 2);
    assert_eq!(body(&latex).matches("\\tex2wordchapterfinish").count(), 2);
}

#[test]
fn edited_base_appendix_labels_keep_their_native_counter() {
    let mut first = profiled_chapter("A", Some("Appendix A"), 11);
    let mut second = profiled_chapter("B", Some("Appendix B"), 11);
    for block in [&mut first, &mut second] {
        let Block::Heading(heading) = block else {
            unreachable!()
        };
        heading.appendix = true;
        heading.chapter_profile = Some("latex-base-book-report-v2".into());
    }
    let latex = tex2word_latex::write_latex(&Document {
        blocks: vec![first, second],
        ..Default::default()
    })
    .unwrap();
    let source = body(&latex);
    let append = source.find(r"\appendix").unwrap();
    let reset = source.find(r"\setcounter{chapter}{1}").unwrap();
    let second_title = source.find(r"\chapter{B}").unwrap();
    assert!(append < reset && reset < second_title, "{source}");
    assert_eq!(source.matches(r"\appendix").count(), 1);
}

#[test]
fn synthetic_sections_and_parts_do_not_infer_chapter_identity_or_pagination() {
    let document = Document {
        blocks: vec![
            Block::Heading(Heading {
                level: 1,
                inlines: vec![Inline::text("Synthetic")],
                ..Default::default()
            }),
            Block::Heading(Heading {
                level: 1,
                inlines: vec![Inline::text("Part")],
                part: true,
                ..Default::default()
            }),
            Block::Heading(Heading {
                level: 2,
                inlines: vec![Inline::text("Section")],
                ..Default::default()
            }),
        ],
        ..Default::default()
    };
    let (bytes, xml) = native(&document);
    assert!(!xml.contains("tex2word:heading:"));
    assert!(!xml.contains("pageBreakBefore"));
    let recovered = read_docx(&bytes, None).unwrap();
    assert!(!recovered.book);
    assert!(headings(&recovered)
        .iter()
        .all(|heading| heading.source_command.is_none() && !heading.page_break_before));
}

#[test]
fn unsupported_heading_identity_is_reported_and_latex_refuses_to_guess() {
    for heading in [
        Heading {
            level: 1,
            page_break_before: true,
            ..Default::default()
        },
        Heading {
            level: 2,
            source_command: Some("chapter".into()),
            page_break_before: true,
            ..Default::default()
        },
        Heading {
            level: 1,
            part: true,
            source_command: Some("chapter".into()),
            page_break_before: true,
            ..Default::default()
        },
        Heading {
            level: 1,
            source_command: Some("section".into()),
            page_break_before: true,
            ..Default::default()
        },
    ] {
        let document = Document {
            blocks: vec![Block::Heading(heading)],
            ..Default::default()
        };
        let mut report = ConversionReport::default();
        let mut writer = DocumentWriter::new(&mut report, WriterOptions::default());
        let xml = String::from_utf8(writer.build(&document).unwrap()).unwrap();
        assert!(!xml.contains("tex2word:heading:"));
        assert!(!xml.contains("pageBreakBefore"));
        assert!(report
            .warnings()
            .iter()
            .any(|warning| warning.construct == "source-heading"));
        assert!(tex2word_latex::write_latex(&document).is_err());
    }
}

#[test]
fn explicit_break_and_chapter_share_only_one_native_control() {
    for own_page in [false, true] {
        let document = Document {
            blocks: vec![
                paragraph("Before."),
                Block::PageBreak(PageBreak {
                    kind: "clearpage".into(),
                }),
                chapter("Chapter", true, own_page),
                paragraph("After."),
            ],
            ..Default::default()
        };
        let (bytes, xml) = native(&document);
        let root = fromstring(xml.as_bytes()).unwrap();
        assert_eq!(root.iter(Some(&qn("w:pageBreakBefore"))).len(), 1);
        assert_eq!(root.iter(Some(&qn("w:p"))).len(), 3);
        let recovered = read_docx(&bytes, None).unwrap();
        assert_eq!(recovered.blocks.len(), 4);
        assert!(matches!(&recovered.blocks[1], Block::PageBreak(page) if page.kind == "clearpage"));
        assert_eq!(
            headings(&recovered)[0].page_break_before,
            own_page,
            "an external request must not promote an unpaged chapter"
        );
    }
}

#[test]
fn native_control_deletion_and_false_value_disable_shared_owners() {
    let document = Document {
        blocks: vec![
            paragraph("Before."),
            Block::PageBreak(PageBreak {
                kind: "clearpage".into(),
            }),
            chapter("Chapter", true, true),
            paragraph("After."),
        ],
        ..Default::default()
    };
    let (_, xml) = native(&document);
    for false_value in [false, true] {
        let changed = disable_controls(&xml, false_value);
        let recovered = read_docx(&package(&changed, None), None).unwrap();
        assert!(!recovered
            .blocks
            .iter()
            .any(|block| matches!(block, Block::PageBreak(_))));
        assert_eq!(
            headings(&recovered)[0].source_command.as_deref(),
            Some("chapter")
        );
        assert!(!headings(&recovered)[0].page_break_before);
        assert!(!body(&tex2word_latex::write_latex(&recovered).unwrap()).contains("\\clearpage"));
    }
}

#[test]
fn word_inserted_native_break_updates_an_unpaged_source_chapter() {
    let document = Document {
        blocks: vec![chapter("Chapter", true, false)],
        ..Default::default()
    };
    let (_, xml) = native(&document);
    let changed = xml.replace(
        "<w:pStyle w:val=\"Heading1\"/>",
        "<w:pStyle w:val=\"Heading1\"/><w:pageBreakBefore/>",
    );
    assert_ne!(changed, xml);
    let recovered = read_docx(&package(&changed, None), None).unwrap();
    assert!(headings(&recovered)[0].page_break_before);
    assert!(!recovered
        .blocks
        .iter()
        .any(|block| matches!(block, Block::PageBreak(_))));
    let latex = tex2word::roundtrip::to_latex(&package(&changed, Some(&document)), true)
        .unwrap()
        .unwrap();
    assert_eq!(body(&latex).matches("\\clearpage").count(), 1);
}

#[test]
fn shared_native_deletion_and_title_edits_survive_manifest_reconciliation() {
    let document = Document {
        blocks: vec![
            paragraph("Before."),
            Block::PageBreak(PageBreak {
                kind: "clearpage".into(),
            }),
            chapter("Old chapter", true, true),
            paragraph("After."),
        ],
        ..Default::default()
    };
    let (_, xml) = native(&document);
    for false_value in [false, true] {
        let changed = disable_controls(&xml, false_value)
            .replace("Old chapter", "Edited chapter")
            .replace("Before.", "Edited before.");
        let bytes = package(&changed, Some(&document));
        let exact = tex2word::roundtrip::to_latex(&bytes, false)
            .unwrap()
            .unwrap();
        assert!(body(&exact).contains("Old chapter"));
        assert_eq!(body(&exact).matches("\\clearpage").count(), 2);
        let edited = tex2word::roundtrip::to_latex(&bytes, true)
            .unwrap()
            .unwrap();
        assert!(
            body(&edited).contains("Edited before."),
            "adjacent prose and break deletion must both survive: {edited}"
        );
        assert!(
            body(&edited).contains("\\chapter{Edited chapter}\\label{chapteranchor}"),
            "{edited}"
        );
        assert!(!body(&edited).contains("Old chapter"));
        assert!(
            !body(&edited).contains("\\clearpage"),
            "the manifest must not restore either deleted owner: {edited}"
        );
    }
}

#[test]
fn chapter_title_prose_edits_preserve_original_inline_math_with_manifest() {
    let mut heading = match chapter("", true, true) {
        Block::Heading(heading) => heading,
        _ => unreachable!(),
    };
    heading.inlines = vec![
        Inline::text("Old "),
        Inline::Math(Math { latex: "x".into() }),
        Inline::text(" title"),
    ];
    let document = Document {
        blocks: vec![Block::Heading(heading)],
        ..Default::default()
    };
    let (_, xml) = native(&document);
    let changed = disable_controls(&xml, false).replace("Old ", "Edited ");
    let latex = tex2word::roundtrip::to_latex(&package(&changed, Some(&document)), true)
        .unwrap()
        .unwrap();
    assert!(
        body(&latex).contains("\\chapter{Edited $x$ title}\\label{chapteranchor}"),
        "{latex}"
    );
    assert!(!body(&latex).contains("\\clearpage"));
}

#[test]
fn malformed_source_heading_tags_and_structures_are_rejected() {
    let heading =
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter</w:t></w:r></w:p>"#;
    let tagged = |tag: &str, content: &str| {
        format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:sdt><w:sdtPr><w:tag w:val="{tag}"/></w:sdtPr><w:sdtContent>{content}</w:sdtContent></w:sdt></w:body></w:document>"#
        )
    };
    for tag in [
        "tex2word:heading:1:",
        "tex2word:heading:1:section",
        "tex2word:heading:1:chapter:unknown",
        "tex2word:heading:1:chapter:page-break-before:page-break-before",
    ] {
        assert!(
            read_docx(&package(&tagged(tag, heading), None), None).is_err(),
            "{tag}"
        );
    }
    for content in [
        String::new(),
        format!("{heading}{heading}"),
        heading.replace("Heading1", "Normal"),
        heading.replace("Heading1", "Heading2"),
        heading.replace("</w:r>", "<w:br w:type=\"page\"/></w:r>"),
    ] {
        assert!(
            read_docx(
                &package(&tagged("tex2word:heading:1:chapter", &content), None),
                None
            )
            .is_err(),
            "{content}"
        );
    }
}

#[test]
fn damaged_native_chapter_must_not_restore_manifest_content() {
    let document = Document {
        blocks: vec![profiled_chapter("Original title", Some("Chapter 1"), 12)],
        ..Default::default()
    };
    let (_, xml) = native(&document);
    let changed = xml.replace("w:after=\"800\"", "w:after=\"801\"");
    assert_ne!(changed, xml);
    let bytes = package(&changed, Some(&document));
    assert!(read_docx(&bytes, None).is_err());
    assert!(
        tex2word::roundtrip::to_latex(&bytes, true).is_err(),
        "reconciliation must not silently replay a chapter whose native layout was rejected"
    );
    assert!(tex2word::roundtrip::to_latex(&bytes, false)
        .unwrap()
        .unwrap()
        .contains("Original title"));
}

#[test]
fn removed_native_chapter_owner_must_not_restore_its_old_source() {
    let document = Document {
        blocks: vec![chapter("Original title", true, true)],
        ..Default::default()
    };
    let (_, xml) = native(&document);
    let changed = xml.replace(
        "tex2word:heading:1:chapter:page-break-before",
        "foreign:heading",
    );
    assert_ne!(changed, xml);
    let bytes = package(&changed, Some(&document));
    assert!(headings(&read_docx(&bytes, None).unwrap())[0]
        .source_command
        .is_none());
    assert!(
        tex2word::roundtrip::to_latex(&bytes, true).is_err(),
        "a removed source owner must not be silently reconstructed from the manifest"
    );
}

#[test]
fn edited_native_chapter_number_survives_with_and_without_manifest() {
    let document = Document {
        blocks: vec![profiled_chapter("Current title", Some("Chapter 1"), 12)],
        ..Default::default()
    };
    let (_, xml) = native(&document);
    let changed = xml.replace("Chapter 1", "Chapter 7");
    assert_ne!(changed, xml);
    for manifest in [None, Some(&document)] {
        let bytes = package(&changed, manifest);
        assert_eq!(
            headings(&read_docx(&bytes, None).unwrap())[0]
                .chapter_label
                .as_deref(),
            Some("Chapter 7")
        );
        let latex = tex2word::roundtrip::to_latex(&bytes, true)
            .unwrap()
            .unwrap();
        assert!(
            body(&latex).contains("\\setcounter{chapter}{6}"),
            "the current visible number must control the generated chapter: {latex}"
        );
    }
}

#[test]
fn arbitrary_native_chapter_label_is_refused_instead_of_discarded() {
    let document = Document {
        blocks: vec![profiled_chapter("Current title", Some("Chapter 1"), 12)],
        ..Default::default()
    };
    let (_, xml) = native(&document);
    let changed = xml.replace("Chapter 1", "Edited visible label");
    assert_ne!(changed, xml);
    let recovered = read_docx(&package(&changed, None), None).unwrap();
    assert_eq!(
        headings(&recovered)[0].chapter_label.as_deref(),
        Some("Edited visible label")
    );
    assert!(
        tex2word_latex::write_latex(&recovered).is_err(),
        "an unrepresentable visible label must not be silently regenerated"
    );
    assert!(tex2word::roundtrip::to_latex(&package(&changed, Some(&document)), true).is_err());
}

#[test]
fn native_chapter_requires_one_owned_content_container() {
    let document = Document {
        blocks: vec![chapter("Current title", true, false)],
        ..Default::default()
    };
    let (_, xml) = native(&document);
    for changed in [
        xml.replace("<w:sdtContent>", "").replace("</w:sdtContent>", ""),
        xml.replace("</w:sdtContent>", "</w:sdtContent><w:sdtContent><w:p><w:r><w:t>Additional visible content</w:t></w:r></w:p></w:sdtContent>"),
    ] {
        assert_ne!(changed, xml);
        assert!(read_docx(&package(&changed, None), None).is_err(), "missing or duplicate owned content must not disappear");
        assert!(tex2word::roundtrip::to_latex(&package(&changed, Some(&document)), true).is_err());
    }
}
