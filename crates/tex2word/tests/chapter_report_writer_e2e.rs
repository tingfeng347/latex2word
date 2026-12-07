//! A base report chapter must preserve its label, title semantics, and top skip
//! across the real parser -> native DOCX writer -> reader path.
use tex2word_backend::{DocumentWriter, DocxPackage, WriterOptions};
use tex2word_frontend::{docx_reader::read_docx, parser::parse_document};
use tex2word_ir::{Block, ConversionReport};
use tex2word_ooxml::{parse::fromstring, xml::qn};

fn native_docx(source: &str) -> (Vec<u8>, String) {
    let (document, report) = parse_document(source, ".", None).unwrap();
    assert!(report
        .warnings()
        .iter()
        .all(|warning| warning.construct != "chapter-heading-style"));
    let mut report = ConversionReport::default();
    let mut writer = DocumentWriter::new(&mut report, WriterOptions::default());
    let xml = writer.build(&document).unwrap();
    let package = DocxPackage {
        document_xml: xml.clone(),
        styles_xml: tex2word_backend::templates::load_styles_xml(),
        numbering_xml: writer.numbering_xml(),
        manifest: None,
        ..Default::default()
    };
    (package.to_bytes(), String::from_utf8(xml).unwrap())
}

#[test]
fn report_chapter_labels_and_top_skip_survive_parser_writer_reader() {
    // Geometry source: TeX Live 2026's report.cls (the matching reference
    // build's .fls resolves /usr/local/texlive/2026/texmf-dist/tex/latex/base/report.cls,
    // lines 351-361; starred chapter geometry is at lines 369-375). These
    // define a 50pt chapter top skip, a 20pt label-to-title skip, and a 40pt
    // title-to-body skip. size12.clo selects \@xxvpt (24.88 TeX pt) on a
    // 30pt baseline. This test locks the archived v2 native/roundtrip contract,
    // not a claim of visual equivalence. The real 024 WPS export disproved
    // its 1520-twip candidate: title baselines were about 8.44 PDF bp too low.
    // The old derivation incorrectly aligned Poppler font bounding boxes;
    // TNR and CM descriptor ascents differ, so equal yMin is not equal ink
    // or baseline alignment. Independent 1352/732 spacing experiments align
    // baselines much better but still fail strict visual acceptance. Evidence:
    // output/local-product/repair-cycle-10/diagnostics/chapter-spacing-025-plan.md.
    // Existing v1/v2 documents keep their versioned layout until a separately
    // supported output profile is implemented and verified.
    let source = r#"\documentclass[12pt,openany]{report}
\begin{document}
\chapter{Alpha}
ALPHA BODY 1.
\newpage
\chapter{Beta}
BETA BODY 2.
\chapter*{Gamma}
GAMMA BODY 3.
\end{document}"#;
    let (bytes, xml) = native_docx(source);
    assert_eq!(xml.matches("chapter:latex-base-book-report-v2:").count(), 3);
    let root = fromstring(xml.as_bytes()).unwrap();
    let paragraphs = root.iter(Some(&qn("w:p")));
    let find = |text: &str| paragraphs.iter().find(|p| p.itertext() == text).unwrap();

    for label in ["Chapter 1", "Chapter 2"] {
        let paragraph = find(label);
        let ppr = paragraph.find(&qn("w:pPr")).unwrap();
        assert_eq!(
            ppr.find(&qn("w:spacing")).unwrap().get(&qn("w:before")),
            Some("1520")
        );
        assert!(
            ppr.find(&qn("w:numPr")).is_none(),
            "chapter labels must be searchable text, not automatic numbering"
        );
        assert!(ppr.find(&qn("w:pageBreakBefore")).is_some());
    }
    for title in ["Alpha", "Beta", "Gamma"] {
        let ppr = find(title).find(&qn("w:pPr")).unwrap();
        assert!(
            ppr.find(&qn("w:numPr")).is_none(),
            "native chapter titles must not use Word automatic numbering"
        );
    }
    let gamma = find("Gamma").find(&qn("w:pPr")).unwrap();
    assert_eq!(
        gamma.find(&qn("w:spacing")).unwrap().get(&qn("w:before")),
        Some("1520")
    );

    let recovered = read_docx(&bytes, None).unwrap();
    let chapters: Vec<_> = recovered
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Heading(heading) if heading.source_command.as_deref() == Some("chapter") => {
                Some(heading)
            }
            _ => None,
        })
        .collect();
    assert_eq!(chapters.len(), 3);
    assert!(chapters
        .iter()
        .all(|heading| heading.chapter_profile.as_deref() == Some("latex-base-book-report-v2")));
    assert_eq!(chapters[0].chapter_label.as_deref(), Some("Chapter 1"));
    assert_eq!(chapters[1].chapter_label.as_deref(), Some("Chapter 2"));
    assert_eq!(chapters[2].chapter_label, None);
}
