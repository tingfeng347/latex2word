use tex2word_frontend::parser::parse_document;
use tex2word_ir::{crossref::inline_text, Block, Inline};

#[test]
fn unbraced_literal_multirow_arguments_are_native_and_keep_the_authored_text() {
    for (call, expected, position) in [
        (r"\multirow{3}*{Beauty}", "Beauty", "center"),
        (r"\multirow3*{Beauty}", "Beauty", "center"),
        (r"\multirow{3}{*}X", "X", "center"),
        (r"\multirow[b]3[0]*[0pt]X", "X", "bottom"),
    ] {
        let source = format!(
            r"\documentclass{{article}}\usepackage{{multirow}}\begin{{document}}
\begin{{tabular}}{{cl}}{call} & Recall \\ & NDCG \\ & MRR \\
\end{{tabular}}\end{{document}}"
        );
        let (document, report) = parse_document(&source, ".", None).unwrap();
        let Block::Table(table) = &document.blocks[0] else {
            panic!("the authored table must remain native: {document:?}")
        };
        let cell = &table.rows[0].cells[0];
        assert_eq!(cell.rowspan, 3, "{call}: {cell:?}");
        assert_eq!(cell.vertical_align.as_deref(), Some(position), "{call}");
        let text: String = cell
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Paragraph(paragraph) => Some(inline_text(&paragraph.inlines)),
                _ => None,
            })
            .collect();
        assert_eq!(text, expected, "{call}");
        assert!(
            report
                .warnings()
                .iter()
                .all(|entry| !entry.construct.contains("multirow")),
            "{call}: {:?}",
            report.entries
        );
    }
}

#[test]
fn unbraced_dynamic_layout_tokens_stay_complete_diagnosed_source() {
    for call in [
        r"\multirow\unknownSpan*{Keep}",
        r"\multirow{3}\unknownWidth{Keep}",
    ] {
        let source = format!(
            r"\documentclass{{article}}\usepackage{{multirow}}\begin{{document}}
\begin{{tabular}}{{cl}}{call} & Recall \\ & NDCG \\ & MRR \\
\end{{tabular}}\end{{document}}"
        );
        let (document, report) = parse_document(&source, ".", None).unwrap();
        let Block::Table(table) = &document.blocks[0] else {
            panic!("the authored table must remain present: {document:?}")
        };
        let cell = &table.rows[0].cells[0];
        assert_eq!(cell.rowspan, 1, "{call}: {cell:?}");
        assert!(cell.vertical_align.is_none(), "{call}");
        let raw: Vec<&str> = cell
            .blocks
            .iter()
            .flat_map(|block| match block {
                Block::Paragraph(paragraph) => paragraph
                    .inlines
                    .iter()
                    .filter_map(|inline| match inline {
                        Inline::RawInline(raw) => Some(raw.latex.as_str()),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(raw, [call], "{call}");
        assert!(
            report
                .warnings()
                .iter()
                .any(|entry| entry.construct.contains("multirow")),
            "{call}: {:?}",
            report.entries
        );
    }
}
