use std::path::PathBuf;

use tex2word_frontend::parser::parse_document;
use tex2word_ir::{ConversionReport, Document, ToJson, Value};

#[derive(Debug, Default)]
struct Facts {
    native: String,
    raw: Vec<String>,
}

impl Facts {
    fn from(document: &Document) -> Self {
        fn visit(value: &Value, facts: &mut Facts) {
            match value.get("@type").and_then(Value::as_str) {
                Some("Text") => facts
                    .native
                    .push_str(value.get("value").and_then(Value::as_str).unwrap()),
                Some("RawInline" | "RawPassthrough") => facts
                    .raw
                    .push(value.get("latex").and_then(Value::as_str).unwrap().into()),
                _ => {}
            }
            match value {
                Value::Array(items) => {
                    for item in items {
                        visit(item, facts);
                    }
                }
                Value::Object(items) => {
                    for (_, item) in items {
                        visit(item, facts);
                    }
                }
                _ => {}
            }
        }
        let mut facts = Self::default();
        visit(&document.to_json(), &mut facts);
        facts
    }
}

fn parse(class: &str, class_options: &str, setup: &str, body: &str) -> (Facts, ConversionReport) {
    let source = format!(
        r"\documentclass[{class_options}]{{{class}}}
\usepackage{{siunitx}}
{setup}
\begin{{document}}{body}\end{{document}}"
    );
    let base = if class == "thuthesis" {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/holdout-v5/projects/thuthesis-example")
    } else {
        PathBuf::from(".")
    };
    let (document, report) = parse_document(&source, base.to_str().unwrap(), None).unwrap();
    (Facts::from(&document), report)
}

fn article(setup: &str, body: &str) -> (Facts, ConversionReport) {
    parse("article", "", setup, body)
}

fn supported(facts: &Facts, report: &ConversionReport) {
    assert!(facts.raw.is_empty(), "{facts:?}");
    assert!(
        !report
            .warnings()
            .iter()
            .any(|e| e.construct == "siunitx-range"),
        "{:?}",
        report.entries
    );
}

#[test]
fn default_english_quantities_repeat_units_and_keep_to() {
    for command in ["SIrange", "qtyrange"] {
        let (facts, report) = article("", &format!(r"\{command}{{10}}{{20}}{{\degreeCelsius}}"));
        supported(&facts, &report);
        assert_eq!(facts.native, "10\u{2009}°C to 20\u{2009}°C");
    }
    let (facts, report) = article("", r"\numrange{10}{20}");
    supported(&facts, &report);
    assert_eq!(facts.native, "10 to 20");
}

#[test]
fn setup_runs_in_source_order_and_optional_keys_are_call_local() {
    let (facts, report) = article(
        r"\sisetup{range-phrase={ through },range-units=single}",
        r"\SIrange{10}{20}{\metre}|\SIrange[range-phrase={ until },range-units=repeat]{10}{20}{\metre}|\SIrange{10}{20}{\metre}",
    );
    supported(&facts, &report);
    assert_eq!(
        facts.native,
        "10 through 20\u{2009}m|10\u{2009}m until 20\u{2009}m|10 through 20\u{2009}m"
    );
    let (facts, report) = article(
        "",
        r"\sisetup{range-units=single}\SIrange{1}{2}{m}\sisetup{range-units=repeat}\SIrange{3}{4}{m}",
    );
    supported(&facts, &report);
    assert_eq!(facts.native, "1 to 2\u{2009}m3\u{2009}m to 4\u{2009}m");
}

#[test]
fn brace_and_environment_scopes_restore_range_settings() {
    let (facts, report) = article(
        "",
        r"{\sisetup{range-units=single}\SIrange{1}{2}{m}}|\SIrange{3}{4}{m}",
    );
    supported(&facts, &report);
    assert_eq!(facts.native, "1 to 2\u{2009}m|3\u{2009}m to 4\u{2009}m");
    let (facts, report) = article(
        "",
        r"\begin{quote}\sisetup{range-units=single}\SIrange{1}{2}{m}\end{quote}\SIrange{3}{4}{m}",
    );
    supported(&facts, &report);
    assert_eq!(facts.native, "1 to 2\u{2009}m3\u{2009}m to 4\u{2009}m");
}

