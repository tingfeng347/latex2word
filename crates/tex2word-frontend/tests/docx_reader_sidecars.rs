use tex2word_frontend::docx_reader::{read_docx, read_docx_for_roundtrip};
use tex2word_ir::{Block, Inline};
use tex2word_ooxml::zip;

fn docx(body: &str) -> Vec<u8> {
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
        xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing">
        <w:body>{body}</w:body></w:document>"#
    );
    zip::write(&[("word/document.xml".into(), xml.into_bytes())])
}

fn sidecar(content: &str) -> String {
    format!(
        r#"<w:tbl><w:tblPr><w:tblpPr/><w:tblCaption w:val="tex2word:sidecar"/></w:tblPr>
        <w:tblGrid><w:gridCol w:w="3200"/></w:tblGrid>
        <w:tr><w:trPr><w:cantSplit/></w:trPr><w:tc><w:tcPr/>{content}</w:tc></w:tr></w:tbl>"#
    )
}

const TABLE: &str = r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Edited cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
    <w:p><w:pPr><w:pStyle w:val="Caption"/></w:pPr><w:r><w:t>Table 7: </w:t></w:r>
    <w:r><w:rPr><w:i/></w:rPr><w:t>New title</w:t></w:r></w:p>"#;
const FIGURE: &str = r#"<w:sdt><w:sdtPr><w:tag w:val="tex2word:figure"/></w:sdtPr><w:sdtContent>
    <w:p><w:r><w:drawing><wp:inline><wp:docPr descr="edited.pdf"/></wp:inline></w:drawing></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="Caption"/></w:pPr><w:bookmarkStart w:id="8" w:name="fig_coast"/>
    <w:r><w:t>Figure 3: Coast</w:t></w:r><w:bookmarkEnd w:id="8"/></w:p></w:sdtContent></w:sdt>"#;
const NOTE: &str = "<w:p><w:r><w:t>Extra text</w:t></w:r></w:p>";

#[test]
fn native_payloads_read_just_like_their_unwrapped_versions() {
    let plain = docx(&format!("{TABLE}{NOTE}{FIGURE}"));
    let wrapped = docx(&format!("{}{NOTE}{}", sidecar(TABLE), sidecar(FIGURE)));
    let raw = read_docx(&wrapped, None).unwrap();
    assert_eq!(raw, read_docx(&plain, None).unwrap());
    let labels = [("fig_coast".to_string(), "fig:coast".to_string())];
    let aligned = read_docx_for_roundtrip(&wrapped, Some(&labels)).unwrap();
    assert_eq!(
        aligned,
        read_docx_for_roundtrip(&plain, Some(&labels)).unwrap()
    );
    let [Block::Table(table), Block::Paragraph(_), Block::Figure(figure)] =
        aligned.blocks.as_slice()
    else {
        panic!("unexpected payloads")
    };
    assert!(matches!(
        table.caption.as_deref(),
        Some([Inline::Emphasis(_)])
    ));
    assert_eq!(figure.label.as_deref(), Some("fig:coast"));
    assert_eq!(figure.image.as_ref().unwrap().path, "edited.pdf");
    assert!(matches!(figure.caption.as_deref(), Some([Inline::Text(t)]) if t.value == "Coast"));
}

#[test]
fn ordinary_floating_tables_are_not_layout_wrappers() {
    for content in [NOTE, TABLE, FIGURE] {
        let ordinary = sidecar(content).replace("tex2word:sidecar", "my table");
        let read = read_docx(&docx(&ordinary), None).unwrap();
        let [Block::Table(table)] = read.blocks.as_slice() else {
            panic!("missing table")
        };
        let expected = read_docx(&docx(content), None).unwrap();
        assert_eq!(table.rows[0].cells[0].blocks, expected.blocks);
    }
}

#[test]
fn ordinary_inline_cells_preserve_nested_tables_and_figures() {
    for payload in [TABLE, FIGURE] {
        let content = format!("{NOTE}{payload}{NOTE}");
        let inline = format!("<w:tbl><w:tr><w:tc>{content}</w:tc></w:tr></w:tbl>");
        let read = read_docx(&docx(&inline), None).unwrap();
        let [Block::Table(table)] = read.blocks.as_slice() else {
            panic!("missing enclosing table")
        };
        let expected = read_docx(&docx(&content), None).unwrap();
        assert_eq!(table.rows[0].cells[0].blocks, expected.blocks);
    }
}

#[test]
fn a_following_caption_does_not_replace_the_one_inside_the_carrier() {
    for (content, kind) in [(TABLE, "Table"), (FIGURE, "Figure")] {
        let extra = format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Caption"/></w:pPr>
            <w:r><w:t>{kind} 9: Added outside</w:t></w:r></w:p>"#
        );
        let wrapped = docx(&format!("{}{extra}", sidecar(content)));
        let mut expected = read_docx(&docx(content), None).unwrap();
        expected
            .blocks
            .extend(read_docx(&docx(&extra), None).unwrap().blocks);
        assert_eq!(read_docx(&wrapped, None).unwrap(), expected);
    }
}

