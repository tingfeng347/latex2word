//! Audited contents pagination uses a native, independently editable boundary.
use tex2word_backend::{DocumentWriter, DocxPackage, WriterOptions};
use tex2word_frontend::docx_reader::read_docx;
use tex2word_ir::{
    Block, ConversionReport, Document, DocumentMeta, FromJson, Heading, Inline, PageBreak,
    Paragraph, TableOfContents, ToJson,
};
use tex2word_ooxml::{parse::fromstring, xml::qn};

fn paragraph(text: &str) -> Block {
    Block::Paragraph(Paragraph {
        inlines: vec![Inline::text(text)],
        ..Default::default()
    })
}

fn contents(page: Option<bool>) -> Block {
    Block::TableOfContents(TableOfContents {
        page_break_before: page,
        ..Default::default()
    })
}

fn heading(text: &str) -> Block {
    Block::Heading(Heading {
        level: 1,
        inlines: vec![Inline::text(text)],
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

fn recovered_contents(document: &Document) -> &TableOfContents {
    let values: Vec<_> = document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::TableOfContents(toc) => Some(toc),
            _ => None,
        })
        .collect();
    assert_eq!(values.len(), 1, "{document:?}");
    values[0]
}

fn body(latex: &str) -> &str {
    latex.split_once("\\begin{document}").unwrap().1
}

fn disable_control(xml: &str, false_value: bool) -> String {
    let replacement = if false_value {
        "<w:pageBreakBefore w:val=\"0\"/>"
    } else {
        ""
    };
    let changed = xml
        .replace("<w:pageBreakBefore w:val=\"1\"/>", replacement)
        .replace("<w:pageBreakBefore/>", replacement);
    assert_ne!(changed, xml);
    changed
}

#[test]
fn toc_json_preserves_legacy_none_and_explicit_true_false() {
    let legacy = TableOfContents::default().to_json();
    assert!(legacy.get("page_break_before").is_none());
    assert_eq!(
        TableOfContents::from_json(&legacy)
            .unwrap()
            .page_break_before,
        None
    );
    for page in [Some(false), Some(true)] {
        let toc = TableOfContents {
            page_break_before: page,
            ..Default::default()
        };
        assert_eq!(
            toc.to_json()
                .get("page_break_before")
                .and_then(|value| value.as_bool()),
            page
        );
        assert_eq!(TableOfContents::from_json(&toc.to_json()).unwrap(), toc);
    }
}

#[test]
fn legacy_contents_keeps_the_existing_native_and_latex_paths() {
    let document = Document {
        book: true,
        blocks: vec![contents(None)],
        ..Default::default()
    };
    let (bytes, xml) = native(&document);
    assert!(!xml.contains("tex2word:toc:"));
    assert!(!xml.contains("pageBreakBefore"));
    let recovered = read_docx(&bytes, None).unwrap();
    assert_eq!(recovered_contents(&recovered).page_break_before, None);
    let latex = tex2word_latex::write_latex(&document).unwrap();
    assert!(body(&latex).contains("\\tableofcontents"));
    assert!(!latex.contains("\\tex2wordchapterstart"));
}

#[test]
fn owned_contents_keeps_live_fields_cached_entries_and_localized_title() {
    for (language, title) in [(None, "Contents"), (Some("zh-CN"), "目录")] {
        let document = Document {
            meta: DocumentMeta {
                language: language.map(str::to_owned),
                ..Default::default()
            },
            blocks: vec![
                paragraph("Before."),
                contents(Some(true)),
                heading("First"),
                heading("Second"),
                paragraph("After."),
            ],
            ..Default::default()
        };
        let (bytes, xml) = native(&document);
        let root = fromstring(xml.as_bytes()).unwrap();
        assert_eq!(
            root.iter(Some(&qn("w:p"))).len(),
            7,
            "do not create a blank pagination paragraph"
        );
        assert_eq!(root.iter(Some(&qn("w:pageBreakBefore"))).len(), 1);
        assert!(xml.contains("w:val=\"tex2word:toc:1:contents:page-break-before\""));
        let title_p = root
            .iter(Some(&qn("w:p")))
            .into_iter()
            .find(|p| p.itertext() == title)
            .unwrap();
        assert!(title_p
            .find(&qn("w:pPr"))
            .unwrap()
            .find(&qn("w:pageBreakBefore"))
            .is_some());
        assert_eq!(xml.matches("TOC ").count(), 1);
        assert_eq!(xml.matches("PAGEREF ").count(), 2);
        assert_eq!(root.iter(Some(&qn("w:hyperlink"))).len(), 2);
        let recovered = read_docx(&bytes, None).unwrap();
        assert_eq!(recovered_contents(&recovered).page_break_before, Some(true));
        assert_eq!(
            recovered.blocks.len(),
            5,
            "cached TOC paragraphs are not independent body prose"
        );
        assert!(matches!(recovered.blocks[1], Block::TableOfContents(_)));
    }
}

#[test]
fn explicit_false_contents_uses_no_native_or_implicit_latex_page_start() {
    for page in [false, true] {
        let document = Document {
            book: true,
            blocks: vec![paragraph("Before."), contents(Some(page))],
            ..Default::default()
        };
        let (bytes, xml) = native(&document);
        assert_eq!(xml.contains("pageBreakBefore"), page);
        let recovered = read_docx(&bytes, None).unwrap();
        assert_eq!(recovered_contents(&recovered).page_break_before, Some(page));
        let latex = tex2word_latex::write_latex(&document).unwrap();
        assert!(body(&latex)
            .contains("\\tex2wordchapterstart\n\\tableofcontents\n\\tex2wordchapterfinish"));
        assert_eq!(
            body(&latex).matches("\\clearpage").count(),
            usize::from(page)
        );
        assert!(latex.contains("\\let\\clearpage\\relax"));
        assert!(latex.contains("\\let\\cleardoublepage\\relax"));
        assert!(latex.contains("\\let\\clearpage\\tex2wordsavedclearpage"));
    }
}

#[test]
fn explicit_break_shares_the_native_control_without_promoting_a_false_toc_owner() {
    for own_page in [false, true] {
        let document = Document {
            blocks: vec![
                paragraph("Before."),
                Block::PageBreak(PageBreak {
                    kind: "clearpage".into(),
                }),
                contents(Some(own_page)),
            ],
            ..Default::default()
        };
        let (bytes, xml) = native(&document);
        assert_eq!(
            fromstring(xml.as_bytes())
                .unwrap()
                .iter(Some(&qn("w:pageBreakBefore")))
                .len(),
            1
        );
        let recovered = read_docx(&bytes, None).unwrap();
        assert!(matches!(&recovered.blocks[1], Block::PageBreak(page) if page.kind == "clearpage"));
        assert_eq!(
            recovered_contents(&recovered).page_break_before,
            Some(own_page)
        );
    }
}

#[test]
fn deleting_a_shared_toc_control_survives_native_and_manifest_recovery() {
    let document = Document {
        book: true,
        blocks: vec![
            paragraph("Before."),
            Block::PageBreak(PageBreak {
                kind: "clearpage".into(),
            }),
            contents(Some(true)),
            paragraph("After."),
        ],
        ..Default::default()
    };
    let (_, xml) = native(&document);
    for false_value in [false, true] {
        let changed = disable_control(&xml, false_value).replace("Before.", "Edited before.");
        let recovered = read_docx(&package(&changed, None), None).unwrap();
        assert_eq!(
            recovered_contents(&recovered).page_break_before,
            Some(false)
        );
        assert!(!recovered
            .blocks
            .iter()
            .any(|block| matches!(block, Block::PageBreak(_))));
        let bytes = package(&changed, Some(&document));
        let exact = tex2word::roundtrip::to_latex(&bytes, false)
            .unwrap()
            .unwrap();
        assert_eq!(body(&exact).matches("\\clearpage").count(), 2);
        let edited = tex2word::roundtrip::to_latex(&bytes, true)
            .unwrap()
            .unwrap();
        assert!(body(&edited).contains("Edited before."));
        assert!(body(&edited)
            .contains("\\tex2wordchapterstart\n\\tableofcontents\n\\tex2wordchapterfinish"));
        assert!(
            !body(&edited).contains("\\clearpage"),
            "the manifest must not revive the deleted boundary: {edited}"
        );
    }
}

#[test]
fn word_added_toc_control_is_read_from_the_actual_native_title() {
    let document = Document {
        blocks: vec![contents(Some(false))],
        ..Default::default()
    };
    let (_, xml) = native(&document);
    let changed = xml.replacen(
        "<w:pStyle w:val=\"Normal\"/>",
        "<w:pStyle w:val=\"Normal\"/><w:pageBreakBefore/>",
        1,
    );
    assert_ne!(changed, xml);
    let recovered = read_docx(&package(&changed, None), None).unwrap();
    assert_eq!(recovered_contents(&recovered).page_break_before, Some(true));
    let latex = tex2word::roundtrip::to_latex(&package(&changed, Some(&document)), true)
        .unwrap()
        .unwrap();
    assert_eq!(body(&latex).matches("\\clearpage").count(), 1);
}

#[test]
fn tagged_toc_rejects_unknown_tags_and_malformed_owned_content() {
    let document = Document {
        blocks: vec![contents(Some(true))],
        ..Default::default()
    };
    let (_, xml) = native(&document);
    for tag in [
        "tex2word:toc:1:",
        "tex2word:toc:1:figures",
        "tex2word:toc:1:tables",
        "tex2word:toc:1:contents:unknown",
        "tex2word:toc:1:contents:page-break-before:page-break-before",
    ] {
        let changed = xml.replace("tex2word:toc:1:contents:page-break-before", tag);
        assert!(read_docx(&package(&changed, None), None).is_err(), "{tag}");
    }
    for changed in [
        xml.replace("TOC ", "UNKNOWN "),
        xml.replace(
            "</w:sdtContent>",
            "<w:p><w:r><w:t>Extra body prose</w:t></w:r></w:p></w:sdtContent>",
        ),
        xml.replace("</w:sdtContent>", "<w:tbl/></w:sdtContent>"),
        xml.replace("<w:tabs>", "<w:pageBreakBefore/><w:tabs>"),
        xml.replace("</w:t>", "</w:t><w:br w:type=\"page\"/>"),
    ] {
        assert!(
            read_docx(&package(&changed, None), None).is_err(),
            "{changed}"
        );
    }
}

#[test]
fn explicit_figure_and_table_list_pagination_is_native_and_editable() {
    for kind in ["figures", "tables"] {
        for page in [true, false] {
            let document = Document {
                blocks: vec![Block::TableOfContents(TableOfContents {
                    kind: kind.into(),
                    page_break_before: Some(page),
                })],
                ..Default::default()
            };
            let (bytes, xml) = native(&document);
            assert!(xml.contains(&format!("tex2word:toc:1:{kind}")));
            assert_eq!(xml.contains("pageBreakBefore"), page);
            let recovered = read_docx(&bytes, None).unwrap();
            assert_eq!(recovered_contents(&recovered).kind, kind);
            assert_eq!(recovered_contents(&recovered).page_break_before, Some(page));
            let latex = tex2word_latex::write_latex(&recovered).unwrap();
            assert_eq!(
                body(&latex).matches("\\clearpage").count(),
                usize::from(page)
            );
            assert!(body(&latex).contains(if kind == "figures" {
                "\\listoffigures"
            } else {
                "\\listoftables"
            }));
            if page {
                let changed = disable_control(&xml, false);
                let recovered = read_docx(&package(&changed, None), None).unwrap();
                assert_eq!(
                    recovered_contents(&recovered).page_break_before,
                    Some(false)
                );
                let latex =
                    tex2word::roundtrip::to_latex(&package(&changed, Some(&document)), true)
                        .unwrap()
                        .unwrap();
                assert!(
                    !body(&latex).contains("\\clearpage"),
                    "a manifest must not revive the edited boundary"
                );
            }
        }
    }
}

#[test]
#[ignore = "requires the optional holdout-v5 thuthesis source project"]
fn audited_thuthesis_figure_and_table_lists_keep_independent_native_page_starts() {
    use tex2word_frontend::parser::parse_document;

    let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    let source = r"\documentclass[degree=master]{thuthesis}\begin{document}\listoffigures\listoftables\end{document}";
    let (document, report) = parse_document(source, project.to_str().unwrap(), None).unwrap();
    let lists: Vec<_> = document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::TableOfContents(toc) => Some(toc),
            _ => None,
        })
        .collect();
    assert_eq!(
        lists
            .iter()
            .map(|toc| toc.kind.as_str())
            .collect::<Vec<_>>(),
        ["figures", "tables"]
    );
    assert!(
        lists.iter().all(|toc| toc.page_break_before == Some(true)),
        "{lists:?}"
    );
    assert!(
        !report
            .warnings()
            .iter()
            .any(|warning| warning.construct == "source-toc"
                || warning.construct == "toc-pagination"),
        "{:?}",
        report.entries
    );

    let (bytes, xml) = native(&document);
    assert_eq!(
        xml.matches("w:pageBreakBefore").count(),
        2,
        "each source list has its own page start: {xml}"
    );
    assert!(
        xml.contains("tex2word:toc:1:figures:page-break-before"),
        "{xml}"
    );
    assert!(
        xml.contains("tex2word:toc:1:tables:page-break-before"),
        "{xml}"
    );
    let recovered = read_docx(&bytes, None).unwrap();
    let lists: Vec<_> = recovered
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::TableOfContents(toc) => Some(toc),
            _ => None,
        })
        .collect();
    assert_eq!(
        lists
            .iter()
            .map(|toc| (toc.kind.as_str(), toc.page_break_before))
            .collect::<Vec<_>>(),
        [("figures", Some(true)), ("tables", Some(true))]
    );
}

