//! Native conversion without an evaluated layout sidecar.
use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::{parse::fromstring, xml::qn, zip::Archive};

#[test]
fn revtex_body_flows_around_full_width_title_and_editable_equation() {
    let source = r"\documentclass[%
        reprint,
        %onecolumn,
        aps]{revtex4-2}
        \begin{document}\title{Wide title}\author{An Author}
        \begin{abstract}Summary.\end{abstract}\maketitle
        First paragraph.
        \begin{widetext}\begin{equation}a=b\end{equation}\end{widetext}
        Last paragraph.\end{document}";
    let result = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&result.docx).unwrap();
    let root = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let sections = root.iter(Some(&qn("w:sectPr")));
    let columns: Vec<_> = sections
        .iter()
        .map(|section| {
            section
                .find(&qn("w:cols"))
                .and_then(|c| c.get(&qn("w:num")))
                .unwrap_or("1")
        })
        .collect();
    assert_eq!(columns, ["1", "2", "1", "2"]);
    for section in &sections[1..] {
        assert_eq!(
            section
                .find(&qn("w:type"))
                .and_then(|t| t.get(&qn("w:val"))),
            Some("continuous")
        );
    }
    assert_eq!(root.iter(Some(&qn("m:oMath"))).len(), 1);
    assert!(root.iter(Some(&qn("w:pageBreakBefore"))).is_empty());
}

#[test]
fn revtex_options_are_class_scoped_and_respect_explicit_columns() {
    for (class, options, explicit, expected) in [
        ("revtex4-2", "twocolumn", None, 2),
        ("revtex4-1", "reprint", None, 2),
        ("revtex4-2", "reprint,onecolumn", None, 1),
        ("revtex4-2", "onecolumn,reprint", None, 2),
        ("revtex4-2", "twocolumn,onecolumn", None, 1),
        ("revtex4-2", "preprint", None, 1),
        ("revtex4-2", "reprint", Some(1), 1),
        ("revtex4-2", "preprint", Some(2), 2),
        ("article", "reprint", None, 1),
        ("custom", "twocolumn,tag={[x]}", None, 2),
        ("revtex4-2", "tag={[x]},reprint", None, 2),
        ("revtex4-2", "tag={foo,reprint,bar}", None, 1),
        ("revtex4-2-custom", "reprint", None, 1),
    ] {
        let source =
            format!(r"\documentclass[{options}]{{{class}}}\begin{{document}}Body.\end{{document}}");
        let opts = ConvertOptions {
            columns_override: explicit,
            ..Default::default()
        };
        let result = convert_source(&source, ".", &opts).unwrap();
        assert_eq!(
            result.document.meta.columns, expected,
            "{source} {explicit:?}"
        );
    }
}

#[test]
fn native_notes_flow_only_at_noted_transitions_after_a_noted_title() {
    for (columns, note, expected) in [
        (2, r"\footnote{Title note}", 2),
        (2, "", 0),
        (1, r"\footnote{Title note}", 0),
    ] {
        let source = format!(
            r"\documentclass[reprint]{{revtex4-2}}\begin{{document}}
          \title{{Wide title{note}}}\author{{A}}\maketitle
          Body\footnote{{Body note}}.
          \begin{{widetext}}Wide.\end{{widetext}}Last\footnote{{Last note}}.\end{{document}}"
        );
        let result = convert_source(
            &source,
            ".",
            &ConvertOptions {
                columns_override: Some(columns),
                ..Default::default()
            },
        )
        .unwrap();
        let archive = Archive::new(&result.docx).unwrap();
        let root = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
        let sections = root.iter(Some(&qn("w:sectPr")));
        let notes = root.iter(Some(&qn("w:footnotePr")));
        assert_eq!(notes.len(), expected, "{source}");
        assert!(sections.last().unwrap().find(&qn("w:footnotePr")).is_none());
        assert!(notes
            .iter()
            .all(|n| n.find(&qn("w:pos")).unwrap().get(&qn("w:val")) == Some("beneathText")));
        assert_eq!(
            root.iter(Some(&qn("w:footnoteReference"))).len(),
            if note.is_empty() { 2 } else { 3 }
        );
    }
}

#[test]
fn revtex_contacts_stay_on_their_authors_and_out_of_body_text() {
    let source = r"\documentclass[reprint]{revtex4-2}\begin{document}
        \preprint{Dept-42}\title{Study}\author{Alice}\altaffiliation[Also at ]{Lab A}
        \author{Bob}\email{b@example.org}\affiliation{Lab B}\collaboration{Joint group}
        \author{Carol}\homepage{https://example.org/~carol}\maketitle Body.\end{document}";
    let result = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&result.docx).unwrap();
    let root = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let notes = fromstring(&archive.read("word/footnotes.xml").unwrap()).unwrap();
    let text = root.itertext();
    assert!(
        text.contains("Dept-42") && text.contains("(Joint group)") && text.contains("Body."),
        "{text}"
    );
    assert!(
        !text.contains('\\') && !text.contains("b@example.org") && !text.contains("Lab A"),
        "{text}"
    );
    let noted: Vec<_> = root
        .iter(Some(&qn("w:p")))
        .into_iter()
        .filter(|p| !p.iter(Some(&qn("w:footnoteReference"))).is_empty())
        .map(|p| p.itertext())
        .collect();
    assert_eq!(noted, ["Alice", "Bob", "Carol"]);
    let printed = notes.itertext();
    for name in [
        "Also at Lab A",
        "b@example.org",
        "https://example.org/~carol",
    ] {
        assert!(printed.contains(name), "{printed}");
    }
    let other = source.replace("revtex4-2", "article");
    let ordinary = convert_source(&other, ".", &ConvertOptions::default()).unwrap();
    assert!(Archive::new(&ordinary.docx)
        .unwrap()
        .read("word/footnotes.xml")
        .is_err());
}
