use tex2word_frontend::parser::parse_document;
use tex2word_ir::{crossref::inline_text, Block};

fn text(body: &str, package: &str) -> String {
    let source = format!(
        r"\documentclass{{article}}\usepackage{{{package}}}\begin{{document}}{body}\end{{document}}"
    );
    let (doc, _) = parse_document(&source, ".", None).unwrap();
    doc.blocks
        .iter()
        .filter_map(|block| match block {
            Block::Paragraph(p) => Some(inline_text(&p.inlines)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn literal_unit_products_and_braced_negative_powers_are_semantic() {
    assert_eq!(
        text(r"\si{kg.m.s^{-1}}", "siunitx"),
        "kg\u{2009}m\u{2009}s⁻¹"
    );
}

#[test]
fn literal_unit_powers_consume_the_complete_signed_integer() {
    assert_eq!(
        text(r"\si{m^{+12}.s^{-23}.kg^2}", "siunitx"),
        "m⁺¹²\u{2009}s⁻²³\u{2009}kg²"
    );
}

#[test]
fn unit_groups_and_known_command_units_compose_with_literal_syntax() {
    assert_eq!(
        text(r"\si{{kg}.{m}.\second^{-1}}", "siunitx"),
        "kg\u{2009}m\u{2009}s⁻¹"
    );
    assert_eq!(
        text(r"\si{\kilo\gram.\metre.\second^{-1}}", "siunitx"),
        "kg\u{2009}m\u{2009}s⁻¹"
    );
}

#[test]
fn existing_command_units_keep_their_meaning() {
    assert_eq!(
        text(r"\si{\kilo\gram\metre\per\second\squared}", "siunitx"),
        "kg\u{2009}m/s²"
    );
}

#[test]
fn unknown_powers_are_preserved_as_complete_source() {
    for body in [r"\si{m^{x+1}}", r"\si{m^{2.5}}", r"\si{m^{2\alpha}}"] {
        let expected = body
            .strip_prefix(r"\si{")
            .unwrap()
            .strip_suffix('}')
            .unwrap();
        assert_eq!(text(body, "siunitx"), expected, "{body}");
    }
}

#[test]
fn free_text_decimal_and_abbreviation_dots_are_unchanged() {
    for body in [
        r"\unit{1.5}",
        r"\unit{v1.2}",
        r"\unit{abbr.}",
        r"\unit{a.b}",
    ] {
        let expected = body
            .strip_prefix(r"\unit{")
            .unwrap()
            .strip_suffix('}')
            .unwrap();
        assert_eq!(text(body, "units"), expected, "{body}");
    }
    assert_eq!(
        text("Version 1.2 and abbr.", "siunitx"),
        "Version 1.2 and abbr."
    );
}

#[test]
fn units_package_free_text_dots_do_not_become_multiplication() {
    assert_eq!(text(r"\unit{m.s}", "units"), "m.s");
    assert_eq!(text(r"\si{m.s}", "siunitx"), "m\u{2009}s");
}

#[test]
fn units_package_free_text_caret_does_not_become_superscript() {
    assert_eq!(text(r"\unit{s^2}", "units"), "s^2");
    assert_eq!(text(r"\unit{s^2}", "siunitx"), "s²");
}

#[test]
fn only_a_single_unbraced_digit_with_a_token_boundary_is_supported() {
    assert_eq!(text(r"\si{m^2.s^3}", "siunitx"), "m²\u{2009}s³");
    for units in ["m^23", "m^+12", "m^-1", "m^2s"] {
        assert_eq!(text(&format!(r"\si{{{units}}}"), "siunitx"), units);
    }
}

#[test]
fn internal_literal_whitespace_does_not_create_a_new_unit_product() {
    assert_eq!(text(r"\si{m s.kg}", "siunitx"), "m s.kg");
}

#[test]
fn opaque_group_content_is_not_flattened_into_unit_syntax() {
    assert_eq!(text(r"\si{{m.s}.kg}", "siunitx"), "m.s.kg");
}

#[test]
fn adjacent_literal_groups_do_not_create_new_unit_products() {
    assert_eq!(text(r"\si{m{s}.kg}", "siunitx"), "ms.kg");
    assert_eq!(text(r"\si{{m}{s}.kg}", "siunitx"), "ms.kg");
}

#[test]
fn literal_and_command_adjacency_does_not_guess_a_new_product() {
    assert_eq!(text(r"\si{m\second.kg}", "siunitx"), "m\u{2009}s.kg");
    assert_eq!(text(r"\si{{\metre}\second.kg}", "siunitx"), "m\u{2009}s.kg");
}
