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
    assert_eq!(report.entries.len(), 1, "{:?}", report.entries);
    let entry = &report.entries[0];
    assert_eq!(entry.severity, "warning");
    assert_eq!(entry.construct, "float-placement");
    assert_eq!(entry.message, "figure (class/package default placement): placement degraded to source-order body content; TeX float position selection and queue scheduling are not evaluated");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn file_listings_preserve_source_font_metrics_and_line_highlights() {
    let dir = std::env::temp_dir().join(format!("t2w-listing-metrics-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("program.tex"), "first\nsecond\n").unwrap();
    std::fs::write(
        dir.join("paper.sty"),
        r"\RequirePackage[nomono]{newtxtt}
\renewcommand{\tiny}{\@setfontsize\tiny\@vipt\@viipt}
\renewcommand{\scriptsize}{\@setfontsize\scriptsize\@viipt\@viiipt}",
    )
    .unwrap();
    let source = r"\documentclass{article}\usepackage{paper}\begin{document}
\begin{figure}
\newtcbinputlisting{\program}[3][]{listing only,fontupper=\tiny,fonttitle=\scriptsize,
 minted language=latex,minted options={linenos=true,#1},title={#2},listing file={#3}}
\begin{tcbraster}[raster columns=2]
\program[numbers=right,highlightlines={2}]{Example}{program.tex}
\end{tcbraster}\caption{Programs}\end{figure}\end{document}";
    let (doc, report) = parse_document(source, dir.to_str().unwrap(), None).unwrap();
    let Block::Figure(figure) = &doc.blocks[0] else {
        panic!("{:?}", doc.blocks)
    };
    let source = figure.source.as_str();
    assert!(source.contains(r"fontupper={\fontsize{6}{7}}"), "{source}");
    assert!(source.contains(r"fonttitle={\fontsize{7}{8}}"), "{source}");
    assert!(source.contains("fontfamily={newtxtt}"), "{source}");
    assert!(source.contains("numbers={right}"), "{source}");
    assert!(source.contains("highlightlines={2}"), "{source}");
    let Block::CodeBlock(code) = &figure.blocks[0] else {
        panic!("{:?}", figure.blocks)
    };
    assert_eq!(code.text, "first\nsecond");
    assert_eq!(report.entries.len(), 1, "{:?}", report.entries);
    let entry = &report.entries[0];
    assert_eq!(entry.severity, "warning");
    assert_eq!(entry.construct, "float-placement");
    assert_eq!(entry.message, "figure (class/package default placement): placement degraded to source-order body content; TeX float position selection and queue scheduling are not evaluated");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn listing_font_mapping_requires_a_real_package_and_explicit_code_metrics() {
    let dir = std::env::temp_dir().join(format!("t2w-listing-font-guard-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("program.tex"), "literal code\n").unwrap();
    for (declaration, options, expected) in [
        (
            r"\usepackage[straightquotes]{newtxtt}",
            r",fontupper=\tiny",
            true,
        ),
        (r"\usepackage{graphicx,newtxtt}", r",fontupper=\tiny", true),
        ("% \\usepackage{newtxtt}\n", r",fontupper=\tiny", false),
        (
            r"\usepackage{newtxtt-alternative}",
            r",fontupper=\tiny",
            false,
        ),
        (r"\usepackage{newtxtt}", ",fonttitle=\\tiny", false),
        (
            r"\usepackage{newtxtt}",
            r",fontupper=\customunknownsize",
            false,
        ),
    ] {
        let source = format!(
            r"\documentclass{{article}}{declaration}\begin{{document}}
\begin{{figure}}
\newtcbinputlisting{{\program}}[2]{{listing only{options},title={{#1}},listing file={{#2}}}}
\program{{Example}}{{program.tex}}
\caption{{Programs}}\end{{figure}}\end{{document}}"
        );
        let (doc, _) = parse_document(&source, dir.to_str().unwrap(), None).unwrap();
        let Block::Figure(figure) = &doc.blocks[0] else {
            panic!("{:?}", doc.blocks)
        };
        assert_eq!(
            figure.source.contains("fontfamily={newtxtt}"),
            expected,
            "{source}\n{}",
            figure.source
        );
        let Block::CodeBlock(code) = &figure.blocks[0] else {
            panic!("{:?}", figure.blocks)
        };
        assert_eq!(code.text, "literal code");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
