//! An active LaTeX tilde is a tie (latex.ltx, \nobreakspace), not an operator.
use tex2word_math::{omml, omml_reader};
use tex2word_ooxml::{parse::fromstring, xml::qn};

#[test]
fn revtex_scattering_equation_keeps_each_tie_without_printing_tildes() {
    // REVTeX apssamp.tex, lines 328–329. The same spacing occurs in a tagged equation.
    let source = r"g^+g^+ \rightarrow g^+g^+g^+g^+ \dots ~,~~q^+q^+\rightarrow
q^+g^+g^+ \dots ~.";
    let lines = omml::render_block_lines(source, false).unwrap();
    assert_eq!(lines.len(), 1);
    assert_eq!(
        lines[0].itertext(),
        "g+g+→g+g+g+g+…\u{a0},\u{a0}\u{a0}q+q+→q+g+g+…\u{a0}."
    );
}

#[test]
fn inline_tie_is_nonbreaking_space() {
    let math = omml::render_inline("x~y").unwrap();
    assert_eq!(math.itertext(), "x\u{a0}y");
}

#[test]
fn ties_survive_readback_at_boundaries_and_in_merged_text_runs() {
    for source in ["~x~~y~", r"\text{Eq.~1}", r"\frac{a~b}{c}"] {
        let math = omml::render_inline(source).unwrap();
        assert!(math.itertext().contains('\u{a0}'), "{source}");
        let read = omml_reader::omath_to_latex(&math).unwrap();
        assert_eq!(read, source);
        assert_eq!(omml::render_inline(&read).unwrap(), math);
    }
    assert_eq!(
        omml::render_inline(r"x\nobreakspace y").unwrap(),
        omml::render_inline("x~y").unwrap()
    );
}

#[test]
fn ordinary_spaces_relations_and_accents_remain_distinct() {
    let math = omml::render_inline(r"x \sim \tilde{y}\,z").unwrap();
    assert_eq!(math.itertext(), "x∼y\u{2009}z");
    assert_eq!(math.iter(Some(&qn("m:acc"))).len(), 1);
    assert_eq!(
        omml::render_inline(r"\text{a b}").unwrap().itertext(),
        "a b"
    );
}

#[test]
fn a_visible_tilde_edited_in_word_does_not_turn_into_a_tie() {
    let math = fromstring(br#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x~y&#160;z</m:t></m:r></m:oMath>"#).unwrap();
    let read = omml_reader::omath_to_latex(&math).unwrap();
    assert_eq!(read, r"x\text{\textasciitilde}y~z");
    assert_eq!(omml::render_inline(&read).unwrap().itertext(), "x~y\u{a0}z");
}
