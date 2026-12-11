use tex2word_frontend::parser::parse_document;
use tex2word_ir::{crossref::inline_text, Block};

#[test]
fn teaser_figure_has_native_caption_label_and_description() {
    let source = r"\documentclass{acmart}
\begin{document}
\begin{teaserfigure}
\includegraphics[width=\textwidth]{sampleteaser}
\caption{Seattle Mariners at Spring Training, 2010.}
\Description{Enjoying the baseball game from the third-base seats.}
\label{fig:teaser}
\end{teaserfigure}
\end{document}";
    let (doc, _) = parse_document(source, ".", None).unwrap();
    let figure = doc
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::Figure(f) => Some(f),
            _ => None,
        })
        .expect("teaserfigure must stay a native Figure");
    assert!(
        figure.caption.is_some(),
        "teaser caption is not native: {:#?}",
        doc.blocks
    );
    assert_eq!(
        inline_text(figure.caption.as_ref().unwrap()),
        "Seattle Mariners at Spring Training, 2010."
    );
    assert_eq!(figure.label.as_deref(), Some("fig:teaser"));
    assert_eq!(
        figure.image.as_ref().unwrap().alt,
        "Enjoying the baseball game from the third-base seats."
    );
    assert!(figure.spanning);
}

#[test]
fn ordinary_figure_description_is_image_metadata() {
    let source = r"\documentclass{acmart}\begin{document}
\begin{figure}\includegraphics{roadster}\caption{A roadster.}
\Description{A woman and a girl in an open car.}\end{figure}
\end{document}";
    let (doc, _) = parse_document(source, ".", None).unwrap();
    let figure = doc
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::Figure(f) => Some(f),
            _ => None,
        })
        .unwrap();
    assert_eq!(inline_text(figure.caption.as_ref().unwrap()), "A roadster.");
    assert_eq!(
        figure.image.as_ref().unwrap().alt,
        "A woman and a girl in an open car."
    );
}

#[test]
fn description_before_image_keeps_long_text_styles_and_math() {
    let source = r"\documentclass{article}\begin{document}
\begin{figure}\Description[Short]{A \textcolor{red}{red} \emph{plot} of $x^2$.}
\includegraphics{plot}\caption{Caption $y^3$.}\label{fig:plot}\end{figure}
\end{document}";
    let (doc, _) = parse_document(source, ".", None).unwrap();
    let Block::Figure(figure) = &doc.blocks[0] else {
        panic!("{:#?}", doc.blocks)
    };
    assert_eq!(figure.image.as_ref().unwrap().alt, "A red plot of x^2.");
    assert!(figure
        .caption
        .as_ref()
        .unwrap()
        .iter()
        .any(|inline| matches!(inline, tex2word_ir::Inline::Math(math) if math.latex == "y^3")));
    assert_eq!(figure.label.as_deref(), Some("fig:plot"));
}

#[test]
fn descriptions_survive_panel_splitting_and_subfigure_overrides() {
    let source = r"\documentclass{article}\begin{document}
\begin{figure}\Description{Two panels.}\includegraphics{a}\caption{A.}
\includegraphics{b}\caption{B.}\end{figure}
\begin{figure}\Description{Whole figure.}
\begin{subfigure}{.4\textwidth}\includegraphics{c}\Description{Local panel.}\caption{C.}\end{subfigure}
\begin{subfigure}{.4\textwidth}\includegraphics{d}\caption{D.}\end{subfigure}
\caption{C and D.}\end{figure}\end{document}";
    let (doc, _) = parse_document(source, ".", None).unwrap();
    let figures: Vec<_> = doc
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Figure(figure) => Some(figure),
            _ => None,
        })
        .collect();
    assert_eq!(figures.len(), 3);
    for figure in &figures[..2] {
        assert_eq!(figure.image.as_ref().unwrap().alt, "Two panels.");
    }
    assert_eq!(
        figures[2].subfigures[0].image.as_ref().unwrap().alt,
        "Local panel."
    );
    assert_eq!(
        figures[2].subfigures[1].image.as_ref().unwrap().alt,
        "Whole figure."
    );
}

#[test]
fn locally_defined_teaser_keeps_native_structure_and_literal_code_stays_literal() {
    let source = r"\documentclass{article}
\newenvironment{teaserfigure}{\begin{center}}{\end{center}}
\begin{document}\begin{teaserfigure}\includegraphics{a}\caption{Native.}\end{teaserfigure}
\begin{verbatim}
\begin{teaserfigure}\caption{Literal.}\Description{Literal description.}\end{teaserfigure}
\end{verbatim}\end{document}";
    let (doc, _) = parse_document(source, ".", None).unwrap();
    let Block::Figure(figure) = &doc.blocks[0] else {
        panic!("{:#?}", doc.blocks)
    };
    assert_eq!(inline_text(figure.caption.as_ref().unwrap()), "Native.");
    assert!(
        matches!(&doc.blocks[1], Block::CodeBlock(code) if code.text.contains(r"\Description{Literal description.}"))
    );
}

#[test]
fn exposed_acm_teaser_caption_and_description_remain_distinct() {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v2/projects/acmart-sigconf");
    let source = std::fs::read_to_string(base.join("sample-sigconf.tex")).unwrap();
    let (doc, _) = parse_document(&source, base.to_str().unwrap(), None).unwrap();
    let figure = doc
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::Figure(f) if f.label.as_deref() == Some("fig:teaser") => Some(f),
            _ => None,
        })
        .expect("exposed ACM teaser must retain its label and native Figure");
    assert_eq!(
        inline_text(figure.caption.as_ref().unwrap()),
        "Seattle Mariners at Spring Training, 2010."
    );
    assert!(figure
        .image
        .as_ref()
        .unwrap()
        .alt
        .contains("Ichiro Suzuki preparing to bat."));
}
