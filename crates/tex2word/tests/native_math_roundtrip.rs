use tex2word::{convert_source, roundtrip, ConvertOptions};
use tex2word_ooxml::{
    parse::fromstring,
    xml::{el, qn, serialize, Element},
    zip::{self, Archive},
};

fn edit_math(source: &str, before: &str, after: &str) -> Vec<u8> {
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let members: Vec<_> = archive
        .names()
        .iter()
        .map(|name| {
            let bytes = archive.read(name).unwrap();
            let bytes = if *name == "word/document.xml" {
                let xml = String::from_utf8(bytes).unwrap();
                assert_eq!(
                    xml.matches(before).count(),
                    1,
                    "edit must bind one real OMML token: {xml}"
                );
                xml.replacen(before, after, 1).into_bytes()
            } else {
                bytes
            };
            (name.to_string(), bytes)
        })
        .collect();
    zip::write(&members)
}

fn replace_native_math(source: &str, body: &str, keep_manifest: bool) -> Vec<u8> {
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let members: Vec<_> = archive
        .names()
        .iter()
        .filter(|name| keep_manifest || **name != "word/tex2word/manifest.json")
        .map(|name| {
            let bytes = archive.read(name).unwrap();
            let bytes = if *name == "word/document.xml" {
                let xml = String::from_utf8(bytes).unwrap();
                assert_eq!(xml.matches("<m:oMath>").count(), 1);
                let start = xml.find("<m:oMath>").unwrap() + "<m:oMath>".len();
                let end = xml.find("</m:oMath>").unwrap();
                format!("{}{}{}", &xml[..start], body, &xml[end..]).into_bytes()
            } else {
                bytes
            };
            (name.to_string(), bytes)
        })
        .collect();
    zip::write(&members)
}

#[test]
fn legacy_limit_objects_do_not_rewrite_unedited_source_math() {
    let source = r"\documentclass{article}\begin{document}\[\lim_{h \to 0} h\]\end{document}";
    let original = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let expected = roundtrip::to_latex(&original.docx, true).unwrap();
    // Older converter versions encoded a function name as an n-ary glyph.
    // A newer writer's corrected shape must not turn that into a source edit.
    let legacy = replace_native_math(
        source,
        r#"<m:nary><m:naryPr><m:chr m:val="lim"/><m:limLoc m:val="undOvr"/></m:naryPr><m:sub><m:r><m:t>h→0</m:t></m:r></m:sub><m:sup/><m:e><m:r><m:t>h</m:t></m:r></m:e></m:nary>"#,
        true,
    );
    assert_eq!(roundtrip::to_latex(&legacy, true).unwrap(), expected);
}

#[test]
fn edits_to_legacy_limit_objects_are_still_recovered() {
    let legacy = replace_native_math(
        r"\documentclass{article}\begin{document}\[\lim_{h \to 0} h\]\end{document}",
        r#"<m:nary><m:naryPr><m:chr m:val="lim"/><m:limLoc m:val="undOvr"/></m:naryPr><m:sub><m:r><m:t>h→0</m:t></m:r></m:sub><m:sup/><m:e><m:r><m:t>k</m:t></m:r></m:e></m:nary>"#,
        true,
    );
    let latex = roundtrip::to_latex(&legacy, true).unwrap().unwrap();
    assert!(latex.contains("}k"), "{latex}");
    assert!(!latex.contains(r"\lim_{h \to 0} h"), "{latex}");
}

#[test]
fn unsupported_native_math_fails_instead_of_disappearing_or_reviving_old_content() {
    for formula in [
        "$x+1$",
        r"\[x+1\]",
        r"\begin{equation}\label{eq:unknown}x+1\end{equation}",
    ] {
        let source = format!(
            r"\documentclass{{article}}\begin{{document}}Left {formula} right.\end{{document}}"
        );
        for keep_manifest in [true, false] {
            let edited = replace_native_math(
                &source,
                "<m:unknownContent><m:r><m:t>new</m:t></m:r></m:unknownContent>",
                keep_manifest,
            );
            let error = roundtrip::to_latex(&edited, true).unwrap_err();
            assert!(
                error.0.contains("unsupported native math element")
                    && error.0.contains("unknownContent"),
                "{error}"
            );
        }
    }
}

