//! Native limit-function regressions from thuthesis-example/data/chap03.tex.

use tex2word_ir::ConversionReport;
use tex2word_math::cascade::{MathCascade, MathResult};
use tex2word_math::latex_math::{MNode, Nary};
use tex2word_math::{omml, omml_reader};
use tex2word_ooxml::xml::{tostring, Element, ToString};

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
fn limit_function_name_is_native_text_with_a_lower_limit() {
    // A multi-letter function is not a single n-ary operator glyph: WPS
    // displays only the first letter of m:chr m:val="lim".
    let math = omml::render_inline(r"\lim_{n \to \infty}").unwrap();
    let actual = xml(&math);
    assert!(actual.contains("<m:limLow>"), "{actual}");
    assert!(actual.contains(">lim<"), "{actual}");
    assert!(!actual.contains("<m:nary>"), "{actual}");
    let latex = omml_reader::omath_to_latex(&math).unwrap();
    assert!(latex.contains(r"\lim"), "{latex}");
    assert_eq!(xml(&omml::render_inline(&latex).unwrap()), actual);
}

#[test]
fn bare_and_side_script_limits_keep_the_complete_function_name() {
    let bare = xml(&omml::render_inline(r"\lim").unwrap());
    assert!(bare.contains(">lim<"), "{bare}");
    assert!(!bare.contains("<m:nary>"), "{bare}");
    let beside = xml(&omml::render_inline(r"\lim\nolimits_{x \to 0} f(x)").unwrap());
    assert!(beside.contains("<m:sSub>"), "{beside}");
    assert!(beside.contains(">lim<"), "{beside}");
    assert!(!beside.contains("<m:limLow>"), "{beside}");
}

#[test]
fn historical_multi_character_nary_limit_still_reads_as_limit() {
    // Earlier versions emitted this invalid n-ary glyph. Continue reading
    // those documents as lim after removing it from the valid glyph table.
    let legacy = MNode::Nary(Nary {
        op: "lim".into(),
        body: None,
        sub: None,
        sup: None,
        limloc: "undOvr".into(),
    });
    assert_eq!(omml_reader::ast_to_latex(&legacy), r"\lim ");
}

#[test]
fn thuthesis_constant_limit_survives_native_display_cascade() {
    let latex = r"\uppi = 3.14\dots; \quad \symup{i}^2 = -1; \quad \symup{e} = \lim_{n \to \infty} \left( 1 + \frac{1}{n} \right)^n.";
    let mut cascade = MathCascade::default();
    let mut report = ConversionReport::default();
    for collapse in [false, true] {
        let MathResult::Omml(lines) = cascade.block(latex, collapse, &mut report) else {
            panic!("constant limit must remain native editable math");
        };
        let actual = lines.iter().map(xml).collect::<String>();
        assert!(actual.contains("<m:limLow>"), "{actual}");
        assert!(actual.contains(">lim<"), "{actual}");
        assert!(!actual.contains("<m:nary>"), "{actual}");
        assert!(
            actual.contains("<m:f>") && actual.contains("<m:sSup>"),
            "{actual}"
        );
    }
    assert_eq!(report.math_raw, 0);
}
