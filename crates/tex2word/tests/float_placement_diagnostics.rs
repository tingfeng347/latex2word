//! Float placement remains unsupported: it must never silently look proved.
use tex2word::{convert_source, ConvertOptions};
use tex2word_frontend::parser::parse_document;
use tex2word_ir::Block;
use tex2word_ooxml::zip::Archive;

fn source(body: &str) -> String {
    format!(r"\documentclass[twocolumn]{{article}}\begin{{document}}{body}\end{{document}}")
}

#[test]
fn opposing_float_requests_cannot_silently_export_the_same_native_layout() {
    for environment in ["figure", "figure*", "table", "table*"] {
        let body = if environment.starts_with("figure") {
            r"\fbox{Editable diagram}\caption{Current figure}"
        } else {
            r"\begin{tabular}{c}Current cell\\\end{tabular}\caption{Current table}"
        };
        let mut exported = Vec::new();
        for placement in ["t", "b"] {
            let input = source(&format!(
                r"\begin{{{environment}}}[{placement}]{body}\end{{{environment}}}"
            ));
            let result = convert_source(&input, ".", &ConvertOptions::default()).unwrap();
            let warnings: Vec<_> = result
                .report
                .warnings()
                .into_iter()
                .filter(|entry| entry.construct == "float-placement")
                .collect();
            assert_eq!(
                warnings.len(),
                1,
                "{environment}[{placement}]: {:?}",
                result.report.entries
            );
            let handling = if environment == "table" && placement == "t" {
                "a root-flow table[t] request is retained and scheduled only as the first table in a titled two-column document with an abstract and non-section-relative table numbering; other float queue placement is not evaluated"
            } else if environment.ends_with('*') {
                "document-body spanning floats are deferred in source order only when a later root-flow clearpage exists; otherwise they retain source order; exact [t]/[b] placement and nested float scheduling are not evaluated"
            } else {
                "placement degraded to source-order body content; TeX float position selection and queue scheduling are not evaluated"
            };
            assert_eq!(
                warnings[0].message,
                format!("{environment}[{placement}]: {handling}")
            );
            let zip = Archive::new(&result.docx).unwrap();
            exported.push(zip.read("word/document.xml").unwrap());
        }
        // This records the actual limitation, rather than pretending the
        // warning implements top/bottom placement or TeX pagination.
        assert_eq!(exported[0], exported[1]);
    }
}

#[test]
fn default_empty_and_complex_requests_are_disclosed_without_guessing() {
    for (option, request) in [
        ("", " (class/package default placement)"),
        ("[]", "[]"),
        ("[!htbp]", "[!htbp]"),
        ("[H]", "[H]"),
        (r"[\unknownplacement]", r"[\unknownplacement]"),
    ] {
        let input = source(&format!(
            r"\begin{{figure}}{option}\fbox{{Body}}\caption{{Caption}}\end{{figure}}"
        ));
        let (_, report) = parse_document(&input, ".", None).unwrap();
        let warnings: Vec<_> = report
            .warnings()
            .into_iter()
            .filter(|entry| entry.construct == "float-placement")
            .collect();
        assert_eq!(warnings.len(), 1, "{option}: {:?}", report.entries);
        assert!(
            warnings[0]
                .message
                .starts_with(&format!("figure{request}:")),
            "{:?}",
            report.entries
        );
    }
}

#[test]
fn one_float_with_multiple_panels_reports_one_source_request() {
    let input = source(
        r"\begin{figure*}[t]\includegraphics{a.png}\includegraphics{b.png}\caption{Panels}\end{figure*}",
    );
    let (document, report) = parse_document(&input, ".", None).unwrap();
    assert_eq!(
        document
            .blocks
            .iter()
            .filter(|block| matches!(block, Block::Figure(_)))
            .count(),
        2
    );
    assert_eq!(
        report
            .warnings()
            .into_iter()
            .filter(|entry| entry.construct == "float-placement")
            .count(),
        1
    );
}

#[test]
fn literal_float_text_and_nonfloating_tabular_have_no_float_diagnostic() {
    let input = source(
        r"% \begin{figure}[t] hidden\end{figure}
\begin{verbatim}
\begin{figure}[b] example\end{figure}
\end{verbatim}
\begin{tabular}{c}Ordinary table\\\end{tabular}",
    );
    let (_, report) = parse_document(&input, ".", None).unwrap();
    assert!(
        !report
            .warnings()
            .iter()
            .any(|entry| entry.construct == "float-placement"),
        "{:?}",
        report.entries
    );
}
