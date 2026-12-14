use tex2word_backend::{DocumentWriter, DocxPackage, WriterOptions};
use tex2word_frontend::{docx_reader::read_docx, parser::parse_document};
use tex2word_ir::{Block, ConversionReport, Document, FromJson, Table, ToJson};
use tex2word_ooxml::{parse::fromstring, xml::qn};

fn table(document: &Document) -> &Table {
    document
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Table(table) => Some(table),
            _ => None,
        })
        .expect("source table should remain represented")
}

#[test]
fn nested_merge_with_authored_content_inside_rectangle_is_rejected_after_json_roundtrip() {
    let source = r"\begin{document}\begin{tabular}{ccc}\multicolumn{2}{c}{\multirow{2}{*}{H}} & a \\ & b\end{tabular}\end{document}";
    let document = parse_document(source, ".", None).unwrap().0;
    let table = table(&document);

    assert_eq!(table.rows[0].cells[0].colspan, 2);
    assert_eq!(table.rows[0].cells[0].rowspan, 2);
    assert_eq!(table.rows[1].cells.len(), 2);
    assert!(table.rows[1].cells[0].blocks.is_empty());
    assert!(matches!(
        &table.rows[1].cells[1].blocks[0],
        Block::Paragraph(paragraph) if paragraph.inlines.iter().any(|inline| matches!(inline, tex2word_ir::Inline::Text(text) if text.value == "b"))
    ));

    let recovered = Document::from_json(&document.to_json()).unwrap();
    assert_eq!(
        recovered, document,
        "merge content must survive serialized IR"
    );
    for current in [&document, &recovered] {
        let mut report = ConversionReport::default();
        let error = DocumentWriter::new(&mut report, WriterOptions::default())
            .build(current)
            .unwrap_err();
        assert!(
            error
                .0
                .contains("overlaps authored cell content or incomplete continuation slots"),
            "{error}"
        );
        assert!(report
            .warnings()
            .iter()
            .any(|warning| warning.construct == "table-merge"));
        let latex = tex2word_latex::write_latex(current).unwrap();
        for text in ["H", "a", "b"] {
            assert!(latex.contains(text), "authored content was lost: {latex}");
        }
    }
}

#[test]
fn rectangular_nested_merge_keeps_equal_native_spans_after_json_and_native_roundtrips() {
    let source = r"\begin{document}\begin{tabular}{ccc}\multicolumn{2}{c}{\multirow{2}{*}{H}} & a \\ & & b\end{tabular}\end{document}";
    let original = parse_document(source, ".", None).unwrap().0;
    let recovered = Document::from_json(&original.to_json()).unwrap();
    assert_eq!(recovered, original);
    let xml = DocumentWriter::new(&mut ConversionReport::default(), WriterOptions::default())
        .build(&recovered)
        .unwrap();
    let tree = fromstring(&xml).unwrap();
    let rows = tree.iter(Some(&qn("w:tr")));
    assert_eq!(rows.len(), 2);
    for row in rows {
        let cells = row.findall(&qn("w:tc"));
        assert_eq!(cells.len(), 2);
        assert_eq!(
            cells[0]
                .find(&qn("w:tcPr"))
                .unwrap()
                .find(&qn("w:gridSpan"))
                .unwrap()
                .get(&qn("w:val")),
            Some("2")
        );
    }
    for manifest in [None, Some(tex2word::roundtrip::build_manifest(&recovered))] {
        let bytes = DocxPackage {
            document_xml: xml.clone(),
            styles_xml: tex2word_backend::templates::load_styles_xml(),
            manifest,
            ..Default::default()
        }
        .to_bytes();
        let current = read_docx(&bytes, None).unwrap();
        let native = table(&current);
        assert_eq!(
            (
                native.rows[0].cells[0].colspan,
                native.rows[0].cells[0].rowspan
            ),
            (2, 2)
        );
        assert_eq!(native.rows[1].cells[0].colspan, 2);
        assert_eq!(native.rows[1].cells.len(), 2);
        let latex = tex2word::roundtrip::to_latex(&bytes, true)
            .unwrap()
            .unwrap();
        assert!(latex.contains("{H}"), "{latex}");
        let reparsed = parse_document(&latex, ".", None).unwrap().0;
        assert!(
            matches!(
                &table(&reparsed).rows[1].cells.last().unwrap().blocks[0],
                Block::Paragraph(paragraph) if paragraph.inlines.iter().any(|inline| matches!(inline, tex2word_ir::Inline::Text(text) if text.value == "b"))
            ),
            "{latex}"
        );
    }
}

#[test]
fn source_conversion_expands_only_an_unambiguous_empty_continuation() {
    for spec in ["cc", "ccc"] {
        let source = format!(
            r"\begin{{document}}\begin{{tabular}}{{{spec}}}\multicolumn{{2}}{{c}}{{\multirow{{2}}{{*}}{{Heading}}}} & A \\ & Tail\end{{tabular}}\end{{document}}"
        );
        let result = tex2word::convert_source(&source, ".", &Default::default()).unwrap();
        assert!(result
            .report
            .warnings()
            .iter()
            .any(|w| w.construct == "table-merge"));
        let native = read_docx(&result.docx, None).unwrap();
        for doc in [&native, &result.document] {
            let cells = &table(doc).rows[1].cells;
            assert_eq!(cells.len(), 2);
            assert_eq!(cells[0].colspan, 2);
            assert!(
                matches!(&cells[1].blocks[0], Block::Paragraph(p) if matches!(&p.inlines[0], tex2word_ir::Inline::Text(t) if t.value == "Tail"))
            );
        }
        let latex = tex2word::roundtrip::to_latex(&result.docx, true)
            .unwrap()
            .unwrap();
        assert!(
            latex.contains("Heading") && latex.contains("Tail"),
            "{latex}"
        );
    }
    for tail in ["Body & Tail", " & Body & Tail", r"\cellcolor{red} & Tail"] {
        let source = format!(
            r"\begin{{document}}\begin{{tabular}}{{ccc}}\multicolumn{{2}}{{c}}{{\multirow{{2}}{{*}}{{Heading}}}} & A \\ {tail}\end{{tabular}}\end{{document}}"
        );
        assert!(
            tex2word::convert_source(&source, ".", &Default::default()).is_err(),
            "{tail}"
        );
    }
}
