use tex2word_bib::{bbl::parse_bbl, render::format_reference};

#[test]
fn bibliography_logo_macros_keep_the_printed_uppercase_letters() {
    let items = parse_bbl(
        r"\bibitem{tex}\emph{The {\TeX}book}.
\bibitem{latex}\emph{{\LaTeX}: A Document Preparation System}.
\bibitem{literal}A literal TeX and LaTeX title.",
    );
    for (key, expected) in [
        ("tex", "The TEXbook."),
        ("latex", "LATEX: A Document Preparation System."),
        ("literal", "A literal TeX and LaTeX title."),
    ] {
        assert_eq!(format_reference(items.get(key).unwrap()), expected);
    }
}
