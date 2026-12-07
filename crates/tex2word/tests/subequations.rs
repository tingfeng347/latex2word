use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::{parse::fromstring, xml::qn, zip::Archive};

#[test]
fn subequations_resolve_the_group_and_lettered_children() {
    let converted = convert_source(
        r"\documentclass{article}\usepackage{amsmath}\begin{document}
\section{Previous}\label{sec:previous}
\begin{subequations}\label{eq:group}
\begin{equation}x=1\label{eq:first}\end{equation}
\begin{equation}y=2\label{eq:second}\end{equation}
\end{subequations}
\begin{equation}z=3\label{eq:next}\end{equation}
See \ref{eq:group}, \ref{eq:first}, \ref{eq:second}, and \ref{eq:next}.
\end{document}",
        ".",
        &ConvertOptions::default(),
    )
    .unwrap();
    assert!(
        converted.document.labels.contains_key("eq:group"),
        "the subequations parent must have its own equation target"
    );
    let archive = Archive::new(&converted.docx).unwrap();
    let root = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let text: String = root
        .iter(Some(&qn("w:t")))
        .iter()
        .filter_map(|node| node.text.as_deref())
        .collect();
    assert!(text.contains("See 1, 1a, 1b, and 2."), "{text}");
    assert_eq!(root.iter(Some(&qn("m:oMath"))).len(), 3);
    assert!(!converted.report.warnings().iter().any(|entry| {
        entry.construct == "subequations" || entry.message.contains("unresolved reference")
    }));
}
