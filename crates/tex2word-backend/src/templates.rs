//! Packaged reference templates (port of `templates/__init__.py`): the
//! bundled `styles.xml` and the language/font edits applied to it.

use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::{el, serialize, sub, Element};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn w(name: &str) -> String {
    format!("{{{W}}}{name}")
}

/// The curated reference `styles.xml` shipped with the package.
pub fn load_styles_xml() -> Vec<u8> {
    include_bytes!("../data/styles.xml").to_vec()
}

/// Select exact styles rather than every outline paragraph. Starred headings
/// retain their own Heading-derived navigation styles and stay out on update.
pub const CONTENTS_TOC_CODE: &str =
    "TOC \\t \"heading 1,1,heading 2,2,heading 3,3,标题 1,1,标题 2,2,标题 3,3\" \\h \\z";

pub fn contents_toc_code(styles_xml: &[u8]) -> String {
    let Ok(root) = fromstring(styles_xml) else {
        return CONTENTS_TOC_CODE.into();
    };
    let mut aliases = Vec::new();
    let mut mapping = (1..=3)
        .map(|level| {
            let id = format!("Heading{level}");
            let fallback = format!("heading {level}");
            let name = root
                .children
                .iter()
                .rev()
                .find(|s| s.is(&w("style")) && s.get(&w("styleId")) == Some(id.as_str()))
                .and_then(|s| s.find(&w("name")))
                .and_then(|n| n.get(&w("val")))
                .unwrap_or(&fallback);
            // Chinese WPS resolves built-in TOC styles by their localized UI
            // names, although its saved styles.xml still says "heading N".
            // A real WPS full-update trial verified that both mappings yield
            // one entry per numbered heading and keep starred headings out.
            // Preserve actual names for other readers and custom references;
            // add only the confirmed aliases of built-in heading names.
            if name.eq_ignore_ascii_case(&fallback) {
                aliases.push(format!("标题 {level},{level}"));
            }
            format!("{},{level}", name.replace('"', "\\\""))
        })
        .collect::<Vec<_>>();
    mapping.extend(aliases);
    format!("TOC \\t \"{}\" \\h \\z", mapping.join(","))
}

