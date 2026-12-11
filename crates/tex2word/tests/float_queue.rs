//! Root-flow spanning floats wait for an explicit clearpage boundary.
use tex2word::{convert_source, ConvertOptions};
use tex2word_frontend::parser::parse_document;
use tex2word_ir::{crossref::inline_text, Block};
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::qn;

fn labels(source: &str) -> Vec<String> {
    let (document, _) = parse_document(source, ".", None).unwrap();
    document
        .blocks
        .iter()
        .map(|block| match block {
            Block::Paragraph(paragraph) => format!("text:{}", inline_text(&paragraph.inlines)),
            Block::Figure(figure) => format!("figure:{}", figure.spanning),
            Block::Table(table) => format!("table:{}", table.spanning),
            Block::PageBreak(page) => format!("break:{}", page.kind),
            other => format!("other:{}", other.type_name()),
        })
        .collect()
}

#[test]
fn clearpage_flushes_root_spanning_floats_as_an_ordered_float_page() {
    let source = r"\documentclass[twocolumn]{article}
\begin{document}
Start.
\begin{figure*}[t]\fbox{first figure}\caption{First}\end{figure*}
Between.
\begin{table*}[t]\begin{tabular}{c}cell\\\end{tabular}\caption{Second}\end{table*}
End.\clearpage Tail.
\end{document}";

    assert_eq!(
        labels(source),
        [
            "text:Start.",
            "text:Between.",
            "text:End.",
            "break:floatpage",
            "figure:true",
            "table:true",
            "break:clearpage",
            "text:Tail.",
        ],
    );
}

#[test]
fn newpage_keeps_the_queue_pending_until_clearpage() {
    let source = r"\documentclass[twocolumn]{article}
\begin{document}
\begin{figure*}[t]\fbox{queued}\caption{Queued}\end{figure*}
Before clear.\newpage After newpage.\clearpage After clearpage.
\end{document}";

    assert_eq!(
        labels(source),
        [
            "text:Before clear.",
            "break:newpage",
            "text:After newpage.",
            "break:floatpage",
            "figure:true",
            "break:clearpage",
            "text:After clearpage.",
        ],
    );
}

#[test]
fn native_docx_keeps_the_synthetic_float_page_editable_and_recoverable() {
    let source = r"\documentclass[twocolumn]{article}
\begin{document}
Introductory prose.
\begin{figure*}[t]\fbox{editable figure}\caption{Queued figure}\end{figure*}
Closing prose.\clearpage References.
\end{document}";
    let result = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let xml = tex2word_ooxml::zip::Archive::new(&result.docx)
        .unwrap()
        .read("word/document.xml")
        .unwrap();
    let serialized = String::from_utf8_lossy(&xml);
    assert!(serialized.contains("tex2word:page-break:floatpage"));
    let root = fromstring(&xml).unwrap();
    let body = root.find(&qn("w:body")).unwrap();
    let figure_index = body
        .children
        .iter()
        .position(|child| {
            child
                .find(&qn("w:sdtPr"))
                .and_then(|properties| properties.find(&qn("w:tag")))
                .and_then(|tag| tag.get(&qn("w:val")))
                == Some("tex2word:figure:1:spanning")
        })
        .unwrap();
    let figure = &body.children[figure_index];
    let first_figure_paragraph = figure.iter(Some(&qn("w:p"))).into_iter().next().unwrap();
    assert!(
        first_figure_paragraph
            .find(&qn("w:pPr"))
            .and_then(|properties| properties.find(&qn("w:pageBreakBefore")))
            .is_none(),
        "the floatpage request must not force a break before the spanning figure: {serialized}"
    );
    let section_carrier = body.children[figure_index + 1..]
        .iter()
        .find(|child| {
            child
                .find(&qn("w:pPr"))
                .and_then(|properties| properties.find(&qn("w:sectPr")))
                .is_some()
        })
        .expect("the spanning float group must close at a native section boundary");
    let section = section_carrier
        .find(&qn("w:pPr"))
        .unwrap()
        .find(&qn("w:sectPr"))
        .unwrap();
    assert_eq!(
        section
            .find(&qn("w:type"))
            .and_then(|kind| kind.get(&qn("w:val"))),
        Some("nextPage")
    );
    assert_eq!(
        section
            .find(&qn("w:vAlign"))
            .and_then(|align| align.get(&qn("w:val"))),
        Some("center")
    );

    let recovered = tex2word_frontend::docx_reader::read_docx(&result.docx, None).unwrap();
    let float_page = recovered
        .blocks
        .iter()
        .position(|block| matches!(block, Block::PageBreak(page) if page.kind == "floatpage"))
        .unwrap();
    let figure = recovered
        .blocks
        .iter()
        .position(|block| matches!(block, Block::Figure(figure) if figure.spanning))
        .unwrap();
    assert!(float_page < figure, "{:#?}", recovered.blocks);

    // Deleting the native section break must also delete the recovered source
    // request; the empty marker alone is not proof that pagination remains.
    let edited_xml = serialized.replace(
        "<w:type w:val=\"nextPage\"/>",
        "<w:type w:val=\"continuous\"/>",
    );
    assert_ne!(
        edited_xml, serialized,
        "expected one native nextPage section boundary"
    );
    let edited = tex2word_frontend::docx_reader::read_docx(
        &tex2word_backend::DocxPackage {
            document_xml: edited_xml.into_bytes(),
            ..Default::default()
        }
        .to_bytes(),
        None,
    )
    .unwrap();
    assert!(!edited
        .blocks
        .iter()
        .any(|block| matches!(block, Block::PageBreak(page) if page.kind == "floatpage")));

    let latex = tex2word_latex::write_latex(&recovered).unwrap();
    assert!(latex.find("\\clearpage").unwrap() < latex.find("\\begin{figure*}").unwrap());
}
