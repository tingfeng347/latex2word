use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::qn;
use tex2word_ooxml::zip::Archive;

const SOURCE: &str = r"\documentclass{article}\begin{document}
$\symbf{x}+\symbf{\Sigma}+\symbf{\alpha}+\symbfsf{T}+\frac{1}{2}$
\end{document}";

#[test]
fn explicit_iso_symbols_reach_native_math_and_the_conversion_report() {
    let converted = convert_source(
        SOURCE,
        ".",
        &ConvertOptions {
            math_bold_style: Some("iso".into()),
            math_sans_style: Some("italic".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    for symbol in ["x", "Σ", "α", "T"] {
        let run = document
            .iter(Some(&qn("m:r")))
            .into_iter()
            .find(|run| run.find(&qn("m:t")).and_then(|t| t.text.as_deref()) == Some(symbol))
            .unwrap_or_else(|| panic!("missing native symbol {symbol}"));
        assert_eq!(
            run.find_path(&[&qn("m:rPr"), &qn("m:sty")])
                .and_then(|style| style.get(&qn("m:val"))),
            Some("bi"),
            "{symbol} must use the verified reference's bold italic alphabet"
        );
    }
    assert_eq!(document.iter(Some(&qn("m:f"))).len(), 1);
    assert_eq!(converted.report.math_raw, 0);
    let info = converted
        .report
        .entries
        .iter()
        .find(|entry| entry.construct == "math-symbol-style" && entry.severity == "info")
        .expect("explicit symbol choices must be disclosed");
    assert!(info.message.contains("explicit --math-bold-style: iso"));
    assert!(info.message.contains("explicit --math-sans-style: italic"));
    assert!(!converted
        .report
        .entries
        .iter()
        .any(|entry| { entry.construct == "math-symbol-style" && entry.severity == "warning" }));
}

fn native_style(docx: &[u8], symbol: &str) -> (String, Option<String>) {
    let archive = Archive::new(docx).unwrap();
    let document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let run = document
        .iter(Some(&qn("m:r")))
        .into_iter()
        .find(|run| run.find(&qn("m:t")).and_then(|t| t.text.as_deref()) == Some(symbol))
        .unwrap_or_else(|| panic!("missing native symbol {symbol}"));
    let property = |name: &str| {
        run.find_path(&[&qn("m:rPr"), &qn(name)])
            .and_then(|style| style.get(&qn("m:val")))
            .map(str::to_owned)
    };
    (property("m:sty").unwrap(), property("m:scr"))
}

#[test]
fn bold_and_sans_overrides_are_independent() {
    for (bold, sans, x_style, t_style) in [
        ("tex", "upright", "b", "b"),
        ("tex", "italic", "b", "bi"),
        ("iso", "upright", "bi", "b"),
        ("iso", "italic", "bi", "bi"),
    ] {
        let converted = convert_source(
            SOURCE,
            ".",
            &ConvertOptions {
                math_bold_style: Some(bold.into()),
                math_sans_style: Some(sans.into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            native_style(&converted.docx, "x").0,
            x_style,
            "{bold}/{sans}"
        );
        assert_eq!(
            native_style(&converted.docx, "Σ").0,
            x_style,
            "{bold}/{sans}"
        );
        assert_eq!(
            native_style(&converted.docx, "T"),
            (t_style.into(), Some("sans-serif".into())),
            "{bold}/{sans}"
        );
    }
}

#[test]
fn a_single_override_uses_and_discloses_the_other_tex_default() {
    for (bold, sans, symbol, expected, disclosure) in [
        (
            Some("iso"),
            None,
            "T",
            "b",
            "--math-sans-style omitted; unicode-math TeX default: upright",
        ),
        (
            None,
            Some("italic"),
            "x",
            "b",
            "--math-bold-style omitted; unicode-math TeX default: tex",
        ),
    ] {
        let converted = convert_source(
            SOURCE,
            ".",
            &ConvertOptions {
                math_bold_style: bold.map(str::to_owned),
                math_sans_style: sans.map(str::to_owned),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(native_style(&converted.docx, symbol).0, expected);
        assert!(converted.report.entries.iter().any(|entry| {
            entry.construct == "math-symbol-style"
                && entry.severity == "info"
                && entry.message.contains(disclosure)
        }));
    }
}

#[test]
fn omitted_styles_preserve_tex_defaults_and_the_unproven_context_warning() {
    let converted = convert_source(SOURCE, ".", &ConvertOptions::default()).unwrap();
    assert_eq!(native_style(&converted.docx, "x").0, "b");
    assert_eq!(native_style(&converted.docx, "Σ").0, "b");
    assert_eq!(native_style(&converted.docx, "α").0, "bi");
    assert_eq!(native_style(&converted.docx, "T").0, "b");
    let entries: Vec<_> = converted
        .report
        .entries
        .iter()
        .filter(|entry| entry.construct == "math-symbol-style")
        .collect();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].severity, "warning");
}

#[test]
fn invalid_api_styles_are_rejected() {
    for (bold, sans, flag) in [
        (Some("ISO"), None, "--math-bold-style"),
        (Some("upright"), None, "--math-bold-style"),
        (Some(""), None, "--math-bold-style"),
        (None, Some("tex"), "--math-sans-style"),
        (None, Some("ITALIC"), "--math-sans-style"),
        (None, Some(" "), "--math-sans-style"),
    ] {
        let error = convert_source(
            SOURCE,
            ".",
            &ConvertOptions {
                math_bold_style: bold.map(str::to_owned),
                math_sans_style: sans.map(str::to_owned),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains(flag), "{error}");
        assert!(error.contains("invalid value"), "{error}");
    }
}
