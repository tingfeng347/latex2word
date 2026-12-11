use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::{qn, Element};
use tex2word_ooxml::zip::Archive;

const SOURCE: &str = r"\documentclass{article}
\setmainfont{Source Latin}
\setCJKmainfont{Source CJK}
\setCJKsansfont{Source Sans}
\setCJKmonofont{Source Mono}
\begin{document}
\section{見出し}本文 \texttt{code文字}.
\begin{verbatim}
code文字
\end{verbatim}
\end{document}";

fn part(docx: &[u8], name: &str) -> Element {
    fromstring(&Archive::new(docx).unwrap().read(name).unwrap()).unwrap()
}

fn defaults(styles: &Element) -> &Element {
    styles
        .find_path(&[
            &qn("w:docDefaults"),
            &qn("w:rPrDefault"),
            &qn("w:rPr"),
            &qn("w:rFonts"),
        ])
        .unwrap()
}

fn style_fonts<'a>(styles: &'a Element, id: &str) -> &'a Element {
    styles
        .children
        .iter()
        .find(|s| s.get(&qn("w:styleId")) == Some(id))
        .unwrap()
        .find_path(&[&qn("w:rPr"), &qn("w:rFonts")])
        .unwrap()
}

#[test]
fn stock_times_keeps_its_courier_typewriter_family_and_explicit_override_wins() {
    let source = r"\documentclass{article}\usepackage{times}\usepackage{url}
\begin{document}Path \path{generated/results_raw.json}.\end{document}";
    for (requested, expected) in [(None, "Courier New"), (Some("Menlo"), "Menlo")] {
        let converted = convert_source(
            source,
            ".",
            &ConvertOptions {
                mono_font: requested.map(str::to_owned),
                ..Default::default()
            },
        )
        .unwrap();
        let document = part(&converted.docx, "word/document.xml");
        let code = document
            .iter(Some(&qn("w:r")))
            .into_iter()
            .find(|run| {
                run.iter(Some(&qn("w:t")))
                    .iter()
                    .any(|t| t.text.as_deref() == Some("generated/results_raw.json"))
            })
            .unwrap();
        let fonts = code.find_path(&[&qn("w:rPr"), &qn("w:rFonts")]).unwrap();
        assert_eq!(fonts.get(&qn("w:ascii")), Some(expected));
        assert_eq!(fonts.get(&qn("w:hAnsi")), Some(expected));
    }
}

#[test]
fn times_typewriter_mapping_does_not_guess_overrides_or_unknown_packages() {
    for extra in [r"\renewcommand{\ttdefault}{cmtt}", r"\usepackage{newtxtt}"] {
        let source = format!(
            r"\documentclass{{article}}\usepackage{{times}}{extra}
\begin{{document}}\texttt{{literal}}\end{{document}}"
        );
        let converted = convert_source(&source, ".", &ConvertOptions::default()).unwrap();
        let document = part(&converted.docx, "word/document.xml");
        let fonts = document.iter(Some(&qn("w:rFonts")));
        assert!(fonts
            .iter()
            .all(|f| f.get(&qn("w:ascii")) != Some("Courier New")));
    }
}

#[test]
fn times_typewriter_mapping_requires_an_active_preamble_import() {
    for source in [
        r"\documentclass{article}\usepackage{url}\begin{document}\begin{verbatim}\usepackage{times}\end{verbatim}\path{generated/results_raw.json}\end{document}",
        r"\documentclass{article}\newcommand{\unused}{\usepackage{times}}\begin{document}\texttt{literal}\end{document}",
        r"\documentclass{article}\iffalse\usepackage{times}\fi\begin{document}\texttt{literal}\end{document}",
        r"\documentclass{article}\newcommand{\unused}[1]{}\unused{\usepackage{times}}\begin{document}\texttt{literal}\end{document}",
    ] {
        let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
        let document = part(&converted.docx, "word/document.xml");
        assert!(
            document
                .iter(Some(&qn("w:rFonts")))
                .iter()
                .all(|font| font.get(&qn("w:ascii")) != Some("Courier New")),
            "{source}"
        );
    }
}

#[test]
fn omitted_font_options_preserve_explicit_source_families() {
    let converted = convert_source(SOURCE, ".", &ConvertOptions::default()).unwrap();
    let styles = part(&converted.docx, "word/styles.xml");
    assert_eq!(defaults(&styles).get(&qn("w:ascii")), Some("Source Latin"));
    assert_eq!(defaults(&styles).get(&qn("w:eastAsia")), Some("Source CJK"));
    assert_eq!(
        style_fonts(&styles, "Heading1").get(&qn("w:eastAsia")),
        Some("Source Sans")
    );
    assert_eq!(
        style_fonts(&styles, "SourceCode").get(&qn("w:eastAsia")),
        Some("Source Mono")
    );
}

