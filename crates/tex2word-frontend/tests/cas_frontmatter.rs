use tex2word_frontend::ir::{Block, Inline};
use tex2word_frontend::parser::parse_document;

fn text(inlines: &[Inline]) -> String {
    inlines
        .iter()
        .map(|inline| match inline {
            Inline::Text(t) => t.value.clone(),
            Inline::Emphasis(e) => text(&e.inlines),
            Inline::Link(l) => text(&l.inlines),
            other => format!("{other:?}"),
        })
        .collect()
}

const POPULATED_CAS: &str = r"
\documentclass{cas-sc}
\begin{document}
\shorttitle{Brief title}\shortauthors{Chen et al.}
\title[mode=title]{An editable study}\tnotemark[1]
\tnotetext[1]{Supported by a public grant.}
\author[1]{Lin Chen}[type=editor,orcid=0000-0001-2345-6789]
\cormark[1]\fnmark[2]
\ead{lin@example.test}\credit{Conceptualization, Software}
\affiliation[1]{organization={Research Institute},city={Shanghai},country={China}}
\author[2]{Maya Singh}\fnmark[2]
\affiliation[2]{organization={Another Institute},country={India}}
\cortext[1]{Corresponding author}\fntext[2]{Equal contribution.}
\begin{abstract}A summary with \textbf{editable} text.\end{abstract}
\begin{highlights}\item A substantive result.\item A reusable method.\end{highlights}
\begin{keywords}conversion\sep editable documents\sep semantics\end{keywords}
\maketitle
\section{Introduction}Body content.
\printcredits
\end{document}
";

#[test]
fn cas_populated_frontmatter_keeps_semantics_without_command_residue() {
    let (doc, report) = parse_document(POPULATED_CAS, ".", None).unwrap();
    println!("CAS_POPULATED_DOCUMENT={doc:#?}\nREPORT={report:#?}");
    assert_eq!(text(doc.meta.title.as_ref().unwrap()), "An editable study⋆");
    assert_eq!(doc.meta.authors.len(), 2);
    assert_eq!(text(&doc.meta.authors[0]), "Lin Chen1,∗,2");
    assert_eq!(text(&doc.meta.authors[1]), "Maya Singh2,2");
    assert_eq!(
        text(doc.meta.keywords.as_ref().unwrap()),
        "conversion; editable documents; semantics"
    );
    assert!(doc.meta.date.is_none(), "{:?}", doc.meta.date);
    let dump = format!("{doc:?}");
    for content in [
        "Supported by a public grant.",
        "Equal contribution.",
        "Conceptualization, Software",
        "Lin Chen",
        "Research Institute",
        "editable",
        "A substantive result.",
    ] {
        assert!(dump.contains(content), "missing {content}: {dump}");
    }
    for residue in [
        "RawInline",
        "RawBlock",
        "type=editor",
        "shortauthors",
        "tnotemark",
        "printcredits",
    ] {
        assert!(!dump.contains(residue), "residue {residue}: {dump}");
    }
    assert!(
        doc.blocks.iter().any(|b| matches!(b, Block::ItemList(_))),
        "{:?}",
        doc.blocks
    );
}

#[test]
fn cas_empty_frontmatter_does_not_emit_orphaned_markers_or_keywords() {
    let source = r"\documentclass{cas-sc}\begin{document}
        \shortauthors{}\title[mode=title]{}\tnotemark[1]\tnotetext[1]{}
        \author[1]{}[type=editor]\cormark[1]\fnmark[1]\credit{}
        \affiliation[1]{organization={},city={},country={}}\ead{}
        \fntext[1]{}\begin{abstract}A real abstract.\end{abstract}
        \begin{highlights}\item \item \item \end{highlights}
        \begin{keywords}\sep \sep \sep\end{keywords}
        \maketitle Body.\printcredits\end{document}";
    let (doc, _) = parse_document(source, ".", None).unwrap();
    println!("CAS_EMPTY_DOCUMENT={doc:#?}");
    assert!(doc.meta.authors.is_empty());
    assert!(doc.meta.affiliations.is_empty());
    assert!(
        doc.meta.front_notes.is_empty(),
        "{:?}",
        doc.meta.front_notes
    );
    assert!(doc.meta.keywords.is_none(), "{:?}", doc.meta.keywords);
    assert!(
        !doc.blocks.iter().any(|b| matches!(b, Block::ItemList(_))),
        "{:?}",
        doc.blocks
    );
    let dump = format!("{doc:?}");
    assert!(
        !dump.contains("RawInline") && !dump.contains("RawBlock"),
        "{dump}"
    );
}

