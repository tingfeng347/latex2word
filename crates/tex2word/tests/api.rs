//! Smoke tests of the public API: convert, validate, read back.

use tex2word::roundtrip::{recover_ir, to_latex};
use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::zip::Archive;

const SRC: &str = r"\documentclass{article}
\title{Smoke}
\begin{document}
\maketitle
\section{Intro}\label{sec:intro}
Euler: $e^{i\pi} + 1 = 0$, see Section~\ref{sec:intro}.
\begin{equation}\label{eq:a}
\int_0^1 x^2\,dx = \frac{1}{3}
\end{equation}
\end{document}
";

#[test]
fn converts_to_a_valid_docx() {
    let r = convert_source(SRC, ".", &ConvertOptions::default()).unwrap();
    assert!(r.docx.starts_with(b"PK"));
    assert_eq!(
        tex2word_validate::validate_docx(&r.docx).unwrap(),
        Vec::<String>::new()
    );
    assert_eq!(r.report.math_omml, 2);
}

#[test]
fn round_trips_through_the_manifest() {
    let r = convert_source(SRC, ".", &ConvertOptions::default()).unwrap();
    let ir = recover_ir(&r.docx).unwrap().expect("manifest");
    assert_eq!(ir.blocks, r.document.blocks);
    let tex = to_latex(&r.docx, true).unwrap().unwrap();
    assert!(tex.contains("\\section{Intro}\\label{sec:intro}"), "{tex}");
    assert!(tex.contains("\\begin{equation}"), "{tex}");
}

#[test]
fn reads_a_docx_without_manifest() {
    let opts = ConvertOptions {
        embed_manifest: false,
        ..ConvertOptions::default()
    };
    let r = convert_source(SRC, ".", &opts).unwrap();
    let tex = to_latex(&r.docx, true).unwrap().unwrap();
    assert!(tex.contains("\\section{Intro}"), "{tex}");
    assert!(tex.contains("\\frac{1}{3}"), "{tex}");
}

#[test]
fn resolves_images_from_graphicspath() {
    let dir = std::env::temp_dir().join(format!("t2w-graphicspath-{}", std::process::id()));
    let figures = dir.join("figures");
    std::fs::create_dir_all(&figures).unwrap();
    let png = [
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0,
        0, 1, 0, 0, 0, 1,
    ];
    std::fs::write(figures.join("chart.png"), png).unwrap();
    let source = r#"\documentclass{article}
\usepackage{graphicx}
\graphicspath{{figures/}}
\begin{document}
\begin{figure}\includegraphics{chart.png}\caption{Chart}\end{figure}
\end{document}
"#;
    let converted =
        convert_source(source, dir.to_str().unwrap(), &ConvertOptions::default()).unwrap();
    let media = Archive::new(&converted.docx).unwrap();
    assert!(media
        .names()
        .iter()
        .any(|name| name.starts_with("word/media/")));
    assert!(!converted.report.entries.iter().any(|entry| {
        entry.construct == "includegraphics" && entry.message.contains("image file not found")
    }));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn resolves_nested_graphicspath_with_relative_base_dir() {
    let cwd = std::env::current_dir().unwrap();
    let relative = format!("target/t2w-graphicspath-nested-{}", std::process::id());
    let dir = cwd.join(&relative);
    let figures = dir.join("figures");
    let sections = dir.join("sections");
    std::fs::create_dir_all(&figures).unwrap();
    std::fs::create_dir_all(&sections).unwrap();
    let png = [
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0,
        0, 1, 0, 0, 0, 1,
    ];
    std::fs::write(figures.join("nested.png"), png).unwrap();
    std::fs::write(
        sections.join("body.tex"),
        r"\graphicspath{{figures/}}\begin{figure}\includegraphics{nested.png}\caption{Nested}\end{figure}",
    )
    .unwrap();
    let source = r"\documentclass{article}
\usepackage{graphicx}
\begin{document}
\input{sections/body}
\end{document}
";
    let converted = convert_source(source, &relative, &ConvertOptions::default()).unwrap();
    let media = Archive::new(&converted.docx).unwrap();
    assert!(media
        .names()
        .iter()
        .any(|name| name.starts_with("word/media/")));
    assert!(!converted.report.entries.iter().any(|entry| {
        entry.construct == "includegraphics" && entry.message.contains("image file not found")
    }));
    let _ = std::fs::remove_dir_all(dir);
}
