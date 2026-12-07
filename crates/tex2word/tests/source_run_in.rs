use std::sync::atomic::{AtomicU64, Ordering};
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

fn local_class_document_with_source(class_options: &str, class_source: &str) -> Element {
    static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "t2w-run-in-class-{}-{}",
        std::process::id(),
        NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("bxfixture.cls"), class_source).unwrap();
    let source = format!(
        r"\documentclass[{class_options}]{{bxfixture}}
\begin{{document}}\paragraph{{Run-in heading}}Body.\end{{document}}"
    );
    let result =
        convert_source(&source, dir.to_str().unwrap(), &ConvertOptions::default()).unwrap();
    let _ = std::fs::remove_dir_all(dir);
    let xml = Archive::new(&result.docx)
        .unwrap()
        .read("word/document.xml")
        .unwrap();
    fromstring(&xml).unwrap()
}

fn local_class_document(class_options: &str) -> Element {
    local_class_document_with_source(
        class_options,
        r"\newif\if@slide
\@slidefalse
\DeclareOption{slide}{\@slidetrue}
\ProcessOptions\relax
\newcommand{\jsParagraphMark}{■}
\if@slide
  \newcommand{\paragraph}{\@startsection{paragraph}{4}{\z@}{0.5\Cvs}{0.5\Cvs}{\normalfont\normalsize\headfont\jsParagraphMark}}
\else
  \newcommand{\paragraph}{\@startsection{paragraph}{4}{\z@}{0.5\Cvs}{-1\zw}{\normalfont\normalsize\headfont\jsParagraphMark}}
\fi
",
    )
}

fn count(node: &Element, tag: &str) -> usize {
    usize::from(node.tag() == w(tag))
        + node
            .children
            .iter()
            .map(|child| count(child, tag))
            .sum::<usize>()
}

fn heading_paragraph<'a>(xml: &'a Element, heading: &str, style: &str) -> &'a Element {
    xml.iter(Some(&w("p")))
        .into_iter()
        .find(|p| {
            p.find_path(&[&w("pPr"), &w("pStyle")])
                .and_then(|n| n.get(&w("val")))
                == Some(style)
                && p.iter(Some(&w("t")))
                    .iter()
                    .filter_map(|n| n.text.as_deref())
                    .collect::<String>()
                    .contains(heading)
        })
        .unwrap_or_else(|| panic!("missing {heading} in actual style {style}"))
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
fn local_japanese_class_resolves_conditional_negative_one_zw_after_skip() {
    let xml = local_class_document("");
    assert_eq!(count(&xml, "specVanish"), 1);
    assert!(xml.iter(Some(&w("p"))).iter().any(|p| {
        p.find_path(&[&w("pPr"), &w("pStyle")])
            .and_then(|style| style.get(&w("val")))
            == Some("Heading4")
            && p.iter(Some(&w("t")))
                .iter()
                .filter_map(|node| node.text.as_deref())
                .collect::<String>()
                .contains("Run-in heading")
    }));
}

#[test]
fn selected_slide_option_does_not_make_conditional_class_heading_run_in() {
    let xml = local_class_document("slide");
    assert_eq!(count(&xml, "specVanish"), 0);
}

#[test]
fn class_option_handler_runs_at_process_options_after_default_assignments() {
    let xml = local_class_document_with_source(
        "slide",
        r"\newif\if@slide
\DeclareOption{slide}{\@slidetrue}
\@slidefalse
\ProcessOptions\relax
\newcommand{\paragraph}{\@startsection{paragraph}{4}{0pt}{1ex}{\if@slide -1\zw\else 1em\fi}{\normalfont}}",
    );
    assert_eq!(count(&xml, "specVanish"), 1);
}

#[test]
fn unknown_class_options_do_not_establish_run_in_headings() {
    assert_eq!(count(&local_class_document("unknown"), "specVanish"), 0);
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
fn book_subsubsection_and_paragraph_use_distinct_levels_and_run_in_behavior() {
    let xml = document(
        r"\documentclass{book}
\renewcommand{\paragraph}{\@startsection{paragraph}{4}{0pt}{1ex}{-1em}{\normalfont\bfseries}}
\begin{document}\subsubsection{A structural heading}Body.
\paragraph{A run-in heading}More body.\end{document}",
    );
    assert_eq!(
        count(
            heading_paragraph(&xml, "A structural heading", "Heading4"),
            "specVanish"
        ),
        0
    );
    assert_eq!(
        count(
            heading_paragraph(&xml, "A run-in heading", "Heading5"),
            "specVanish"
        ),
        1
    );
    assert_eq!(count(&xml, "specVanish"), 1);
}

#[test]
fn shared_paragraph_and_subparagraph_levels_do_not_hide_conflicting_paragraph_marks() {
    for (class, style) in [("article", "Heading4"), ("book", "Heading5")] {
        let source = format!(
            r"\documentclass{{{class}}}
\renewcommand{{\paragraph}}{{\@startsection{{paragraph}}{{4}}{{0pt}}{{1ex}}{{-1em}}{{\normalfont\bfseries}}}}
\renewcommand{{\subparagraph}}{{\@startsection{{subparagraph}}{{5}}{{0pt}}{{1ex}}{{1em}}{{\normalfont\bfseries}}}}
\begin{{document}}\paragraph{{Run-in declaration}}Body.\subparagraph{{Block declaration}}More body.\end{{document}}"
        );
        let xml = document(&source);
        for heading in ["Run-in declaration", "Block declaration"] {
            assert_eq!(
                count(heading_paragraph(&xml, heading, style), "specVanish"),
                0,
                "{class}: {heading}"
            );
        }
        assert_eq!(count(&xml, "specVanish"), 0, "{class}");
    }
}