#[test]
fn native_arrays_bars_and_operator_boxes_survive_structural_readback() {
    for (body, expected) in [
        (
            "<m:eqArr><m:e><m:r><m:t>y=9</m:t></m:r></m:e><m:e><m:r><m:t>z=8</m:t></m:r></m:e></m:eqArr>",
            r"\begin{gathered} y=9 \\ z=8 \end{gathered}",
        ),
        (
            r#"<m:bar><m:barPr><m:pos m:val="bot"/></m:barPr><m:e><m:r><m:t>y+9</m:t></m:r></m:e></m:bar>"#,
            r"\underline{y+9}",
        ),
        (
            r#"<m:box><m:boxPr><m:opEmu/></m:boxPr><m:e><m:r><m:t>==</m:t></m:r></m:e></m:box>"#,
            r"\mathop{==}",
        ),
    ] {
        for keep_manifest in [true, false] {
            let edited = replace_native_math(
                r"\documentclass{article}\begin{document}Before.\begin{equation}\label{eq:containers}x+1\end{equation}After.\end{document}",
                body,
                keep_manifest,
            );
            let latex = roundtrip::to_latex(&edited, true).unwrap().unwrap();
            for content in [expected, "Before.", "After.", r"\label{eq:containers}"] {
                assert!(latex.contains(content), "lost {content}: {latex}");
            }
            assert!(!latex.contains("x+1"), "revived old math: {latex}");
        }
    }
}

#[test]
fn edited_native_prescripts_keep_isotope_numbers_and_compile_dependencies() {
    for keep_manifest in [true, false] {
        let edited = replace_native_math(
            r"\documentclass{article}\begin{document}Before $x+1$ after.\end{document}",
            "<m:sPre><m:sub><m:r><m:t>6</m:t></m:r></m:sub><m:sup><m:r><m:t>14</m:t></m:r></m:sup><m:e><m:r><m:t>C</m:t></m:r></m:e></m:sPre>",
            keep_manifest,
        );
        let latex = roundtrip::to_latex(&edited, true).unwrap().unwrap();
        for expected in [
            r"\prescript{14}{6}{C}",
            r"\usepackage{mathtools}",
            "Before",
            "after.",
        ] {
            assert!(latex.contains(expected), "lost {expected}: {latex}");
        }
        assert!(!latex.contains("x+1"), "revived stale source: {latex}");
    }
}

