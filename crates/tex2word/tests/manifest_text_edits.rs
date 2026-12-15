use tex2word::{convert_source, roundtrip, ConvertOptions};
use tex2word_ooxml::zip::{self, Archive};

const SOURCE: &str = r"\documentclass{article}
\begin{document}
\section{Datasets}\label{sec:data}
\begin{table}
\begin{tabular}{lc}
Source & Count \\
curated & 1566 \\
\end{tabular}
\caption{Breakdown of \textsc{Da\emph{t}a} sources.}\label{tab:dataset}
\end{table}
We introduce \textsc{Da\emph{t}a} here. See Section~\ref{sec:data} for examples.
\section{Results}
The curated set is unchanged here.
\end{document}";

const EDITS: [(&str, &str); 3] = [
    (">curated</w:t>", ">ChangedCell</w:t>"),
    ("Breakdown of", "ChangedCaption of"),
    ("We introduce", "ChangedParagraph"),
];

const EXPECTED: [(&str, &str); 3] = [
    ("curated &", "ChangedCell &"),
    ("Breakdown of", "ChangedCaption of"),
    ("We introduce", "ChangedParagraph"),
];

fn edit(docx: &[u8], edits: &[(&str, &str)], manifest: bool) -> Vec<u8> {
    let archive = Archive::new(docx).unwrap();
    let members = archive
        .names()
        .into_iter()
        .filter(|name| manifest || *name != "word/tex2word/manifest.json")
        .map(|name| {
            let mut data = archive.read(name).unwrap();
            if name == "word/document.xml" {
                let mut xml = String::from_utf8(data).unwrap();
                for &(old, new) in edits {
                    assert_eq!(xml.matches(old).count(), 1, "ambiguous edit {old}");
                    xml = xml.replacen(old, new, 1);
                }
                data = xml.into_bytes();
            }
            (name.to_string(), data)
        })
        .collect::<Vec<_>>();
    zip::write(&members)
}

fn latex(docx: &[u8], reconcile: bool) -> String {
    roundtrip::to_latex(docx, reconcile).unwrap().unwrap()
}

#[test]
fn only_explicit_source_recovery_ignores_native_text_edits() {
    let docx = convert_source(SOURCE, ".", &ConvertOptions::default())
        .unwrap()
        .docx;
    let original = latex(&docx, false);
    assert!(original.contains(r"\label{tab:dataset}"));
    assert!(original.contains(r"\ref{sec:data}"));
    assert_eq!(latex(&docx, true), original);
    let edited = edit(&docx, &EDITS, true);
    assert_eq!(latex(&edited, false), original);
    assert_eq!(
        roundtrip::recover_ir(&edited).unwrap(),
        roundtrip::recover_ir(&docx).unwrap()
    );
    let native = latex(&edit(&docx, &EDITS, false), true);
    let mut expected = original;
    for (old, new) in EXPECTED {
        assert_eq!(native.matches(new).count(), 1, "{native}");
        assert_eq!(expected.matches(old).count(), 1);
        expected = expected.replacen(old, new, 1);
    }
    assert_eq!(latex(&edited, true), expected);

    // Same editable table and caption, wrapped in a floating one-cell grid.
    let sidecar = edit(
        &edited,
        &[
            (
                "<w:tbl>",
                r#"<w:tbl><w:tblPr><w:tblpPr/><w:tblCaption w:val="tex2word:sidecar"/></w:tblPr><w:tr><w:tc><w:tbl>"#,
            ),
            (
                " sources.</w:t></w:r></w:p>",
                " sources.</w:t></w:r></w:p></w:tc></w:tr></w:tbl>",
            ),
        ],
        true,
    );
    assert_eq!(latex(&sidecar, true), expected);
}

#[test]
fn each_text_edit_survives_in_isolation() {
    let docx = convert_source(SOURCE, ".", &ConvertOptions::default())
        .unwrap()
        .docx;
    let original = latex(&docx, false);
    for (change, (old, new)) in EDITS.into_iter().zip(EXPECTED) {
        let edited = edit(&docx, &[change], true);
        assert_eq!(latex(&edited, true), original.replacen(old, new, 1));
    }
}

