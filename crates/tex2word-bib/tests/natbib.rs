use tex2word_bib::{
    bbl::parse_bbl,
    render::{build_bibliography, format_reference, render_citation},
};
use tex2word_ir::Cite;

fn citation(keys: &[&str], mode: &str) -> Cite {
    Cite {
        keys: keys.iter().map(|key| key.to_string()).collect(),
        mode: mode.into(),
        ..Cite::default()
    }
}

#[test]
fn natbib_labels_separate_short_authors_year_and_long_authors() {
    let items = parse_bbl(
        r"
\begin{thebibliography}{2}
\bibitem[{Garc{\'i}a et~al.(2023{\natexlab{b}})Garc{\'i}a, Lin, and Doe}]{one}
Garc{\'i}a, Lin, and Doe. 2023{\natexlab{b}}. A title.
\bibitem[{Smith and Doe(2024)}]{two}Smith and Doe. 2024. Another title.
\end{thebibliography}
",
    );
    let bib = build_bibliography(&items, &["one".into(), "two".into()], "author-year");
    assert_eq!(
        render_citation(&citation(&["one"], "paren"), &bib),
        "(García et al., 2023b)"
    );
    assert_eq!(
        render_citation(&citation(&["one"], "text"), &bib),
        "García et al. (2023b)"
    );
    assert_eq!(
        render_citation(&citation(&["one"], "author"), &bib),
        "García et al."
    );
    assert_eq!(render_citation(&citation(&["one"], "year"), &bib), "2023b");
    assert_eq!(
        render_citation(&citation(&["one", "two"], "bare"), &bib),
        "García et al., 2023b; Smith and Doe, 2024"
    );
}

#[test]
fn bibliography_uses_link_display_text_and_preserves_accents() {
    let items = parse_bbl(
        r"\begin{thebibliography}{1}
\bibitem[{Doe(2023)}]{one}Ren{\'e} Doe. 2023{\natexlab{a}}.
\newblock \href {https://example.test/paper} {{A {nested} title}}.
\newblock In \emph{Proceedings}, pages 1--2.\end{thebibliography}",
    );
    let text = format_reference(items.get("one").unwrap());
    assert_eq!(
        text,
        "René Doe. 2023a. A nested title. In Proceedings, pages 1–2."
    );
    assert!(!text.contains("example.test"));
}

#[test]
fn explicit_non_natbib_labels_remain_literal() {
    let items = parse_bbl(r"\bibitem[Custom label]{one}A reference.");
    let bib = build_bibliography(&items, &["one".into()], "author-year");
    assert_eq!(
        render_citation(&citation(&["one"], "paren"), &bib),
        "(Custom label)"
    );
}

#[test]
fn visible_wrappers_preserve_adjacent_control_word_boundaries() {
    let items = parse_bbl(
        r"\bibitem{year}\newblock\natexlab{a}Knuth, D.
\bibitem{author}*\newblock\bibinfo{author}{X}\providecommand{\x}{}",
    );
    assert_eq!(format_reference(items.get("year").unwrap()), "aKnuth, D.");
    assert_eq!(format_reference(items.get("author").unwrap()), "* X.");
}

#[test]
fn escaped_wrapper_names_do_not_turn_group_braces_into_visible_text() {
    let items = parse_bbl(r"\bibitem{one}\\natexlab{a}");
    assert_eq!(format_reference(items.get("one").unwrap()), "natexlaba.");
    let items = parse_bbl(r"\bibitem{one}\\\natexlab{a}");
    assert_eq!(format_reference(items.get("one").unwrap()), "a.");
}
