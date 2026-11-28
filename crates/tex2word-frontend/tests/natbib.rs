use tex2word_frontend::parser::parse_document;
use tex2word_ir::{Block, Inline};

#[test]
fn natbib_bare_modes_do_not_add_nested_parentheses() {
    let source = r"\documentclass{article}\begin{document}
(see \citealp{paper}); \citealt{paper}.
\begin{thebibliography}{1}\bibitem{paper}Reference.\end{thebibliography}
\end{document}";
    let (doc, _) = parse_document(source, ".", None).unwrap();
    let cites: Vec<_> = doc
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Paragraph(p) => Some(&p.inlines),
            _ => None,
        })
        .flatten()
        .filter_map(|inline| match inline {
            Inline::Cite(cite) => Some(cite),
            _ => None,
        })
        .collect();
    assert_eq!(cites.len(), 2);
    assert_eq!(cites[0].mode, "bare");
    assert_eq!(cites[1].mode, "text-bare");
    assert_eq!(cites[0].rendered.as_deref(), Some("1"));
}
