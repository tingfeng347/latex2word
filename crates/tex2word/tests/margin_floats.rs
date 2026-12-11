use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::{parse::fromstring, xml::qn, zip::Archive};

#[test]
fn margin_float_captions_are_native_omml_and_live_references_not_raw_wrappers() {
    let dir = std::env::temp_dir().join(format!("t2w-margin-floats-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png = [
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0,
        0, 1, 0, 0, 0, 1,
    ];
    std::fs::write(dir.join("helix.png"), png).unwrap();
    let source = r"\documentclass{article}\usepackage{graphicx,fancyvrb}
\begin{document}
\begin{marginfigure}[1.25cm]
\includegraphics{helix.png}\caption{Native margin figure $x^2$}\label{fig:helix}
\end{marginfigure}
\begin{margintable}[-2cm]
\caption{Native margin table $n^2$}\label{tab:values}
\begin{tabular}{cr}A & 12\\B & 34\\\end{tabular}
\end{margintable}
See figure \ref{fig:helix} and table \ref{tab:values}.
\begin{Verbatim}
\begin{marginfigure}\caption{Literal $z^2$}\end{marginfigure}
\end{Verbatim}
\end{document}";
    let result = convert_source(source, dir.to_str().unwrap(), &ConvertOptions::default()).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let archive = Archive::new(&result.docx).unwrap();
    let root = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let captions: Vec<_> = root
        .iter(Some(&qn("w:p")))
        .into_iter()
        .filter(|paragraph| {
            paragraph
                .iter(Some(&qn("w:pStyle")))
                .iter()
                .any(|style| style.get(&qn("w:val")) == Some("Caption"))
        })
        .collect();
    assert_eq!(
        captions.len(),
        2,
        "both actual captions must use the native Caption style"
    );
    assert_eq!(
        root.iter(Some(&qn("m:oMath"))).len(),
        2,
        "caption math must be editable; literal code is not math"
    );
    assert_eq!(root.iter(Some(&qn("w:tbl"))).len(), 1);
    assert_eq!(root.iter(Some(&qn("w:drawing"))).len(), 1);
    let fields: Vec<_> = root
        .iter(Some(&qn("w:instrText")))
        .iter()
        .map(|field| field.itertext())
        .collect();
    for expected in ["SEQ Figure", "SEQ Table", "REF fig_helix", "REF tab_values"] {
        assert!(
            fields.iter().any(|field| field.contains(expected)),
            "missing {expected}: {fields:?}"
        );
    }
    for expected in ["fig_helix", "tab_values"] {
        assert!(
            root.iter(Some(&qn("w:bookmarkStart")))
                .iter()
                .any(|bookmark| bookmark.get(&qn("w:name")) == Some(expected)),
            "missing bookmark {expected}"
        );
    }
    let paragraphs: Vec<_> = root
        .iter(Some(&qn("w:p")))
        .into_iter()
        .map(|paragraph| {
            paragraph
                .iter(Some(&qn("w:t")))
                .iter()
                .map(|text| text.itertext())
                .collect::<String>()
        })
        .collect();
    assert!(
        paragraphs
            .iter()
            .any(|text| text == "See figure 1 and table 1."),
        "REF caches must point to the actual captions: {paragraphs:?}"
    );
    let code = r"\begin{marginfigure}\caption{Literal $z^2$}\end{marginfigure}";
    assert!(paragraphs.iter().any(|text| text == code));
    assert_eq!(
        paragraphs
            .iter()
            .filter(|text| text.contains(r"\caption"))
            .count(),
        1,
        "only intentional source code may contain caption wrappers"
    );
    assert!(!paragraphs
        .iter()
        .any(|text| text.contains("1.25cm") || text.contains("-2cm")));
    assert_eq!(result.report.math_omml, 2);
    assert_eq!(result.report.math_image, 0);
    assert_eq!(result.report.math_raw, 0);
    assert_eq!(
        result.report.warnings().len(),
        2,
        "{:?}",
        result.report.entries
    );
    assert!(result
        .report
        .warnings()
        .iter()
        .all(|entry| entry.message.contains("placement degraded")));
    assert!(tex2word_validate::validate_docx(&result.docx)
        .unwrap()
        .is_empty());
}

#[test]
fn ordinary_figures_and_tables_do_not_gain_margin_placement_warnings() {
    let source = r"\documentclass{article}\begin{document}
\begin{figure}\fbox{Body}\caption{Ordinary figure}\end{figure}
\begin{table}\begin{tabular}{c}A\\\end{tabular}\caption{Ordinary table}\end{table}
\end{document}";
    let result = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    assert!(!result
        .report
        .warnings()
        .iter()
        .any(|entry| entry.message.contains("margin")));
}

#[test]
fn marginfigure_roundtrip_rejects_an_environment_the_generated_preamble_cannot_define() {
    for environment in ["marginfigure", "marginfigure*"] {
        let source = format!(
            r"\documentclass{{article}}\begin{{document}}
\begin{{{environment}}}\fbox{{Body}}\caption{{Margin figure $x^2$}}\label{{fig:margin}}\end{{{environment}}}
\end{{document}}"
        );
        let result = convert_source(&source, ".", &ConvertOptions::default()).unwrap();
        for reconcile in [false, true] {
            let error = tex2word::roundtrip::to_latex(&result.docx, reconcile)
                .expect_err("the generated article/report preamble cannot replay marginfigure");
            assert!(
                error.0.contains("unsupported source environment") && error.0.contains(environment),
                "{error}"
            );
        }
    }
}

#[test]
fn marginfigure_replay_guard_checks_the_source_root_not_literal_examples() {
    use tex2word_ir::{Block, Document, Figure};

    for root in [
        r"\begin{marginfigure}\caption{Actual}\end{marginfigure}",
        r"\begin{marginfigure*}\caption{Actual}\end{marginfigure*}",
        concat!(
            "  % Leading source comment\n ",
            r"\begin {marginfigure}\caption{Actual}\end{marginfigure}"
        ),
    ] {
        let document = Document {
            blocks: vec![Block::Figure(Figure {
                source: root.into(),
                ..Figure::default()
            })],
            ..Document::default()
        };
        assert!(
            tex2word_latex::write_latex(&document).is_err(),
            "actual source root must be rejected: {root}"
        );
    }

    let literal = r"\begin{figure}
\begin{verbatim}
\begin{marginfigure}\caption{Literal}\end{marginfigure}
\end{verbatim}
\caption{Ordinary figure}
\end{figure}";
    let document = Document {
        blocks: vec![Block::Figure(Figure {
            source: literal.into(),
            ..Figure::default()
        })],
        ..Document::default()
    };
    let latex = tex2word_latex::write_latex(&document)
        .expect("an ordinary source root containing a literal marginfigure example is supported");
    assert!(latex.contains(literal));
}

#[test]
fn margintable_roundtrip_uses_standard_table_and_literal_margin_code_remains_supported() {
    let source = r"\documentclass{article}\begin{document}
\begin{margintable}[2cm]
\caption{Values $n^2$}\label{tab:values}
\begin{tabular}{cr}A & 12\\B & 34\\\end{tabular}
\end{margintable}
\begin{verbatim}
\begin{marginfigure}\caption{Literal}\end{marginfigure}
\end{verbatim}
\end{document}";
    let result = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    for reconcile in [false, true] {
        let latex = tex2word::roundtrip::to_latex(&result.docx, reconcile)
            .unwrap()
            .unwrap();
        assert!(latex.contains(r"\begin{table}"), "{latex}");
        assert!(latex.contains(r"\begin{tabular}"), "{latex}");
        assert!(latex.contains(r"\caption{Values $n^2$}"), "{latex}");
        assert!(!latex.contains(r"\begin{margintable}"), "{latex}");
        assert!(
            latex.contains("\\begin{verbatim}\n\\begin{marginfigure}\\caption{Literal}\\end{marginfigure}\n\\end{verbatim}"),
            "{latex}"
        );
    }
}
