//! Native editor structures from the OfficeMath content model.
//! These are synthetic XML regressions, not application-save fixtures.

use tex2word_math::{omml, omml_reader};
use tex2word_ooxml::parse::fromstring;

fn read(body: &str) -> String {
    let xml = format!(
        r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">{body}</m:oMath>"#
    );
    omml_reader::omath_to_latex(&fromstring(xml.as_bytes()).unwrap()).unwrap()
}

#[test]
fn equation_array_retains_every_row_in_a_gathered_expression() {
    let latex = read(
        "<m:eqArr><m:eqArrPr/><m:e><m:r><m:t>a=b+c</m:t></m:r></m:e><m:e><m:r><m:t>d+e=f</m:t></m:r></m:e></m:eqArr>",
    );
    assert_eq!(latex, r"\begin{gathered} a=b+c \\ d+e=f \end{gathered}");
    assert!(omml::render_inline(&latex).is_ok(), "{latex}");
}

#[test]
fn equation_array_keeps_textual_alignment_points_and_nested_math() {
    let latex = read(
        "<m:eqArr><m:e><m:r><m:t>a&amp;=b</m:t></m:r></m:e><m:e><m:r><m:t>c&amp;=</m:t></m:r><m:f><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:r><m:t>d</m:t></m:r></m:den></m:f></m:e></m:eqArr>",
    );
    assert_eq!(
        latex,
        r"\begin{aligned} a & =b \\ c & =\frac{1}{d} \end{aligned}"
    );
    assert!(omml::render_inline(&latex).is_ok(), "{latex}");
}

#[test]
fn equation_array_keeps_alignment_properties_at_run_boundaries() {
    let latex = read(
        "<m:eqArr><m:e><m:r><m:t>a</m:t></m:r><m:r><m:rPr><m:aln/></m:rPr><m:t>=b</m:t></m:r></m:e><m:e><m:r><m:t>c</m:t></m:r><m:r><m:rPr><m:aln/></m:rPr><m:t>=d</m:t></m:r></m:e></m:eqArr>",
    );
    assert_eq!(latex, r"\begin{aligned} a & =b \\ c & =d \end{aligned}");
}

#[test]
fn bars_preserve_their_authored_position_and_are_convertible_again() {
    for (properties, expected) in [
        ("", r"\overline{x}"),
        (
            r#"<m:barPr><m:pos m:val="top"/></m:barPr>"#,
            r"\overline{x}",
        ),
        (
            r#"<m:barPr><m:pos m:val="bot"/></m:barPr>"#,
            r"\underline{x}",
        ),
    ] {
        let latex = read(&format!(
            "<m:bar>{properties}<m:e><m:r><m:t>x</m:t></m:r></m:e></m:bar>"
        ));
        assert_eq!(latex, expected);
        assert!(omml::render_inline(&latex).is_ok(), "{latex}");
    }
}

#[test]
fn grouping_boxes_are_distinct_from_visible_border_boxes() {
    assert_eq!(
        read("<m:box><m:e><m:r><m:t>a+b</m:t></m:r></m:e></m:box>"),
        "a+b"
    );
    let latex = read(
        r#"<m:box><m:boxPr><m:opEmu m:val="true"/></m:boxPr><m:e><m:r><m:t>==</m:t></m:r></m:e></m:box>"#,
    );
    assert_eq!(latex, r"\mathop{==}");
    assert!(omml::render_inline(&latex).is_ok(), "{latex}");
}

#[test]
fn new_native_containers_keep_enclosing_math_alphabets() {
    for (source, expected) in [
        (r"\mathbf{\mathop{x}}", r"\mathop{\mathbf{x}}"),
        (r"\mathbf{\underline{x}}", r"\underline{\mathbf{x}}"),
        (r"\mathcal{\mathop{x}}", r"\mathop{\mathcal{x}}"),
    ] {
        let native = omml::render_inline(source).unwrap();
        assert_eq!(omml_reader::omath_to_latex(&native).unwrap(), expected);
    }
}
