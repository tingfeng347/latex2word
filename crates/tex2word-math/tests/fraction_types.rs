//! Fraction kinds are asserted independently at the native XML boundary.
//! A reader and writer that both add a bar must not pass by round trip alone.

use tex2word_math::{omml, omml_reader};
use tex2word_ooxml::{parse::fromstring, xml::Element};

const M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";

fn child<'a>(element: &'a Element, name: &str) -> Option<&'a Element> {
    element.find(&format!("{{{M}}}{name}"))
}

fn native(properties: &str) -> Element {
    fromstring(format!(r#"<m:oMath xmlns:m="{M}"><m:f><m:fPr>{properties}</m:fPr><m:num><m:r><m:t>n+1</m:t></m:r></m:num><m:den><m:r><m:t>k</m:t></m:r></m:den></m:f></m:oMath>"#).as_bytes()).unwrap()
}

fn find_fraction(element: &Element) -> Option<&Element> {
    if element.local == "f" && element.ns.as_deref() == Some(M) {
        Some(element)
    } else {
        element.children.iter().find_map(find_fraction)
    }
}

fn assert_no_bar(math: &Element, source: &str) {
    let fraction = find_fraction(math).unwrap_or_else(|| panic!("{source}: no native fraction"));
    let properties = child(fraction, "fPr").expect("fraction properties");
    let kind = child(properties, "type").expect("explicit fraction kind");
    assert_eq!(kind.get(&format!("{{{M}}}val")), Some("noBar"), "{source}");
}

#[test]
fn native_bar_defaults_remain_ordinary_fractions() {
    for properties in ["", "<m:type/>", r#"<m:type m:val="bar"/>"#] {
        assert_eq!(
            omml_reader::omath_to_latex(&native(properties)).unwrap(),
            r"\frac{n+1}{k}"
        );
    }
}

#[test]
fn native_no_bar_fraction_does_not_gain_a_fraction_rule() {
    let latex = omml_reader::omath_to_latex(&native(r#"<m:type m:val="noBar"/>"#)).unwrap();
    assert_eq!(latex, r"\genfrac{}{}{0pt}{}{n+1}{k}");
    assert_no_bar(&omml::render_inline(&latex).unwrap(), &latex);
}

#[test]
fn binomials_and_zero_rule_general_fractions_use_native_stacks() {
    for source in [
        r"\binom{n+1}{k}",
        r"\genfrac{}{}{0pt}{}{n+1}{k}",
        r"\genfrac{\{}{\}}{0pt}{}{n+1}{k}",
    ] {
        assert_no_bar(&omml::render_inline(source).unwrap(), source);
    }
}

#[test]
fn unrepresented_fraction_kinds_fail_instead_of_becoming_barred() {
    for kind in ["lin", "skw", "unknown"] {
        let error = omml_reader::omath_to_latex(&native(&format!(r#"<m:type m:val="{kind}"/>"#)))
            .unwrap_err();
        assert!(
            error.starts_with(omml_reader::UNSUPPORTED_ELEMENT_ERROR_PREFIX),
            "{error}"
        );
        assert!(error.contains(kind), "{error}");
    }
}

#[test]
fn zero_rule_dimensions_are_distinct_from_unsupported_nonzero_rules() {
    for rule in ["0", "0pt", "0.00pt", "+0.0em", "-0ex", "0mm"] {
        let source = format!(r"\genfrac{{}}{{}}{{{rule}}}{{}}{{n}}{{k}}");
        assert_no_bar(
            &omml::render_inline(&source).unwrap_or_else(|error| panic!("{source}: {error}")),
            &source,
        );
    }
    for rule in ["1pt", "0.001pt", "1em", "0foo", "1e-999pt"] {
        let source = format!(r"\genfrac{{}}{{}}{{{rule}}}{{}}{{n}}{{k}}");
        assert!(omml::render_inline(&source).is_err(), "{source}");
    }
    let source = r"\genfrac{}{}{}{}{n}{k}";
    let math = omml::render_inline(source).unwrap();
    let fraction = find_fraction(&math).unwrap();
    assert!(child(fraction, "fPr").is_none());
}

#[test]
fn stack_arguments_retain_nary_operands_and_symbol_alphabets() {
    let source = r"\symbfit{\genfrac{}{}{0pt}{}{\sum_i x}{y}}";
    let math = omml::render_inline(source).unwrap();
    assert_no_bar(&math, source);
    let fraction = find_fraction(&math).unwrap();
    let numerator = child(fraction, "num").unwrap();
    let sum = child(numerator, "nary").unwrap();
    for run in [
        child(child(sum, "e").unwrap(), "r").unwrap(),
        child(child(fraction, "den").unwrap(), "r").unwrap(),
    ] {
        let style = child(child(run, "rPr").unwrap(), "sty").unwrap();
        assert_eq!(style.get(&format!("{{{M}}}val")), Some("bi"));
    }
}
