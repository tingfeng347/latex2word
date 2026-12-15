//! ACM CCS terms must be editable in the document, including without the manifest.
use tex2word::{convert_source, roundtrip, ConvertOptions};
use tex2word_ooxml::{
    parse::fromstring,
    xml::{qn, Element},
    zip::{self, Archive},
};

fn document(source: &str) -> Element {
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    fromstring(&archive.read("word/document.xml").unwrap()).unwrap()
}

fn text(node: &Element) -> String {
    node.iter(Some(&qn("w:t")))
        .into_iter()
        .filter_map(|t| t.text.as_deref())
        .collect()
}

#[test]
fn sigconf_groups_terms_in_first_seen_order_and_preserves_every_specific() {
    let doc = document(
        r"\documentclass[sigconf]{acmart}
\settopmatter{printccs=false}
\ccsdesc[500]{Networks~Routing}
\keywords{Index term}
\begin{document}
\title{A paper}\author{Ada}\author{Ada}
\begin{abstract}Summary.\end{abstract}
\begin{CCSXML}<concept_desc>XML only</concept_desc>\end{CCSXML}
\ccsdesc{Theory~Sets \& graphs}
\ccsdesc[300]{Networks~Routing}
\ccsdesc{Networks~Routing}
\ccsdesc[100]{Networks~Routing}
\settopmatter{printacmref=false, printccs=true}
\maketitle\ccsdesc{Late~Ignored}\maketitle
\section{Start}Body.\end{document}",
    );
    let paragraphs = doc.iter(Some(&qn("w:p")));
    let lines: Vec<_> = paragraphs.iter().map(|p| text(p)).collect();
    let position = lines.iter().position(|line| line == "Summary.").unwrap();
    assert_eq!(
        paragraphs[position + 1]
            .find_path(&[&qn("w:pPr"), &qn("w:pStyle")])
            .and_then(|style| style.get(&qn("w:val"))),
        Some("UnnumberedHeading1")
    );
    assert_eq!(
        &lines[position..position + 4],
        &[
            "Summary.",
            "CCS Concepts",
            "• Networks → Routing; Routing; Routing; Routing; • Theory → Sets & graphs.",
            "Keywords: Index term",
        ]
    );
    let visible = text(&doc);
    for (term, count) in [
        ("Ada", 2),
        ("CCS Concepts", 1),
        ("Routing", 4),
        ("Index term", 1),
        ("XML only", 0),
        ("Ignored", 0),
    ] {
        assert_eq!(visible.matches(term).count(), count, "{visible}");
    }
    let runs = paragraphs[position + 2].iter(Some(&qn("w:r")));
    for (style, expected) in [("w:b", "NetworksRoutingTheory"), ("w:i", "Routing")] {
        let styled: String = runs
            .iter()
            .filter(|r| r.find_path(&[&qn("w:rPr"), &qn(style)]).is_some())
            .map(|r| text(r))
            .collect();
        assert_eq!(styled, expected);
    }
}

#[test]
fn only_visible_sigconf_declarations_reach_the_title() {
    for (class, preamble, body) in [
        (
            "[sigconf]{acmart}",
            r"\settopmatter{printccs=false}",
            r"\ccsdesc{Hidden~Term}\maketitle",
        ),
        (
            "[sigconf]{acmart}",
            "",
            r"\ccsdesc{Hidden~Term}\settopmatter{authorsperrow=2, printccs = {false}}\maketitle",
        ),
        (
            "[sigconf]{acmart}",
            "",
            r"\begin{CCSXML}Hidden\end{CCSXML}\ccsdesc{}\maketitle",
        ),
        ("[sigconf]{acmart}", "", r"\ccsdesc{Hidden~Term}"),
        ("[sigplan]{acmart}", "", r"\ccsdesc{Hidden~Term}\maketitle"),
        ("[sigconf]{article}", "", r"\ccsdesc{Hidden~Term}\maketitle"),
    ] {
        let visible = text(&document(&format!(
            r"\documentclass{class}{preamble}\begin{{document}}{body}Body.\end{{document}}"
        )));
        assert!(
            !visible.contains("CCS Concepts")
                && !visible.contains("Hidden")
                && visible.contains("Body."),
            "{visible}"
        );
    }
}

#[test]
fn edited_terms_survive_native_and_reconciled_readback() {
    let source = r"\documentclass[format=sigconf]{acmart}\begin{document}
\begin{abstract}Summary.\end{abstract}
\ccsdesc{Theory~Automata}\keywords{Language}\maketitle\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let members: Vec<_> = archive
        .names()
        .into_iter()
        .map(|name| {
            let mut data = archive.read(name).unwrap();
            if name == "word/document.xml" {
                data = String::from_utf8(data)
                    .unwrap()
                    .replace("Automata", "Logic")
                    .into_bytes();
            }
            (name.to_string(), data)
        })
        .collect();
    let edited = zip::write(&members);
    let native = tex2word_frontend::docx_reader::read_docx(&edited, None).unwrap();
    for latex in [
        tex2word_latex::write_latex(&native).unwrap(),
        roundtrip::to_latex(&edited, true).unwrap().unwrap(),
    ] {
        assert_eq!(latex.matches("CCS Concepts").count(), 1, "{latex}");
        assert_eq!(latex.matches("Logic").count(), 1, "{latex}");
        assert!(!latex.contains("Automata"), "{latex}");
        assert!(
            latex.find("Summary.").unwrap() < latex.find("Logic").unwrap()
                && latex.find("Logic").unwrap() < latex.find("Language").unwrap(),
            "{latex}"
        );
    }
}
