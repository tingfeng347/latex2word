use tex2word_frontend::parser::parse_document;
use tex2word_ir::walk::{self, NodeRef};
use tex2word_ir::{ConversionReport, Inline};
use tex2word_math::cascade::{MathCascade, MathResult};
use tex2word_math::omml;

// Frozen thusetup.tex:187-195. The class switch is evaluated when dif is used.
const DIF: &str = r"\newcommand\dif{%
  \mathop{}\!%
  \ifthu@math@style@TeX
    d%
  \else
    \mathrm{d}%
  \fi
}";

fn convert(class: &str, preamble: &str, body: &str) -> (Vec<MathResult>, ConversionReport) {
    let source = format!(
        r"\documentclass{class}\makeatletter{DIF}\makeatother
{preamble}\begin{{document}}{body}\end{{document}}"
    );
    convert_source(&source, ".")
}

fn convert_source(source: &str, base_dir: &str) -> (Vec<MathResult>, ConversionReport) {
    let (doc, report) = parse_document(source, base_dir, None).unwrap();
    let mut expressions = Vec::new();
    walk::for_each_node(&doc.blocks, |node| {
        if let NodeRef::Inline(Inline::Math(m)) = node {
            expressions.push(m.latex.clone());
        }
    });
    let mut cascade = MathCascade::default();
    let mut math_report = ConversionReport::default();
    let rendered = expressions
        .iter()
        .map(|latex| cascade.inline(latex, &mut math_report))
        .collect();
    (rendered, report)
}

fn assert_native(class: &str, preamble: &str, upright: bool) {
    assert_native_in_body(class, preamble, r"$\dif y / \dif x$", upright);
}

fn assert_native_in_body(class: &str, preamble: &str, body: &str, upright: bool) {
    let (math, report) = convert(class, preamble, body);
    let d = if upright { r"\mathrm{d}" } else { "d" };
    let expected =
        omml::render_inline(&format!(r"\mathop{{}}\!{d} y / \mathop{{}}\!{d} x")).unwrap();
    assert!(
        math == [MathResult::Omml(vec![expected])],
        "expected native differential; result={:?}; diagnostics={:?}",
        math.iter()
            .map(|m| matches!(m, MathResult::Raw(_)))
            .collect::<Vec<_>>(),
        report.entries
    );
    assert!(
        !report
            .warnings()
            .iter()
            .any(|w| w.construct == "thuthesis-math-style"),
        "{:?}",
        report.entries
    );
}

fn assert_unknown(class: &str, preamble: &str, body: &str, count: usize) {
    let (math, report) = convert(class, preamble, body);
    assert_eq!(math.len(), count);
    assert!(math
        .iter()
        .all(|m| matches!(m, MathResult::Raw(s) if s.contains(r"\ifthu@math@style@TeX"))));
    assert!(
        report
            .warnings()
            .iter()
            .any(|w| w.construct == "thuthesis-math-style" && w.message.contains("cannot prove")),
        "missing class-state diagnostic: {:?}",
        report.entries
    );
}

#[test]
fn chinese_default_and_english_class_language_select_actual_differential_style() {
    assert_native("[degree=master]{thuthesis}", "", true);
    assert_native("[language=english]{thuthesis}", "", false);
}

#[test]
fn literal_math_style_after_the_macro_definition_controls_use_time() {
    for (style, upright) in [("GB", true), ("ISO", true), ("TeX", false)] {
        assert_native(
            "{thuthesis}",
            &format!(r"\thusetup{{math-style={style}}}"),
            upright,
        );
    }
}

#[test]
fn language_hooks_and_explicit_math_style_follow_preamble_key_order() {
    for (keys, upright) in [
        ("language=english", false),
        ("main-language=english", false),
        ("math-style=TeX, main-language=chinese", true),
        ("main-language=english, math-style=GB", true),
        ("math-style=GB, language=english", false),
    ] {
        assert_native("{thuthesis}", &format!(r"\thusetup{{{keys}}}"), upright);
    }
}

#[test]
fn unrelated_nested_keys_comments_and_verbatim_do_not_change_state() {
    assert_native(
        "{thuthesis}",
        r"\thusetup{keywords={one, two}, math-font=xits}
% \thusetup{math-style=TeX}
\verb|\thusetup{math-style=TeX}|",
        true,
    );
}

