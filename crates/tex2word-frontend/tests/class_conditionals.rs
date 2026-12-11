use std::path::PathBuf;

use tex2word_frontend::parser::parse_document;

#[test]
fn ieee_captionsoff_default_selects_the_false_branch() {
    let source = r#"\documentclass{IEEEtran}
\begin{document}
Before.
\ifCLASSOPTIONcaptionsoff
  \newpage
\else
  Captions remain in place.
\fi
After.
\end{document}"#;
    let (document, _report) = parse_document(source, ".", None).unwrap();
    let ir = format!("{:?}", document.blocks);

    assert!(ir.contains("Before.") && ir.contains("After."), "{ir}");
    assert!(
        ir.contains("Captions remain in place.") && !ir.contains("Captions disabled."),
        "{ir}"
    );
    assert!(
        !ir.contains("CLASSOPTIONcaptionsoff") && !ir.contains("RawInline"),
        "the default-false IEEEtran option leaked into document content: {ir}"
    );
}

#[test]
fn ieee_captionsoff_option_keeps_its_selected_branch() {
    let source = r#"\documentclass[captionsoff]{IEEEtran}
\begin{document}
\ifCLASSOPTIONcaptionsoff Captions disabled.\else Captions enabled.\fi
\end{document}"#;
    let (document, _report) = parse_document(source, ".", None).unwrap();
    let ir = format!("{:?}", document.blocks);

    assert!(
        ir.contains("Captions disabled.") && !ir.contains("Captions enabled."),
        "{ir}"
    );
    assert!(
        !ir.contains("CLASSOPTIONcaptionsoff") && !ir.contains("RawInline"),
        "the selected IEEEtran option leaked into document content: {ir}"
    );
}

#[test]
fn relax_is_consumed_as_a_noop_in_document_text() {
    let source = r#"\documentclass{article}
\begin{document}
Before\relax after.
\end{document}"#;
    let (document, _report) = parse_document(source, ".", None).unwrap();
    let ir = format!("{:?}", document.blocks);

    assert!(ir.contains("Before") && ir.contains("after."), "{ir}");
    assert!(!ir.contains("RawInline") && !ir.contains("\\relax"), "{ir}");
}

#[test]
fn exposed_ieee_journal_sample_has_no_captionsoff_or_relax_residue() {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v4/projects/ieee-bare-jrnl");
    let source = std::fs::read_to_string(base.join("bare_jrnl.tex")).unwrap();
    let (document, report) = parse_document(&source, base.to_str().unwrap(), None).unwrap();
    let ir = format!("{:?}", document.blocks);

    for construct in ["\\ifCLASSOPTIONcaptionsoff", "\\fi", "\\relax"] {
        assert!(
            !report
                .warnings()
                .iter()
                .any(|entry| entry.construct == construct),
            "unexpected {construct} diagnostic: {:?}",
            report.warnings()
        );
        assert!(!ir.contains(construct), "{construct} leaked into {ir}");
    }
}
