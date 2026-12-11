use tex2word_math::omml;
use tex2word_ooxml::xml::{tostring, ToString};

fn render(source: &str) -> String {
    let element = omml::render_inline(source).unwrap_or_else(|error| panic!("{source}: {error}"));
    tostring(
        &element,
        ToString {
            utf8: true,
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn revtex_relation_aliases_match_their_declared_canonical_relations() {
    // TeX Live 2026 revsymb4-2.sty, lines 69-70:
    // \DeclareRobustCommand\alt{\lesssim}
    // \DeclareRobustCommand\agt{\gtrsim}
    for (alias, canonical, glyph) in [("alt", "lesssim", "≲"), ("agt", "gtrsim", "≳")] {
        let aliased = render(&format!(r"a \{alias} b"));
        assert_eq!(aliased, render(&format!(r"a \{canonical} b")));
        assert!(aliased.contains(glyph));
    }
}

#[test]
fn revtex_open_one_is_an_editable_double_struck_one() {
    // revsymb4-2.sty, line 53 constructs an open one from overlapping 1s.
    // OMML represents the same numeral with its native double-struck style.
    let open_one = render(r"\openone");
    assert_eq!(open_one, render(r"\mathbb{1}"));
    assert!(open_one.contains(r#"<m:scr m:val="double-struck""#));
    assert!(open_one.contains(">1</m:t>"));
}