#[test]
fn ordinary_article_frontmatter_and_unknown_macros_remain_observable() {
    let source = r"\documentclass{article}\title{Ordinary paper}\author{Alice \and Bob}\date{}
        \begin{document}\maketitle\begin{abstract}Summary.\end{abstract}
        \keywords{one\and two}Body \unrecognizedFrontMatter{KEEP ME}.\end{document}";
    let (doc, report) = parse_document(source, ".", None).unwrap();
    assert_eq!(text(doc.meta.title.as_ref().unwrap()), "Ordinary paper");
    assert_eq!(
        doc.meta.authors.iter().map(|a| text(a)).collect::<Vec<_>>(),
        ["Alice", "Bob"]
    );
    assert_eq!(text(doc.meta.keywords.as_ref().unwrap()), "one · two");
    let dump = format!("{doc:?}");
    assert!(
        dump.contains("unrecognizedFrontMatter") && dump.contains("KEEP ME"),
        "{dump}"
    );
    assert!(!report.warnings().is_empty(), "{report:?}");
}

#[test]
fn unknown_cas_macro_is_not_silently_discarded() {
    let source = r"\documentclass{cas-dc}\begin{document}\title{A title}\author{A name}
        \unknownCasFront{KEEP CAS}\maketitle Body.\end{document}";
    let (doc, report) = parse_document(source, ".", None).unwrap();
    let dump = format!("{doc:?}");
    assert!(
        dump.contains("unknownCasFront") && dump.contains("KEEP CAS"),
        "{dump}"
    );
    assert!(!report.warnings().is_empty(), "{report:?}");
}

#[test]
fn cas_named_notes_follow_definition_order_and_keep_author_roles() {
    let source = r"\documentclass{cas-dc}\begin{document}
        \title{Forward notes}\author{Ada\corref{corb}\fnref{fnb}}[role=Investigator]
        \cortext[cora]{First corresponding note.}\cortext[corb]{Second corresponding note.}
        \fntext[fna]{First author note.}\fntext[fnb]{Second author note.}
        \maketitle Body.\end{document}";
    let (doc, _) = parse_document(source, ".", None).unwrap();
    println!("CAS_NAMED_NOTES={:#?}", doc.meta);
    let author = text(&doc.meta.authors[0]);
    assert!(author.contains("∗∗") && author.contains('2'), "{author}");
    assert!(author.contains("Investigator"), "{author}");
    let notes: Vec<String> = doc.meta.front_notes.iter().map(|note| text(note)).collect();
    assert_eq!(
        notes,
        [
            "∗ First corresponding note.",
            "∗∗ Second corresponding note.",
            "1 First author note.",
            "2 Second author note."
        ]
    );
}

#[test]
fn exposed_official_cas_template_has_no_frontmatter_command_residue() {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v4/projects/cas-sc-template");
    let source = std::fs::read_to_string(base.join("cas-sc-template.tex")).unwrap();
    let (doc, report) = parse_document(&source, base.to_str().unwrap(), None).unwrap();
    println!(
        "CAS_OFFICIAL_TEMPLATE_META={:#?}\nREPORT={report:#?}",
        doc.meta
    );
    assert!(doc.meta.authors.is_empty());
    assert!(doc.meta.keywords.is_none());
    assert!(doc.meta.running_head.is_none());
    assert!(doc
        .meta
        .front_notes
        .iter()
        .all(|note| text(note).trim() != "1"));
    for command in [
        "shortauthors",
        "tnotemark",
        "tnotetext",
        "cormark",
        "fnmark",
        "credit",
        "printcredits",
    ] {
        assert!(
            !report
                .warnings()
                .iter()
                .any(|entry| entry.construct == format!("\\{command}")),
            "{report:?}"
        );
    }
    assert!(!doc.blocks.iter().any(|block| matches!(block, Block::ItemList(list) if list.items.iter().any(|item| item.blocks.is_empty()))));
}

#[test]
fn official_cas_populated_sample_retains_real_authors_and_named_notes() {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v4/projects/cas-sc-template");
    let source = std::fs::read_to_string(base.join("cas-sc-sample.tex")).unwrap();
    let (doc, report) = parse_document(&source, base.to_str().unwrap(), None).unwrap();
    println!(
        "CAS_OFFICIAL_SAMPLE_META={:#?}\nREPORT={report:#?}",
        doc.meta
    );
    assert!(text(doc.meta.title.as_ref().unwrap()).starts_with("This is a specimen"));
    assert_eq!(doc.meta.authors.len(), 4);
    let authors: Vec<String> = doc.meta.authors.iter().map(|author| text(author)).collect();
    for name in ["J.K. Krishnan", "Han Thane", "William", "T. Rafeeq"] {
        assert!(
            authors.iter().any(|author| author.contains(name)),
            "{authors:?}"
        );
    }
    let meta = format!("{:?}", doc.meta);
    assert!(
        meta.contains("Researcher") && meta.contains("Co-ordinator"),
        "{meta}"
    );
    let notes = format!("{:?}", doc.meta.front_notes);
    assert!(
        !notes.contains("cor1")
            && !notes.contains("cor2")
            && !notes.contains("fn1")
            && !notes.contains("fn2"),
        "{notes}"
    );
    assert!(
        !meta.contains("RawInline { latex: \"\\\\tnotemark"),
        "{meta}"
    );
}