/// Add only missing native styles used by generated headings and TOCs,
/// including when adopting a reference document without those styles.
pub fn ensure_generated_styles(styles_xml: &[u8], document_xml: &[u8]) -> Vec<u8> {
    let uses = |needle: &[u8]| document_xml.windows(needle.len()).any(|s| s == needle);
    if !uses(b"UnnumberedHeading")
        && !uses(b"ArticleAbstractHeading")
        && !uses(b"PlainVerbatim")
        && !uses(b"TOC ")
    {
        return styles_xml.to_vec();
    }
    let (Ok(mut root), Ok(document)) = (fromstring(styles_xml), fromstring(document_xml)) else {
        return styles_xml.to_vec();
    };
    let style_index = |root: &Element, id: &str| {
        root.children
            .iter()
            .rposition(|s| s.is(&w("style")) && s.get(&w("styleId")) == Some(id))
    };
    let mut changed = false;
    if uses(b"PlainVerbatim") && style_index(&root, "PlainVerbatim").is_none() {
        let mut style = el(
            "w:style",
            &[("w:type", "paragraph"), ("w:styleId", "PlainVerbatim")],
        );
        sub(&mut style, "w:name", &[("w:val", "Plain Verbatim")]);
        sub(&mut style, "w:basedOn", &[("w:val", "Normal")]);
        let pp = sub(&mut style, "w:pPr", &[]);
        sub(
            pp,
            "w:spacing",
            &[
                ("w:after", "0"),
                ("w:line", "200"),
                ("w:lineRule", "atLeast"),
            ],
        );
        sub(pp, "w:jc", &[("w:val", "left")]);
        let rp = sub(&mut style, "w:rPr", &[]);
        set_rfonts(
            rp,
            &[
                ("ascii", Some("Courier New")),
                ("hAnsi", Some("Courier New")),
            ],
        );
        sub(rp, "w:noProof", &[]);
        sub(rp, "w:sz", &[("w:val", "16")]);
        root.append(style);
        changed = true;
    }
    if document
        .iter(Some(&w("pStyle")))
        .iter()
        .any(|style| style.get(&w("val")) == Some("ArticleAbstractHeading"))
        && style_index(&root, "ArticleAbstractHeading").is_none()
    {
        // Stock two-column article uses section* for its abstract title.
        // Inherit the document's actual section typography without adding a
        // numbered section or a TOC outline entry. Existing reference styles
        // remain authoritative, and unrelated documents get no new style.
        let mut style = el(
            "w:style",
            &[
                ("w:type", "paragraph"),
                ("w:styleId", "ArticleAbstractHeading"),
            ],
        );
        sub(
            &mut style,
            "w:name",
            &[("w:val", "Article Abstract Heading")],
        );
        sub(&mut style, "w:basedOn", &[("w:val", "Heading1")]);
        sub(&mut style, "w:next", &[("w:val", "Normal")]);
        sub(&mut style, "w:qFormat", &[]);
        let properties = sub(&mut style, "w:pPr", &[]);
        sub(properties, "w:keepNext", &[]);
        let numbering = sub(properties, "w:numPr", &[]);
        sub(numbering, "w:numId", &[("w:val", "0")]);
        sub(properties, "w:ind", &[("w:firstLine", "0")]);
        sub(properties, "w:outlineLvl", &[("w:val", "9")]);
        root.append(style);
        changed = true;
    }
    for level in 1..=5 {
        let id = format!("UnnumberedHeading{level}");
        if !document
            .iter(Some(&w("pStyle")))
            .iter()
            .any(|s| s.get(&w("val")) == Some(id.as_str()))
            || style_index(&root, &id).is_some()
        {
            continue;
        }
        let mut style = el(
            "w:style",
            &[
                ("w:type", "paragraph"),
                ("w:customStyle", "1"),
                ("w:styleId", &id),
            ],
        );
        sub(
            &mut style,
            "w:name",
            &[("w:val", &format!("Unnumbered heading {level}"))],
        );
        sub(
            &mut style,
            "w:basedOn",
            &[("w:val", &format!("Heading{level}"))],
        );
        sub(&mut style, "w:next", &[("w:val", "Normal")]);
        let properties = sub(&mut style, "w:pPr", &[]);
        let numbering = sub(properties, "w:numPr", &[]);
        sub(numbering, "w:numId", &[("w:val", "0")]);
        sub(
            properties,
            "w:outlineLvl",
            &[("w:val", &(level - 1).to_string())],
        );
        root.append(style);
        changed = true;
    }
    // The writer calculates the tab stop at the TOC's active text-column
    // width. Persist it in TOC1–3 so an application's field update keeps it.
    let toc_tabs = document
        .iter(Some(&w("p")))
        .into_iter()
        .filter(|p| {
            p.iter(Some(&w("instrText"))).iter().any(|e| {
                e.text
                    .as_deref()
                    .is_some_and(|text| text.starts_with("TOC "))
            })
        })
        .find_map(|p| p.find_path(&[&w("pPr"), &w("tabs")]).cloned());
    if let Some(tabs) = toc_tabs {
        for level in 1..=3 {
            let id = format!("TOC{level}");
            let index = match style_index(&root, &id) {
                Some(index) => index,
                None => {
                    let mut style = el("w:style", &[("w:type", "paragraph"), ("w:styleId", &id)]);
                    sub(&mut style, "w:name", &[("w:val", &format!("toc {level}"))]);
                    sub(&mut style, "w:basedOn", &[("w:val", "Normal")]);
                    sub(&mut style, "w:next", &[("w:val", "Normal")]);
                    let properties = sub(&mut style, "w:pPr", &[]);
                    sub(
                        properties,
                        "w:ind",
                        &[("w:left", &((level - 1) * 360).to_string())],
                    );
                    root.append(style);
                    root.children.len() - 1
                }
            };
            let style = &mut root.children[index];
            if style.find(&w("pPr")).is_none() {
                let index = style
                    .children
                    .iter()
                    .position(|e| e.is(&w("rPr")))
                    .unwrap_or(style.children.len());
                style.insert(index, el("w:pPr", &[]));
            }
            let properties = style.find_mut(&w("pPr")).unwrap();
            if let Some(existing) = properties.find_mut(&w("tabs")) {
                existing
                    .children
                    .retain(|tab| tab.get(&w("val")) != Some("right"));
                existing.children.extend(tabs.children.clone());
            } else {
                // w:tabs follows w:numPr and precedes spacing/indentation.
                let index = properties
                    .children
                    .iter()
                    .position(|e| {
                        matches!(
                            e.local.as_str(),
                            "suppressAutoHyphens"
                                | "kinsoku"
                                | "wordWrap"
                                | "overflowPunct"
                                | "topLinePunct"
                                | "autoSpaceDE"
                                | "autoSpaceDN"
                                | "bidi"
                                | "adjustRightInd"
                                | "snapToGrid"
                                | "spacing"
                                | "ind"
                                | "contextualSpacing"
                                | "mirrorIndents"
                                | "suppressOverlap"
                                | "jc"
                                | "textDirection"
                                | "textAlignment"
                                | "textboxTightWrap"
                                | "outlineLvl"
                                | "divId"
                                | "cnfStyle"
                                | "rPr"
                                | "sectPr"
                                | "pPrChange"
                        )
                    })
                    .unwrap_or(properties.children.len());
                properties.insert(index, tabs.clone());
            }
            changed = true;
        }
    }
    if changed {
        serialize(&root).unwrap_or_else(|_| styles_xml.to_vec())
    } else {
        styles_xml.to_vec()
    }
}