#[test]
fn explicit_target_fonts_cover_body_headings_and_native_code() {
    let options = ConvertOptions {
        embed_manifest: false,
        main_font: Some("Times New Roman".into()),
        cjk_main_font: Some("Hiragino Mincho ProN".into()),
        cjk_sans_font: Some("Hiragino Kaku Gothic ProN".into()),
        cjk_mono_font: Some("Hiragino Kaku Gothic ProN".into()),
        mono_font: Some("Menlo".into()),
        ..Default::default()
    };
    let converted = convert_source(SOURCE, ".", &options).unwrap();
    let styles = part(&converted.docx, "word/styles.xml");
    let body = defaults(&styles);
    for slot in ["ascii", "hAnsi", "cs"] {
        assert_eq!(body.get(&qn(&format!("w:{slot}"))), Some("Times New Roman"));
        assert_eq!(
            style_fonts(&styles, "SourceCode").get(&qn(&format!("w:{slot}"))),
            Some("Menlo")
        );
    }
    assert_eq!(body.get(&qn("w:eastAsia")), Some("Hiragino Mincho ProN"));
    assert_eq!(
        style_fonts(&styles, "Heading1").get(&qn("w:eastAsia")),
        Some("Hiragino Kaku Gothic ProN")
    );
    let document = part(&converted.docx, "word/document.xml");
    let code_runs: Vec<_> = document
        .iter(Some(&qn("w:r")))
        .into_iter()
        .filter(|r| {
            r.find_path(&[&qn("w:rPr"), &qn("w:rStyle")])
                .and_then(|s| s.get(&qn("w:val")))
                == Some("SourceCodeChar")
        })
        .collect();
    assert!(!code_runs.is_empty());
    for run in code_runs {
        let fonts = run.find_path(&[&qn("w:rPr"), &qn("w:rFonts")]).unwrap();
        assert_eq!(fonts.get(&qn("w:ascii")), Some("Menlo"));
        assert_eq!(
            fonts.get(&qn("w:eastAsia")),
            Some("Hiragino Kaku Gothic ProN")
        );
    }
    let tex = tex2word::roundtrip::to_latex(&converted.docx, false)
        .unwrap()
        .unwrap();
    assert!(tex.contains("\\texttt{code文字}"), "{tex}");
    assert!(tex2word_validate::validate_docx(&converted.docx)
        .unwrap()
        .is_empty());
}

#[test]
fn explicit_font_override_keeps_reference_document_geometry() {
    let reference = convert_source(
        r"\documentclass{article}\usepackage[paperwidth=170mm,paperheight=240mm,margin=17mm]{geometry}\begin{document}Template.\end{document}",
        ".", &ConvertOptions::default(),
    ).unwrap();
    let path = std::env::temp_dir().join(format!("t2w-font-reference-{}.docx", std::process::id()));
    std::fs::write(&path, &reference.docx).unwrap();
    let options = ConvertOptions {
        reference_doc: Some(path.to_string_lossy().into_owned()),
        main_font: Some("Times New Roman".into()),
        mono_font: Some("Menlo".into()),
        ..Default::default()
    };
    let converted = convert_source(SOURCE, ".", &options).unwrap();
    std::fs::remove_file(path).unwrap();
    let styles = part(&converted.docx, "word/styles.xml");
    assert_eq!(
        defaults(&styles).get(&qn("w:ascii")),
        Some("Times New Roman")
    );
    let reference_xml = part(&reference.docx, "word/document.xml");
    let converted_xml = part(&converted.docx, "word/document.xml");
    for property in ["pgSz", "pgMar"] {
        assert_eq!(
            reference_xml.iter(Some(&qn(&format!("w:{property}"))))[0],
            converted_xml.iter(Some(&qn(&format!("w:{property}"))))[0],
        );
    }
}

#[test]
fn explicit_body_font_covers_generated_text_arrows_in_body_and_footnotes() {
    let source = r"\documentclass{article}\begin{document}Body → text.\footnote{Footnote → text.}\end{document}";
    for main_font in [None, Some("Times New Roman")] {
        let options = ConvertOptions {
            main_font: main_font.map(str::to_owned),
            ..Default::default()
        };
        let converted = convert_source(source, ".", &options).unwrap();
        for story in ["word/document.xml", "word/footnotes.xml"] {
            let root = part(&converted.docx, story);
            let symbols: Vec<_> = root
                .iter(Some(&qn("w:r")))
                .into_iter()
                .filter(|run| {
                    run.find(&qn("w:t")).and_then(|text| text.text.as_deref()) == Some("→")
                })
                .collect();
            assert_eq!(symbols.len(), 1, "{story}");
            let fonts = symbols[0]
                .find_path(&[&qn("w:rPr"), &qn("w:rFonts")])
                .unwrap();
            for slot in ["ascii", "hAnsi", "eastAsia", "cs"] {
                assert_eq!(
                    fonts.get(&qn(&format!("w:{slot}"))),
                    Some(main_font.unwrap_or("Segoe UI Symbol")),
                    "{story}: {slot}"
                );
            }
        }
    }
}
