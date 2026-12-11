use tex2word::{convert_source, roundtrip, ConvertOptions};
use tex2word_ir::Block;
use tex2word_ooxml::zip::{self, Archive};

const SOURCE: &str = r"\documentclass{article}
\renewcommand{\normalsize}{\@setfontsize\normalsize{10}{11}}
\renewcommand{\paragraph}{\@startsection{paragraph}{4}{0pt}{1ex}{-1em}{\normalfont\normalsize\bfseries}}
\begin{document}
\paragraph{Compiler Diagnostics}\label{sec:diagnostics}
The diagnostics-based scoring function evaluates $x^2$.
\end{document}";

#[test]
fn run_in_layout_preserves_heading_and_body_during_reconciled_roundtrip() {
    let converted = convert_source(SOURCE, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap()).unwrap();
    assert!(xml.contains("w:specVanish"), "exercise the run-in path");
    let read_back = tex2word_frontend::docx_reader::read_docx(&converted.docx, None).unwrap();
    assert!(matches!(read_back.blocks.first(), Some(Block::Heading(h)) if h.level == 4));
    assert!(matches!(read_back.blocks.get(1), Some(Block::Paragraph(_))));
    let expected = tex2word_latex::write_latex(&converted.document).unwrap();
    assert_eq!(
        roundtrip::to_latex(&converted.docx, true).unwrap().unwrap(),
        expected
    );
}

#[test]
fn prose_edits_after_a_run_in_heading_keep_heading_bookmark_and_native_math() {
    let converted = convert_source(SOURCE, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let members: Vec<_> = archive
        .names()
        .iter()
        .map(|name| {
            let bytes = archive.read(name).unwrap();
            let data = if *name == "word/document.xml" {
                let xml = String::from_utf8(bytes).unwrap();
                assert!(xml.contains("w:specVanish"), "exercise the run-in path");
                xml.replace("diagnostics-based", "improved").into_bytes()
            } else {
                bytes
            };
            (name.to_string(), data)
        })
        .collect();
    let edited = zip::write(&members);
    let expected = tex2word_latex::write_latex(&converted.document)
        .unwrap()
        .replace("diagnostics-based", "improved");
    assert_eq!(
        roundtrip::to_latex(&edited, true).unwrap().unwrap(),
        expected
    );
}