fn default_rpr(root: &mut Element) -> Option<&mut Element> {
    root.find_path_mut(&[&w("docDefaults"), &w("rPrDefault"), &w("rPr")])
}

/// Set the document default language in the styles docDefaults `w:lang`
/// (`w:val` = Latin proofing language, `w:eastAsia` = CJK). A CJK `lang`
/// fills both halves unless `east_asia` overrides it. Unchanged bytes when
/// the structure isn't found.
pub fn apply_language(styles_xml: &[u8], lang: Option<&str>, east_asia: Option<&str>) -> Vec<u8> {
    let lang = lang.filter(|l| !l.is_empty());
    let mut east_asia = east_asia.map(str::to_string);
    if let Some(l) = lang {
        let primary = l.split('-').next().unwrap_or("").to_lowercase();
        if east_asia.is_none() && matches!(primary.as_str(), "zh" | "ja" | "ko") {
            east_asia = Some(l.to_string());
        }
    }
    let east_asia = east_asia.filter(|e| !e.is_empty());
    if lang.is_none() && east_asia.is_none() {
        return styles_xml.to_vec();
    }
    let Ok(mut root) = fromstring(styles_xml) else {
        return styles_xml.to_vec();
    };
    let Some(rpr) = default_rpr(&mut root) else {
        return styles_xml.to_vec();
    };
    if rpr.find(&w("lang")).is_none() {
        rpr.append(Element::new(&w("lang"))); // last child (lang is late in CT_RPr)
    }
    let lang_el = rpr.find_mut(&w("lang")).unwrap();
    if let Some(l) = lang {
        lang_el.set(&w("val"), l);
    }
    if let Some(e) = &east_asia {
        lang_el.set(&w("eastAsia"), e.as_str());
    }
    serialize(&root).unwrap_or_else(|_| styles_xml.to_vec())
}

