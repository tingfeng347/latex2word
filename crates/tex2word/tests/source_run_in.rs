use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::Element;
use tex2word_ooxml::zip::Archive;

fn w(name: &str) -> String {
    format!("{{http://schemas.openxmlformats.org/wordprocessingml/2006/main}}{name}")
}

fn document(source: &str) -> Element {
    let result = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let xml = Archive::new(&result.docx)
        .unwrap()
        .read("word/document.xml")
        .unwrap();
    fromstring(&xml).unwrap()
}

fn count(node: &Element, tag: &str) -> usize {
    usize::from(node.tag() == w(tag))
        + node
            .children
            .iter()
            .map(|child| count(child, tag))
            .sum::<usize>()
}

#[test]
fn negative_one_em_after_skip_keeps_heading_and_body_as_native_paragraphs() {
    let xml = document(
        r"\documentclass{article}
\renewcommand{\paragraph}{\@startsection{paragraph}{4}{0pt}{1ex}{-1em}{\normalfont\bfseries}}
\begin{document}\paragraph{Compiler Diagnostics}The diagnostics-based reward.\end{document}",
    );
    assert_eq!(count(&xml, "specVanish"), 1);
    assert_eq!(count(&xml, "p"), 2);
    assert_eq!(count(&xml, "pStyle"), 2);
}

#[test]
fn positive_or_unsupported_after_skip_does_not_hide_the_paragraph_mark() {
    for after in ["1em", "-5pt", r"\afterSkip"] {
        let source = format!(
            r"\documentclass{{article}}
\renewcommand{{\paragraph}}{{\@startsection{{paragraph}}{{4}}{{0pt}}{{1ex}}{{{after}}}{{\normalfont\bfseries}}}}
\begin{{document}}\paragraph{{Heading}}Body.\end{{document}}"
        );
        assert_eq!(count(&document(&source), "specVanish"), 0, "{after}");
    }
}

#[test]
fn book_level_four_is_ambiguous_and_stays_unchanged() {
    let xml = document(
        r"\documentclass{book}
\renewcommand{\paragraph}{\@startsection{paragraph}{4}{0pt}{1ex}{-1em}{\normalfont\bfseries}}
\begin{document}\subsubsection{A structural heading}Body.
\paragraph{A run-in heading}More body.\end{document}",
    );
    assert_eq!(count(&xml, "specVanish"), 0);
}