#[test]
fn edited_native_stacks_keep_their_content_and_rule_in_both_readback_paths() {
    for keep_manifest in [true, false] {
        let edited = replace_native_math(
            r"\documentclass{article}\begin{document}Before $x+1$ after.\end{document}",
            r#"<m:f><m:fPr><m:type m:val="noBar"/></m:fPr><m:num><m:r><m:t>n+9</m:t></m:r></m:num><m:den><m:r><m:t>k+8</m:t></m:r></m:den></m:f>"#,
            keep_manifest,
        );
        let latex = roundtrip::to_latex(&edited, true).unwrap().unwrap();
        for expected in [
            r"\genfrac{}{}{0pt}{}{n+9}{k+8}",
            r"\usepackage{amsmath}",
            "Before",
            "after.",
        ] {
            assert!(latex.contains(expected), "lost {expected}: {latex}");
        }
        assert!(!latex.contains("x+1"), "revived stale source: {latex}");
        let converted = convert_source(&latex, ".", &ConvertOptions::default()).unwrap();
        let archive = Archive::new(&converted.docx).unwrap();
        let xml = String::from_utf8(archive.read("word/document.xml").unwrap()).unwrap();
        assert!(xml.contains(r#"<m:type m:val="noBar"/>"#), "{xml}");
        assert_eq!(converted.report.math_omml, 1);
    }
}

#[test]
fn unrepresented_native_fraction_types_cannot_revive_manifest_math() {
    for kind in ["lin", "skw", "invalid"] {
        for keep_manifest in [true, false] {
            let edited = replace_native_math(
                r"\documentclass{article}\begin{document}$x+1$\end{document}",
                &format!(
                    r#"<m:f><m:fPr><m:type m:val="{kind}"/></m:fPr><m:num><m:r><m:t>9</m:t></m:r></m:num><m:den><m:r><m:t>8</m:t></m:r></m:den></m:f>"#
                ),
                keep_manifest,
            );
            let error = roundtrip::to_latex(&edited, true).unwrap_err();
            assert!(
                error.0.contains("unsupported native math element"),
                "{error}"
            );
            assert!(error.0.contains(kind), "{error}");
        }
    }
}

#[test]
fn native_phantom_visibility_and_extent_edits_survive_manifest_reconciliation() {
    for (properties, expected) in [
        ("", r"\mathord{y+9}"),
        ("<m:zeroAsc/>", r"\smash[t]{y+9}"),
        ("<m:zeroDesc/>", r"\smash[b]{y+9}"),
        (
            r#"<m:show m:val="false"/><m:zeroAsc/><m:zeroDesc/>"#,
            r"\hphantom{y+9}",
        ),
        (r#"<m:show m:val="0"/><m:zeroWid/>"#, r"\vphantom{y+9}"),
    ] {
        let body = format!("<m:phant><m:phantPr>{properties}</m:phantPr><m:e><m:r><m:t>y+9</m:t></m:r></m:e></m:phant>");
        for keep_manifest in [true, false] {
            let edited = replace_native_math(
                r"\documentclass{article}\begin{document}Before.\[\phantom{x+1}\]After.\end{document}",
                &body,
                keep_manifest,
            );
            let latex = roundtrip::to_latex(&edited, true).unwrap().unwrap();
            for content in [expected, "Before.", "After."] {
                assert!(latex.contains(content), "lost {content}: {latex}");
            }
            assert!(!latex.contains("x+1"), "revived stale math: {latex}");
        }
    }
}

#[test]
fn unsupported_phantom_layout_cannot_revive_manifest_math() {
    for properties in ["<m:transp/>", "<m:zeroWid/>"] {
        let body = format!("<m:phant><m:phantPr>{properties}</m:phantPr><m:e><m:r><m:t>y+9</m:t></m:r></m:e></m:phant>");
        for keep_manifest in [true, false] {
            let edited = replace_native_math(
                r"\documentclass{article}\begin{document}$x+1$\end{document}",
                &body,
                keep_manifest,
            );
            let error = roundtrip::to_latex(&edited, true).unwrap_err();
            assert!(
                error.0.contains("unsupported native math element"),
                "{error}"
            );
            assert!(error.0.contains("phant"), "{error}");
        }
    }
}

#[test]
fn dimension_restricted_math_boxes_use_native_objects_without_fallback() {
    let source = r"\documentclass{article}\usepackage{amsmath}\begin{document}$\hphantom{x}$ $\vphantom{y}$ $\smash[t]{z}$ $\smash[b]{w}$\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    assert_eq!(converted.report.math_omml, 4);
    assert_eq!(converted.report.math_raw, 0);
    assert_eq!(converted.report.math_image, 0);
    assert!(
        converted.report.warnings().is_empty(),
        "{:?}",
        converted.report.warnings()
    );
    assert!(tex2word_validate::validate_docx(&converted.docx)
        .unwrap()
        .is_empty());
    let archive = Archive::new(&converted.docx).unwrap();
    let members = archive
        .names()
        .iter()
        .filter(|name| **name != "word/tex2word/manifest.json")
        .map(|name| (name.to_string(), archive.read(name).unwrap()))
        .collect::<Vec<_>>();
    let latex = roundtrip::to_latex(&zip::write(&members), true)
        .unwrap()
        .unwrap();
    for expected in [
        r"\hphantom{x}",
        r"\vphantom{y}",
        r"\smash[t]{z}",
        r"\smash[b]{w}",
    ] {
        assert!(latex.contains(expected), "lost {expected}: {latex}");
    }
}

#[test]
fn inline_native_math_edit_is_not_revived_from_the_manifest() {
    let edited = edit_math(
        r"\documentclass{article}\begin{document}Left $x+1$ right.\end{document}",
        ">1</m:t>",
        ">7</m:t>",
    );
    let latex = roundtrip::to_latex(&edited, true).unwrap().unwrap();
    assert!(latex.contains("x+7"), "native OMML edit was lost: {latex}");
    assert!(!latex.contains("x+1"), "old math revived: {latex}");
    assert!(roundtrip::to_latex(&edited, false)
        .unwrap()
        .unwrap()
        .contains("x+1"));
}

#[test]
fn native_function_edits_survive_with_and_without_the_manifest() {
    // A standards-shaped OOXML edit exercises the structural reader and the
    // manifest reconciliation path. It is not evidence of a GUI save.
    let source = r"\documentclass{article}\begin{document}Left $x+1$ right.\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    for keep_manifest in [true, false] {
        let members: Vec<_> = archive
            .names()
            .iter()
            .filter(|name| keep_manifest || **name != "word/tex2word/manifest.json")
            .map(|name| {
                let bytes = archive.read(name).unwrap();
                let bytes = if *name == "word/document.xml" {
                    let xml = String::from_utf8(bytes).unwrap();
                    assert_eq!(xml.matches("<m:oMath>").count(), 1);
                    let start = xml.find("<m:oMath>").unwrap() + "<m:oMath>".len();
                    let end = xml.find("</m:oMath>").unwrap();
                    let function = r#"<m:func><m:funcPr/><m:fName><m:r><m:rPr><m:nor/></m:rPr><m:t>sin</m:t></m:r></m:fName><m:e><m:r><m:t>x+7</m:t></m:r></m:e></m:func>"#;
                    format!("{}{}{}", &xml[..start], function, &xml[end..]).into_bytes()
                } else {
                    bytes
                };
                (name.to_string(), bytes)
            })
            .collect();
        let edited = zip::write(&members);
        let latex = roundtrip::to_latex(&edited, true).unwrap().unwrap();
        for expected in [r"\sin x+7", "Left", "right."] {
            assert!(latex.contains(expected), "lost {expected}: {latex}");
        }
        assert!(!latex.contains("x+1"), "stale math revived: {latex}");
    }
}

#[test]
fn editor_explicit_roman_default_does_not_change_math_spelling() {
    let edited = edit_math(
        r"\documentclass{article}\begin{document}Left $\symup{x}$ right.\end{document}",
        r#"<m:sty m:val="p"/>"#,
        r#"<m:scr m:val="roman"/><m:sty m:val="p"/>"#,
    );
    assert_eq!(
        roundtrip::to_latex(&edited, true).unwrap(),
        roundtrip::to_latex(&edited, false).unwrap(),
        "explicit default style is not a native formula edit"
    );
}

#[test]
fn native_normal_text_and_root_visibility_edits_are_applied() {
    for (source, before, after, expected, stale) in [
        (
            r"\documentclass{article}\begin{document}Left $\mathrm{ab}$ right.\end{document}",
            "<m:nor/>",
            r#"<m:nor m:val="false"/>"#,
            "$ab$",
            r"\mathrm{ab}",
        ),
        (
            r"\documentclass{article}\begin{document}Left $\sqrt[3]{x}$ right.\end{document}",
            "<m:rad>",
            r#"<m:rad><m:radPr><m:degHide m:val="true"/></m:radPr>"#,
            r"\sqrt{x}",
            r"\sqrt[3]{x}",
        ),
    ] {
        let edited = edit_math(source, before, after);
        let latex = roundtrip::to_latex(&edited, true).unwrap().unwrap();
        assert!(latex.contains(expected), "lost {expected}: {latex}");
        assert!(!latex.contains(stale), "revived {stale}: {latex}");
    }
}

#[test]
fn every_active_formula_fragment_in_a_display_is_recovered() {
    for equation in [
        r"\[y=2\]",
        r"\begin{equation}\label{eq:fragments}y=2\end{equation}",
    ] {
        let source = format!(
            r"\documentclass{{article}}\begin{{document}}Before.{equation}After.\end{{document}}"
        );
        let converted = convert_source(&source, ".", &ConvertOptions::default()).unwrap();
        let archive = Archive::new(&converted.docx).unwrap();
        let members: Vec<_> = archive
            .names()
            .iter()
            .map(|name| {
                let bytes = archive.read(name).unwrap();
                let bytes = if *name == "word/document.xml" {
                    let xml = String::from_utf8(bytes).unwrap();
                    assert_eq!(xml.matches("<m:oMath>").count(), 1);
                    let start = xml.find("<m:oMath>").unwrap() + "<m:oMath>".len();
                    let end = xml.find("</m:oMath>").unwrap();
                    let fragments = r#"<m:r><m:t>y=9</m:t></m:r></m:oMath><w:del w:id="900"><m:oMath><m:r><m:t>STALE</m:t></m:r></m:oMath></w:del><w:ins w:id="901"><m:oMath><m:r><m:t>+z=8</m:t></m:r></m:oMath></w:ins><m:oMath><m:r><m:t>+t=7</m:t></m:r>"#;
                    format!("{}{}{}", &xml[..start], fragments, &xml[end..]).into_bytes()
                } else {
                    bytes
                };
                (name.to_string(), bytes)
            })
            .collect();
        let edited = zip::write(&members);
        let latex = roundtrip::to_latex(&edited, true).unwrap().unwrap();
        for expected in ["y=9", "+z=8", "+t=7", "Before.", "After."] {
            assert!(latex.contains(expected), "lost {expected}: {latex}");
        }
        for stale in ["y=2", "STALE"] {
            assert!(!latex.contains(stale), "revived {stale}: {latex}");
        }
        if equation.contains("label") {
            assert!(latex.contains(r"\label{eq:fragments}"), "{latex}");
        }
    }
}

#[test]
fn display_native_math_edit_preserves_source_numbering_and_label() {
    let edited = edit_math(
        r"\documentclass{article}\begin{document}Before.\begin{equation}\label{eq:owned}y=2\end{equation}After.\end{document}",
        ">2</m:t>",
        ">9</m:t>",
    );
    let latex = roundtrip::to_latex(&edited, true).unwrap().unwrap();
    assert!(
        latex.contains("y=9"),
        "display OMML edit was lost: {latex}; recovered={:?}; original={:?}",
        tex2word_frontend::docx_reader::read_docx(&edited, None),
        roundtrip::recover_ir(&edited)
    );
    assert!(
        latex.contains(r"\begin{equation}") && latex.contains(r"\label{eq:owned}"),
        "source ownership lost: {latex}"
    );
    assert!(!latex.contains("y=2"), "old math revived: {latex}");
}

#[test]
fn native_math_edit_inside_styling_is_kept_beside_an_opaque_reference() {
    let edited = edit_math(
        r"\documentclass{article}\begin{document}\section{Anchor}\label{sec:a}See \ref{sec:a}: \textbf{$z+3$}.\end{document}",
        ">3</m:t>",
        ">8</m:t>",
    );
    let latex = roundtrip::to_latex(&edited, true).unwrap().unwrap();
    assert!(latex.contains("z+8"), "styled OMML edit was lost: {latex}");
    assert!(
        latex.contains(r"\ref{sec:a}"),
        "source reference lost: {latex}"
    );
}

#[test]
fn unchanged_lossy_math_readback_keeps_source_spelling() {
    let source = r"\documentclass{article}\begin{document}Left $\bigl(\frac{1}{2}\bigr)$ right.\[\boxed{a=b}\]\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    assert_eq!(
        roundtrip::to_latex(&converted.docx, true).unwrap(),
        roundtrip::to_latex(&converted.docx, false).unwrap()
    );
}

#[test]
fn variable_case_changes_and_text_spaces_are_real_native_edits() {
    for (source, before, after, expected) in [
        (
            r"\documentclass{article}\begin{document}Left $x$ right.\end{document}",
            ">x</m:t>",
            ">X</m:t>",
            "$X$",
        ),
        (
            r"\documentclass{article}\begin{document}Left $\text{A B}$ right.\end{document}",
            ">A B</m:t>",
            ">A  B</m:t>",
            r"\text{A  B}",
        ),
    ] {
        let edited = edit_math(source, before, after);
        let latex = roundtrip::to_latex(&edited, true).unwrap().unwrap();
        assert!(
            latex.contains(expected),
            "meaningful OMML token edit lost: {latex}"
        );
    }
}

#[test]
fn simultaneous_prose_and_one_of_multiple_formula_edits_keep_all_current_content() {
    let edited = edit_math(
        r"\documentclass{article}\begin{document}Left $a+1$ middle $b+2$ right.\end{document}",
        ">2</m:t>",
        ">6</m:t>",
    );
    let archive = Archive::new(&edited).unwrap();
    let members: Vec<_> = archive
        .names()
        .iter()
        .map(|name| {
            let bytes = archive.read(name).unwrap();
            (
                name.to_string(),
                if *name == "word/document.xml" {
                    String::from_utf8(bytes)
                        .unwrap()
                        .replace("Left ", "Updated ")
                        .into_bytes()
                } else {
                    bytes
                },
            )
        })
        .collect();
    let latex = roundtrip::to_latex(&zip::write(&members), true)
        .unwrap()
        .unwrap();
    assert!(
        latex.contains("Updated $a+1$ middle $b+6$ right."),
        "combined edits lost: {latex}"
    );
}

#[test]
fn inserted_and_deleted_native_formulas_fail_explicitly() {
    let source = r"\documentclass{article}\begin{document}Before $x+1$ after.\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    for insert in [false, true] {
        let members: Vec<_> = archive
            .names()
            .iter()
            .map(|name| {
                let bytes = archive.read(name).unwrap();
                let bytes = if *name == "word/document.xml" {
                    let xml = String::from_utf8(bytes).unwrap();
                    let begin = xml.find("<m:oMath>").unwrap();
                    let end = begin + xml[begin..].find("</m:oMath>").unwrap() + "</m:oMath>".len();
                    if insert {
                        format!("{}{}{}", &xml[..end], &xml[begin..end], &xml[end..])
                    } else {
                        format!("{}{}", &xml[..begin], &xml[end..])
                    }
                    .into_bytes()
                } else {
                    bytes
                };
                (name.to_string(), bytes)
            })
            .collect();
        let error = roundtrip::to_latex(&zip::write(&members), true).unwrap_err();
        assert!(
            error.0.contains("native inline math count changed"),
            "{error}"
        );
    }
}

