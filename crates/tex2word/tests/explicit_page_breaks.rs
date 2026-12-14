//! Explicit page requests, native pagination, and manifestless recovery.
use tex2word_backend::{DocumentWriter, DocxPackage, WriterOptions};
use tex2word_frontend::{docx_reader::read_docx, parser::parse_document};
use tex2word_ir::{
    Block, ConversionReport, Document, FromJson, IndexEntry, Inline, LayoutRegion, PageBreak,
    Paragraph, Text, ToJson,
};
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::qn;

const SOURCE: &str =
    r"\documentclass{article}\begin{document}Alpha.\newpage Beta.\clearpage Gamma.\end{document}";

fn parse() -> (Document, ConversionReport) {
    parse_document(SOURCE, ".", None).unwrap()
}

fn types(doc: &Document) -> Vec<String> {
    doc.blocks
        .iter()
        .map(|b| {
            b.to_json()
                .get("@type")
                .unwrap()
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

fn kinds(doc: &Document) -> Vec<String> {
    doc.blocks
        .iter()
        .filter_map(|b| {
            let j = b.to_json();
            (j.get("@type").and_then(|x| x.as_str()) == Some("PageBreak")).then(|| {
                j.get("kind")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string()
            })
        })
        .collect()
}

fn native(doc: &Document) -> (Vec<u8>, String) {
    let mut report = ConversionReport::default();
    let mut writer = DocumentWriter::new(&mut report, WriterOptions::default());
    let xml = writer.build(doc).unwrap();
    let pkg = DocxPackage {
        document_xml: xml.clone(),
        styles_xml: tex2word_backend::templates::load_styles_xml(),
        numbering_xml: writer.numbering_xml(),
        manifest: None,
        ..Default::default()
    };
    (pkg.to_bytes(), String::from_utf8(xml).unwrap())
}

#[test]
fn explicit_breaks_split_paragraphs_and_preserve_source_command() {
    let (doc, report) = parse();
    assert_eq!(
        types(&doc),
        [
            "Paragraph",
            "PageBreak",
            "Paragraph",
            "PageBreak",
            "Paragraph"
        ]
    );
    assert_eq!(kinds(&doc), ["newpage", "clearpage"]);
    assert!(
        report
            .warnings()
            .iter()
            .any(|w| w.construct.contains("clearpage")
                && w.message.to_ascii_lowercase().contains("float")),
        "clearpage must disclose unsupported float flushing: {:?}",
        report.entries
    );
}

#[test]
fn writer_uses_native_page_controls_without_literal_macros() {
    let (doc, _) = parse();
    let (_, xml) = native(&doc);
    let controls =
        xml.matches("w:type=\"page\"").count() + xml.matches("w:pageBreakBefore").count();
    assert_eq!(
        controls, 2,
        "each explicit command must become one native page control: {xml}"
    );
    assert!(!xml.contains(r"\newpage") && !xml.contains(r"\clearpage"));
}

#[test]
fn manifestless_reader_retains_break_order_and_kind() {
    let (doc, _) = parse();
    let (bytes, _) = native(&doc);
    let recovered = read_docx(&bytes, None).unwrap();
    assert_eq!(
        types(&recovered),
        [
            "Paragraph",
            "PageBreak",
            "Paragraph",
            "PageBreak",
            "Paragraph"
        ]
    );
    assert_eq!(kinds(&recovered), ["newpage", "clearpage"]);
}

#[test]
fn latex_writer_roundtrips_explicit_breaks_after_native_read() {
    let (doc, _) = parse();
    let (bytes, _) = native(&doc);
    let recovered = read_docx(&bytes, None).unwrap();
    let latex = tex2word_latex::write_latex(&recovered).unwrap();
    let a = latex.find("Alpha.").unwrap();
    let n = latex.find(r"\newpage").expect("newpage lost");
    let b = latex.find("Beta.").unwrap();
    let c = latex.find(r"\clearpage").expect("clearpage lost");
    let g = latex.find("Gamma.").unwrap();
    assert!(a < n && n < b && b < c && c < g, "{latex}");
}

#[test]
fn cleardoublepage_is_not_silently_guessed_as_newpage() {
    let (doc, report) = parse_document(
        r"\documentclass{article}\begin{document}A.\cleardoublepage B.\end{document}",
        ".",
        None,
    )
    .unwrap();
    assert!(kinds(&doc).is_empty());
    assert!(report
        .warnings()
        .iter()
        .any(|w| w.construct.contains("cleardoublepage")));
    assert!(doc.blocks.iter().any(|b| matches!(b, Block::Paragraph(_))));
}

#[test]
fn native_pagination_does_not_add_empty_paragraphs() {
    let (doc, _) = parse();
    let (_, xml) = native(&doc);
    let root = fromstring(xml.as_bytes()).unwrap();
    assert_eq!(
        root.iter(Some(&qn("w:p"))).len(),
        3,
        "do not leave a paragraph mark at the new page top"
    );
    assert_eq!(root.iter(Some(&qn("w:br"))).len(), 0);
    assert_eq!(root.iter(Some(&qn("w:pageBreakBefore"))).len(), 2);
}

#[test]
fn ir_json_preserves_explicit_break_kinds() {
    let (doc, _) = parse();
    let recovered = Document::from_json(&doc.to_json()).unwrap();
    assert_eq!(recovered, doc);
}

#[test]
fn grouped_breaks_are_block_scoped_and_inline_arguments_are_reported() {
    let (doc, report) = parse_document(r"\documentclass{article}\begin{document}Alpha.{\newpage Beta.}\textbf{\clearpage Gamma.}\end{document}", ".", None).unwrap();
    assert_eq!(kinds(&doc), ["newpage"]);
    assert!(report
        .warnings()
        .iter()
        .any(|w| w.construct.contains("clearpage")));
    let source = tex2word_latex::write_latex(&doc).unwrap();
    assert!(
        source.contains(r"\clearpage"),
        "unsupported inline request must remain recoverable"
    );
}

#[test]
fn consecutive_and_trailing_requests_recover_without_blank_pages() {
    let (doc, _) = parse_document(r"\documentclass{article}\begin{document}Alpha.\newpage\clearpage Beta.\newpage\end{document}", ".", None).unwrap();
    let (bytes, xml) = native(&doc);
    let root = fromstring(xml.as_bytes()).unwrap();
    assert_eq!(root.iter(Some(&qn("w:p"))).len(), 2);
    assert_eq!(root.iter(Some(&qn("w:pageBreakBefore"))).len(), 1);
    assert_eq!(
        kinds(&read_docx(&bytes, None).unwrap()),
        ["newpage", "clearpage", "newpage"]
    );
}

#[test]
fn deletion_or_false_setting_of_native_control_wins_over_metadata() {
    let (doc, _) = parse();
    let (_, xml) = native(&doc);
    for changed in [
        xml.replace("<w:pageBreakBefore/>", ""),
        xml.replace("<w:pageBreakBefore/>", "<w:pageBreakBefore w:val=\"0\"/>"),
    ] {
        let bytes = DocxPackage {
            document_xml: changed.into_bytes(),
            ..Default::default()
        }
        .to_bytes();
        assert!(kinds(&read_docx(&bytes, None).unwrap()).is_empty());
    }
}

#[test]
fn headings_and_tables_retain_explicit_break_boundaries() {
    let (doc, _) = parse_document(r"\documentclass{article}\begin{document}Alpha.\newpage\section{Beta}\clearpage\begin{tabular}{l}Gamma\end{tabular}\end{document}", ".", None).unwrap();
    let (bytes, xml) = native(&doc);
    assert_eq!(
        fromstring(xml.as_bytes())
            .unwrap()
            .iter(Some(&qn("w:pageBreakBefore")))
            .len(),
        2
    );
    let read = read_docx(&bytes, None).unwrap();
    assert_eq!(
        types(&read),
        ["Paragraph", "PageBreak", "Heading", "PageBreak", "Table"]
    );
    assert_eq!(kinds(&read), ["newpage", "clearpage"]);
}

#[test]
fn page_started_article_heading_overrides_template_before_spacing() {
    let (doc, _) = parse_document(
        r"\documentclass{article}\begin{document}Before.\clearpage\section{Protocol}Body.\end{document}",
        ".",
        None,
    )
    .unwrap();
    let (_, xml) = native(&doc);
    let root = fromstring(xml.as_bytes()).unwrap();
    let heading = root
        .iter(Some(&qn("w:p")))
        .into_iter()
        .find(|paragraph| {
            paragraph
                .iter(Some(&qn("w:t")))
                .iter()
                .any(|text| text.text.as_deref() == Some("Protocol"))
        })
        .expect("page-start heading");
    let properties = heading.find(&qn("w:pPr")).expect("paragraph properties");
    assert!(properties.find(&qn("w:pageBreakBefore")).is_some());
    let spacing = properties
        .find(&qn("w:spacing"))
        .expect("direct spacing override");
    assert_eq!(spacing.get(&qn("w:before")), Some("0"));
}

#[test]
fn foreign_page_br_splits_a_styled_run_and_keeps_order() {
    let xml = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:pPr><w:pStyle w:val="Normal"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>Alpha.</w:t><w:br w:type="page"/><w:t>Beta.</w:t></w:r></w:p></w:body></w:document>"#;
    let bytes = DocxPackage {
        document_xml: xml.to_vec(),
        ..Default::default()
    }
    .to_bytes();
    let doc = read_docx(&bytes, None).unwrap();
    assert_eq!(types(&doc), ["Paragraph", "PageBreak", "Paragraph"]);
    let latex = tex2word_latex::write_latex(&doc).unwrap();
    assert!(latex.contains(r"\textbf{Alpha.}"));
    assert!(latex.contains(r"\textbf{Beta.}"));
    assert!(latex.find("Alpha.").unwrap() < latex.find(r"\newpage").unwrap());
    assert!(latex.find(r"\newpage").unwrap() < latex.find("Beta.").unwrap());
}

fn text_block(value: &str) -> Block {
    Block::Paragraph(Paragraph {
        inlines: vec![Inline::Text(Text {
            value: value.into(),
        })],
        ..Default::default()
    })
}

fn foreign_document(body: &str) -> Vec<u8> {
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
    );
    DocxPackage {
        document_xml: xml.into_bytes(),
        ..Default::default()
    }
    .to_bytes()
}

#[test]
fn trailing_break_in_layout_sdt_reaches_outer_following_paragraph() {
    let doc = Document {
        blocks: vec![
            text_block("Alpha."),
            Block::LayoutRegion(LayoutRegion {
                blocks: vec![
                    text_block("Inside."),
                    Block::PageBreak(PageBreak::default()),
                ],
                source_environment: "widetext".into(),
                columns: 1,
            }),
            text_block("Beta."),
        ],
        ..Default::default()
    };
    let (bytes, xml) = native(&doc);
    let root = fromstring(xml.as_bytes()).unwrap();
    let beta = root
        .iter(Some(&qn("w:p")))
        .into_iter()
        .find(|p| {
            p.iter(Some(&qn("w:t")))
                .iter()
                .any(|t| t.text.as_deref() == Some("Beta."))
        })
        .unwrap();
    assert!(
        beta.find(&qn("w:pPr"))
            .and_then(|pr| pr.find(&qn("w:pageBreakBefore")))
            .is_some(),
        "SDT tail request must paginate the next outer paragraph: {xml}"
    );
    assert_eq!(kinds(&read_docx(&bytes, None).unwrap()), ["newpage"]);
}

#[test]
fn zero_visible_field_paragraph_does_not_consume_pending_request() {
    let doc = Document {
        blocks: vec![
            text_block("Alpha."),
            Block::PageBreak(PageBreak::default()),
            Block::Paragraph(Paragraph {
                inlines: vec![Inline::IndexEntry(IndexEntry {
                    term: "hidden".into(),
                })],
                ..Default::default()
            }),
            text_block("Beta."),
        ],
        ..Default::default()
    };
    let (_, xml) = native(&doc);
    let root = fromstring(xml.as_bytes()).unwrap();
    let paragraphs = root.iter(Some(&qn("w:p")));
    let paginated: Vec<_> = paragraphs
        .into_iter()
        .filter(|p| {
            p.find(&qn("w:pPr"))
                .and_then(|pr| pr.find(&qn("w:pageBreakBefore")))
                .is_some()
        })
        .collect();
    assert_eq!(paginated.len(), 1);
    assert!(
        paginated[0]
            .iter(Some(&qn("w:t")))
            .iter()
            .any(|t| t.text.as_deref() == Some("Beta.")),
        "hidden XE field must not consume the break: {xml}"
    );
}

#[test]
fn grouped_and_quote_tail_requests_apply_to_outer_text() {
    for source in [
        r"Alpha.{Grouped.\newpage}Beta.",
        r"Alpha.\begin{quote}Quoted.\newpage\end{quote}Beta.",
    ] {
        let source =
            format!(r"\documentclass{{article}}\begin{{document}}{source}\end{{document}}");
        let (doc, _) = parse_document(&source, ".", None).unwrap();
        let (_, xml) = native(&doc);
        let root = fromstring(xml.as_bytes()).unwrap();
        let beta = root
            .iter(Some(&qn("w:p")))
            .into_iter()
            .find(|p| {
                p.iter(Some(&qn("w:t")))
                    .iter()
                    .any(|t| t.text.as_deref() == Some("Beta."))
            })
            .unwrap();
        assert!(
            beta.find(&qn("w:pPr"))
                .and_then(|pr| pr.find(&qn("w:pageBreakBefore")))
                .is_some(),
            "{source}: {xml}"
        );
    }
}

#[test]
fn foreign_complex_hard_break_is_rejected_with_context() {
    for body in [
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> REF target </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Alpha</w:t><w:br w:type="page"/><w:t>Beta</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
        r#"<w:p><w:bookmarkStart w:id="7" w:name="anchor"/><w:r><w:t>Alpha</w:t><w:br w:type="page"/><w:t>Beta</w:t></w:r><w:bookmarkEnd w:id="7"/></w:p>"#,
        r#"<w:p><w:pPr><w:sectPr/></w:pPr><w:r><w:t>Alpha</w:t><w:br w:type="page"/><w:t>Beta</w:t></w:r></w:p>"#,
    ] {
        let error = read_docx(&foreign_document(body), None)
            .expect_err("complex hard break must not report successful structural recovery");
        assert!(error.message.contains("hard page break"), "{error}");
        assert!(error.message.contains("cannot safely split"), "{error}");
    }
}

#[test]
fn deleted_revision_break_does_not_paginate_current_view() {
    for revision in ["del", "moveFrom"] {
        let body = format!(
            r#"<w:p><w:r><w:t>Alpha</w:t></w:r><w:{revision} w:id="7"><w:r><w:br w:type="page"/></w:r></w:{revision}><w:r><w:t>Beta</w:t></w:r></w:p>"#
        );
        let doc = read_docx(&foreign_document(&body), None).unwrap();
        assert!(kinds(&doc).is_empty());
    }
}

#[test]
fn bookmark_only_paragraph_does_not_hide_tagged_native_control() {
    let body = r#"<w:sdt><w:sdtPr><w:tag w:val="tex2word:page-break:newpage"/></w:sdtPr><w:sdtContent><w:p><w:bookmarkStart w:id="9" w:name="empty"/><w:bookmarkEnd w:id="9"/></w:p><w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>Beta.</w:t></w:r></w:p></w:sdtContent></w:sdt>"#;
    let doc = read_docx(&foreign_document(body), None).unwrap();
    assert_eq!(kinds(&doc), ["newpage"]);
    assert_eq!(types(&doc), ["PageBreak", "Paragraph"]);
}

#[test]
fn consecutive_requests_across_sdt_front_keep_both_source_kinds() {
    let doc = Document {
        blocks: vec![
            text_block("Alpha."),
            Block::PageBreak(PageBreak::default()),
            Block::LayoutRegion(LayoutRegion {
                blocks: vec![
                    Block::PageBreak(PageBreak {
                        kind: "clearpage".into(),
                    }),
                    text_block("Beta."),
                ],
                source_environment: "widetext".into(),
                columns: 1,
            }),
        ],
        ..Default::default()
    };
    let (bytes, xml) = native(&doc);
    assert_eq!(
        fromstring(xml.as_bytes())
            .unwrap()
            .iter(Some(&qn("w:pageBreakBefore")))
            .len(),
        1
    );
    let recovered = read_docx(&bytes, None).unwrap();
    let serialized = format!("{:?}", recovered.to_json());
    assert!(
        serialized.contains("newpage") && serialized.contains("clearpage"),
        "{serialized}"
    );
}

#[test]
fn multicolumn_newpage_reports_physical_page_degradation_from_effective_columns() {
    use tex2word::{convert_source, ConvertOptions};
    let single = r"\documentclass{article}\begin{document}Alpha.\newpage Beta.\end{document}";
    let double =
        r"\documentclass[twocolumn]{article}\begin{document}Alpha.\newpage Beta.\end{document}";
    for (source, columns_override, expected_columns, expected_warning) in [
        (single, None, 1, false),
        (double, None, 2, true),
        (single, Some(2), 2, true),
        (double, Some(1), 1, false),
    ] {
        let converted = convert_source(
            source,
            ".",
            &ConvertOptions {
                columns_override,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(converted.document.meta.columns, expected_columns);
        let warned = converted.report.warnings().iter().any(|entry| {
            entry.construct == "newpage"
                && entry.message.contains("physical page break")
                && entry.message.contains("column-break semantics")
        });
        assert_eq!(
            warned, expected_warning,
            "effective columns={expected_columns}: {:?}",
            converted.report.entries
        );
        let archive = tex2word_ooxml::zip::Archive::new(&converted.docx).unwrap();
        let root = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
        assert_eq!(
            root.iter(Some(&qn("w:pageBreakBefore"))).len(),
            1,
            "warning must not guess a different layout"
        );
    }
}

#[test]
fn trailing_clearpage_is_carried_by_the_last_table_caption_without_a_blank_block() {
    let source = r"\documentclass{article}\begin{document}\begin{table}\begin{tabular}{l}Value\\ Data\end{tabular}\caption{Sample caption}\end{table}\clearpage\end{document}";
    let (doc, _) = parse_document(source, ".", None).unwrap();
    let (bytes, xml) = native(&doc);
    assert!(xml.contains("tex2word:page-break-after:clearpage"), "{xml}");
    assert!(!xml.contains("<w:sdtContent/>") && !xml.contains("w:pageBreakBefore"));
    let recovered = read_docx(&bytes, None).unwrap();
    assert_eq!(types(&recovered), ["Table", "PageBreak"]);
    assert_eq!(kinds(&recovered), ["clearpage"]);
    assert!(tex2word_latex::write_latex(&recovered)
        .unwrap()
        .contains("Sample caption"));
    let edited = DocxPackage {
        document_xml: xml.replace("Sample caption", "Edited caption").into_bytes(),
        ..Default::default()
    }
    .to_bytes();
    let recovered = read_docx(&edited, None).unwrap();
    assert_eq!(types(&recovered), ["Table", "PageBreak"]);
    assert!(tex2word_latex::write_latex(&recovered)
        .unwrap()
        .contains("Edited caption"));
    for suffix in [r"\newpage", r"\clearpage\newpage", r"\clearpage More text."] {
        let (doc, _) = parse_document(&source.replace(r"\clearpage", suffix), ".", None).unwrap();
        let (bytes, xml) = native(&doc);
        assert!(!xml.contains("tex2word:page-break-after:"));
        assert_eq!(kinds(&read_docx(&bytes, None).unwrap()), kinds(&doc));
    }
}
