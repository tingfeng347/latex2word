use tex2word::roundtrip::to_latex;
use tex2word::{convert_source, ConvertOptions};
use tex2word_frontend::docx_reader::read_docx;
use tex2word_ir::{Block, Table};
use tex2word_ooxml::{parse::fromstring, qn, zip::Archive};

const SOURCE: &str = r#"\documentclass[twocolumn]{article}
\title{Top table acceptance}
\author{A. Author}
\date{}
\begin{document}
\maketitle
\begin{abstract}
This abstract must follow the top table in the editable document.
\end{abstract}
\section{Results}
See Table~\ref{tab:results}.
\begin{table}[t]
\centering
\caption{Quality and cost of the three variants}
\label{tab:results}
\begin{tabular}{lc}
Variant & Score \\
Baseline & 0.91 \\
\end{tabular}
\end{table}
\end{document}
"#;

fn table(blocks: &[Block]) -> &Table {
    blocks
        .iter()
        .find_map(|block| match block {
            Block::Table(table) => Some(table),
            _ => None,
        })
        .expect("table block")
}

#[test]
fn root_table_top_is_editable_and_round_trips_before_abstract() {
    let options = ConvertOptions {
        embed_manifest: false,
        ..ConvertOptions::default()
    };
    let converted = convert_source(SOURCE, ".", &options).unwrap();
    let source_table = table(&converted.document.blocks);
    assert_eq!(
        source_table.float_placement.as_deref(),
        Some("t"),
        "meta: {:?}",
        converted.document.meta
    );

    let package = Archive::new(&converted.docx).unwrap();
    let xml = package.read("word/document.xml").unwrap();
    let root = fromstring(&xml).unwrap();
    let body = root.find(&qn("w:body")).unwrap();
    let table_sdt = body
        .children
        .iter()
        .find(|child| {
            child
                .find(&qn("w:sdtPr"))
                .and_then(|properties| properties.find(&qn("w:tag")))
                .and_then(|tag| tag.get(&qn("w:val")))
                .is_some_and(|tag| tag == "tex2word:table:1:top:1")
        })
        .expect("tagged editable top table");
    let content = table_sdt.find(&qn("w:sdtContent")).unwrap();
    assert_eq!(content.children.len(), 2);
    assert!(content.children[0].is(&qn("w:p")));
    assert!(content.children[1].is(&qn("w:tbl")));
    let top_index = body
        .children
        .iter()
        .position(|child| std::ptr::eq(child, table_sdt))
        .unwrap();
    let title_section = body.children[..top_index]
        .iter()
        .find_map(|child| {
            child
                .find(&qn("w:pPr"))
                .and_then(|properties| properties.find(&qn("w:sectPr")))
        })
        .expect("the page-wide title must end before a single-column table float");
    assert_eq!(
        title_section
            .find(&qn("w:cols"))
            .and_then(|columns| columns.get(&qn("w:num")))
            .unwrap_or("1"),
        "1"
    );
    assert_eq!(
        content.children[1]
            .find_path(&[&qn("w:tblPr"), &qn("w:jc")])
            .and_then(|alignment| alignment.get(&qn("w:val"))),
        Some("center"),
        "source centering must center the native table inside its body column"
    );
    let abstract_index = body
        .children
        .iter()
        .position(|child| {
            child.is(&qn("w:sdt"))
                && child
                    .find(&qn("w:sdtPr"))
                    .and_then(|properties| properties.find(&qn("w:tag")))
                    .and_then(|tag| tag.get(&qn("w:val")))
                    == Some("tex2word:abstract-section:1:abstract")
        })
        .expect("editable abstract section");
    assert!(top_index < abstract_index);
    let instructions: Vec<_> = root
        .iter(Some(&qn("w:instrText")))
        .iter()
        .filter_map(|node| node.text.as_deref())
        .collect();
    assert!(
        instructions
            .iter()
            .any(|instruction| instruction.contains("SEQ Table")),
        "{instructions:?}"
    );
    assert!(
        instructions
            .iter()
            .any(|instruction| instruction.contains("REF tab_results")),
        "{instructions:?}"
    );

    let recovered = read_docx(&converted.docx, None).unwrap();
    let recovered_table = table(&recovered.blocks);
    assert_eq!(recovered_table.float_placement.as_deref(), Some("t"));
    assert_eq!(recovered_table.align.as_deref(), Some("center"));
    assert_eq!(recovered_table.label.as_deref(), Some("tab:results"));
    assert_eq!(
        recovered_table
            .caption
            .as_ref()
            .unwrap()
            .iter()
            .map(|inline| match inline {
                tex2word_ir::Inline::Text(text) => text.value.as_str(),
                _ => "",
            })
            .collect::<String>(),
        "Quality and cost of the three variants"
    );

    let latex = to_latex(&converted.docx, true).unwrap().unwrap();
    let maketitle = latex.find("\\maketitle").unwrap();
    let top = latex.find("\\begin{table}[t]").unwrap();
    let abstract_position = latex.find("\\begin{abstract}").unwrap();
    let caption = latex
        .find("\\caption{Quality and cost of the three variants}")
        .unwrap();
    let tabular = latex.find("\\begin{tabular}").unwrap();
    assert!(
        maketitle < top && top < abstract_position && caption < tabular,
        "{latex}"
    );
}

#[test]
fn source_alignment_is_native_and_current_grid_edits_survive_round_trip() {
    let options = ConvertOptions {
        embed_manifest: false,
        ..ConvertOptions::default()
    };
    let converted = convert_source(SOURCE, ".", &options).unwrap();
    let package = Archive::new(&converted.docx).unwrap();
    let mut parts = Vec::new();
    for name in package.names() {
        let mut data = package.read(name).unwrap();
        if name == "word/document.xml" {
            let mut root = fromstring(&data).unwrap();
            let grid = root.iter(Some(&qn("w:tbl")))[0];
            assert_eq!(
                grid.find_path(&[&qn("w:tblPr"), &qn("w:jc")])
                    .and_then(|alignment| alignment.get(&qn("w:val"))),
                Some("center")
            );
            for table in root
                .children
                .iter_mut()
                .flat_map(|body| body.children.iter_mut())
            {
                if let Some(grid) = table
                    .find_mut(&qn("w:sdtContent"))
                    .and_then(|content| content.find_mut(&qn("w:tbl")))
                {
                    grid.find_mut(&qn("w:tblPr"))
                        .unwrap()
                        .find_mut(&qn("w:jc"))
                        .unwrap()
                        .set(&qn("w:val"), "right");
                }
            }
            data = tex2word_ooxml::xml::serialize(&root).unwrap();
        }
        parts.push((name.to_string(), data));
    }
    let edited = tex2word_ooxml::zip::write(&parts);
    let recovered = read_docx(&edited, None).unwrap();
    assert_eq!(table(&recovered.blocks).align.as_deref(), Some("right"));
    let latex = to_latex(&edited, true).unwrap().unwrap();
    assert!(latex.contains("\\raggedleft"), "{latex}");
}