#[test]
fn ambiguous_sidecars_cannot_silently_fall_back_to_a_stale_manifest() {
    for xml in [
        sidecar(TABLE).replace("<w:tblpPr/>", ""),
        sidecar(TABLE).replace("<w:tblpPr/>", "<w:tblpPr/><w:tblpPr/>"),
        sidecar(TABLE).replace("<w:tcPr/>", r#"<w:tcPr><w:gridSpan w:val="2"/></w:tcPr>"#),
        sidecar(TABLE).replace("<w:tblPr>", "<w:tblPr/><w:tblPr>"),
        sidecar(TABLE).replace("<w:tblGrid>", "<w:tblGrid><w:gridCol/>"),
        sidecar(TABLE).replace("<w:tblpPr/>", r#"<w:tblCaption w:val="other"/><w:tblpPr/>"#),
        sidecar(TABLE).replace(
            "<w:tr><w:trPr>",
            &format!("<w:tr><w:tc>{NOTE}</w:tc></w:tr><w:tr><w:trPr>"),
        ),
        sidecar(TABLE).replace(
            "<w:tc><w:tcPr/>",
            &format!("<w:tc>{NOTE}</w:tc><w:tc><w:tcPr/>"),
        ),
        sidecar(&format!("{TABLE}{NOTE}")),
        sidecar(&TABLE.replace("<w:tbl>", &format!("<w:tbl>{NOTE}"))),
        sidecar(&TABLE.replace("Caption", "Normal")),
        sidecar(&TABLE.replace("</w:pPr>", r#"<w:pStyle w:val="Normal"/></w:pPr>"#)),
        sidecar(&TABLE.replace("Table 7:", "Figure 7:")),
        sidecar(&FIGURE.replace("tex2word:figure", "other")),
        sidecar(&FIGURE.replace("Figure 3:", "Table 3:")),
        sidecar(&FIGURE.replace("<w:sdtContent>", "<w:sdtContent/><w:sdtContent>")),
        sidecar(&FIGURE.replace("</w:sdtContent>", &format!("{NOTE}</w:sdtContent>"))),
        sidecar(&FIGURE.replace("</w:sdtPr>", r#"<w:tag w:val="other"/></w:sdtPr>"#)),
        sidecar(&FIGURE.replace(
            "</w:drawing>",
            "</w:drawing></w:r><w:r><w:t>Added prose</w:t>",
        )),
    ] {
        let error = read_docx_for_roundtrip(&docx(&xml), None).expect_err(&xml);
        assert!(
            error.is_native_table_error() || error.is_native_figure_error(),
            "{error}"
        );
    }
}

#[test]
fn a_gap_edited_with_multiple_runs_keeps_formatting_and_tracked_changes() {
    let read = |content: &str| {
        read_docx(
            &docx(&format!(r#"<w:p><w:r><w:t> </w:t></w:r>{content}</w:p>"#)),
            None,
        )
        .unwrap()
    };
    let tagged = |runs: &str| {
        format!(
            r#"<w:sdt><w:sdtPr><w:id w:val="1"/><w:tag w:val="tex2word:run-in-gap"/></w:sdtPr>
        <w:sdtContent>{runs}</w:sdtContent></w:sdt>"#
        )
    };
    let spacer = "<w:r><w:rPr/><w:t>\u{2002}</w:t></w:r>";
    assert_eq!(read(&tagged(spacer)), read(""));
    let runs = format!("{spacer}<w:del><w:r><w:t>Deleted</w:t></w:r></w:del><w:ins><w:r><w:rPr><w:b/></w:rPr><w:t>Added</w:t></w:r></w:ins>");
    assert_eq!(read(&tagged(&runs)), read(&runs));
}

#[test]
fn only_the_writers_single_tagged_gap_is_layout() {
    for text in [
        " ",
        "\u{2002}",
        "\u{2003}",
        "\u{2003}user text",
        "  ",
        "\u{a0}",
    ] {
        let gap = format!(
            r#"<w:sdt><w:sdtPr><w:tag w:val="tex2word:run-in-gap"/></w:sdtPr>
            <w:sdtContent><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:sdtContent></w:sdt>"#
        );
        let expected = if matches!(text, " " | "\u{2002}" | "\u{2003}") {
            String::new()
        } else {
            format!("<w:r><w:t>{text}</w:t></w:r>")
        };
        let body = |part: &str| {
            docx(&format!(
                r#"<w:p><w:pPr><w:pStyle w:val="Heading3"/></w:pPr><w:r><w:t>Title</w:t></w:r>{part}</w:p>
            <w:p>{part}<w:r><w:t> Body</w:t></w:r></w:p>"#
            ))
        };
        assert_eq!(
            read_docx(&body(&gap), None).unwrap(),
            read_docx(&body(&expected), None).unwrap(),
            "gap: {text:?}"
        );
    }
}