#[test]
fn decimal_locale_does_not_translate_the_english_range_phrase() {
    let (facts, report) = article(
        r"\sisetup{locale=DE,range-units=single}",
        r"\SIrange{1.5}{2.5}{m}|\SIrange[locale=US]{1.5}{2.5}{m}|\SIrange{1.5}{2.5}{m}",
    );
    supported(&facts, &report);
    assert_eq!(
        facts.native,
        "1,5 to 2,5\u{2009}m|1.5 to 2.5\u{2009}m|1,5 to 2,5\u{2009}m"
    );
    let (facts, report) = article(
        "",
        r"\numrange[locale=DE,output-decimal-marker={.}]{1.5}{2.5}",
    );
    supported(&facts, &report);
    assert_eq!(facts.native, "1.5 to 2.5");
}

#[test]
fn package_options_precede_later_setup_and_call_options() {
    let source = r"\documentclass{article}\usepackage[range-units=single,range-phrase={ until }]{siunitx}
\sisetup{range-phrase={ through }}\begin{document}\SIrange[range-units=repeat]{1}{2}{m}\end{document}";
    let (document, report) = parse_document(source, ".", None).unwrap();
    let facts = Facts::from(&document);
    supported(&facts, &report);
    assert_eq!(facts.native, "1\u{2009}m through 2\u{2009}m");
}

#[test]
#[ignore = "requires the optional holdout-v5 audited thuthesis source project"]
fn real_thuthesis_chinese_hook_and_english_negative_control() {
    for (options, expected) in [
        ("degree=master", "10\u{2009}°C～20\u{2009}°C"),
        (
            "degree=master,language=english",
            "10\u{2009}°C to 20\u{2009}°C",
        ),
    ] {
        let (facts, report) = parse(
            "thuthesis",
            options,
            "",
            r"\SIrange{10}{20}{\degreeCelsius}",
        );
        supported(&facts, &report);
        assert_eq!(facts.native, expected);
    }
}

#[test]
#[ignore = "requires the optional holdout-v5 audited thuthesis source project"]
fn thuthesis_language_callback_and_abstract_scope_restore_chinese() {
    let (facts, report) = parse(
        "thuthesis",
        "degree=master",
        "",
        r"{\thusetup{language=english}\SIrange{1}{2}{m}}|\SIrange{3}{4}{m}",
    );
    supported(&facts, &report);
    assert_eq!(
        facts.native,
        "1\u{2009}m to 2\u{2009}m|3\u{2009}m～4\u{2009}m"
    );
    let (facts, report) = parse(
        "thuthesis",
        "degree=master",
        "",
        r"\begin{abstract*}\SIrange{1}{2}{m}\end{abstract*}\SIrange{3}{4}{m}",
    );
    supported(&facts, &report);
    assert!(
        facts.native.contains("1\u{2009}m to 2\u{2009}m"),
        "{facts:?}"
    );
    assert!(
        facts.native.ends_with("3\u{2009}m～4\u{2009}m"),
        "{facts:?}"
    );
}

#[test]
#[ignore = "requires the optional holdout-v5 audited thuthesis source project"]
fn explicit_range_phrase_overrides_class_language_until_next_language_callback() {
    let (facts, report) = parse(
        "thuthesis",
        "degree=master",
        r"\sisetup{range-phrase={ through }}",
        r"\SIrange{1}{2}{m}|\thusetup{language=english}\SIrange{3}{4}{m}",
    );
    supported(&facts, &report);
    assert_eq!(
        facts.native,
        "1\u{2009}m through 2\u{2009}m|3\u{2009}m to 4\u{2009}m"
    );
}

