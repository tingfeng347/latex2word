use tex2word_frontend::parser::parse_document;
use tex2word_ir::{Block, Inline};

#[test]
fn file_backed_tcolorbox_calls_keep_literal_code_and_source_titles() {
    let dir = std::env::temp_dir().join(format!("t2w-input-listing-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("program.tex"),
        "discard header\n% keep literal percent\n\\begin{tikzpicture}\n\\draw (0,0) -- (1,1);\n\\end{tikzpicture}\n",
    ).unwrap();
    let source = r"\documentclass{article}
\newcommand{\model}{Example}
\begin{document}
\begin{figure}
\newtcbinputlisting{\program}[3][]{listing only,minted language=latex,
  minted options={firstline=2,#1},title={#2},listing file={#3}}
\begin{tcbraster}[raster columns=2]
\program{\model (A)}{program.tex}
\program[lastline=3]{Second}{program.tex}
\end{tcbraster}
\caption{Programs}\label{fig:programs}
\end{figure}
\end{document}";
    let (doc, report) = parse_document(source, dir.to_str().unwrap(), None).unwrap();
    let Block::Figure(figure) = &doc.blocks[0] else {
        panic!("{:?}", doc.blocks)
    };
    assert_eq!(figure.blocks.len(), 2, "{:?}", figure.blocks);
    let codes: Vec<_> = figure
        .blocks
        .iter()
        .map(|block| {
            let Block::CodeBlock(code) = block else {
                panic!("{block:?}")
            };
            code
        })
        .collect();
    assert_eq!(codes[0].lang.as_deref(), Some("latex"));
    assert_eq!(
        codes[0].text,
        "% keep literal percent\n\\begin{tikzpicture}\n\\draw (0,0) -- (1,1);\n\\end{tikzpicture}"
    );
    assert_eq!(
        codes[1].text,
        "% keep literal percent\n\\begin{tikzpicture}"
    );
    assert!(
        matches!(&codes[0].caption.as_ref().unwrap()[0], Inline::Text(t) if t.value == "Example (A)")
    );
    assert!(!codes[0].caption_numbered);
    assert!(
        report
            .to_value()
            .get("entries")
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty(),
        "{:?}",
        report.to_value()
    );
    std::fs::remove_dir_all(dir).unwrap();
}