#[test]
fn unknown_dynamic_or_invalid_preamble_values_preserve_raw_and_diagnose() {
    for preamble in [
        r"\thusetup{math-style=\unknownstyle}",
        r"\thusetup{language=\unknownlanguage}",
        r"\thusetup{math-style=unknown}",
        r"\thusetup{\unknownkeys}",
    ] {
        assert_unknown("{thuthesis}", preamble, r"$\dif y / \dif x$", 1);
    }
}

#[test]
fn related_body_changes_keep_all_affected_math_unknown() {
    for key in [
        "math-style=TeX",
        "language=english",
        "main-language=english",
    ] {
        assert_unknown(
            "{thuthesis}",
            "",
            &format!(r"$\dif y / \dif x$\thusetup{{{key}}}$\dif y / \dif x$"),
            2,
        );
    }
}

#[test]
fn mixed_gb_tex_body_changes_are_not_flattened_to_one_global_value() {
    assert_unknown(
        "{thuthesis}",
        r"\thusetup{math-style=GB}",
        r"$\dif y / \dif x$\thusetup{math-style=TeX}$\dif y / \dif x$
\thusetup{math-style=GB}$\dif y / \dif x$",
        3,
    );
}

#[test]
fn grouped_hooked_or_macro_generated_settings_are_not_guessed() {
    for preamble in [
        r"{\thusetup{math-style=TeX}}",
        r"\AtBeginDocument{\thusetup{math-style=TeX}}",
        r"\newcommand\setstyle{\thusetup{math-style=TeX}}\setstyle",
    ] {
        assert_unknown("{thuthesis}", preamble, r"$\dif y / \dif x$", 1);
    }
}

#[test]
fn direct_internal_switch_changes_are_not_overridden_by_a_class_default() {
    assert_unknown(
        "{thuthesis}",
        r"\makeatletter\thu@math@style@TeXtrue\makeatother",
        r"$\dif y / \dif x$",
        1,
    );
}

#[test]
fn identical_keys_in_other_classes_do_not_supply_thuthesis_state() {
    let (math, report) = convert(
        "[language=english]{article}",
        r"\thusetup{math-style=TeX}",
        r"$\dif y / \dif x$",
    );
    assert!(matches!(&math[..], [MathResult::Raw(s)] if s.contains(r"\ifthu")));
    assert!(!report
        .warnings()
        .iter()
        .any(|w| w.construct == "thuthesis-math-style"));
}

#[test]
fn undecidable_preamble_conditionals_cannot_execute_both_settings_branches() {
    for preamble in [
        r"\ifnum1=1\thusetup{math-style=TeX}\else\thusetup{math-style=GB}\fi",
        r"\ifx\unknown\other\thusetup{math-style=TeX}\else\thusetup{math-style=GB}\fi",
    ] {
        assert_unknown("{thuthesis}", preamble, r"$\dif y / \dif x$", 1);
    }
}

#[test]
fn preprocessing_cannot_erase_internal_assignments_and_guess_definition_time_state() {
    assert_unknown(
        "{thuthesis}",
        r"\makeatletter\newif\ifthu@math@style@TeX\thu@math@style@TeXtrue\makeatother",
        r"$\dif y / \dif x$",
        1,
    );
}

#[test]
fn local_package_state_changes_cannot_be_silently_replaced_by_class_default() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "t2w-thuthesis-package-state-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!(
        r"\documentclass{{thuthesis}}\makeatletter{DIF}\makeatother