#[test]
fn unknown_macros_numbers_units_and_options_preserve_complete_call() {
    for call in [
        r"\SIrange{\UnknownLow}{20}{\degreeCelsius}",
        r"\SIrange{10}{20}{\UnknownUnit}",
        r"\SIrange[range-phrase={\UnknownPhrase}]{10}{20}{\degreeCelsius}",
        r"\SIrange[range-units=independent]{10}{20}{\degreeCelsius}",
        r"\SIrange[round-mode=places]{1.25}{2.75}{\degreeCelsius}",
        r"\SIrange{1e3}{2e3}{m}",
    ] {
        let (facts, report) = article("", &format!("Before.{call}After."));
        assert_eq!(facts.raw, [call], "{facts:?}");
        assert_eq!(facts.native, "Before.After.");
        assert!(report
            .warnings()
            .iter()
            .any(|e| e.construct == "siunitx-range"));
    }
}

#[test]
fn unknown_setup_is_diagnosed_in_scope_and_does_not_leak_out() {
    let call = r"\SIrange{1}{2}{m}";
    let (facts, report) = article(
        "",
        &format!(r"{{\sisetup{{range-phrase={{\UnknownPhrase}}}}{call}}}|{call}"),
    );
    assert!(facts.raw.iter().any(|raw| raw == call), "{facts:?}");
    assert_eq!(facts.native, "|1\u{2009}m to 2\u{2009}m");
    assert!(report
        .warnings()
        .iter()
        .any(|e| e.construct == "siunitx-range"));
}

#[test]
fn unproven_custom_class_does_not_acquire_chinese_range_semantics() {
    let source = r"\documentclass{unproven}\usepackage{siunitx}\begin{document}\SIrange{1}{2}{m}\end{document}";
    let (document, report) = parse_document(source, ".", None).unwrap();
    let facts = Facts::from(&document);
    assert_eq!(facts.raw, [r"\SIrange{1}{2}{m}"]);
    assert!(report
        .warnings()
        .iter()
        .any(|e| e.construct == "siunitx-range"));
}

#[test]
fn list_items_share_the_environment_scope_and_restore_outside() {
    for body in [
        r"\begin{itemize}\item\sisetup{range-units=single}\SIrange{1}{2}{m}\item\SIrange{3}{4}{m}\end{itemize}\SIrange{5}{6}{m}",
        r"\begin{itemize}\sisetup{range-units=single}\item\SIrange{1}{2}{m}\item\SIrange{3}{4}{m}\end{itemize}\SIrange{5}{6}{m}",
    ] {
        let (facts, report) = article("", body);
        supported(&facts, &report);
        assert_eq!(
            facts.native,
            "1 to 2\u{2009}m3 to 4\u{2009}m5\u{2009}m to 6\u{2009}m"
        );
    }
}

#[test]
fn table_cells_and_block_arguments_have_real_local_scopes() {
    for body in [
        r"\begin{tabular}{ll}\sisetup{range-units=single}\SIrange{1}{2}{m}&\SIrange{3}{4}{m}\end{tabular}\SIrange{5}{6}{m}",
        r"\parbox{4cm}{\sisetup{range-units=single}\begin{quote}\SIrange{1}{2}{m}\end{quote}}\SIrange{3}{4}{m}\SIrange{5}{6}{m}",
        r"\resizebox{4cm}{!}{\sisetup{range-units=single}\begin{quote}\SIrange{1}{2}{m}\end{quote}}\SIrange{3}{4}{m}\SIrange{5}{6}{m}",
    ] {
        let (facts, report) = article("", body);
        supported(&facts, &report);
        assert_eq!(
            facts.native,
            "1 to 2\u{2009}m3\u{2009}m to 4\u{2009}m5\u{2009}m to 6\u{2009}m"
        );
    }
}

#[test]
fn explicit_plus_uses_the_default_and_unproved_numeric_forms_stay_raw() {
    let (facts, report) = article("", r"\numrange{+1}{+2}");
    supported(&facts, &report);
    assert_eq!(facts.native, "1 to 2");
    for call in [
        r"\numrange{0001}{0002}",
        r"\numrange{-1}{-2}",
        r"\SIrange{1}{2}{\kilo\kilo\metre}",
    ] {
        let (facts, report) = article("", call);
        assert_eq!(facts.raw, [call]);
        assert!(report
            .warnings()
            .iter()
            .any(|entry| entry.construct == "siunitx-range"));
    }
}