/// Heading/title styles that pick up the CJK *sans* font.
const SANS_CJK_STYLES: &[&str] = &[
    "Title", "Subtitle", "Heading1", "Heading2", "Heading3", "Heading4", "Heading5",
];

/// Set/merge `w:rFonts` (first child of `w:rPr`).
fn set_rfonts(rpr: &mut Element, attrs: &[(&str, Option<&str>)]) {
    if rpr.find(&w("rFonts")).is_none() {
        rpr.insert(0, Element::new(&w("rFonts")));
    }
    let rfonts = rpr.find_mut(&w("rFonts")).unwrap();
    for (key, val) in attrs {
        if let Some(v) = val.filter(|v| !v.is_empty()) {
            rfonts.set(&w(key), v);
            rfonts.remove_attr(&w(&format!("{key}Theme")));
        }
    }
}

/// Apply XeLaTeX/xeCJK font choices to the styles `docDefaults` (Latin and
/// East-Asian defaults) and to the heading (`cjk_sans`) and Source Code
/// (`cjk_mono`) styles. Unchanged bytes when the structure isn't present.
pub fn apply_fonts(
    styles_xml: &[u8],
    main: Option<&str>,
    cjk_main: Option<&str>,
    cjk_sans: Option<&str>,
    cjk_mono: Option<&str>,
) -> Vec<u8> {
    fn nz(x: Option<&str>) -> Option<&str> {
        x.filter(|s| !s.is_empty())
    }
    let (main, cjk_main, cjk_sans, cjk_mono) = (nz(main), nz(cjk_main), nz(cjk_sans), nz(cjk_mono));
    if main.is_none() && cjk_main.is_none() && cjk_sans.is_none() && cjk_mono.is_none() {
        return styles_xml.to_vec();
    }
    let Ok(mut root) = fromstring(styles_xml) else {
        return styles_xml.to_vec();
    };
    if main.is_some() || cjk_main.is_some() {
        if let Some(rpr) = default_rpr(&mut root) {
            set_rfonts(
                rpr,
                &[
                    ("ascii", main),
                    ("hAnsi", main),
                    ("cs", main),
                    ("eastAsia", cjk_main),
                ],
            );
        }
    }
    if cjk_sans.is_some() || cjk_mono.is_some() {
        // styles_by_id: the last style with a given id wins (dict semantics)
        let style_index = |root: &Element, sid: &str| -> Option<usize> {
            root.children
                .iter()
                .enumerate()
                .filter(|(_, s)| s.is(&w("style")) && s.get(&w("styleId")) == Some(sid))
                .map(|(i, _)| i)
                .next_back()
        };
        let apply = |root: &mut Element, sid: &str, font: &str| {
            if let Some(i) = style_index(root, sid) {
                let style = &mut root.children[i];
                if style.find(&w("rPr")).is_none() {
                    style.append(Element::new(&w("rPr"))); // rPr is late in CT_Style
                }
                set_rfonts(
                    style.find_mut(&w("rPr")).unwrap(),
                    &[("eastAsia", Some(font))],
                );
            }
        };
        if let Some(f) = cjk_sans {
            for sid in SANS_CJK_STYLES {
                apply(&mut root, sid, f);
            }
        }
        if let Some(f) = cjk_mono {
            apply(&mut root, "SourceCode", f);
        }
    }
    serialize(&root).unwrap_or_else(|_| styles_xml.to_vec())
}

/// An explicit target body-font request also wins over a template's Normal
/// style, which may carry its own direct fonts instead of inheriting defaults.
pub fn apply_body_font_overrides(xml: &[u8], latin: Option<&str>, cjk: Option<&str>) -> Vec<u8> {
    let latin = latin.filter(|s| !s.is_empty());
    let cjk = cjk.filter(|s| !s.is_empty());
    if latin.is_none() && cjk.is_none() {
        return xml.to_vec();
    }
    let Ok(mut root) = fromstring(xml) else {
        return xml.to_vec();
    };
    if let Some(style) = root
        .children
        .iter_mut()
        .rev()
        .find(|s| s.is(&w("style")) && s.get(&w("styleId")) == Some("Normal"))
    {
        if style.find(&w("rPr")).is_none() {
            style.append(Element::new(&w("rPr")));
        }
        set_rfonts(
            style.find_mut(&w("rPr")).unwrap(),
            &[
                ("ascii", latin),
                ("hAnsi", latin),
                ("cs", latin),
                ("eastAsia", cjk),
            ],
        );
    }
    serialize(&root).unwrap_or_else(|_| xml.to_vec())
}

