//! Regressions copied from the frozen thuthesis-example project's chap03.tex.
//! Its default Chinese math style selects unicode-math's ISO style, including
//! bold italic letters and bold italic sans-serif tensors.

use tex2word_ir::ConversionReport;
use tex2word_math::cascade::{MathCascade, MathResult};
use tex2word_math::latex_math::{BoldSymbolStyle, SansSymbolStyle, SymbolStyleContext};
use tex2word_math::{latex_math, omml, omml_reader};
use tex2word_ooxml::xml::{tostring, Element, ToString};

fn inline(latex: &str) -> String {
    with_styles(latex, SymbolStyleContext::ISO)
}

fn with_styles(latex: &str, styles: SymbolStyleContext) -> String {
    let math = omml::render_inline_with_symbol_styles(latex, styles)
        .unwrap_or_else(|err| panic!("{latex}: {err}"));
    xml(&math)
}

fn xml(math: &Element) -> String {
    tostring(
        math,
        ToString {
            utf8: true,
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn default_generic_alphabets_follow_unicode_math_tex_defaults() {
    for (latex, style) in [
        (r"\symbf{x}", "b"),
        (r"\symbf{\Sigma}", "b"),
        (r"\symbf{\alpha}", "bi"),
        (r"\symbfsf{T}", "b"),
    ] {
        let actual = xml(&omml::render_inline(latex).unwrap());
        assert!(
            actual.contains(&format!(r#"<m:sty m:val="{style}""#)),
            "{actual}"
        );
        assert!(!actual.contains("<m:nor"), "{actual}");
        assert_eq!(actual, with_styles(latex, SymbolStyleContext::default()));
    }
}

#[test]
fn bold_and_sans_context_options_are_independent() {
    let upright_sans = SymbolStyleContext {
        bold: BoldSymbolStyle::Iso,
        sans: SansSymbolStyle::Upright,
    };
    let bold = with_styles(r"\symbf{x}", upright_sans);
    assert!(bold.contains(r#"<m:sty m:val="bi""#), "{bold}");
    let sans = with_styles(r"\symbfsf{T}", upright_sans);
    assert!(sans.contains(r#"<m:scr m:val="sans-serif""#), "{sans}");
    assert!(sans.contains(r#"<m:sty m:val="b""#), "{sans}");
    let upright = with_styles(
        r"\symbf{\alpha}",
        SymbolStyleContext {
            bold: BoldSymbolStyle::Upright,
            ..SymbolStyleContext::default()
        },
    );
    assert!(upright.contains(r#"<m:sty m:val="b""#), "{upright}");
}

#[test]
fn cascade_passes_explicit_styles_to_inline_and_both_display_paths() {
    let mut cascade = MathCascade::default();
    cascade.symbol_styles = Some(SymbolStyleContext::ISO);
    let mut report = ConversionReport::default();
    let MathResult::Omml(inline) = cascade.inline(r"\symbf{x}", &mut report) else {
        panic!("ISO inline must remain native math");
    };
    assert!(xml(&inline[0]).contains(r#"<m:sty m:val="bi""#));
    for collapse in [false, true] {
        let MathResult::Omml(lines) =
            cascade.block(r"\symbfsf{T} &= \symbf{x}", collapse, &mut report)
        else {
            panic!("ISO display must remain native math");
        };
        let display = xml(&lines[0]);
        assert_eq!(
            display.matches(r#"<m:sty m:val="bi""#).count(),
            2,
            "{display}"
        );
        assert!(
            display.contains(r#"<m:scr m:val="sans-serif""#),
            "{display}"
        );
    }
    assert_eq!(report.math_raw, 0);
    assert!(report.warnings().is_empty());
}

#[test]
fn unproven_generic_styles_use_tex_defaults_with_one_diagnostic() {
    let mut cascade = MathCascade::default();
    let mut report = ConversionReport::default();
    for latex in [r"\symbf{x}", r"\symbfsf{T}"] {
        let MathResult::Omml(math) = cascade.inline(latex, &mut report) else {
            panic!("generic commands must remain native math");
        };
        assert!(xml(&math[0]).contains(r#"<m:sty m:val="b""#));
    }
    assert_eq!(report.warnings().len(), 1);
    assert_eq!(report.warnings()[0].construct, "math-symbol-style");
    assert!(report.warnings()[0].message.contains("TeX defaults"));
}

#[test]
fn thuthesis_increment_is_an_upright_increment_symbol() {
    // chap03.tex:17; unicode-math-table.tex assigns U+2206 to \increment.
    let xml = inline(r"\increment");
    assert!(xml.contains(">∆<"), "{xml}");
    assert!(xml.contains(r#"<m:sty m:val="p""#), "{xml}");
}

#[test]
fn thuthesis_uppi_is_upright_pi() {
    // chap03.tex:36.
    let xml = inline(r"\uppi");
    assert!(xml.contains(">π<"), "{xml}");
    assert!(xml.contains(r#"<m:sty m:val="p""#), "{xml}");
}

#[test]
fn thuthesis_symbf_keeps_bold_italic_latin_and_greek_math() {
    // chap03.tex:41. This must remain a math style, not a text run.
    for (latex, glyph) in [(r"\symbf{x}", ">x<"), (r"\symbf{\Sigma}", ">Σ<")] {
        let xml = inline(latex);
        assert!(xml.contains(glyph), "{xml}");
        assert!(xml.contains(r#"<m:sty m:val="bi""#), "{xml}");
        assert!(!xml.contains("<m:nor"), "{xml}");
    }
}

#[test]
fn thuthesis_symbfsf_keeps_bold_italic_sans_serif_math() {
    // chap03.tex:41; math-style=ISO also selects sans-style=italic.
    let xml = inline(r"\symbfsf{T}");
    assert!(xml.contains(">T<"), "{xml}");
    assert!(xml.contains(r#"<m:scr m:val="sans-serif""#), "{xml}");
    assert!(xml.contains(r#"<m:sty m:val="bi""#), "{xml}");
    assert!(!xml.contains("<m:nor"), "{xml}");
}

#[test]
fn thuthesis_residue_equation_remains_native_editable_math() {
    // chap03.tex:66 and appendix.tex:50, without label metadata.
    let xml = inline(
        r"\frac{1}{2 \uppi \symup{i}} \int_\gamma f = \sum_{k=1}^m n(\gamma; a_k) \mathscr{R}(f; a_k).",
    );
    assert!(xml.contains("<m:f>"), "{xml}");
    assert_eq!(xml.matches("<m:nary>").count(), 2, "{xml}");
    assert!(xml.contains(">π<") && xml.contains(">i<"), "{xml}");
    for command in ["uppi", "symup", "frac", "mathscr"] {
        assert!(!xml.contains(command), "command leaked: {xml}");
    }
}

#[test]
fn unicode_symbol_styles_keep_scripts_and_numerals() {
    let xml = inline(r"\symbf{x_1 + \Sigma}");
    assert!(xml.contains("<m:sSub>"), "{xml}");
    assert_eq!(xml.matches(r#"<m:sty m:val="bi""#).count(), 2, "{xml}");
    assert_eq!(xml.matches(r#"<m:sty m:val="b""#).count(), 1, "{xml}");
    assert!(!xml.contains("<m:nor"), "{xml}");
}

#[test]
fn symbol_alphabets_preserve_inner_styles_and_text_operators() {
    for body in [r"\symup{x}", r"\sin", r"\text{x}", r"\mathbb{x}"] {
        let outer = inline(&format!(r"\symbf{{{body}}}"));
        assert_eq!(outer, inline(body), "{body}");
    }
}

#[test]
fn unicode_symbol_styles_round_trip_with_explicit_shape() {
    for (latex, expected) in [
        (r"\increment", r"\increment"),
        (r"\uppi", r"\uppi"),
        (r"\symup{i}", r"\symup{i}"),
        (r"\symbf{x}", r"\symbfit{x}"),
        (r"\symbf{\Sigma}", r"\symbfit{\Sigma}"),
        (r"\symbfsf{T}", r"\symbfsfit{T}"),
    ] {
        let math = omml::render_inline_with_symbol_styles(latex, SymbolStyleContext::ISO).unwrap();
        let back = omml_reader::omath_to_latex(&math).unwrap();
        assert_eq!(back, expected, "{latex}");
        assert_eq!(inline(&back), inline(latex), "{latex}");
    }
}

#[test]
fn unknown_thuthesis_conditionals_are_still_unsupported() {
    let error = latex_math::parse(r"\ifthu@math@style@TeX x\else y\fi").unwrap_err();
    assert!(
        error.to_string().contains("unsupported math construct"),
        "{error}"
    );
}