#[test]
#[ignore = "requires the optional holdout-v5 thuthesis source project"]
fn thuthesis_list_redefinitions_keep_content_without_claiming_page_starts() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tex2word_frontend::parser::parse_document;

    let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    for definition in [
        r"\renewcommand{\listoffigures}{Local figures}",
        r"\def\thu@listof#1{Local list}",
        r"\renewcommand{\clearpage}{}",
        r"\AddToHook{cmd/listoftables/before}{Local}",
    ] {
        let source = format!(
            r"\documentclass[degree=master]{{thuthesis}}{definition}\begin{{document}}\listoffigures\listoftables\end{{document}}"
        );
        let (document, report) = parse_document(&source, project.to_str().unwrap(), None).unwrap();
        assert!(document.blocks.iter().all(|block| !matches!(block, Block::TableOfContents(toc) if toc.page_break_before.is_some())), "{definition}: {document:?}");
        assert!(
            report
                .warnings()
                .iter()
                .any(|warning| warning.construct == "toc-pagination"),
            "{definition}: {:?}",
            report.entries
        );
    }
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let directory = std::env::temp_dir().join(format!(
        "tex2word-list-class-override-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let class = std::fs::read_to_string(project.join("thuthesis.cls")).unwrap();
    std::fs::write(
        directory.join("thuthesis.cls"),
        format!("{class}\n\\renewcommand{{\\listoftables}}{{Local list}}"),
    )
    .unwrap();
    let parsed = parse_document(
        r"\documentclass[degree=master]{thuthesis}\begin{document}\listoffigures\listoftables\end{document}",
        directory.to_str().unwrap(),
        None,
    );
    std::fs::remove_dir_all(directory).unwrap();
    let (document, report) = parsed.unwrap();
    assert!(document.blocks.iter().all(
        |block| !matches!(block, Block::TableOfContents(toc) if toc.page_break_before.is_some())
    ));
    assert!(report
        .warnings()
        .iter()
        .any(|warning| warning.construct == "toc-pagination"));
}

#[test]
fn article_lists_keep_legacy_pagination_without_class_name_inference() {
    let (document, _) = tex2word_frontend::parser::parse_document(
        r"\documentclass{article}\begin{document}\listoffigures\listoftables\end{document}",
        ".",
        None,
    )
    .unwrap();
    let lists: Vec<_> = document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::TableOfContents(toc) => Some(toc),
            _ => None,
        })
        .collect();
    assert_eq!(lists.len(), 2);
    assert!(lists.iter().all(|toc| toc.page_break_before.is_none()));
    let (_, xml) = native(&document);
    assert!(!xml.contains("tex2word:toc:"));
    assert!(!xml.contains("pageBreakBefore"));
}

#[test]
fn unknown_list_kind_does_not_gain_owned_native_pagination() {
    let document = Document {
        blocks: vec![Block::TableOfContents(TableOfContents {
            kind: "unknown".into(),
            page_break_before: Some(true),
        })],
        ..Default::default()
    };
    let mut report = ConversionReport::default();
    let mut writer = DocumentWriter::new(&mut report, WriterOptions::default());
    let xml = String::from_utf8(writer.build(&document).unwrap()).unwrap();
    assert!(!xml.contains("tex2word:toc:"));
    assert!(!xml.contains("pageBreakBefore"));
    assert!(report
        .warnings()
        .iter()
        .any(|warning| warning.construct == "source-toc"));
    assert!(tex2word_latex::write_latex(&document).is_err());
}
