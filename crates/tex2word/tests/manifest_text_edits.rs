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
