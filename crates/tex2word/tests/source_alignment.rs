use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::Element;
use tex2word_ooxml::zip::Archive;

fn w(name: &str) -> String {
    format!("{{http://schemas.openxmlformats.org/wordprocessingml/2006/main}}{name}")
}

fn part(source: &str, options: &ConvertOptions, name: &str) -> Element {
    let result = convert_source(source, ".", options).unwrap();
    let xml = Archive::new(&result.docx).unwrap().read(name).unwrap();
    fromstring(&xml).unwrap()
}

fn document(source: &str, options: &ConvertOptions) -> Element {
    part(source, options, "word/document.xml")
}

fn paragraphs(node: &Element) -> Vec<&Element> {
    let mut result = Vec::new();
    if node.tag() == w("p") {
        result.push(node);
    }
    for child in &node.children {
        result.extend(paragraphs(child));
    }
    result
}

fn alignment(paragraph: &Element) -> Option<&str> {
    paragraph
        .find_path(&[&w("pPr"), &w("jc")])
        .and_then(|node| node.get(&w("val")))
}

#[test]
fn explicit_source_typography_justifies_body_but_keeps_local_alignment() {
    let source = r"\documentclass{article}
\renewcommand{\normalsize}{\@setfontsize\normalsize{10}{11}}
\begin{document}
Ordinary body text.\\Second line.
\begin{flushleft}Left aligned text.\end{flushleft}
\begin{center}Centered text.\end{center}
\begin{tabular}{l}Table text.\end{tabular}
\end{document}";
    let xml = document(source, &ConvertOptions::default());
    let ps = paragraphs(&xml);
    assert_eq!(alignment(ps[0]), Some("both"));
    assert_eq!(ps[0].iter(Some(&w("br"))).len(), 1);
    assert_ne!(alignment(ps[1]), Some("both"));
    assert_eq!(alignment(ps[2]), Some("center"));
    assert_ne!(alignment(ps[3]), Some("both"));
    let settings = part(source, &ConvertOptions::default(), "word/settings.xml");
    assert!(settings
        .find_path(&[&w("compat"), &w("doNotExpandShiftReturn")])
        .is_some());
}

#[test]
fn documents_without_source_typography_keep_the_existing_alignment() {
    let source = r"\documentclass{article}\begin{document}Body.\end{document}";
    let xml = document(source, &ConvertOptions::default());
    assert_eq!(alignment(paragraphs(&xml)[0]), None);
    let settings = part(source, &ConvertOptions::default(), "word/settings.xml");
    assert!(settings.find(&w("compat")).is_none());
}

#[test]
fn reference_doc_keeps_its_alignment_authority() {
    let reference = convert_source(
        r"\documentclass{article}\begin{document}Template.\end{document}",
        ".",
        &ConvertOptions::default(),
    )
    .unwrap();
    let path = std::env::temp_dir().join(format!(
        "t2w-alignment-reference-{}.docx",
        std::process::id()
    ));
    std::fs::write(&path, reference.docx).unwrap();
    let options = ConvertOptions {
        reference_doc: Some(path.to_string_lossy().into_owned()),
        ..ConvertOptions::default()
    };
    let source = r"\documentclass{article}
\renewcommand{\normalsize}{\@setfontsize\normalsize{10}{11}}
\begin{document}Body.\end{document}";
    let xml = document(source, &options);
    assert_eq!(alignment(paragraphs(&xml)[0]), None);
    let settings = part(source, &options, "word/settings.xml");
    assert!(settings.find(&w("compat")).is_none());
    let _ = std::fs::remove_file(path);
}
