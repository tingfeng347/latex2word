use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::{parse::fromstring, qn, xml::Element, zip::Archive};

fn on(element: Option<&Element>) -> Option<bool> {
    element.map(|node| !matches!(node.get(&qn("w:val")), Some("0" | "false" | "off")))
}

fn effective_italic(document: &Element, styles: &Element, word: &str) -> bool {
    let paragraph = document
        .iter(Some(&qn("w:p")))
        .into_iter()
        .find(|paragraph| {
            paragraph.iter(Some(&qn("w:t"))).iter().any(|text| {
                text.text
                    .as_deref()
                    .is_some_and(|value| value.contains(word))
            })
        })
        .unwrap();
    let run = paragraph
        .iter(Some(&qn("w:r")))
        .into_iter()
        .find(|run| {
            run.iter(Some(&qn("w:t"))).iter().any(|text| {
                text.text
                    .as_deref()
                    .is_some_and(|value| value.contains(word))
            })
        })
        .unwrap();
    if let Some(value) = on(run.find_path(&[&qn("w:rPr"), &qn("w:i")])) {
        return value;
    }
    let mut style_id = paragraph
        .find_path(&[&qn("w:pPr"), &qn("w:pStyle")])
        .and_then(|style| style.get(&qn("w:val")))
        .unwrap_or("Normal");
    // Follow the actual DOCX style inheritance: a native paragraph must not
    // gain italics merely because the writer labels it as a quotation.
    loop {
        let style = styles
            .children
            .iter()
            .find(|style| style.get(&qn("w:styleId")) == Some(style_id))
            .unwrap();
        if let Some(value) = on(style.find_path(&[&qn("w:rPr"), &qn("w:i")])) {
            return value;
        }
        match style
            .find(&qn("w:basedOn"))
            .and_then(|base| base.get(&qn("w:val")))
        {
            Some(base) => style_id = base,
            None => return false,
        }
    }
}

#[test]
fn quote_quotation_and_verse_keep_plain_text_upright_and_explicit_emphasis_italic() {
    for environment in ["quote", "quotation", "verse"] {
        let source = format!(
            r"\documentclass{{article}}\begin{{document}}
\begin{{{environment}}}plainword \emph{{emphasizedword}}\end{{{environment}}}
\end{{document}}"
        );
        let converted = convert_source(&source, ".", &ConvertOptions::default()).unwrap();
        let archive = Archive::new(&converted.docx).unwrap();
        let document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
        let styles = fromstring(&archive.read("word/styles.xml").unwrap()).unwrap();
        assert!(
            !effective_italic(&document, &styles, "plainword"),
            "{environment}"
        );
        assert!(
            effective_italic(&document, &styles, "emphasizedword"),
            "{environment}"
        );
    }
}

#[test]
fn quotation_inherits_outer_emphasis_and_preserves_local_upright_overrides() {
    let source = r"\documentclass{article}\begin{document}
\begin{em}\begin{quote}outerword \emph{nestedplain} \textit{fixeditalic}\end{quote}\end{em}
\par afterword
\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let styles = fromstring(&archive.read("word/styles.xml").unwrap()).unwrap();
    for (word, expected) in [
        ("outerword", true),
        ("nestedplain", false),
        ("fixeditalic", true),
        ("afterword", false),
    ] {
        assert_eq!(
            effective_italic(&document, &styles, word),
            expected,
            "{word}"
        );
    }
}

#[test]
fn unused_quote_style_keeps_the_bundled_bytes_and_reference_owns_used_quote_formatting() {
    let body = r"\documentclass{article}\begin{document}Quote example.\end{document}";
    let reference = convert_source(body, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&reference.docx).unwrap();
    let styles = archive.read("word/styles.xml").unwrap();
    assert_eq!(styles, tex2word_backend::templates::load_styles_xml());
    let directory =
        std::env::temp_dir().join(format!("tex2word-reference-quote-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("reference.docx");
    std::fs::write(&path, &reference.docx).unwrap();
    let converted = convert_source(
        r"\documentclass{article}\begin{document}\begin{quote}referenceword\end{quote}\end{document}",
        ".",
        &ConvertOptions { reference_doc: Some(path.to_str().unwrap().into()), ..Default::default() },
    ).unwrap();
    let actual = Archive::new(&converted.docx).unwrap();
    let actual_styles = fromstring(&actual.read("word/styles.xml").unwrap()).unwrap();
    let expected_styles = fromstring(&styles).unwrap();
    let quote_style = |root: &Element| {
        root.children
            .iter()
            .find(|style| style.get(&qn("w:styleId")) == Some("Quote"))
            .unwrap()
            .clone()
    };
    assert_eq!(quote_style(&actual_styles), quote_style(&expected_styles));
    let document = fromstring(&actual.read("word/document.xml").unwrap()).unwrap();
    assert!(effective_italic(
        &document,
        &fromstring(&styles).unwrap(),
        "referenceword"
    ));
    std::fs::remove_dir_all(directory).unwrap();
}
