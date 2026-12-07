use tex2word_frontend::parser::parse_document;
use tex2word_ir::{crossref::inline_text, Block, Inline};

fn source(body: &str) -> String {
    format!(
        r"\documentclass{{article}}\usepackage{{graphicx,fancyvrb}}\begin{{document}}{body}\end{{document}}"
    )
}

#[test]
fn margin_figures_preserve_native_caption_math_and_label_without_offset_text() {
    for offset in ["", "[1.25cm]"] {
        let source = source(&format!(
            r"\begin{{marginfigure}}{offset}\includegraphics{{helix.png}}\caption{{A helix $x^2$ and $y=1$.}}\label{{fig:helix}}\end{{marginfigure}}
See figure \ref{{fig:helix}}."
        ));
        let (doc, report) = parse_document(&source, ".", None).unwrap();
        let Some(Block::Figure(figure)) = doc.blocks.first() else {
            panic!("marginfigure must be a Figure: {:#?}", doc.blocks);
        };
        assert_eq!(figure.image.as_ref().unwrap().path, "helix.png");
        assert_eq!(figure.label.as_deref(), Some("fig:helix"));
        assert!(!figure.spanning);
        let caption = figure.caption.as_ref().unwrap();
        assert_eq!(inline_text(caption), "A helix  and .");
        let mathematics: Vec<_> = caption
            .iter()
            .filter_map(|inline| match inline {
                Inline::Math(math) => Some(math.latex.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(mathematics, ["x^2", "y=1"]);
        // Figure.source intentionally retains the original environment for
        // drawing fallback. Only Word-visible prose must omit the offset.
        assert!(!doc
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Paragraph(paragraph) => Some(inline_text(&paragraph.inlines)),
                _ => None,
            })
            .any(|text| text.contains("1.25cm")));
        assert!(!caption
            .iter()
            .any(|inline| matches!(inline, Inline::RawInline(_))));
        let warnings = report.warnings();
        assert_eq!(warnings.len(), 1, "{:?}", report.entries);
        assert_eq!(warnings[0].construct, "marginfigure");
        assert!(warnings[0].message.contains("placement degraded"));
        assert!(warnings[0].message.contains("body figure"));
    }
}

#[test]
fn margin_tables_keep_native_cells_caption_math_and_label() {
    let (doc, report) = parse_document(
        &source(
            r"\begin{margintable}[-2cm]\caption{Values $n^2$}\label{tab:values}
\begin{tabular}{cr}A & 12\\B & 34\\\end{tabular}\end{margintable}
See table \ref{tab:values}.",
        ),
        ".",
        None,
    )
    .unwrap();
    let Some(Block::Table(table)) = doc.blocks.first() else {
        panic!("margintable must be a Table: {:#?}", doc.blocks);
    };
    assert_eq!(table.rows.len(), 2);
    assert_eq!(table.rows[0].cells.len(), 2);
    assert_eq!(table.label.as_deref(), Some("tab:values"));
    assert!(!table.spanning);
    assert!(table
        .caption
        .as_ref()
        .unwrap()
        .iter()
        .any(|i| matches!(i, Inline::Math(math) if math.latex == "n^2")));
    assert!(!format!("{:#?}", doc.blocks).contains("-2cm"));
    let warnings = report.warnings();
    assert_eq!(warnings.len(), 1, "{:?}", report.entries);
    assert_eq!(warnings[0].construct, "margintable");
    assert!(warnings[0].message.contains("placement degraded"));
    assert!(warnings[0].message.contains("body table"));
}

#[test]
fn starred_margin_captions_remain_unnumbered() {
    let (doc, _) = parse_document(&source(
        r"\begin{marginfigure}\includegraphics{a.png}\caption*{Unnumbered figure}\end{marginfigure}
\begin{margintable}\begin{tabular}{c}A\\\end{tabular}\caption*{Unnumbered table}\end{margintable}"
    ), ".", None).unwrap();
    assert!(matches!(&doc.blocks[0], Block::Figure(figure) if !figure.caption_numbered));
    assert!(matches!(&doc.blocks[1], Block::Table(table) if !table.caption_numbered));
}

#[test]
fn locally_defined_margin_environments_keep_their_native_structure() {
    let source = r"\documentclass{article}
\newenvironment{marginfigure}[1][]{\begin{center}}{\end{center}}
\newenvironment{margintable}[1][]{\begin{center}}{\end{center}}
\begin{document}
\begin{marginfigure}[3cm]\includegraphics{a.png}\caption{Local figure}\end{marginfigure}
\begin{margintable}[4cm]\begin{tabular}{c}A\\\end{tabular}\caption{Local table}\end{margintable}
\end{document}";
    let (doc, report) = parse_document(source, ".", None).unwrap();
    assert!(
        matches!(&doc.blocks[0], Block::Figure(_)),
        "{:#?}",
        doc.blocks
    );
    assert!(
        matches!(&doc.blocks[1], Block::Table(_)),
        "{:#?}",
        doc.blocks
    );
    assert_eq!(report.warnings().len(), 2, "{:?}", report.entries);
}

#[test]
fn literal_margin_float_examples_are_not_converted_or_warned() {
    let literal = r"\begin{marginfigure}[2cm]
\begin{tikzpicture}\node{Literal};\end{tikzpicture}
\caption{Literal $x^2$}\label{fig:literal}
\end{marginfigure}
\begin{margintable}\caption{Literal table}\end{margintable}";
    let source = source(&format!(
        "\\begin{{Verbatim}}\n{literal}\n\\end{{Verbatim}}\nLiteral \\Verb|\\begin{{marginfigure}}\\caption{{x}}\\end{{marginfigure}}|."
    ));
    let (doc, report) = parse_document(&source, ".", None).unwrap();
    assert_eq!(doc.blocks.len(), 2, "{:#?}", doc.blocks);
    assert!(matches!(&doc.blocks[0], Block::CodeBlock(code) if code.text == literal));
    assert!(
        matches!(&doc.blocks[1], Block::Paragraph(paragraph) if inline_text(&paragraph.inlines) == r"Literal \begin{marginfigure}\caption{x}\end{marginfigure}.")
    );
    assert!(report.warnings().is_empty(), "{:?}", report.entries);
}

#[test]
fn drawing_margin_figures_keep_the_original_drawing_program() {
    let source = source(
        r"\begin{marginfigure}
\newlength\gap\setlength{\gap}{0.1pt}
\begin{tikzpicture}\node{Native};\end{tikzpicture}
\caption{Drawing}\label{fig:drawing}\end{marginfigure}",
    );
    let (doc, _) = parse_document(&source, ".", None).unwrap();
    let Some(Block::Figure(figure)) = doc.blocks.first() else {
        panic!("{:#?}", doc.blocks);
    };
    assert!(figure.source.contains(r"\newlength\gap"));
    assert!(figure.source.contains(r"\setlength{\gap}{0.1pt}"));
    assert!(!figure.source.contains("texTwoWordDrawingSource"));
}

#[test]
fn exposed_tufte_actual_margin_caption_is_native_while_code_remains_literal() {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v2/projects/tufte-handout");
    let source = std::fs::read_to_string(base.join("sample-handout.tex")).unwrap();
    let (doc, report) = parse_document(&source, base.to_str().unwrap(), None).unwrap();
    let figure = doc
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Figure(figure) if figure.label.as_deref() == Some("fig:marginfig") => {
                Some(figure)
            }
            _ => None,
        })
        .expect("the exposed Tufte margin figure must remain a labelled native figure");
    let caption = figure.caption.as_ref().unwrap();
    assert!(inline_text(caption).contains("This is a margin figure."));
    assert_eq!(
        caption
            .iter()
            .filter(|inline| matches!(inline, Inline::Math(_)))
            .count(),
        3
    );
    assert!(!caption
        .iter()
        .any(|inline| matches!(inline, Inline::RawInline(_))));
    assert!(doc.blocks.iter().any(|block| matches!(block, Block::CodeBlock(code) if code.text.contains(r"\begin{marginfigure}") && code.text.contains(r"\caption{This is a margin figure.}"))));
    assert!(report
        .warnings()
        .iter()
        .any(|entry| entry.construct == "marginfigure"
            && entry.message.contains("placement degraded")));
}
