use tex2word_math::{omml, omml_reader};
use tex2word_ooxml::{parse::fromstring, xml::Element};

const M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";

fn child<'a>(element: &'a Element, name: &str) -> Option<&'a Element> {
    element.find(&format!("{{{M}}}{name}"))
}

fn on(element: &Element, name: &str, default: bool) -> bool {
    child(element, name).map_or(default, |p| {
        !matches!(p.get(&format!("{{{M}}}val")), Some("0" | "false"))
    })
}

fn read(properties: &str) -> Result<String, String> {
    let math = fromstring(
        format!(r#"<m:oMath xmlns:m="{M}"><m:phant><m:phantPr>{properties}</m:phantPr><m:e><m:r><m:t>x</m:t></m:r></m:e></m:phant></m:oMath>"#).as_bytes(),
    ).unwrap();
    omml_reader::omath_to_latex(&math)
}

#[test]
fn source_math_boxes_preserve_visibility_and_independent_extents() {
    for (latex, show, ascent, descent, width) in [
        (r"\phantom{x}", false, false, false, false),
        (r"\hphantom{x}", false, true, true, false),
        (r"\vphantom{x}", false, false, false, true),
        (r"\smash{x}", true, true, true, false),
        (r"\smash[t]{x}", true, true, false, false),
        (r"\smash[b]{x}", true, false, true, false),
        (r"\smash[tb]{x}", true, true, true, false),
        (r"\mathord{x}", true, false, false, false),
    ] {
        let math = omml::render_inline(latex).unwrap_or_else(|e| panic!("{latex}: {e}"));
        let phantom = child(&math, "phant")
            .unwrap_or_else(|| panic!("{latex}: missing native extent object"));
        let pr = child(phantom, "phantPr").unwrap();
        assert_eq!(on(pr, "show", true), show, "{latex}: visibility");
        assert_eq!(on(pr, "zeroAsc", false), ascent, "{latex}: zero ascent");
        assert_eq!(on(pr, "zeroDesc", false), descent, "{latex}: zero descent");
        assert_eq!(on(pr, "zeroWid", false), width, "{latex}: zero width");
        assert!(child(phantom, "e").is_some());
    }
}

#[test]
fn visible_phantom_default_does_not_hide_formula_content() {
    for pr in [
        "",
        "<m:show/>",
        r#"<m:show m:val="1"/>"#,
        r#"<m:show m:val="true"/>"#,
    ] {
        assert_eq!(read(pr).unwrap(), r"\mathord{x}");
    }
}

#[test]
fn hidden_phantom_dimensions_read_back_without_growing_the_box() {
    for (pr, expected) in [
        ("", r"\phantom{x}"),
        ("<m:zeroAsc/>", r"\smash[t]{\phantom{x}}"),
        ("<m:zeroDesc/>", r"\smash[b]{\phantom{x}}"),
        ("<m:zeroAsc/><m:zeroDesc/>", r"\hphantom{x}"),
        ("<m:zeroWid/>", r"\vphantom{x}"),
        ("<m:zeroWid/><m:zeroAsc/>", r"\smash[t]{\vphantom{x}}"),
        ("<m:zeroWid/><m:zeroDesc/>", r"\smash[b]{\vphantom{x}}"),
        (
            "<m:zeroWid/><m:zeroAsc/><m:zeroDesc/>",
            r"\smash{\vphantom{x}}",
        ),
    ] {
        assert_eq!(
            read(&format!(r#"<m:show m:val="false"/>{pr}"#)).unwrap(),
            expected
        );
        let rendered = omml::render_inline(expected).unwrap();
        assert_eq!(omml_reader::omath_to_latex(&rendered).unwrap(), expected);
    }
}

#[test]
fn native_smash_keeps_visible_content_and_the_requested_dimension() {
    for (pr, expected) in [
        ("<m:zeroAsc/>", r"\smash[t]{x}"),
        ("<m:zeroDesc/>", r"\smash[b]{x}"),
        ("<m:zeroAsc/><m:zeroDesc/>", r"\smash{x}"),
    ] {
        assert_eq!(read(pr).unwrap(), expected);
    }
}

#[test]
fn false_extent_properties_are_not_applied() {
    assert_eq!(read(r#"<m:show m:val="false"/><m:zeroWid m:val="false"/><m:zeroAsc m:val="0"/><m:zeroDesc m:val="false"/><m:transp m:val="0"/>"#).unwrap(), r"\phantom{x}");
}

#[test]
fn unrepresented_phantom_layout_is_rejected_instead_of_silently_changed() {
    for (properties, property) in [("<m:transp/>", "transp"), ("<m:zeroWid/>", "zeroWid")] {
        let error = read(properties).unwrap_err();
        assert!(
            error.starts_with(omml_reader::UNSUPPORTED_ELEMENT_ERROR_PREFIX),
            "{error}"
        );
        assert!(error.contains(property), "{error}");
    }
}

#[test]
fn invalid_smash_options_are_not_discarded() {
    for latex in [r"\smash[z]{x}", r"\smash[bt]{x}", r"\smash[]{x}"] {
        assert!(omml::render_inline(latex).is_err(), "{latex}");
    }
}

#[test]
fn symbol_alphabets_and_nary_bodies_reach_the_extent_contents() {
    let math = omml::render_inline(r"\symbfit{\smash[t]{\sum_i x}}").unwrap();
    let phantom = child(&math, "phant").unwrap();
    let nary = child(child(phantom, "e").unwrap(), "nary").unwrap();
    for slot in ["sub", "e"] {
        let run = child(child(nary, slot).unwrap(), "r").unwrap();
        let style = child(child(run, "rPr").unwrap(), "sty").unwrap();
        assert_eq!(style.get(&format!("{{{M}}}val")), Some("bi"));
    }
}
