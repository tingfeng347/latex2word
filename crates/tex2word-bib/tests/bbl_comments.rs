use tex2word_bib::{bbl::parse_bbl, render::format_reference};

#[test]
fn acm_bibitem_comment_before_key_is_tex_whitespace() {
    let items = parse_bbl(
        r"\begin{thebibliography}{1}
\bibitem[Doe(2026)]%
        {paper}
Doe. 2026. Formatted reference with complete note.
\end{thebibliography}",
    );
    assert_eq!(
        items.len(),
        1,
        "ACM-style BibTeX output must not become an empty bibliography"
    );
    assert_eq!(
        format_reference(items.get("paper").unwrap()),
        "Doe. 2026. Formatted reference with complete note."
    );
}

#[test]
fn acm_nested_bibliography_wrappers_print_content_without_metadata_names() {
    let items = parse_bbl(
        r"\bibitem[Doe(2026)]%
{paper}
\bibfield{author}{\bibinfo{person}{Ren{\'e} Doe}.}
\bibinfo{year}{2026}\natexlab{}.
\newblock \bibinfo{title}{\emph{A complete title}}.
\newblock \shownote{Preserve this formatted note}.",
    );
    assert_eq!(
        format_reference(items.get("paper").unwrap()),
        "René Doe. 2026. A complete title. Preserve this formatted note."
    );
}

#[test]
fn comment_separators_support_unlabelled_entries_and_escaped_percent_notes() {
    let items = parse_bbl(
        "\\bibitem% generated header\n{first}A 50\\% result.\n\\bibitem% first comment\n[Doe(2026)]% second comment\r\n{second}Second reference.",
    );
    assert_eq!(items.len(), 2);
    assert_eq!(
        format_reference(items.get("first").unwrap()),
        "A 50% result."
    );
    assert_eq!(
        format_reference(items.get("second").unwrap()),
        "Second reference."
    );
}

#[test]
fn bibliography_keeps_tex_and_latex_names_inside_titles() {
    let items = parse_bbl(
        r"\bibitem{manual}\bibinfo{title}{{\LaTeX}: A Document Preparation System}.
\bibitem{group}\bibinfo{title}{Institutional members of the {\TeX} Users Group}.",
    );
    assert_eq!(
        format_reference(items.get("manual").unwrap()),
        "LATEX: A Document Preparation System."
    );
    assert_eq!(
        format_reference(items.get("group").unwrap()),
        "Institutional members of the TEX Users Group."
    );
}