#[test]
fn unchanged_float_caption_math_uses_the_actual_native_inventory() {
    for source in [
        r"\documentclass{article}\begin{document}Body $b+1$.\begin{figure}\fbox{Body}\caption{Figure $x^2$}\label{fig:owned}\end{figure}\[y=2\]\end{document}",
        r"\documentclass{article}\begin{document}Body $b+1$.\begin{margintable}\caption{Values $n^2$}\label{tab:owned}\begin{tabular}{c}A\\\end{tabular}\end{margintable}\[y=2\]\end{document}",
    ] {
        let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
        let archive = Archive::new(&converted.docx).unwrap();
        let root = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
        assert_eq!(root.iter(Some(&qn("m:oMath"))).len(), 3);
        assert_eq!(root.iter(Some(&qn("m:oMathPara"))).len(), 1);
        assert_eq!(
            roundtrip::to_latex(&converted.docx, true).unwrap(),
            roundtrip::to_latex(&converted.docx, false).unwrap(),
            "unchanged native caption math must not be treated as deleted: {source}"
        );
    }
}

#[test]
fn inserted_and_deleted_native_caption_formulas_still_fail_explicitly() {
    let source = r"\documentclass{article}\begin{document}\begin{figure}\fbox{Body}\caption{Figure $x+1$}\label{fig:owned}\end{figure}\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    for insert in [false, true] {
        let members: Vec<_> = archive
            .names()
            .iter()
            .map(|name| {
                let bytes = archive.read(name).unwrap();
                let bytes = if *name == "word/document.xml" {
                    let xml = String::from_utf8(bytes).unwrap();
                    let begin = xml.find("<m:oMath>").unwrap();
                    let end = begin + xml[begin..].find("</m:oMath>").unwrap() + "</m:oMath>".len();
                    if insert {
                        format!("{}{}{}", &xml[..end], &xml[begin..end], &xml[end..])
                    } else {
                        format!("{}{}", &xml[..begin], &xml[end..])
                    }
                    .into_bytes()
                } else {
                    bytes
                };
                (name.to_string(), bytes)
            })
            .collect();
        let error = roundtrip::to_latex(&zip::write(&members), true).unwrap_err();
        assert!(
            error.0.contains("native inline math count changed"),
            "{error}"
        );
    }
}

