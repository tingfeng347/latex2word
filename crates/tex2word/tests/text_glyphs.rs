use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::{parse::fromstring, qn, zip::Archive};

#[test]
fn docx_keeps_printed_text_glyphs_and_literal_code_editable() {
    let source = r"\documentclass{article}
\begin{document}
The document's directory. \texttt{file's.tex}. \cite{tex,latex}
\begin{thebibliography}{2}
\bibitem{tex}The {\TeX}book.
\bibitem{latex}{\LaTeX}: A Document Preparation System.
\end{thebibliography}
\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let text = document
        .iter(Some(&qn("w:t")))
        .iter()
        .filter_map(|node| node.text.as_deref())
        .collect::<String>();
    for expected in [
        "document’s directory",
        "file's.tex",
        "The TEXbook",
        "LATEX: A Document Preparation System",
    ] {
        assert!(
            text.contains(expected),
            "missing {expected:?} from {text:?}"
        );
    }
    let problems = tex2word_validate::validate_docx(&converted.docx).unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    assert!(
        archive
            .names()
            .iter()
            .all(|name| !name.starts_with("word/media/")),
        "text-glyph correction must remain native editable runs"
    );
}
