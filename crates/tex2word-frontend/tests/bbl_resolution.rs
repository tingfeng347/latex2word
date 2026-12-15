use tex2word_frontend::parser::parse_document;
use tex2word_ir::{walk, Inline};

#[test]
fn commented_bibitem_header_uses_authoritative_bbl_instead_of_bib_fallback() {
    let dir = std::env::temp_dir().join(format!("t2w-bbl-comments-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.bbl"),
        r"\begin{thebibliography}{1}
\bibitem[Doe(2026)]%
        {paper} Doe. 2026. Formatted reference with complete note.
\end{thebibliography}",
    )
    .unwrap();
    std::fs::write(
        dir.join("refs.bib"),
        r"@misc{paper, author={Doe}, year={2026}, title={Lossy fallback title}}",
    )
    .unwrap();
    let source = r"\documentclass{article}\begin{document}
See \cite{paper}.\bibliographystyle{plain}\bibliography{refs}
\end{document}";
    let (doc, report) = parse_document(source, dir.to_str().unwrap(), None).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    assert!(
        report
            .entries
            .iter()
            .any(|entry| entry.message == "used the .bbl (formatted .bst output)"),
        "authoritative .bbl was not used: {report:?}"
    );
    let ir = format!("{doc:?}");
    assert!(
        ir.contains("Formatted reference with complete note."),
        "{ir}"
    );
    assert!(!ir.contains("Lossy fallback title"), "{ir}");
}

#[test]
fn acm_sigconf_uses_bbl_order_unless_citation_mode_is_overridden() {
    let dir = std::env::temp_dir().join(format!("t2w-acm-cites-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("paper.bbl"),
        r"\begin{thebibliography}{2}
\bibitem[Able(2024)]%
{first} Able. 2024. A formatted reference.
\bibitem[Baker(2025)]%
{second} Baker. 2025. A different title.
\end{thebibliography}",
    )
    .unwrap();
    for (class, settings, expected) in [
        ("sigconf", "", "[2]"),
        ("format=sigconf", "% \\citestyle{acmauthoryear}\n", "[2]"),
        ("sigconf", r"\citestyle{acmauthoryear}", "(Baker, 2025)"),
        ("sigconf", r"\setcitestyle{authoryear}", "(Baker, 2025)"),
        ("sigconf,natbib=false", "", "(Baker, 2025)"),
        ("acmsmall", "", "(Baker, 2025)"),
    ] {
        let source = format!(
            r"\documentclass[{class}]{{acmart}}
{settings}
\begin{{document}}
\begin{{verbatim}}
  \citestyle{{acmauthoryear}}
\end{{verbatim}}
See \cite{{second}} and \cite{{first}}.
\bibliographystyle{{ACM-Reference-Format}}\bibliography{{refs}}
\end{{document}}"
        );
        let (doc, _) = parse_document(&source, dir.to_str().unwrap(), None).unwrap();
        let ir = format!("{doc:?}");
        assert!(
            ir.contains(&format!("rendered: Some({expected:?})")),
            "{class} {settings}: {ir}"
        );
        assert!(ir.contains("A formatted reference"));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sigconf_sorts_only_resolved_numeric_markers_and_keeps_the_source_keys() {
    let dir = std::env::temp_dir().join(format!("t2w-acm-ranges-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let items: String = (1..=10)
        .map(|n| format!("\\bibitem[Author{n}({})]{{k{n}}} Item {n}.\n", 2000 + n))
        .collect();
    std::fs::write(
        dir.join("main.bbl"),
        format!("\\begin{{thebibliography}}{{10}}\n{items}\\end{{thebibliography}}"),
    )
    .unwrap();
    let source = r"\documentclass[format=sigconf]{acmart}
\title{Title \cite{k10,k2}}
\begin{document}
\emph{\citep[see][p. 8]{k9,k2,k8,k4,k10,k1,k3,k6}}
\cite{k3,k2} \cite{k3,k1,k2,k2} \cite{k3,2,k1}
\citealp{k3,k1,k2} \citenum{k3,k1,k2}
\citeauthor{k2,k1} \citeyear{k2,k1}
\bibliographystyle{ACM-Reference-Format}\bibliography{refs}
\end{document}";
    let (doc, report) = parse_document(source, dir.to_str().unwrap(), None).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let mut cites = Vec::new();
    let mut collect = |node: walk::NodeRef<'_>| {
        if let walk::NodeRef::Inline(Inline::Cite(cite)) = node {
            cites.push(cite.clone());
        }
    };
    walk::meta_for_each_node(&doc.meta, &mut collect);
    walk::for_each_node(&doc.blocks, collect);
    assert_eq!(
        cites[1].keys,
        ["k9", "k2", "k8", "k4", "k10", "k1", "k3", "k6"]
    );
    assert_eq!(cites[1].prefix.as_deref(), Some("see"));
    assert_eq!(cites[1].suffix.as_deref(), Some("p. 8"));
    assert_eq!(cites[3].keys, ["k3", "k1", "k2", "k2"]);
    assert!(report
        .entries
        .iter()
        .any(|entry| entry.message.contains("unknown citation key '2'")));
    assert_eq!(
        cites
            .iter()
            .map(|c| c.rendered.as_deref().unwrap())
            .collect::<Vec<_>>(),
        [
            "[2, 10]",
            "[see 1–4, 6, 8–10, p. 8]",
            "[2, 3]",
            "[1, 2, 2, 3]",
            "[3, 2, 1]",
            "1–3",
            "1–3",
            "Author2, Author1",
            "2002, 2001"
        ]
    );
}

#[test]
fn sigconf_compression_leaves_explicit_settings_and_other_numeric_styles_alone() {
    let dir = std::env::temp_dir().join(format!("t2w-acm-overrides-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.bbl"),
        r"\begin{thebibliography}{3}
\bibitem{a} First. \bibitem{b} Second. \bibitem{c} Third.
\end{thebibliography}",
    )
    .unwrap();
    let acm = "ACM-Reference-Format";
    for (class, settings, style, csl) in [
        ("sigconf", r"\setcitestyle{nosort,nocompress}", acm, None),
        ("sigconf", r"\usepackage[numbers]{natbib}", acm, None),
        ("sigconf,natbib=false", "", acm, None),
        ("sigconf", "", acm, Some("style.csl")),
        ("sigconf", "", "plain", None),
        ("acmsmall", "", acm, None),
    ] {
        let source = format!(
            r"\documentclass[{class}]{{acmart}}{settings}
\begin{{document}}\cite{{c,a,b}}\bibliographystyle{{{style}}}\bibliography{{refs}}\end{{document}}"
        );
        let (doc, _) = parse_document(&source, dir.to_str().unwrap(), csl).unwrap();
        let mut visible = Vec::new();
        walk::for_each_node(&doc.blocks, |node| {
            if let walk::NodeRef::Inline(Inline::Cite(cite)) = node {
                visible.push(cite.rendered.clone().unwrap());
            }
        });
        assert_eq!(visible, ["[3, 1, 2]"], "{source}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