/// Apply explicit target code fonts to the code paragraph style and to the
/// writer's generated typewriter runs. Other directly selected fonts are kept.
/// The character style records code semantics independently of its font name.
pub fn apply_code_fonts(xml: &[u8], latin: Option<&str>, cjk: Option<&str>) -> Vec<u8> {
    let latin = latin.filter(|s| !s.is_empty());
    let cjk = cjk.filter(|s| !s.is_empty());
    if latin.is_none() && cjk.is_none() {
        return xml.to_vec();
    }
    let Ok(mut root) = fromstring(xml) else {
        return xml.to_vec();
    };
    let attrs = [
        ("ascii", latin),
        ("hAnsi", latin),
        ("cs", latin),
        ("eastAsia", cjk),
    ];
    if root.is(&w("styles")) {
        for id in ["SourceCode", "PlainVerbatim"] {
            if let Some(style) = root
                .children
                .iter_mut()
                .rev()
                .find(|s| s.is(&w("style")) && s.get(&w("styleId")) == Some(id))
            {
                if style.find(&w("rPr")).is_none() {
                    style.append(Element::new(&w("rPr")));
                }
                set_rfonts(style.find_mut(&w("rPr")).unwrap(), &attrs);
            }
        }
        if !root
            .children
            .iter()
            .any(|s| s.is(&w("style")) && s.get(&w("styleId")) == Some("SourceCodeChar"))
        {
            let mut style = Element::new(&w("style"));
            style.set(&w("type"), "character");
            style.set(&w("styleId"), "SourceCodeChar");
            let mut name = Element::new(&w("name"));
            name.set(&w("val"), "Source Code Char");
            style.append(name);
            root.append(style);
        }
        let style = root
            .children
            .iter_mut()
            .rev()
            .find(|s| s.is(&w("style")) && s.get(&w("styleId")) == Some("SourceCodeChar"))
            .unwrap();
        if style.find(&w("rPr")).is_none() {
            style.append(Element::new(&w("rPr")));
        }
        set_rfonts(style.find_mut(&w("rPr")).unwrap(), &attrs);
    } else {
        fn visit(node: &mut Element, attrs: &[(&str, Option<&str>)]) {
            if node.is(&w("rPr")) {
                let generated = node.find(&w("rFonts")).is_some_and(|fonts| {
                    fonts.get(&w("ascii")) == Some("Consolas")
                        && fonts.get(&w("hAnsi")) == Some("Consolas")
                });
                if generated {
                    // Do not replace another character style (e.g. Hyperlink).
                    if node.find(&w("rStyle")).is_none() {
                        let mut style = Element::new(&w("rStyle"));
                        style.set(&w("val"), "SourceCodeChar");
                        node.insert(0, style);
                    }
                    set_rfonts(node, attrs);
                }
            }
            for child in &mut node.children {
                visit(child, attrs);
            }
        }
        visit(&mut root, &attrs);
    }
    serialize(&root).unwrap_or_else(|_| xml.to_vec())
}

