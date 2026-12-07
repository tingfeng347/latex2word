use tex2word_bib::{
    bbl::parse_bbl,
    render::{build_bibliography, render_citation},
};
use tex2word_ir::{Cite, Value};

// These labels and entries come from the authoritative thuthesis-example.bbl
// generated during repair-cycle-10/thuthesis-example-native-wps-003.
const THUTHESIS_SPECIAL_DATES: &str = r"
\begin{thebibliography}{2}
\bibitem[王夫之(1865（清同治四年）)]{wangfuzhi1865songlun}
王夫之.
\newblock 宋论\allowbreak[M].
\newblock 刻本.
\newblock 金陵: 曾氏, 1865（清同治四年）.

\bibitem[中国图书馆学会(1957/1990)]{tushuguan1957tushuguanxue}
中国图书馆学会.
\newblock 图书馆学通讯\allowbreak[J].
\newblock 1957\allowbreak (1)--1990\allowbreak (4).
\newblock 北京: 北京图书馆, 1957--1990.
\end{thebibliography}
";

fn citation(key: &str, mode: &str) -> Cite {
    Cite {
        keys: vec![key.into()],
        mode: mode.into(),
        ..Cite::default()
    }
}

#[test]
fn historical_year_annotation_remains_natbib_author_year_metadata() {
    let items = parse_bbl(THUTHESIS_SPECIAL_DATES);
    let entry = items.get("wangfuzhi1865songlun").unwrap();
    assert_eq!(
        entry
            .csl_fields
            .get("_author_label")
            .and_then(Value::as_str),
        Some("王夫之")
    );
    assert_eq!(
        entry.csl_fields.get("_year_label").and_then(Value::as_str),
        Some("1865（清同治四年）")
    );
    let bib = build_bibliography(&items, std::slice::from_ref(&entry.id), "author-year");
    assert_eq!(
        render_citation(&citation(&entry.id, "paren"), &bib),
        "(王夫之, 1865（清同治四年）)"
    );
    assert_eq!(
        render_citation(&citation(&entry.id, "text"), &bib),
        "王夫之 (1865（清同治四年）)"
    );
    assert_eq!(
        render_citation(&citation(&entry.id, "author"), &bib),
        "王夫之"
    );
    assert_eq!(
        render_citation(&citation(&entry.id, "year"), &bib),
        "1865（清同治四年）"
    );
}

#[test]
fn year_range_remains_natbib_author_year_metadata() {
    let items = parse_bbl(THUTHESIS_SPECIAL_DATES);
    let entry = items.get("tushuguan1957tushuguanxue").unwrap();
    assert_eq!(
        entry
            .csl_fields
            .get("_author_label")
            .and_then(Value::as_str),
        Some("中国图书馆学会")
    );
    assert_eq!(
        entry.csl_fields.get("_year_label").and_then(Value::as_str),
        Some("1957/1990")
    );
    let bib = build_bibliography(&items, std::slice::from_ref(&entry.id), "author-year");
    assert_eq!(
        render_citation(&citation(&entry.id, "paren"), &bib),
        "(中国图书馆学会, 1957/1990)"
    );
    assert_eq!(
        render_citation(&citation(&entry.id, "text"), &bib),
        "中国图书馆学会 (1957/1990)"
    );
    assert_eq!(
        render_citation(&citation(&entry.id, "author"), &bib),
        "中国图书馆学会"
    );
    assert_eq!(
        render_citation(&citation(&entry.id, "year"), &bib),
        "1957/1990"
    );
}

#[test]
fn custom_parenthesized_labels_are_not_promoted_to_year_metadata() {
    for label in [
        "Custom(edition)",
        "Custom(1957/unknown)",
        "Custom(1865（annotation)",
        "Custom(1865（）)",
        "Custom(1957/1990/2024)",
    ] {
        let items = parse_bbl(&format!(r"\bibitem[{label}]{{one}}A reference."));
        let entry = items.get("one").unwrap();
        assert!(!entry.csl_fields.contains_key("_author_label"), "{label}");
        assert!(!entry.csl_fields.contains_key("_year_label"), "{label}");
        let bib = build_bibliography(&items, &["one".into()], "author-year");
        assert_eq!(
            render_citation(&citation("one", "paren"), &bib),
            format!("({label})"),
            "{label}"
        );
    }
}
