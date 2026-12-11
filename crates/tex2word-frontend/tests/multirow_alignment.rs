use tex2word_frontend::parser::parse_document;
use tex2word_ir::{Block, ConversionReport, Document, Inline, Table, ToJson};

fn parse(body: &str) -> (Document, ConversionReport) {
    parse_document(
        &format!(
            r"\documentclass{{article}}\usepackage{{multirow}}
\begin{{document}}{body}\end{{document}}"
        ),
        ".",
        None,
    )
    .unwrap()
}

fn table(document: &Document) -> &Table {
    document
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Table(table) => Some(table),
            _ => None,
        })
        .expect("the authored table must remain native")
}

fn raw_sources(blocks: &[Block]) -> Vec<&str> {
    blocks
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
        .collect()
}

#[test]
fn default_and_explicit_multirow_positions_are_independent_of_horizontal_alignment() {
    for (option, position) in [
        ("", "center"),
        ("[c]", "center"),
        ("[t]", "top"),
        ("[b]", "bottom"),
    ] {
        let call = format!(r"\multirow{option}{{2}}{{*}}{{Kept member}}");
        let (document, report) = parse(&format!(
            r"\begin{{tabular}}{{lr}}{call} & ordinary \\ & continuation \end{{tabular}}"
        ));
        let table = table(&document);
        assert_eq!(table.rows.len(), 2, "{document:?}");
        let cell = &table.rows[0].cells[0];
        assert_eq!(cell.rowspan, 2, "{document:?}");
        assert_eq!(cell.align, "left");
        assert_eq!(
            cell.vertical_align.as_deref(),
            Some(position),
            "{document:?}"
        );
        assert!(raw_sources(&cell.blocks).is_empty());
        assert!(table.rows[0].cells[1].vertical_align.is_none());
        assert!(table.rows[1]
            .cells
            .iter()
            .all(|cell| cell.vertical_align.is_none()));
        assert!(
            !report
                .warnings()
                .iter()
                .any(|entry| entry.construct.contains("multirow")),
            "{:?}",
            report.entries
        );
    }
}

#[test]
fn nested_multicolumn_and_multirow_keep_both_alignment_axes() {
    for (call, vertical) in [
        (r"\multicolumn{1}{r}{\multirow[t]{2}{*}{Member}}", "top"),
        (r"\multirow[b]{2}{*}{\multicolumn{1}{r}{Member}}", "bottom"),
    ] {
        let (document, _) = parse(&format!(
            r"\begin{{tabular}}{{lc}}{call} & A \\ & B \end{{tabular}}"
        ));
        let cell = &table(&document).rows[0].cells[0];
        assert_eq!(cell.align, "right");
        assert_eq!(cell.rowspan, 2);
        assert_eq!(cell.vertical_align.as_deref(), Some(vertical));
    }
}

#[test]
fn unsupported_layout_arguments_are_complete_diagnosed_source_not_false_native_merges() {
    for call in [
        r"\multirow[x]{2}{*}{Keep}",
        r"\multirow{2}[2]{*}{Keep}",
        r"\multirow{2}{*}[3pt]{Keep}",
        r"\multirow{-2}{*}{Keep}",
        r"\multirow{1.5}{*}{Keep}",
        r"\multirow{\unknown}{*}{Keep}",
        r"\multirow{2}{2cm}{Keep}",
    ] {
        let (document, report) = parse(&format!(
            r"\begin{{tabular}}{{lc}}{call} & A \\ & B \end{{tabular}}"
        ));
        let cell = &table(&document).rows[0].cells[0];
        assert_eq!(cell.rowspan, 1, "{call}: {cell:?}");
        assert!(cell.vertical_align.is_none());
        assert_eq!(raw_sources(&cell.blocks), [call], "{document:?}");
        assert!(
            report
                .warnings()
                .iter()
                .any(|entry| entry.construct.contains("multirow")),
            "{:?}",
            report.entries
        );
    }
}

#[test]
fn ordinary_cells_and_legacy_json_do_not_gain_vertical_alignment_overrides() {
    let (document, _) = parse(r"\begin{tabular}{lc}Header & Other \\ A & B \end{tabular}");
    for row in &table(&document).rows {
        for cell in &row.cells {
            assert!(cell.vertical_align.is_none());
            assert!(cell.to_json().get("vertical_align").is_none());
        }
    }
}

#[test]
fn harmless_explicit_defaults_keep_the_full_six_argument_signature() {
    let (document, report) =
        parse(r"\begin{tabular}{lc}\multirow[t]{2}[0]{*}[0pt]{Member} & A \\ & B\end{tabular}");
    let cell = &table(&document).rows[0].cells[0];
    assert_eq!(cell.rowspan, 2);
    assert_eq!(cell.vertical_align.as_deref(), Some("top"));
    assert!(raw_sources(&cell.blocks).is_empty());
    assert!(!report
        .warnings()
        .iter()
        .any(|entry| entry.construct.contains("multirow")));
}

#[test]
fn nonisolated_multirow_keeps_adjacent_authored_words_and_the_complete_call() {
    for call in [
        r"\multirow{2}{*}{Member}",
        r"\multirow[t]{2}[2]{2cm}[3pt]{Member}",
    ] {
        let (document, report) = parse(&format!(
            r"\begin{{tabular}}{{lc}}Before {call} After & Other \\ & Kept\end{{tabular}}"
        ));
        let cell = &table(&document).rows[0].cells[0];
        assert_eq!(cell.rowspan, 1, "a partial cell must not become a merge");
        assert_eq!(raw_sources(&cell.blocks), [call]);
        let text: String = cell
            .blocks
            .iter()
            .flat_map(|block| match block {
                Block::Paragraph(paragraph) => paragraph
                    .inlines
                    .iter()
                    .filter_map(|inline| match inline {
                        Inline::Text(text) => Some(text.value.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            })
            .collect();
        assert!(
            text.contains("Before") && text.contains("After"),
            "{cell:?}"
        );
        assert!(report
            .warnings()
            .iter()
            .any(|entry| entry.construct.contains("multirow")));
    }
}