/// Let ordinary text arrows follow an explicitly requested target body font.
/// Only the writer's complete default symbol-font signature is replaced; icon
/// stand-ins, other explicit fonts, and Office Math keep their own fonts.
pub fn apply_text_symbol_font_overrides(xml: &[u8], latin: Option<&str>) -> Vec<u8> {
    let Some(latin) = latin.filter(|s| !s.is_empty()) else {
        return xml.to_vec();
    };
    let Ok(mut root) = fromstring(xml) else {
        return xml.to_vec();
    };
    fn visit(node: &mut Element, latin: &str) {
        if node.ns.as_deref() == Some("http://schemas.openxmlformats.org/officeDocument/2006/math")
        {
            return;
        }
        if node.is(&w("r")) {
            let ordinary_arrow = node.find(&w("t")).is_some_and(|text| {
                text.text.as_deref().is_some_and(|s| {
                    !s.is_empty() && s.chars().all(|ch| matches!(ch, '→' | '←' | '↑' | '↓'))
                })
            });
            if ordinary_arrow {
                if let Some(rpr) = node.find_mut(&w("rPr")) {
                    let generated = rpr.find(&w("rFonts")).is_some_and(|fonts| {
                        ["ascii", "hAnsi", "eastAsia", "cs"]
                            .iter()
                            .all(|slot| fonts.get(&w(slot)) == Some("Segoe UI Symbol"))
                    });
                    if generated {
                        set_rfonts(
                            rpr,
                            &[
                                ("ascii", Some(latin)),
                                ("hAnsi", Some(latin)),
                                ("eastAsia", Some(latin)),
                                ("cs", Some(latin)),
                            ],
                        );
                    }
                }
            }
        }
        for child in &mut node.children {
            visit(child, latin);
        }
    }
    visit(&mut root, latin);
    serialize(&root).unwrap_or_else(|_| xml.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toc_builtin_mapping_keeps_real_names_and_the_verified_wps_aliases() {
        assert_eq!(contents_toc_code(&load_styles_xml()), CONTENTS_TOC_CODE);
        assert_eq!(contents_toc_code(b"invalid XML"), CONTENTS_TOC_CODE);
        assert!(CONTENTS_TOC_CODE.contains("heading 1,1,heading 2,2,heading 3,3"));
        assert!(CONTENTS_TOC_CODE.contains("标题 1,1,标题 2,2,标题 3,3"));
    }

    #[test]
    fn toc_custom_reference_names_do_not_get_guessed_localized_aliases() {
        let mut styles = fromstring(&load_styles_xml()).unwrap();
        styles
            .children
            .iter_mut()
            .find(|style| style.get(&w("styleId")) == Some("Heading2"))
            .unwrap()
            .find_mut(&w("name"))
            .unwrap()
            .set(&w("val"), "Research subsection");
        assert_eq!(
            contents_toc_code(&serialize(&styles).unwrap()),
            "TOC \\t \"heading 1,1,Research subsection,2,heading 3,3,标题 1,1,标题 3,3\" \\h \\z"
        );
    }

    #[test]
    fn main_font_is_applied_to_all_latin_script_slots() {
        let styles = apply_fonts(
            &load_styles_xml(),
            Some("Latin Modern Roman"),
            None,
            None,
            None,
        );
        let root = fromstring(&styles).unwrap();
        let rpr = root
            .find_path(&[&w("docDefaults"), &w("rPrDefault"), &w("rPr")])
            .unwrap();
        let fonts = rpr.find(&w("rFonts")).unwrap();

        for script in ["ascii", "hAnsi", "cs"] {
            assert_eq!(fonts.get(&w(script)), Some("Latin Modern Roman"));
        }
        // A Latin font override must leave the document's East-Asian fallback
        // alone unless the input explicitly provides a CJK font.
        assert_eq!(fonts.get(&w("eastAsia")), None);
    }

    #[test]
    fn explicit_body_fonts_override_normal_style_and_remove_competing_themes() {
        let xml = br#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:styleId="Normal"><w:rPr><w:rFonts w:ascii="Old" w:asciiTheme="minorHAnsi" w:eastAsia="OldCJK" w:eastAsiaTheme="minorEastAsia"/></w:rPr></w:style></w:styles>"#;
        let changed =
            apply_body_font_overrides(xml, Some("Times New Roman"), Some("Hiragino Mincho ProN"));
        let root = fromstring(&changed).unwrap();
        let fonts = root
            .find_path(&[&w("style"), &w("rPr"), &w("rFonts")])
            .unwrap();
        assert_eq!(fonts.get(&w("ascii")), Some("Times New Roman"));
        assert_eq!(fonts.get(&w("eastAsia")), Some("Hiragino Mincho ProN"));
        assert_eq!(fonts.get(&w("asciiTheme")), None);
        assert_eq!(fonts.get(&w("eastAsiaTheme")), None);
        assert_eq!(apply_body_font_overrides(xml, None, None), xml);
    }

    #[test]
    fn code_font_override_keeps_other_explicit_run_fonts_and_symbols() {
        let xml = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas"/></w:rPr><w:t>code</w:t></w:r><w:r><w:rPr><w:rFonts w:ascii="Explicit" w:hAnsi="Explicit"/></w:rPr><w:t>source font</w:t></w:r><w:r><w:rPr><w:rFonts w:ascii="Segoe UI Symbol" w:hAnsi="Segoe UI Symbol"/></w:rPr><w:t>symbol</w:t></w:r></w:p></w:body></w:document>"#;
        let changed = apply_code_fonts(xml, Some("Menlo"), Some("Hiragino Kaku Gothic ProN"));
        let root = fromstring(&changed).unwrap();
        let fonts = root.iter(Some(&w("rFonts")));
        assert_eq!(fonts[0].get(&w("ascii")), Some("Menlo"));
        assert_eq!(
            fonts[0].get(&w("eastAsia")),
            Some("Hiragino Kaku Gothic ProN")
        );
        assert_eq!(fonts[1].get(&w("ascii")), Some("Explicit"));
        assert_eq!(fonts[2].get(&w("ascii")), Some("Segoe UI Symbol"));
        assert_eq!(apply_code_fonts(xml, None, None), xml);
    }

    #[test]
    fn text_symbol_override_preserves_icons_explicit_fonts_and_office_math() {
        let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><w:body><w:p><w:r><w:rPr><w:rFonts w:ascii="Segoe UI Symbol" w:hAnsi="Segoe UI Symbol" w:eastAsia="Segoe UI Symbol" w:cs="Segoe UI Symbol"/></w:rPr><w:t>→</w:t></w:r><w:r><w:rPr><w:rFonts w:ascii="Explicit" w:hAnsi="Explicit"/></w:rPr><w:t>→</w:t></w:r><w:r><w:rPr><w:rFonts w:ascii="Segoe UI Symbol" w:hAnsi="Segoe UI Symbol" w:eastAsia="Segoe UI Symbol" w:cs="Segoe UI Symbol"/></w:rPr><w:t>✉</w:t></w:r><m:oMath><m:r><w:rPr><w:rFonts w:ascii="Segoe UI Symbol" w:hAnsi="Segoe UI Symbol" w:eastAsia="Segoe UI Symbol" w:cs="Segoe UI Symbol"/></w:rPr><m:t>→</m:t></m:r></m:oMath></w:p></w:body></w:document>"#.as_bytes();
        let changed = apply_text_symbol_font_overrides(xml, Some("Times New Roman"));
        let root = fromstring(&changed).unwrap();
        let fonts = root.iter(Some(&w("rFonts")));
        for slot in ["ascii", "hAnsi", "eastAsia", "cs"] {
            assert_eq!(fonts[0].get(&w(slot)), Some("Times New Roman"));
        }
        assert_eq!(fonts[1].get(&w("ascii")), Some("Explicit"));
        assert_eq!(fonts[2].get(&w("ascii")), Some("Segoe UI Symbol"));
        assert_eq!(fonts[3].get(&w("ascii")), Some("Segoe UI Symbol"));
        assert_eq!(apply_text_symbol_font_overrides(xml, None), xml);
    }
}
