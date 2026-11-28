use tex2word_frontend::parser::parse_document;
use tex2word_ir::Block;

#[test]
fn drawing_keeps_savebox_graphics_inside_its_source() {
    let source = r"
\documentclass{article}
\begin{document}
\begin{figure}
\newlength\gap
\setlength{\gap}{0.1pt}
\newsavebox\icon
\sbox{\icon}{\includegraphics{icon.pdf}}
\newtcbox{\model}[1]{\includegraphics{#1}}
\begin{tikzpicture}\node{\usebox\icon};\end{tikzpicture}
\caption{Architecture}\label{fig:architecture}
\end{figure}
\end{document}
";
    let (document, _) = parse_document(source, ".", None).unwrap();
    let figures: Vec<_> = document
        .blocks
        .iter()
        .filter_map(|block| {
            if let Block::Figure(figure) = block {
                Some(figure)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(figures.len(), 1, "{figures:#?}");
    let figure = figures[0];
    assert!(figure.image.is_none(), "{figure:#?}");
    assert!(figure.source.contains(r"\sbox"), "{figure:#?}");
    assert!(figure.source.contains(r"\begin{tikzpicture}"));
    assert!(figure.source.contains(r"\setlength{\gap}{0.1pt}"));
    assert_eq!(figure.label.as_deref(), Some("fig:architecture"));
}

#[test]
fn preserved_drawing_sources_follow_their_own_marker() {
    let source = r"\documentclass{article}\begin{document}
\begin{figure}\includegraphics{ordinary.png}\caption{Ordinary}\end{figure}
\begin{figure}\newlength\first\begin{tikzpicture}\node{One};\end{tikzpicture}\caption{One}\end{figure}
\begin{figure}\newlength\second\begin{tikzpicture}\node{Two};\end{tikzpicture}\caption{Two}\end{figure}
\end{document}";
    let (document, _) = parse_document(source, ".", None).unwrap();
    let figures: Vec<_> = document
        .blocks
        .iter()
        .filter_map(|block| {
            if let Block::Figure(figure) = block {
                Some(figure)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(figures.len(), 3);
    assert!(figures[1].source.contains(r"\newlength\first"));
    assert!(!figures[1].source.contains(r"\newlength\second"));
    assert!(figures[2].source.contains(r"\newlength\second"));
    assert!(!figures
        .iter()
        .any(|figure| figure.source.contains("texTwoWordDrawingSource")));
}