\usepackage{{settings}}\begin{{document}}$\dif y / \dif x$\end{{document}}"
    );
    for (package, known_plain_style) in [
        (r"\thusetup{math-style=TeX}", true),
        (
            r"\newcommand\setstyle{\thusetup{math-style=TeX}}\setstyle",
            true,
        ),
        (r"\makeatletter\thu@math@style@TeXtrue\makeatother", true),
        (r"\thusetup{\unknownkeys}", false),
    ] {
        std::fs::write(dir.join("settings.sty"), package).unwrap();
        let (math, report) = convert_source(&source, dir.to_str().unwrap());
        let expected_plain = omml::render_inline(r"\mathop{}\!d y / \mathop{}\!d x").unwrap();
        let resolved_to_actual_state =
            known_plain_style && math == [MathResult::Omml(vec![expected_plain])];
        let safely_unresolved = math.iter().all(|m| {
            matches!(m, MathResult::Raw(s)
            if s.contains(r"\ifthu@math@style@TeX"))
        }) && report
            .warnings()
            .iter()
            .any(|w| w.construct == "thuthesis-math-style" && w.message.contains("cannot prove"));
        if !resolved_to_actual_state && !safely_unresolved {
            let _ = std::fs::remove_dir_all(&dir);
        }
        assert!(resolved_to_actual_state || safely_unresolved,
            "package changed the state, but converter silently used a class default: {package}; raw={:?}; report={:?}",
            math.iter().map(|m| matches!(m, MathResult::Raw(_))).collect::<Vec<_>>(),
            report.entries);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn exact_gb_iso_tex_conditions_keep_their_own_branch() {
    let probe =
        r"\newcommand\styleprobe{\ifthu@math@style@GB a\else\ifthu@math@style@ISO b\else c\fi\fi}";
    for (style, expected) in [("GB", "a"), ("ISO", "b"), ("TeX", "c")] {
        let preamble = format!(r"{probe}\thusetup{{math-style={style}}}");
        let (math, report) = convert("{thuthesis}", &preamble, r"$\styleprobe$");
        assert_eq!(
            math,
            [MathResult::Omml(vec![
                omml::render_inline(expected).unwrap()
            ])]
        );
        assert!(!report
            .warnings()
            .iter()
            .any(|w| w.construct == "thuthesis-math-style"));
    }
}

#[test]
fn unrelated_body_settings_do_not_poison_preamble_math_style() {
    for keys in [
        "keywords={one, two}",
        "keywords*={one, two}",
        "cite-style=super",
        "math-font=xits",
    ] {
        let body = format!(r"\thusetup{{{keys}}}$\dif y / \dif x$");
        assert_native_in_body("{thuthesis}", r"\thusetup{math-style=TeX}", &body, false);
    }
}

#[test]
fn unrelated_group_hook_and_macro_settings_do_not_change_math_style() {
    for preamble in [
        r"{\thusetup{keywords={one, two}}}",
        r"\AtBeginDocument{\thusetup{cite-style=super}}",
        r"\newcommand\setkeywords{\thusetup{keywords*={one, two}}}\setkeywords",
        r"\ifnum1=1\thusetup{keywords={one, two}}\else\thusetup{cite-style=super}\fi",
    ] {
        assert_native("{thuthesis}", preamble, true);
    }
}

#[test]
fn unrelated_local_package_settings_do_not_poison_math_style() {
    let dir = std::env::temp_dir().join(format!(
        "t2w-thuthesis-unrelated-package-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!(
        r"\documentclass{{thuthesis}}\makeatletter{DIF}\makeatother
\usepackage{{settings}}\begin{{document}}$\dif y / \dif x$\end{{document}}"
    );
    for package in [
        r"\thusetup{keywords={one, two}}",
        r"{\thusetup{cite-style=super}}",
        r"\AtBeginDocument{\thusetup{keywords*={one, two}}}",
        r"\newcommand\setkeywords{\thusetup{keywords={one, two}}}\setkeywords",
    ] {
        std::fs::write(dir.join("settings.sty"), package).unwrap();
        let (math, report) = convert_source(&source, dir.to_str().unwrap());
        let expected =
            omml::render_inline(r"\mathop{}\!\mathrm{d} y / \mathop{}\!\mathrm{d} x").unwrap();
        let native = math == [MathResult::Omml(vec![expected])];
        if !native {
            let _ = std::fs::remove_dir_all(&dir);
        }
        assert!(
            native,
            "unrelated local setting poisoned math: {package}; report={:?}",
            report.entries
        );
        assert!(!report
            .warnings()
            .iter()
            .any(|w| w.construct == "thuthesis-math-style"));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unknown_setting_keys_still_poison_body_and_group_scans() {
    for preamble in [
        r"{\thusetup{\unknownkeys}}",
        r"\AtBeginDocument{\thusetup{\unknownkeys}}",
    ] {
        assert_unknown("{thuthesis}", preamble, r"$\dif y / \dif x$", 1);
    }
    assert_unknown(
        "{thuthesis}",
        "",
        r"\thusetup{\unknownkeys}$\dif y / \dif x$",
        1,
    );
}

#[test]
fn nested_state_changing_programs_in_metadata_values_stay_unknown() {
    for preamble in [
        r"\thusetup{keywords={\thusetup{math-style=TeX}}}",
        r"\thusetup{keywords={\makeatletter\thu@math@style@TeXtrue\makeatother}}",
    ] {
        assert_unknown("{thuthesis}", preamble, r"$\dif y / \dif x$", 1);
    }
}