#[test]
fn footnote_math_counts_only_the_body_the_writer_emits() {
    let source =
        r"\documentclass{article}\begin{document}Body $b+1$\footnote{Note $n+2$.}.\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    for part in ["word/document.xml", "word/footnotes.xml"] {
        let root = fromstring(&archive.read(part).unwrap()).unwrap();
        assert_eq!(root.iter(Some(&qn("m:oMath"))).len(), 1, "{part}");
    }
    assert_eq!(
        roundtrip::to_latex(&converted.docx, true).unwrap(),
        roundtrip::to_latex(&converted.docx, false).unwrap(),
        "the footnote inline fallback and block body are alternative representations"
    );
}

#[test]
fn simultaneous_native_text_inline_display_and_drawing_edits_are_all_recovered() {
    // Normal release conversion of the roundtrip probe; no TeX installation
    // is needed to exercise its native OMML, drawing owners and source labels.
    // These ZIP edits are a synthetic regression, not GUI-save evidence.
    let archive = Archive::new(include_bytes!("fixtures/native_math_drawing_probe.docx")).unwrap();
    let members: Vec<_> = archive
        .names()
        .iter()
        .map(|name| {
            let bytes = archive.read(name).unwrap();
            let bytes = if *name == "word/document.xml" {
                let mut xml = String::from_utf8(bytes).unwrap();
                for (before, after) in [
                    ("ROUNDTRIPTEXTBEFORE", "ROUNDTRIPTEXTAFTER"),
                    (">1</m:t>", ">7</m:t>"),
                    (">2</m:t>", ">9</m:t>"),
                    ("SHAPEBEFORE", "SHAPEAFTER"),
                ] {
                    assert_eq!(
                        xml.matches(before).count(),
                        1,
                        "one native edit target: {before}"
                    );
                    xml = xml.replacen(before, after, 1);
                }
                xml.into_bytes()
            } else {
                bytes
            };
            (name.to_string(), bytes)
        })
        .collect();
    let edited = zip::write(&members);
    let latex = roundtrip::to_latex(&edited, true).unwrap().unwrap();
    for expected in [
        "ROUNDTRIPTEXTAFTER",
        "x+7",
        "y=9",
        "SHAPEAFTER",
        r"\label{eq:edit}",
        r"\label{fig:edit}",
    ] {
        assert!(
            latex.contains(expected),
            "missing {expected}: {latex}; current={:?}; original={:?}",
            tex2word_frontend::docx_reader::read_docx(&edited, None),
            roundtrip::recover_ir(&edited)
        );
    }
    for stale in ["ROUNDTRIPTEXTBEFORE", "x+1", "y=2", "SHAPEBEFORE"] {
        assert!(
            !latex.contains(stale),
            "old content revived: {stale}: {latex}"
        );
    }
}

