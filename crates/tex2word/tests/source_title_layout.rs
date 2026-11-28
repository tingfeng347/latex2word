use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::Element;
use tex2word_ooxml::zip::Archive;

fn w(name: &str) -> String {
    format!("{{http://schemas.openxmlformats.org/wordprocessingml/2006/main}}{name}")
}

fn text(node: &Element) -> String {
    node.text.clone().unwrap_or_default() + &node.children.iter().map(text).collect::<String>()
}

#[test]
fn source_title_rules_author_rows_and_abstract_heading_reach_word() {
    let source = r"\documentclass{article}
\usepackage[final]{styles/neurips_2024}
\title{An editable paper}
\author{Alice\footnotemark\And Bob\footnotemark\And Carol\footnotemark\AND\\[-20pt]Research group\footnotemark[2] $^{∗,‡}$}
\begin{document}\maketitle
\begin{abstract}A short summary.\end{abstract}
Body\footnote{A real note}.\end{document}";
    let directory = format!("{}/../../examples/detikzify", env!("CARGO_MANIFEST_DIR"));
    let converted = convert_source(source, &directory, &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let body = document.find(&w("body")).unwrap();
    let title = body
        .children
        .iter()
        .find(|p| text(p).contains("An editable paper"))
        .unwrap();
    let borders = title.find_path(&[&w("pPr"), &w("pBdr")]).unwrap();
    assert_eq!(borders.find(&w("top")).unwrap().get(&w("sz")), Some("32"));
    assert_eq!(borders.find(&w("bottom")).unwrap().get(&w("sz")), Some("8"));
    let authors = body
        .children
        .iter()
        .find(|p| text(p).contains("Alice"))
        .unwrap();
    assert!(text(authors).contains("Bob") && text(authors).contains("Carol"));
    for marker in ['∗', '†', '‡'] {
        assert!(text(authors).contains(marker));
    }
    let heading = body
        .children
        .iter()
        .find(|p| text(p) == "Abstract")
        .unwrap();
    assert_eq!(
        heading
            .find_path(&[&w("pPr"), &w("jc")])
            .unwrap()
            .get(&w("val")),
        Some("center")
    );
    let notes = String::from_utf8(archive.read("word/footnotes.xml").unwrap()).unwrap();
    assert_eq!(notes.matches("w:footnote w:id=").count(), 1, "{notes}");
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap()).unwrap();
    assert!(
        !xml.contains("m:oMath"),
        "pure author markers should be native superscript runs"
    );
}