#[test]
fn table_changes_require_one_intact_owner_and_one_unambiguous_grid() {
    let docx = convert_source(SOURCE, ".", &ConvertOptions::default())
        .unwrap()
        .docx;
    let original = latex(&docx, false);
    for problem in [
        ("w:name=\"tab_dataset\"", "w:name=\"different\""),
        ("w:name=\"sec_data\"", "w:name=\"tab_dataset\""),
        ("SEQ Table", "SEQ Other"),
        (">1566</w:t>", ">AnotherChange</w:t>"),
    ] {
        let edited = edit(&docx, &[EDITS[0], EDITS[1], problem], true);
        assert_eq!(latex(&edited, true), original, "{problem:?}");
    }
}

#[test]
fn do_not_rebind_retargeted_refs_or_replace_several_text_runs() {
    let docx = convert_source(SOURCE, ".", &ConvertOptions::default())
        .unwrap()
        .docx;
    let original = latex(&docx, false);
    for problem in [
        ("REF sec_data", "REF tab_dataset"),
        ("for examples.", "for details."),
    ] {
        let edited = edit(&docx, &[EDITS[2], problem], true);
        assert_eq!(latex(&edited, true), original, "{problem:?}");
    }
}

#[test]
fn cell_text_is_escaped_and_native_layout_font_size_is_not_imported() {
    let docx = convert_source(SOURCE, ".", &ConvertOptions::default())
        .unwrap()
        .docx;
    let edited = edit(
        &docx,
        &[(
            r#"<w:r><w:t xml:space="preserve">curated</w:t>"#,
            r#"<w:r><w:rPr><w:sz w:val="20"/></w:rPr><w:t xml:space="preserve">A_50% &amp; B</w:t>"#,
        )],
        true,
    );
    assert_eq!(
        latex(&edited, true),
        latex(&docx, false).replacen("curated &", r"A\_50\% \& B &", 1)
    );
}

// Plain citations reappear as displayed text, so two adjacent paragraphs can
// form a single replacement even when only the first has been edited.
const MIXED: &str = r"\documentclass{article}\begin{document}
Research\footnote{Keep this note.} with \textsc{Case} and \cite{alpha} ends.

Adjacent \cite{beta} remains unchanged.
\end{document}";

fn append_run(docx: &[u8], extra: &str) -> Vec<u8> {
    let end = " ends.</w:t></w:r>";
    edit(docx, &[(end, &format!("{end}{extra}"))], true)
}

const APPEND: &str = r#"<w:r><w:t xml:space="preserve"> A_50% &amp; B.</w:t></w:r>"#;

#[test]
fn plain_append_preserves_source_citations_notes_and_adjacent_paragraphs() {
    for source in [
        MIXED.to_string(),
        MIXED.replace("Adjacent \\cite{beta} remains unchanged.", ""),
    ] {
        let docx = convert_source(&source, ".", &ConvertOptions::default())
            .unwrap()
            .docx;
        let original = latex(&docx, false);
        assert!(original.contains(r"\footnote{Keep this note.}"));
        assert!(original.contains(r"\citep{alpha}"));
        assert_eq!(latex(&docx, true), original);
        let edited = append_run(&docx, APPEND);
        assert_eq!(latex(&edited, false), original);
        assert_eq!(
            latex(&edited, true),
            original.replacen(" ends.", r" ends. A\_50\% \& B.", 1)
        );
    }
}

#[test]
fn mixed_append_does_not_pick_up_field_results_or_changed_prefixes() {
    let docx = convert_source(MIXED, ".", &ConvertOptions::default())
        .unwrap()
        .docx;
    let original = latex(&docx, false);
    let field = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>DATE</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t> 2026</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    assert_eq!(latex(&append_run(&docx, field), true), original);
    let changed = edit(&docx, &[(">Research</w:t>", ">Different</w:t>")], true);
    assert_eq!(latex(&append_run(&changed, APPEND), true), original);
}

#[test]
fn identical_display_with_different_source_notes_does_not_guess_the_owner() {
    let source = r"\documentclass{article}\begin{document}
Same\footnote{First note} \cite{alpha} ends.

Same\footnote{Other note} \cite{alpha} ends.
\end{document}";
    let docx = convert_source(source, ".", &ConvertOptions::default())
        .unwrap()
        .docx;
    let end = " ends.</w:t></w:r></w:p><w:sectPr";
    let edited = edit(
        &docx,
        &[(end, &format!(" ends.</w:t></w:r>{APPEND}</w:p><w:sectPr"))],
        true,
    );
    assert_eq!(latex(&edited, true), latex(&docx, false));
}