#[test]
fn split_sequence_field_does_not_turn_a_numbered_display_into_inline_math() {
    let converted = convert_source(
        r"\documentclass{article}\begin{document}Body $b+1$.\begin{equation}\label{eq:owned}y=2\end{equation}\end{document}",
        ".", &ConvertOptions::default(),
    ).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let members: Vec<_> = archive
        .names()
        .iter()
        .map(|name| {
            let bytes = archive.read(name).unwrap();
            let bytes = if *name == "word/document.xml" {
                let xml = String::from_utf8(bytes).unwrap();
                assert_eq!(xml.matches("SEQ Equation").count(), 1);
                xml.replacen(
                    "SEQ Equation",
                    "SEQ Eq</w:instrText></w:r><w:r><w:instrText>uation",
                    1,
                )
                .into_bytes()
            } else {
                bytes
            };
            (name.to_string(), bytes)
        })
        .collect();
    assert_eq!(
        roundtrip::to_latex(&zip::write(&members), true).unwrap(),
        roundtrip::to_latex(&converted.docx, false).unwrap(),
    );
}

#[test]
fn ambiguous_or_multiline_equations_are_not_anchored_across_a_changed_neighbor() {
    use tex2word_ir::{Block, Figure, Inline, MathBlock};
    let equation = |latex: &str, lines: usize| {
        Block::MathBlock(MathBlock {
            latex: latex.into(),
            label: Some("eq:owned".into()),
            numbered: true,
            line_labels: vec![Some("eq:owned".into()); lines],
            ..Default::default()
        })
    };
    let figure = |caption: &str| {
        Block::Figure(Figure {
            caption: Some(vec![Inline::text(caption)]),
            ..Default::default()
        })
    };
    for (original, current) in [
        (
            vec![equation("y=2", 1), figure("Before")],
            vec![equation(r"y=9\\z=8", 1), figure("After")],
        ),
        (
            vec![equation(r"y=2\\z=3", 1), figure("Before")],
            vec![equation("y=9", 1), figure("After")],
        ),
        (
            vec![equation("y=2", 1), figure("Before")],
            vec![equation("y=9", 2), figure("After")],
        ),
        (
            vec![equation("y=2", 2), figure("Before")],
            vec![equation("y=9", 1), figure("After")],
        ),
        (
            vec![equation("y=2", 1), figure("Before")],
            vec![equation("y=9", 1), equation("z=8", 1), figure("After")],
        ),
        (
            vec![equation("y=2", 1), equation("z=3", 1), figure("Before")],
            vec![equation("y=9", 1), figure("After")],
        ),
    ] {
        // The existing opaque-run fallback is unchanged: this only guards
        // against applying the new one-owner anchor to ambiguous structures.
        assert_eq!(roundtrip::reconcile_blocks(&original, &current), original);
    }
}