#[test]
#[ignore = "requires the optional holdout-v5 audited thuthesis source project"]
fn repeated_package_load_does_not_replay_the_thesis_language_hook() {
    let (facts, report) = parse(
        "thuthesis",
        "degree=master",
        r"\sisetup{range-phrase={ through }}\usepackage{siunitx}",
        r"\SIrange{1}{2}{m}",
    );
    supported(&facts, &report);
    assert_eq!(facts.native, "1\u{2009}m through 2\u{2009}m");
}

#[test]
#[ignore = "requires the optional holdout-v5 audited thuthesis source project"]
fn audited_thesis_page_callbacks_reset_to_main_language() {
    for options in ["degree=master", "degree=master,language=english"] {
        for command in [
            r"\maketitle",
            r"\copyrightpage",
            r"\statement[page-style=empty]",
        ] {
            let (facts, report) = parse(
                "thuthesis",
                options,
                r"\sisetup{range-phrase={ through }}",
                &format!("{command}\\SIrange{{1}}{{2}}{{m}}"),
            );
            assert!(
                !report
                    .warnings()
                    .iter()
                    .any(|entry| entry.construct == "siunitx-range"),
                "{:?}",
                report.entries
            );
            let phrase = if options.contains("language=english") {
                " to "
            } else {
                "～"
            };
            assert!(
                facts
                    .native
                    .ends_with(&format!("1\u{2009}m{phrase}2\u{2009}m")),
                "{facts:?}"
            );
        }
    }
}

#[test]
#[ignore = "requires the optional holdout-v5 audited thuthesis source project"]
fn unrelated_body_thesis_setup_is_retained_without_changing_range_language() {
    let call = r"\thusetup{keywords={keep me}}";
    let (facts, report) = parse(
        "thuthesis",
        "degree=master",
        "",
        &format!("{call}\\SIrange{{1}}{{2}}{{m}}"),
    );
    assert_eq!(facts.raw, [call]);
    assert_eq!(facts.native, "1\u{2009}m～2\u{2009}m");
    assert!(!report
        .warnings()
        .iter()
        .any(|entry| entry.construct == "siunitx-range"));
}

#[test]
fn delayed_state_programs_and_stored_metadata_do_not_guess_execution_time() {
    for setup in [
        r"\newcommand{\ConfigureRange}{\sisetup{range-units=single}}",
        r"\renewenvironment{quote}{\sisetup{range-units=single}}{}",
        r"\title{\SIrange{1}{2}{m}}",
    ] {
        let (facts, report) = article(setup, r"\begin{quote}\SIrange{3}{4}{m}\end{quote}");
        assert!(
            facts.raw.iter().any(|raw| raw == r"\SIrange{3}{4}{m}"),
            "{facts:?}"
        );
        assert!(report
            .warnings()
            .iter()
            .any(|entry| entry.construct == "siunitx-range"));
    }
}

#[test]
fn table_preamble_configuration_is_unproved_inside_its_environment_only() {
    let call = r"\SIrange{1}{2}{m}";
    let (facts, report) = article(
        "",
        &format!(
            r"\begin{{tabular}}{{>{{\sisetup{{range-units=single}}}}l}}{call}\end{{tabular}}\SIrange{{3}}{{4}}{{m}}"
        ),
    );
    assert!(facts.raw.iter().any(|raw| raw == call), "{facts:?}");
    assert!(
        facts.native.ends_with("3\u{2009}m to 4\u{2009}m"),
        "{facts:?}"
    );
    assert!(report
        .warnings()
        .iter()
        .any(|entry| entry.construct == "siunitx-range"));
}

#[test]
fn bibliography_configuration_preserves_the_complete_environment_and_outer_scope() {
    let bibliography = r"\begin{thebibliography}{9}\bibitem{first}\sisetup{range-units=single}\SIrange{1}{2}{m}\bibitem{last}\SIrange{3}{4}{m}\end{thebibliography}";
    let (facts, report) = article("", &format!("{bibliography}\\SIrange{{5}}{{6}}{{m}}"));
    assert_eq!(facts.raw, [bibliography]);
    assert_eq!(facts.native, "5\u{2009}m to 6\u{2009}m");
    assert!(report
        .warnings()
        .iter()
        .any(|entry| entry.construct == "siunitx-range"));
}
