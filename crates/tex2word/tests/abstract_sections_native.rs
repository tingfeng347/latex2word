//! Independent abstracts keep their native ownership without a manifest.
use tex2word_backend::{DocumentWriter, DocxPackage, WriterOptions};
use tex2word_frontend::docx_reader::read_docx;
use tex2word_ir::{
    walk, AbstractSection, Block, ConversionReport, Document, Emphasis, FromJson, Inline,
    PageBreak, Paragraph, ToJson,
};
use tex2word_ooxml::{parse::fromstring, xml::qn};

fn paragraph(text: &str) -> Block {
    Block::Paragraph(Paragraph {
        inlines: vec![Inline::text(text)],
        ..Default::default()
    })
}

fn section(environment: &str, title: Option<&str>, page: bool, blocks: Vec<Block>) -> Block {
    Block::AbstractSection(AbstractSection {
        source_environment: environment.into(),
        title: title.map(|text| vec![Inline::text(text)]),
        blocks,
        page_break_before: page,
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

fn read_xml(xml: &str) -> Document {
    let bytes = DocxPackage {
        document_xml: xml.as_bytes().to_vec(),
        ..Default::default()
    }
    .to_bytes();
    read_docx(&bytes, None).unwrap()
}

fn sections(document: &Document) -> Vec<&AbstractSection> {
    document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::AbstractSection(section) => Some(section),
            _ => None,
        })
        .collect()
}

fn prose(inlines: &[Inline]) -> String {
    inlines
        .iter()
        .filter_map(|inline| match inline {
            Inline::Text(text) => Some(text.value.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn abstract_ir_json_retains_defaults_and_explicit_fields() {
    let default = AbstractSection::default();
    assert_eq!(default.source_environment, "abstract");
    assert_eq!(default.title, None);
    assert!(!default.page_break_before);
    let document = Document {
        blocks: vec![section(
            "abstract*",
            Some("English summary"),
            true,
            vec![paragraph("Body.")],
        )],
        ..Default::default()
    };
    assert_eq!(Document::from_json(&document.to_json()).unwrap(), document);
}

#[test]
fn native_dual_abstracts_keep_titles_order_and_body_without_manifest() {
    let document = Document {
        blocks: vec![
            paragraph("Before."),
            section(
                "abstract",
                Some("Primary summary"),
                true,
                vec![paragraph("Primary body.")],
            ),
            section(
                "abstract*",
                Some("English summary"),
                true,
                vec![paragraph("English body.")],
            ),
            paragraph("After."),
        ],
        ..Default::default()
    };
    let (bytes, xml) = native(&document);
    let root = fromstring(xml.as_bytes()).unwrap();
    assert_eq!(
        root.iter(Some(&qn("w:p"))).len(),
        6,
        "do not create blank pagination paragraphs"
    );
    assert_eq!(root.iter(Some(&qn("w:pageBreakBefore"))).len(), 2);
    assert_eq!(xml.matches("w:val=\"UnnumberedHeading1\"").count(), 2);
    assert!(
        !xml.contains("w:numPr"),
        "abstract titles must not advance chapter counters"
    );
    assert!(xml.contains("w:val=\"tex2word:abstract-section:1:abstract:page-break-before\""));
    assert!(xml.contains("w:val=\"tex2word:abstract-section:1:abstract*:page-break-before\""));
    let recovered = read_docx(&bytes, None).unwrap();
    assert_eq!(recovered.blocks.len(), 4);
    assert!(recovered.meta.abstract_.is_none());
    let summaries = sections(&recovered);
    assert_eq!(summaries.len(), 2);
    assert_eq!(summaries[0].source_environment, "abstract");
    assert_eq!(summaries[1].source_environment, "abstract*");
    assert_eq!(
        prose(summaries[0].title.as_ref().unwrap()),
        "Primary summary"
    );
    assert_eq!(
        prose(summaries[1].title.as_ref().unwrap()),
        "English summary"
    );
    assert!(summaries.iter().all(|summary| summary.page_break_before));
    let latex = tex2word_latex::write_latex(&recovered).unwrap();
    let ordered = [
        "Before.",
        "Primary summary",
        "Primary body.",
        "English summary",
        "English body.",
        "After.",
    ];
    assert!(
        ordered
            .windows(2)
            .all(|pair| latex.find(pair[0]) < latex.find(pair[1])),
        "{latex}"
    );
}

#[test]
fn native_control_deletion_and_false_value_disable_shared_break_owners() {
    let document = Document {
        blocks: vec![
            paragraph("Before."),
            Block::PageBreak(PageBreak {
                kind: "clearpage".into(),
            }),
            section("abstract", Some("Summary"), true, vec![paragraph("Body.")]),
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
    assert!(sections(&recovered)[0].page_break_before);
    for changed in [
        xml.replace("<w:pageBreakBefore w:val=\"1\"/>", "")
            .replace("<w:pageBreakBefore/>", ""),
        xml.replace(
            "<w:pageBreakBefore w:val=\"1\"/>",
            "<w:pageBreakBefore w:val=\"0\"/>",
        )
        .replace("<w:pageBreakBefore/>", "<w:pageBreakBefore w:val=\"0\"/>"),
    ] {
        let edited = read_xml(&changed);
        assert!(!edited
            .blocks
            .iter()
            .any(|block| matches!(block, Block::PageBreak(_))));
        assert!(!sections(&edited)[0].page_break_before);
    }
}

#[test]
fn explicit_outer_and_inner_breaks_do_not_cross_abstract_boundary() {
    for own_page in [false, true] {
        let document = Document {
            blocks: vec![
                paragraph("Before."),
                Block::PageBreak(PageBreak {
                    kind: "clearpage".into(),
                }),
                section(
                    "abstract*",
                    None,
                    own_page,
                    vec![Block::PageBreak(PageBreak::default()), paragraph("Body.")],
                ),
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
        assert_eq!(recovered.blocks.len(), 3, "{recovered:?}");
        assert!(matches!(&recovered.blocks[1], Block::PageBreak(page) if page.kind == "clearpage"));
        let summary = sections(&recovered)[0];
        assert_eq!(summary.page_break_before, own_page);
        assert_eq!(summary.title, None);
        assert!(matches!(&summary.blocks[0], Block::PageBreak(page) if page.kind == "newpage"));
        assert_eq!(summary.blocks.len(), 2);
    }
}

#[test]
fn unpaged_untitled_abstract_does_not_gain_a_default_title_or_break() {
    let document = Document {
        blocks: vec![section("abstract*", None, false, vec![paragraph("Body.")])],
        ..Default::default()
    };
    let (bytes, xml) = native(&document);
    assert!(!xml.contains("abstract-section-title"));
    assert!(!xml.contains("pageBreakBefore"));
    let recovered = read_docx(&bytes, None).unwrap();
    assert_eq!(sections(&recovered)[0].title, None);
    assert!(!sections(&recovered)[0].page_break_before);
    let latex = tex2word_latex::write_latex(&recovered).unwrap();
    assert!(!latex.contains("\\textbf{"));
    assert!(!latex.contains("\\clearpage"));
}

#[test]
fn latex_keeps_both_real_environment_boundaries_and_legacy_metadata() {
    for book in [false, true] {
        let document = Document {
            book,
            blocks: vec![
                section(
                    "abstract",
                    Some("Primary summary"),
                    true,
                    vec![paragraph("Primary body.")],
                ),
                section(
                    "abstract*",
                    Some("English summary"),
                    true,
                    vec![paragraph("English body.")],
                ),
            ],
            ..Default::default()
        };
        let latex = tex2word_latex::write_latex(&document).unwrap();
        for environment in ["abstract", "abstract*"] {
            assert_eq!(
                latex.matches(&format!("\\begin{{{environment}}}")).count(),
                1,
                "{latex}"
            );
            assert_eq!(
                latex.matches(&format!("\\end{{{environment}}}")).count(),
                1,
                "{latex}"
            );
        }
        assert_eq!(latex.matches("\\clearpage").count(), 2);
        assert!(latex.contains("\\def\\abstract{\\par\\ignorespaces}"));
        assert!(latex.contains("\\csname abstract*\\endcsname"));
        let mut legacy = document.clone();
        legacy.meta.abstract_ = Some(vec![paragraph("Legacy summary.")]);
        let latex = tex2word_latex::write_latex(&legacy).unwrap();
        let metadata = latex.find("Legacy summary.").unwrap();
        let wrapper = latex.find("\\begin{tex2wordabstractsection}").unwrap();
        assert!(
            metadata < wrapper,
            "legacy metadata must run with the original environment definition"
        );
    }
}

#[test]
fn native_edits_and_pagination_deletion_survive_manifest_reconciliation() {
    let original = vec![section(
        "abstract",
        Some("Old title"),
        true,
        vec![paragraph("Old body.")],
    )];
    let current = vec![section(
        "abstract",
        Some("Edited title"),
        false,
        vec![paragraph("Edited body.")],
    )];
    let merged = tex2word::roundtrip::reconcile_blocks(&original, &current);
    assert_eq!(merged, current);
}

#[test]
fn common_walk_visits_title_before_abstract_body() {
    let document = Document {
        blocks: vec![section(
            "abstract*",
            Some("Title"),
            false,
            vec![paragraph("Body")],
        )],
        ..Default::default()
    };
    let mut text = Vec::new();
    walk::for_each_node(&document.blocks, |node| {
        if let walk::NodeRef::Inline(Inline::Text(value)) = node {
            text.push(value.value.clone());
        }
    });
    assert_eq!(text, ["Title", "Body"]);
}

#[test]
fn native_title_style_preserves_explicit_inline_emphasis() {
    let title = vec![Inline::Emphasis(Emphasis {
        inlines: vec![Inline::text("Styled title")],
        kind: "bold".into(),
    })];
    let document = Document {
        blocks: vec![Block::AbstractSection(AbstractSection {
            title: Some(title.clone()),
            blocks: vec![paragraph("Body.")],
            ..Default::default()
        })],
        ..Default::default()
    };
    let (bytes, _) = native(&document);
    let recovered = read_docx(&bytes, None).unwrap();
    assert_eq!(sections(&recovered)[0].title.as_ref(), Some(&title));
}