fn move_reference_into_deletion(docx: &[u8], reference: &str) -> Vec<u8> {
    fn wrap(node: &mut Element, reference: &str) -> bool {
        for index in 0..node.children.len() {
            if node.children[index].is(&qn("w:r"))
                && node.children[index].find(&qn(reference)).is_some()
            {
                let run = node.children.remove(index);
                let mut deletion = el(
                    "w:del",
                    &[
                        ("w:id", "900"),
                        ("w:author", "roundtrip-test"),
                        ("w:date", "2026-12-06T00:00:00Z"),
                    ],
                );
                deletion.append(run);
                node.insert(index, deletion);
                return true;
            }
            if wrap(&mut node.children[index], reference) {
                return true;
            }
        }
        false
    }

    let archive = Archive::new(docx).unwrap();
    let members: Vec<_> = archive
        .names()
        .iter()
        .map(|name| {
            let bytes = archive.read(name).unwrap();
            let bytes = if *name == "word/document.xml" {
                let mut root = fromstring(&bytes).unwrap();
                assert!(wrap(&mut root, reference), "missing {reference}");
                serialize(&root).unwrap()
            } else {
                bytes
            };
            (name.to_string(), bytes)
        })
        .collect();
    zip::write(&members)
}

#[test]
fn deleted_footnote_reference_does_not_revive_the_manifest_note() {
    let active = include_bytes!("fixtures/roundtrip/note-active.docx");
    let deleted = include_bytes!("fixtures/roundtrip/note-deleted-reference.docx");
    let active_latex = roundtrip::to_latex(active, true).unwrap().unwrap();
    assert!(
        active_latex.contains(r"\footnote{Note $n+2$.}"),
        "active reference disappeared: {active_latex}"
    );
    let deleted_latex = roundtrip::to_latex(deleted, true).unwrap().unwrap();
    assert!(
        !deleted_latex.contains(r"\footnote{Note $n+2$.}"),
        "deleted reference revived an orphan note: {deleted_latex}"
    );
}

