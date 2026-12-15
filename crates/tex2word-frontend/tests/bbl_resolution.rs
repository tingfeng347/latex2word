use tex2word_frontend::parser::parse_document;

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
