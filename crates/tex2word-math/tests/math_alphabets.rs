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
fn sans_and_typewriter_alphabets_keep_their_native_script() {
    for (command, script) in [("mathsf", "sans-serif"), ("mathtt", "monospace")] {
        let source = format!(r"\{command}{{X}}");
        let native = omml::render_inline(&source).unwrap();
        let rendered = xml(&native);
        assert!(
            rendered.contains(&format!(r#"<m:scr m:val="{script}""#)),
            "{source}: {rendered}"
        );
        assert!(rendered.contains(r#"<m:sty m:val="p""#), "{rendered}");
        assert!(!rendered.contains("<m:nor"), "{rendered}");
        assert_eq!(omml_reader::omath_to_latex(&native).unwrap(), source);
    }
}

#[test]
fn sans_and_typewriter_alphabets_reach_structured_math_without_styling_operators() {
    for (command, script) in [("mathsf", "sans-serif"), ("mathtt", "monospace")] {
        let source = format!(r"\{command}{{x_1+\frac{{A}}{{B}}+\underline{{C}}+\sin y}}");
        let native = omml::render_inline(&source).unwrap();
        let rendered = xml(&native);
        assert_eq!(
            rendered
                .matches(&format!(r#"<m:scr m:val="{script}""#))
                .count(),
            6,
            "{source}: {rendered}"
        );
        let latex = omml_reader::omath_to_latex(&native).unwrap();
        for symbol in ["x", "1", "A", "B", "C", "y"] {
            assert!(
                latex.contains(&format!(r"\{command}{{{symbol}}}")),
                "{latex}"
            );
        }
        assert!(latex.contains(r"\sin "), "{latex}");
        assert_eq!(xml(&omml::render_inline(&latex).unwrap()), rendered);
    }
}

#[test]
fn outer_math_alphabets_preserve_explicit_inner_alphabets() {
    for command in ["mathsf", "mathtt"] {
        let source = format!(r"\{command}{{\mathbb{{R}}+\symbfit{{x}}+\text{{units}}}}");
        let native = omml::render_inline(&source).unwrap();
        assert_eq!(
            xml(&native),
            xml(&omml::render_inline(r"\mathbb{R}+\symbfit{x}+\text{units}").unwrap())
        );
    }
}