#[test]
fn deleted_endnote_reference_does_not_revive_the_manifest_note() {
    let converted = convert_source(
        r"\documentclass{article}\begin{document}Before.\endnote{Old endnote.}After.\end{document}",
        ".",
        &ConvertOptions::default(),
    )
    .unwrap();
    let active = roundtrip::to_latex(&converted.docx, true).unwrap().unwrap();
    assert!(
        active.contains(r"\endnote{Old endnote.}"),
        "active endnote disappeared: {active}"
    );
    let deleted_docx = move_reference_into_deletion(&converted.docx, "w:endnoteReference");
    let deleted = roundtrip::to_latex(&deleted_docx, true).unwrap().unwrap();
    assert!(
        !deleted.contains(r"\endnote{Old endnote.}"),
        "deleted endnote reference revived an orphan note: {deleted}"
    );
}

#[test]
fn deleted_revision_equation_is_ignored_while_the_active_equation_wins() {
    let docx = include_bytes!("fixtures/roundtrip/equation-deleted-before-current.docx");
    let latex = roundtrip::to_latex(docx, true).unwrap().unwrap();
    assert!(
        latex.contains("y=9"),
        "active equation was not read: {latex}"
    );
    assert!(
        !latex.contains("z=8"),
        "deleted revision equation was revived: {latex}"
    );
    assert!(
        latex.contains(r"\label{eq:owned}"),
        "equation source label was lost: {latex}"
    );
}

#[test]
fn manifestless_wps_native_drawing_recovers_current_shapes_caption_and_label() {
    const DOCX: &[u8] = include_bytes!("fixtures/roundtrip/wps-edited-native-figure.docx");
    const WPS: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";
    let archive = Archive::new(DOCX).unwrap();
    assert!(!archive.names().contains(&"word/tex2word/manifest.json"));
    let root = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let owner_alias = "tex2word:native-figure:1:/blocks/3";
    let owners: Vec<_> = root
        .iter(Some(&qn("w:sdt")))
        .into_iter()
        .filter(|sdt| {
            sdt.find(&qn("w:sdtPr"))
                .and_then(|properties| properties.find(&qn("w:alias")))
                .and_then(|alias| alias.get(&qn("w:val")))
                == Some(owner_alias)
        })
        .collect();
    assert_eq!(
        owners.len(),
        1,
        "saved figure owner must remain uniquely identifiable"
    );
    let shapes = root.iter(Some(&format!("{{{WPS}}}wsp")));
    assert_eq!(
        shapes.len(),
        3,
        "all actual saved native shapes must be inspected"
    );
    assert!(
        shapes.iter().any(|shape| shape
            .iter(Some(&qn("w:t")))
            .iter()
            .any(|text| text.text.as_deref() == Some("SHAPEAFTER"))),
        "saved shape text must come from current OOXML"
    );
    assert_eq!(
        root.iter(Some(&qn("w:bookmarkStart")))
            .iter()
            .filter(|bookmark| bookmark.get(&qn("w:name")) == Some("fig_edit"))
            .count(),
        1
    );

    let latex = roundtrip::to_latex(DOCX, true).unwrap().unwrap();
    assert!(
        latex.contains("ROUNDTRIPTEXTAFTER"),
        "current document text was not read: {latex}"
    );
    assert!(
        latex.contains("SHAPEAFTER") && !latex.contains("SHAPEBEFORE"),
        "current native shape text was not translated: {latex}"
    );
    assert!(
        latex.contains("\\path[") && latex.contains("-- cycle"),
        "native geometry was not translated into TikZ paths: {latex}"
    );
    assert!(
        latex.contains("\\caption{Editable native figure.}"),
        "native caption was not read: {latex}"
    );
    assert!(
        latex.contains("\\label{fig:edit}"),
        "native figure bookmark was not restored: {latex}"
    );
    assert!(
        !latex.contains("Native editable TikZ paths and labels"),
        "shape alt text must not be treated as a file path: {latex}"
    );
    assert!(
        latex.contains("\\usepackage{tikz}"),
        "recovered TikZ must compile: {latex}"
    );
}
