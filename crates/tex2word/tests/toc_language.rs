//! Language options must reach visible content as well as package metadata.

use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::zip::Archive;

#[test]
fn explicit_language_reaches_the_writer_before_toc_titles_are_built() {
    let source = r"\documentclass{article}
\begin{document}
\tableofcontents
\listoffigures
\listoftables
\section{Introduction}
Text.
\end{document}";
    let result = convert_source(
        source,
        ".",
        &ConvertOptions {
            language: Some("ja-JP".into()),
            ..ConvertOptions::default()
        },
    )
    .unwrap();
    let archive = Archive::new(&result.docx).unwrap();
    let document = String::from_utf8(archive.read("word/document.xml").unwrap()).unwrap();
    for title in ["目次", "図目次", "表目次"] {
        assert!(document.contains(&format!(">{title}</w:t>")), "{document}");
    }
    assert!(!document.contains(">Contents</w:t>"), "{document}");
    assert_eq!(result.document.meta.language.as_deref(), Some("ja-JP"));
    let styles = String::from_utf8(archive.read("word/styles.xml").unwrap()).unwrap();
    assert!(styles.contains("w:val=\"ja-JP\""), "{styles}");
    let recovered = tex2word::roundtrip::recover_ir(&result.docx)
        .unwrap()
        .expect("embedded manifest");
    assert_eq!(recovered.meta.language.as_deref(), Some("ja-JP"));
}
