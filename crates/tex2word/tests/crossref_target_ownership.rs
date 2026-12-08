//! Cross-reference labels belong to the object that established the target.

use tex2word::{convert_source, ConvertOptions};
use tex2word_ir::Block;
use tex2word_ooxml::{parse::fromstring, xml::qn, zip::Archive};

#[test]
fn labels_inside_heading_arguments_belong_to_that_heading() {
    let converted = convert_source(
        r"\documentclass{article}\begin{document}
\section{\label{sec:first}First}
\subsection{\label{sec:second}Second}
See \ref{sec:first} and \ref{sec:second}.
\end{document}",
        ".",
        &ConvertOptions::default(),
    )
    .unwrap();
    let headings: Vec<_> = converted
        .document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Heading(heading) => Some(heading),
            _ => None,
        })
        .collect();
    assert_eq!(headings.len(), 2);
    assert_eq!(headings[0].label.as_deref(), Some("sec:first"));
    assert_eq!(headings[1].label.as_deref(), Some("sec:second"));
    let archive = Archive::new(&converted.docx).unwrap();
    let document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let names: Vec<_> = document
        .iter(Some(&qn("w:bookmarkStart")))
        .into_iter()
        .filter_map(|bookmark| bookmark.get(&qn("w:name")))
        .collect();
    assert!(names.contains(&"sec_first"));
    assert!(names.contains(&"sec_second"));
    let text: String = document
        .iter(Some(&qn("w:t")))
        .iter()
        .filter_map(|text| text.text.as_deref())
        .collect();
    assert!(text.contains("See 1 and 1.1."), "{text}");
    let instructions: Vec<_> = document
        .iter(Some(&qn("w:instrText")))
        .into_iter()
        .filter_map(|instruction| instruction.text.as_deref())
        .collect();
    assert!(instructions.contains(&"REF sec_first \\r \\h"));
    assert!(instructions.contains(&"REF sec_second \\r \\h"));
}

#[test]
fn subequation_group_and_child_labels_resolve_without_relabeling_heading() {
    let converted = convert_source(
        r"\documentclass{article}\usepackage{amsmath}\begin{document}
\section{Previous}\label{sec:previous}
\begin{subequations}\label{eq:group}
\begin{equation}x=1\label{eq:first}\end{equation}
\end{subequations}
See \ref{eq:group} and \ref{eq:first}.
\end{document}",
        ".",
        &ConvertOptions::default(),
    )
    .unwrap();
    assert!(converted.document.labels.contains_key("sec:previous"));
    assert_eq!(
        converted.document.labels.get("eq:first").unwrap().kind,
        "equation"
    );
    assert!(
        converted.document.labels.contains_key("eq:group"),
        "the subequations parent must have its own equation target"
    );
    assert!(!converted.report.warnings().iter().any(|entry| {
        entry.construct == "subequations" || entry.message.contains("unresolved reference")
    }));
    let archive = Archive::new(&converted.docx).unwrap();
    let document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    assert_eq!(document.iter(Some(&qn("m:oMath"))).len(), 1);
    let instructions: Vec<_> = document
        .iter(Some(&qn("w:instrText")))
        .into_iter()
        .filter_map(|instruction| instruction.text.as_deref())
        .collect();
    assert!(instructions.contains(&"REF eq_first \\h"));
    assert!(instructions.contains(&"REF eq_group \\h"));
}

#[test]
fn equation_ref_and_eqref_share_public_kind_but_render_distinctly() {
    use tex2word_ir::{Inline, ToJson};

    let converted = convert_source(
        r"\documentclass{article}\begin{document}
\begin{equation}x=1\label{eq:one}\end{equation}
Bare \ref{eq:one}; parenthesized \eqref{eq:one}.
\end{document}",
        ".",
        &ConvertOptions::default(),
    )
    .unwrap();
    let paragraph = converted
        .document
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Paragraph(paragraph) => Some(paragraph),
            _ => None,
        })
        .unwrap();
    let refs: Vec<_> = paragraph
        .inlines
        .iter()
        .filter_map(|inline| match inline {
            Inline::Ref(reference) => Some(reference),
            _ => None,
        })
        .collect();
    assert_eq!(refs.len(), 2);
    assert!(refs
        .iter()
        .all(|reference| reference.ref_kind == "equation"));
    assert_eq!(
        refs.iter()
            .map(|reference| reference.equation_bare)
            .collect::<Vec<_>>(),
        [true, false]
    );

    // The implementation-only distinction must not leak into compatible IR JSON.
    for reference in refs {
        let json = reference.to_json();
        assert!(json
            .as_object()
            .unwrap()
            .iter()
            .all(|(key, _)| key != "equation_bare"));
        assert_eq!(json.get("ref_kind").unwrap().as_str(), Some("equation"));
    }

    for reconcile in [false, true] {
        let latex = tex2word::roundtrip::to_latex(&converted.docx, reconcile)
            .unwrap()
            .unwrap();
        assert!(latex.contains(r"\ref{eq:one}"), "{latex}");
        assert!(latex.contains(r"\eqref{eq:one}"), "{latex}");
    }

    let archive = Archive::new(&converted.docx).unwrap();
    let document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let text: String = document
        .iter(Some(&qn("w:t")))
        .into_iter()
        .filter_map(|text| text.text.clone())
        .collect();
    assert!(text.contains("Bare 1; parenthesized (1)."), "{text}");
}
