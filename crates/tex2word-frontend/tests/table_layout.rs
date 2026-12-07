use tex2word_frontend::parser::parse_document;
use tex2word_ir::{Block, Table};

fn parse_table(source: &str) -> Table {
    let source = format!("\\documentclass{{article}}\\begin{{document}}{source}\\end{{document}}");
    let (document, _) = parse_document(&source, ".", None).unwrap();
    let tables: Vec<_> = document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Table(table) => Some(table),
            _ => None,
        })
        .collect();
    assert_eq!(tables.len(), 1, "{:#?}", document.blocks);
    assert_eq!(document.blocks.len(), 1, "{:#?}", document.blocks);
    assert!(
        !document
            .blocks
            .iter()
            .any(|block| matches!(block, Block::RawPassthrough(_))),
        "{:#?}",
        document.blocks
    );
    tables[0].clone()
}

#[test]
fn booktabs_trim_dimensions_do_not_swallow_the_table_body() {
    let table = parse_table(
        r"\begin{table*}
\begin{tabular}{lcc}
\toprule
Models & \multicolumn{2}{c}{Scores}\\
\cmidrule(l{\tabcolsep}r{\tabcolsep}){2-3}
First & 1 & 2\\
\bottomrule
\end{tabular}
\caption{Scores}\label{tab:scores}
\end{table*}",
    );
    assert_eq!(table.rows.len(), 2, "{table:#?}");
    assert_eq!(table.rows[0].cells[1].colspan, 2);
    assert!(table.rows[0].cells[1].border_bottom);
    assert_eq!(table.rows[1].cells.len(), 3);
    assert_eq!(table.label.as_deref(), Some("tab:scores"));
    assert!(table.caption.is_some());
}

#[test]
fn float_alignment_is_scoped_to_each_observed_tabular() {
    for (declaration, expected) in [
        ("\\centering", "center"),
        ("\\raggedright", "left"),
        ("\\raggedleft", "right"),
    ] {
        let table = parse_table(&format!(
            r"\begin{{table}}{declaration}\begin{{tabular}}{{c}}Value\\\end{{tabular}}\end{{table}}"
        ));
        assert_eq!(table.align.as_deref(), Some(expected));
    }
    let table =
        parse_table(r"\begin{table}\begin{tabular}{c}Value\\\end{tabular}\centering\end{table}");
    assert!(
        table.align.is_none(),
        "a declaration after the tabular must not move it"
    );
}

#[test]
fn wide_tabular_produces_an_editable_table() {
    let table = parse_table(
        r"\begin{table*}
\begin{widetabular}{\textwidth}{l *{2}{c}}
\toprule Model & Score & Rank\\\midrule
First & 1.5 & 1\\\bottomrule
\end{widetabular}
\caption{Wide scores}\label{tab:wide}
\end{table*}",
    );
    assert_eq!(table.colspec.len(), 3, "{table:#?}");
    assert_eq!(table.rows.len(), 2);
    assert_eq!(table.label.as_deref(), Some("tab:wide"));
}

#[test]
fn booktabs_rules_are_attached_to_the_expected_rows() {
    let table = parse_table(
        r"\begin{tabular}{cc}
\toprule
A & B\\
\midrule
C & D\\
\bottomrule
\end{tabular}",
    );
    assert!(table.booktabs);
    assert_eq!(table.rows.len(), 2, "{table:#?}");
    assert!(table.rows[0].rule_above, "{table:#?}");
    assert!(table.rows[0].rule_below, "{table:#?}");
    assert!(!table.rows[1].rule_above, "{table:#?}");
    assert!(table.rows[1].rule_below, "{table:#?}");
}

#[test]
fn minipage_height_and_inner_alignment_are_not_cell_text() {
    let table = parse_table(
        r"\begin{table*}
\begin{tabular}{cc}
\begin{minipage}[b][2cm][c]{.4\textwidth}
\includegraphics[width=\textwidth]{first.png}
\end{minipage} & \includegraphics[height=2cm]{second.png}\\
\end{tabular}
\caption{Pictures}\label{tab:pictures}
\end{table*}",
    );
    assert_eq!(table.rows.len(), 1, "{table:#?}");
    let cell = &table.rows[0].cells[0];
    assert_eq!(cell.blocks.len(), 1, "{cell:#?}");
    let text = format!("{cell:#?}");
    assert!(!text.contains("2cm][c]"), "{cell:#?}");
    assert!(text.contains("first.png"), "{cell:#?}");
}

#[test]
fn repeated_fixed_and_custom_columns_keep_their_column_count() {
    let table = parse_table(
        r"\begin{table}
\begin{tabular}{*{2}{w{c}{2cm}} *{2}{d{2.3}} \scorecol{2}{9}{8}}
A & B & C & D & E\\
\end{tabular}
\end{table}",
    );
    assert_eq!(table.colspec.len(), 5, "{table:#?}");
    assert_eq!(table.colwidths[0], Some(720000.0));
    assert_eq!(table.colwidths[1], Some(720000.0));
}

#[test]
fn table_layout_commands_do_not_become_visible_cell_content() {
    let table = parse_table(
        r"\begin{table}
\scriptsize
\newcolumntype{\scorecol}[2]{>{\collectcell{\format{#1}{#2}}}c<{\endcollectcell}}
\pgfmathsetlength{\q}{\textwidth/5 -2\tabcolsep}
\begin{tabular}{cc}A & B\\\end{tabular}
\caption{Small scores}
\end{table}",
    );
    let debug = format!("{table:#?}");
    assert!(debug.contains("half_points: 14"), "{debug}");
}

#[test]
fn unbraced_length_register_does_not_make_setlength_consume_the_tabular() {
    let table = parse_table(
        r"\newlength\q
\begin{table*}
\setlength\q{\dimexpr .5\textwidth -2\tabcolsep}
\begin{tabular}{*{2}{w{c}{\q}}}
A & B\\
\end{tabular}
\caption{Length register}
\end{table*}",
    );
    assert_eq!(table.colspec.len(), 2);
    assert_eq!(table.rows.len(), 1);
}

#[test]
fn column_metadata_is_not_mistaken_for_extra_columns() {
    let table = parse_table(
        r"\begin{table}
\begin{tabular}{@{} >{\bfseries}l @{\hspace{6ex}} l}
A & B\\\end{tabular}\end{table}",
    );
    assert_eq!(table.colspec, ["left", "left"]);
    let table = parse_table(
        r"\begin{table}
\begin{tabular}{@{}L{3.2cm}L{2.0cm}Y@{}}
A & B & C\\\end{tabular}\end{table}",
    );
    assert_eq!(table.colspec.len(), 3);
}

#[test]
fn multicolumn_preamble_font_marks_apply_to_the_visible_number() {
    let table = parse_table(
        r"\begin{table}
\begin{tabular}{cc}
\multicolumn{1}{>{\boldmath}c}{33.775} &
\multicolumn{1}{c<{\llap{\underline{\phantom{2.5}}}}}{2.5}\\
\end{tabular}\end{table}",
    );
    assert!(format!("{:?}", table.rows[0].cells[0]).contains("kind: \"bold\""));
    assert!(format!("{:?}", table.rows[0].cells[1]).contains("kind: \"underline\""));
}
