use tex2word_bib::{
    bbl::{formatted_markup, parse_bbl, parse_bbl_with_formatting},
    render::format_reference,
};
use tex2word_ir::Value;

#[test]
fn revtex_wrappers_keep_the_printed_entry_and_citation_metadata() {
    let source = r"\begin{thebibliography}{1}%
\bibitem [{\citenamefont {Garc{\'i}a}(2001{\natexlab{b}})}]{paper:01}%
  \BibitemOpen
  \bibfield {author} {\bibinfo {author} {\bibfnamefont {R.~P.}\ \bibnamefont
  {Garc{\'i}a}},\ }\href@noop {} {\bibfield {journal} {\bibinfo {journal}
  {Phys.\ Rev.}\ }\textbf {\bibinfo {volume} {94}},\ \bibinfo {pages} {10--12}
  (\bibinfo {year} {\noopsort{1999c}2001})}\BibitemShut {NoStop}%
\end{thebibliography}%";
    let plain = parse_bbl(source);
    let rich = parse_bbl_with_formatting(source);
    for items in [&plain, &rich] {
        let item = items.get("paper:01").unwrap();
        assert_eq!(item.id, "paper:01");
        assert_eq!(
            format_reference(item),
            "R. P. García, Phys. Rev. 94, 10–12 (2001)."
        );
        assert_eq!(
            item.csl_fields.get("_label").and_then(Value::as_str),
            Some("García, 2001b")
        );
    }
    let markup = rich
        .get("paper:01")
        .unwrap()
        .csl_fields
        .get("_formatted_latex")
        .unwrap()
        .as_str()
        .unwrap();
    assert!(markup.contains(r"\textbf"));
    for residue in ["@noop", "Bibitem", "NoStop", "1999c", "bibnamefont", "%"] {
        assert!(!markup.contains(residue), "{markup}");
    }
}

#[test]
fn native_comments_cannot_introduce_entries_or_truncate_the_bibliography() {
    let items = parse_bbl_with_formatting("\\bibitem{one}50\\% of co% } \\bibitem{fake}\r\n  authors% \\end{thebibliography}\n.\n\\bibitem{two}Stop, NoStop and @noop.% end");
    assert_eq!(items.len(), 2);
    assert_eq!(
        format_reference(items.get("one").unwrap()),
        "50% of coauthors."
    );
    let second = items.get("two").unwrap();
    assert_eq!(
        second.csl_fields.get("_order").and_then(Value::as_i64),
        Some(2)
    );
    assert_eq!(format_reference(second), "Stop, NoStop and @noop.");
}

#[test]
fn revtex_link_labels_translation_and_terminal_punctuation_are_visible_once() {
    let items = parse_bbl(
        r"\bibitem{a}\BibitemOpen\href@noop {} {} (2001),\ \Eprint
{https://example.org/abc} {hep-th/0106109} \BibitemShut
{NoStop}%
\bibitem{b}Original,\ \translation{Journal \textbf{34}, 62 (1972)}\BibitemShut{NoStop}%
\bibitem{c}Already done.\BibitemShut {Stop}%
\bibitem{d}Why?\BibitemShut{Stop}%",
    );
    for (id, reference) in [
        ("a", "(2001), hep-th/0106109."),
        ("b", "Original, [Journal 34, 62 (1972)]."),
        ("c", "Already done."),
        ("d", "Why?"),
    ] {
        assert_eq!(format_reference(items.get(id).unwrap()), reference);
    }
}

#[test]
fn leave_unrecognized_controls_and_incomplete_groups_alone() {
    for text in [
        r"\BibitemShut{Maybe}",
        r"\BibitemOpenExtra",
        r"\href@noopMore{a}{b}",
        r"\href@noop{not-paired}",
        r"\\BibitemShut{Stop}",
        r"\noopsortX{sort}",
    ] {
        assert_eq!(formatted_markup(text), text);
    }
}

#[test]
fn comments_keep_control_words_separate_and_url_percents_literal() {
    let items = parse_bbl(
        r"\bibitem{author}\BibitemOpen%
    Doe,\ Joseph\BibitemShut{NoStop}%
\bibitem{links}\href[opt]{https://example.org/a%20b}{Link} and \url{https://example.org/a%20b} remain.
\bibitem{escaped}A \url{https://example.org/a\%20b} remains.",
    );
    for (key, expected) in [
        ("author", "Doe, Joseph."),
        ("links", "Link and <https://example.org/a%20b> remain."),
        ("escaped", "A <https://example.org/a%20b> remains."),
    ] {
        assert_eq!(format_reference(items.get(key).unwrap()), expected);
    }
    assert_eq!(formatted_markup("abc\\\\% comment\nxyz"), r"abc\\xyz");
    assert_eq!(formatted_markup(r"abc\\\%xyz"), r"abc\\\%xyz");
}

#[test]
fn verbatim_percent_does_not_remove_the_author_or_next_entry() {
    let items = parse_bbl(
        r"\bibitem{one}\verb|50%| Smith. % ignore
\bibitem{two}Jones.",
    );
    let text = format_reference(items.get("one").unwrap());
    assert!(text.contains("50%") && text.contains("Smith"), "{text}");
    assert_eq!(format_reference(items.get("two").unwrap()), "Jones.");
}
