use tex2word_math::{omml, omml_reader};
use tex2word_ooxml::{parse::fromstring, xml::Element};

const M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";

fn child<'a>(element: &'a Element, name: &str) -> &'a Element {
    element.find(&format!("{{{M}}}{name}")).unwrap()
}

fn text(element: &Element) -> String {
    element.text.clone().unwrap_or_default()
        + &element.children.iter().map(text).collect::<String>()
}

fn native(body: &str) -> Element {
    fromstring(format!(r#"<m:oMath xmlns:m="{M}">{body}</m:oMath>"#).as_bytes()).unwrap()
}

#[test]
fn prescript_arguments_reach_the_correct_native_slots() {
    // mathtools: \prescript{superscript}{subscript}{base}. A round trip
    // alone cannot catch a parser and reader that both swap these slots.
    let math = omml::render_inline(r"\prescript{14}{6}{C}").unwrap();
    let scripts = child(&math, "sPre");
    assert_eq!(text(child(scripts, "sup")), "14");
    assert_eq!(text(child(scripts, "sub")), "6");
    assert_eq!(text(child(scripts, "e")), "C");
}

#[test]
fn native_prescripts_serialize_superscript_before_subscript() {
    let math = native(
        "<m:sPre><m:sub><m:r><m:t>6</m:t></m:r></m:sub><m:sup><m:r><m:t>14</m:t></m:r></m:sup><m:e><m:r><m:t>C</m:t></m:r></m:e></m:sPre>",
    );
    assert_eq!(
        omml_reader::omath_to_latex(&math).unwrap(),
        r"\prescript{14}{6}{C}"
    );
}

#[test]
fn single_native_prescripts_keep_their_side() {
    for (slot, expected) in [
        ("sub", r"\prescript{}{6}{C}"),
        ("sup", r"\prescript{6}{}{C}"),
    ] {
        let math = native(&format!(
            "<m:sPre><m:{slot}><m:r><m:t>6</m:t></m:r></m:{slot}><m:e><m:r><m:t>C</m:t></m:r></m:e></m:sPre>",
        ));
        assert_eq!(omml_reader::omath_to_latex(&math).unwrap(), expected);
    }
}
