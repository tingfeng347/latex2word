//! Apply executed CJK font measurements to editable Word text runs.
//!
//! A mixed Latin/Japanese run cannot express two font sizes. Split only
//! ordinary text runs, retaining their properties and container boundaries.

use std::collections::{HashMap, HashSet};

use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::{serialize, Element, XML_NS};

use crate::resolved_layout::ResolvedTypography;

fn w(name: &str) -> String {
    format!("{{http://schemas.openxmlformats.org/wordprocessingml/2006/main}}{name}")
}

pub(crate) struct CjkTypography {
    styles: HashMap<String, Element>,
    ratios: HashMap<String, f64>,
    blocked: HashSet<String>,
    default_size: Option<f64>,
    default_width: f64,
}

impl CjkTypography {
    pub fn new(styles: &[u8], source: &str, typography: &ResolvedTypography) -> Option<Self> {
        let root = fromstring(styles).ok()?;
        let book = crate::typography::book_source(source);
        let style_id = |role: &str| {
            if role == "normal" {
                Some("Normal")
            } else {
                crate::typography::role_style(role, book)
            }
        };
        let mut ratios = HashMap::new();
        let mut blocked = HashSet::new();
        for role in typography
            .mixed_roles
            .iter()
            .chain(&typography.incomplete_roles)
        {
            if let Some(id) = style_id(role) {
                blocked.insert(id.to_string());
            }
        }
        for (role, font) in &typography.uniform_roles {
            let Some(id) = style_id(role) else { continue };
            let Some(cjk_size) = font.cjk_font_size_sp else {
                blocked.insert(id.to_string());
                continue;
            };
            let ratio = cjk_size as f64 / font.font_size_sp as f64;
            if ratios
                .get(id)
                .is_some_and(|old: &f64| (old - ratio).abs() > 0.000001)
            {
                blocked.insert(id.to_string());
            }
            ratios.insert(id.to_string(), ratio);
        }
        ratios.retain(|id, _| !blocked.contains(id));
        if ratios.is_empty() {
            return None;
        }
        let default_size = root
            .find_path(&[&w("docDefaults"), &w("rPrDefault"), &w("rPr")])
            .and_then(size);
        let default_width = root
            .find_path(&[&w("docDefaults"), &w("rPrDefault"), &w("rPr")])
            .and_then(width)
            .unwrap_or(100.0);
        let styles = root
            .children
            .into_iter()
            .filter_map(|style| {
                let id = style.get(&w("styleId"))?.to_string();
                Some((id, style))
            })
            .collect();
        Some(Self {
            styles,
            ratios,
            blocked,
            default_size,
            default_width,
        })
    }

    pub fn apply(&self, xml: &[u8]) -> (Vec<u8>, usize) {
        let Ok(mut root) = fromstring(xml) else {
            return (xml.to_vec(), 0);
        };
        let mut changed = 0;
        self.visit(&mut root, &mut changed);
        if changed == 0 {
            (xml.to_vec(), 0)
        } else {
            (serialize(&root).unwrap_or_else(|_| xml.to_vec()), changed)
        }
    }

    fn style_size(&self, id: &str) -> Option<f64> {
        self.style_value(id, "sz").or(self.default_size)
    }

    // Character styles deliberately have no docDefaults fallback: absence
    // must continue down to the paragraph's effective properties.
    fn style_value(&self, id: &str, property: &str) -> Option<f64> {
        let mut current = Some(id);
        let mut seen = HashSet::new();
        while let Some(id) = current {
            if !seen.insert(id) {
                return None;
            }
            let style = self.styles.get(id)?;
            if let Some(value) = style.find(&w("rPr")).and_then(|rpr| {
                if property == "sz" {
                    size(rpr)
                } else {
                    width(rpr)
                }
            }) {
                return Some(value);
            }
            current = style.find(&w("basedOn")).and_then(|n| n.get(&w("val")));
        }
        None
    }

    fn style_ratio(&self, id: &str) -> Option<f64> {
        // Generated starred headings share their numbered heading's font.
        let mapped;
        let id = if let Some(level) = id.strip_prefix("UnnumberedHeading") {
            mapped = format!("Heading{level}");
            mapped.as_str()
        } else {
            id
        };
        let mut current = Some(id);
        let mut seen = HashSet::new();
        while let Some(id) = current {
            if !seen.insert(id) || self.blocked.contains(id) {
                return None;
            }
            if let Some(ratio) = self.ratios.get(id) {
                return Some(*ratio);
            }
            // A role without its own measurement must not inherit the normal
            // font's measurement through the Word style hierarchy.
            if id == "Normal"
                || id == "Title"
                || id == "Subtitle"
                || id == "FootnoteText"
                || id.starts_with("Heading")
            {
                return None;
            }
            let style = self.styles.get(id)?;
            if style
                .find(&w("rPr"))
                .is_some_and(|rpr| size(rpr).is_some() || rpr.find(&w("rFonts")).is_some())
            {
                return None;
            }
            current = style.find(&w("basedOn")).and_then(|n| n.get(&w("val")));
        }
        None
    }

    fn visit(&self, node: &mut Element, changed: &mut usize) {
        if node.is(&w("p")) {
            let id = node
                .find_path(&[&w("pPr"), &w("pStyle")])
                .and_then(|n| n.get(&w("val")))
                .unwrap_or("Normal");
            if let Some((ratio, points)) = self.style_ratio(id).zip(self.style_size(id)) {
                let width = self.style_value(id, "w").unwrap_or(self.default_width);
                self.paragraph_runs(node, ratio, points, width, changed);
            }
            return;
        }
        for child in &mut node.children {
            self.visit(child, changed);
        }
    }

    fn paragraph_runs(
        &self,
        node: &mut Element,
        ratio: f64,
        nominal: f64,
        width: f64,
        changed: &mut usize,
    ) {
        let mut children = Vec::with_capacity(node.children.len());
        for mut child in std::mem::take(&mut node.children) {
            if child.is(&w("r")) {
                let replacements = self.split_run(&child, ratio, nominal, width);
                if let Some(replacements) = replacements {
                    *changed += replacements
                        .iter()
                        .filter(|r| {
                            r.find(&w("t"))
                                .and_then(|t| t.text.as_deref())
                                .is_some_and(|text| text.chars().any(is_cjk))
                        })
                        .count();
                    children.extend(replacements);
                } else {
                    children.push(child);
                }
            } else {
                // Hyperlinks/content controls retain their anchors. Field
                // instructions, math and drawing payloads are never rewritten.
                if child.is(&w("hyperlink")) || child.is(&w("sdt")) || child.is(&w("sdtContent")) {
                    self.paragraph_runs(&mut child, ratio, nominal, width, changed);
                }
                children.push(child);
            }
        }
        node.children = children;
    }

    fn split_run(
        &self,
        run: &Element,
        ratio: f64,
        nominal: f64,
        paragraph_width: f64,
    ) -> Option<Vec<Element>> {
        if (ratio - 1.0).abs() < 0.000001 {
            return None;
        }
        let text_nodes: Vec<_> = run.children.iter().filter(|n| n.is(&w("t"))).collect();
        if text_nodes.len() != 1
            || run
                .children
                .iter()
                .any(|n| !n.is(&w("rPr")) && !n.is(&w("t")))
        {
            return None;
        }
        let text_node = text_nodes[0];
        let text = text_node.text.as_deref()?;
        if !text.chars().any(is_cjk) {
            return None;
        }
        let rpr = run.find(&w("rPr"));
        if rpr.is_some_and(|rpr| rpr.find(&w("rFonts")).is_some()) {
            return None;
        }
        let character_style = rpr
            .and_then(|rpr| rpr.find(&w("rStyle")))
            .and_then(|n| n.get(&w("val")));
        if let Some(id) = character_style {
            let mut id = Some(id);
            let mut seen = HashSet::new();
            while let Some(name) = id {
                if !seen.insert(name) {
                    return None;
                }
                let style = self.styles.get(name)?;
                if style
                    .find(&w("rPr"))
                    .is_some_and(|rpr| rpr.find(&w("rFonts")).is_some())
                {
                    return None;
                }
                id = style.find(&w("basedOn")).and_then(|n| n.get(&w("val")));
            }
        }
        let nominal = rpr
            .and_then(size)
            .or_else(|| character_style.and_then(|id| self.style_value(id, "sz")))
            .unwrap_or(nominal);
        let target = nominal * ratio;
        if !(2.0..=400.0).contains(&target) {
            return None;
        }
        let half_points = target.round();
        // Word sizes are half-points. Compensate their rounding in the native
        // character-width property, keeping measured CJK line advances close
        // without changing Latin size or paragraph leading.
        let original_width = rpr
            .and_then(width)
            .or_else(|| character_style.and_then(|id| self.style_value(id, "w")))
            .unwrap_or(paragraph_width);
        let width = (original_width * target / half_points).round();
        if !(1.0..=600.0).contains(&width) {
            return None;
        }
        let mut segments = Vec::new();
        let mut start = 0;
        let mut previous = None;
        for (index, ch) in text.char_indices() {
            let cjk = if is_variation_selector(ch) {
                previous.unwrap_or(false)
            } else {
                is_cjk(ch)
            };
            if previous.is_some_and(|previous| previous != cjk) {
                segments.push((&text[start..index], previous.unwrap()));
                start = index;
            }
            previous = Some(cjk);
        }
        if let Some(cjk) = previous {
            segments.push((&text[start..], cjk));
        }
        let length = segments.len();
        Some(
            segments
                .into_iter()
                .enumerate()
                .map(|(index, (text, cjk))| {
                    let mut new = run.clone();
                    if index + 1 != length {
                        new.tail = None;
                    }
                    let t = new.find_mut(&w("t")).unwrap();
                    t.text = Some(text.to_string());
                    t.set(&format!("{{{XML_NS}}}space"), "preserve");
                    if cjk {
                        if new.find(&w("rPr")).is_none() {
                            new.insert(0, Element::new(&w("rPr")));
                        }
                        let properties = new.find_mut(&w("rPr")).unwrap();
                        set_run_property(properties, "sz", half_points as i64);
                        set_run_property(properties, "szCs", half_points as i64);
                        set_run_property(properties, "w", width as i64);
                    }
                    new
                })
                .collect(),
        )
    }
}

fn size(rpr: &Element) -> Option<f64> {
    let value = rpr.find(&w("sz"))?.get(&w("val"))?.parse::<f64>().ok()?;
    (value.is_finite() && (2.0..=400.0).contains(&value)).then_some(value)
}

fn width(rpr: &Element) -> Option<f64> {
    let value = rpr.find(&w("w"))?.get(&w("val"))?.parse::<f64>().ok()?;
    (value.is_finite() && (1.0..=600.0).contains(&value)).then_some(value)
}

fn set_run_property(rpr: &mut Element, name: &str, value: i64) {
    if let Some(property) = rpr.find_mut(&w(name)) {
        property.set(&w("val"), value.to_string());
        return;
    }
    // Keep CT_RPr order: sz, szCs, highlight, u, effect, bdr, shd,
    // fitText, vertAlign, rtl, cs, em, lang, eastAsianLayout, specVanish.
    let order = [
        "rStyle",
        "rFonts",
        "b",
        "bCs",
        "i",
        "iCs",
        "caps",
        "smallCaps",
        "strike",
        "dstrike",
        "outline",
        "shadow",
        "emboss",
        "imprint",
        "noProof",
        "snapToGrid",
        "vanish",
        "webHidden",
        "color",
        "spacing",
        "w",
        "kern",
        "position",
        "sz",
        "szCs",
        "highlight",
        "u",
        "effect",
        "bdr",
        "shd",
        "fitText",
        "vertAlign",
        "rtl",
        "cs",
        "em",
        "lang",
        "eastAsianLayout",
        "specVanish",
        "oMath",
        "rPrChange",
    ];
    let rank = |name: &str| {
        order
            .iter()
            .position(|item| *item == name)
            .unwrap_or(order.len())
    };
    let at = rpr
        .children
        .iter()
        .position(|node| rank(&node.local) > rank(name))
        .unwrap_or(rpr.children.len());
    let mut property = Element::new(&w(name));
    property.set(&w("val"), value.to_string());
    rpr.insert(at, property);
}

fn is_variation_selector(ch: char) -> bool {
    matches!(ch as u32, 0xfe00..=0xfe0f | 0xe0100..=0xe01ef)
}

fn is_cjk(ch: char) -> bool {
    matches!(ch as u32, 0x2e80..=0x2fff | 0x3000..=0x30ff | 0x3100..=0x312f
        | 0x3130..=0x318f | 0x31a0..=0x31ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff
        | 0xac00..=0xd7af | 0xf900..=0xfaff | 0xff01..=0xff60 | 0xffe0..=0xffe6
        | 0x20000..=0x2ffff | 0x30000..=0x323af)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolved_layout::ResolvedFont;

    fn capture() -> CjkTypography {
        let mut styles = tex2word_backend::templates::load_styles_xml();
        styles = crate::typography::apply_resolved_normal(&styles, 10.0, 12.0, None);
        let font = |nominal, actual| ResolvedFont {
            font_size_sp: nominal,
            cjk_font_size_sp: Some(actual),
            after_heading_indent: None,
            baseline_skip_sp: 0,
            series: "m".into(),
            shape: "n".into(),
        };
        let typography = ResolvedTypography {
            uniform_roles: vec![
                ("normal".into(), font(655360, 606021)),
                ("footnote".into(), font(524288, 484817)),
            ],
            mixed_roles: vec![],
            incomplete_roles: vec![],
        };
        let (styles, _) = crate::typography::apply_resolved_roles(&styles, "", &typography, false);
        CjkTypography::new(&styles, "", &typography).unwrap()
    }

    fn xml(body: &str) -> Vec<u8> {
        format!(r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#).into_bytes()
    }

    #[test]
    fn only_cjk_segments_change_and_run_attributes_are_preserved() {
        let input = xml(
            r#"<w:p><w:r w:rsidR="abc"><w:rPr><w:b/></w:rPr><w:t>Latin 日本語 body</w:t></w:r></w:p>"#,
        );
        let (out, count) = capture().apply(&input);
        assert_eq!(count, 1);
        let root = fromstring(&out).unwrap();
        let runs = root.iter(Some(&w("r")));
        assert_eq!(runs.len(), 3);
        for run in &runs {
            assert_eq!(run.get(&w("rsidR")), Some("abc"));
            assert!(run.find_path(&[&w("rPr"), &w("b")]).is_some());
        }
        for run in [runs[0], runs[2]] {
            assert!(run.find_path(&[&w("rPr"), &w("sz")]).is_none());
        }
        assert_eq!(
            runs[1]
                .find_path(&[&w("rPr"), &w("sz")])
                .unwrap()
                .get(&w("val")),
            Some("18")
        );
        assert_eq!(
            runs[1]
                .find_path(&[&w("rPr"), &w("w")])
                .unwrap()
                .get(&w("val")),
            Some("103")
        );
    }

    #[test]
    fn footnote_uses_its_final_size_and_missing_heading_capture_is_untouched() {
        let input = xml(
            r#"<w:p><w:pPr><w:pStyle w:val="FootnoteText"/></w:pPr><w:r><w:t>注記 Latin</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>見出し</w:t></w:r></w:p>"#,
        );
        let (out, count) = capture().apply(&input);
        assert_eq!(count, 1);
        let root = fromstring(&out).unwrap();
        let runs = root.iter(Some(&w("r")));
        assert_eq!(
            runs[0]
                .find_path(&[&w("rPr"), &w("sz")])
                .unwrap()
                .get(&w("val")),
            Some("15")
        );
        assert!(runs[1].find(&w("rPr")).is_none());
        assert!(runs[2].find(&w("rPr")).is_none());
    }

    #[test]
    fn explicit_font_size_and_hyperlink_container_survive() {
        let input = xml(
            r#"<w:p><w:hyperlink w:anchor="target"><w:r><w:rPr><w:rStyle w:val="Hyperlink"/><w:sz w:val="32"/></w:rPr><w:t>日本ABC</w:t></w:r></w:hyperlink></w:p>"#,
        );
        let (out, count) = capture().apply(&input);
        assert_eq!(count, 1);
        let root = fromstring(&out).unwrap();
        assert_eq!(
            root.iter(Some(&w("hyperlink")))[0].get(&w("anchor")),
            Some("target")
        );
        let runs = root.iter(Some(&w("r")));
        assert_eq!(
            runs[0]
                .find_path(&[&w("rPr"), &w("sz")])
                .unwrap()
                .get(&w("val")),
            Some("30")
        );
        assert_eq!(
            runs[1]
                .find_path(&[&w("rPr"), &w("sz")])
                .unwrap()
                .get(&w("val")),
            Some("32")
        );
    }

    #[test]
    fn fields_symbols_code_and_math_are_not_rewritten() {
        let input = xml(
            r#"<w:p><w:r><w:instrText>REF 日本</w:instrText></w:r><w:r><w:t>日本</w:t><w:footnoteReference w:id="1"/></w:r><w:r><w:rPr><w:rFonts w:ascii="Consolas"/></w:rPr><w:t>日本code</w:t></w:r></w:p>"#,
        );
        assert_eq!(capture().apply(&input), (input, 0));
    }

    #[test]
    fn variation_selector_stays_with_its_cjk_character() {
        let input = xml("<w:p><w:r><w:t>A漢\u{e0100}B</w:t></w:r></w:p>");
        let (out, count) = capture().apply(&input);
        assert_eq!(count, 1);
        let root = fromstring(&out).unwrap();
        assert_eq!(
            root.iter(Some(&w("t")))[1].text.as_deref(),
            Some("漢\u{e0100}")
        );
    }

    fn add_test_style(capture: &mut CjkTypography, id: &str, properties: &str) {
        let style = fromstring(format!(
            r#"<w:style xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" w:styleId="{id}">{properties}</w:style>"#
        ).as_bytes()).unwrap();
        capture.styles.insert(id.to_string(), style);
    }

    #[test]
    fn inherited_character_style_size_is_used_before_cjk_scaling() {
        let mut capture = capture();
        add_test_style(
            &mut capture,
            "BigChar",
            r#"<w:rPr><w:sz w:val="40"/></w:rPr>"#,
        );
        add_test_style(
            &mut capture,
            "CustomChar",
            r#"<w:basedOn w:val="BigChar"/>"#,
        );
        let input = xml(
            r#"<w:p><w:r><w:rPr><w:rStyle w:val="CustomChar"/></w:rPr><w:t>日本ABC</w:t></w:r></w:p>"#,
        );
        let (out, count) = capture.apply(&input);
        assert_eq!(count, 1);
        let root = fromstring(&out).unwrap();
        let runs = root.iter(Some(&w("r")));
        assert_eq!(
            runs[0]
                .find_path(&[&w("rPr"), &w("sz")])
                .unwrap()
                .get(&w("val")),
            Some("37")
        );
        assert!(runs[1].find_path(&[&w("rPr"), &w("sz")]).is_none());
        assert_eq!(
            runs[1]
                .find_path(&[&w("rPr"), &w("rStyle")])
                .unwrap()
                .get(&w("val")),
            Some("CustomChar")
        );
    }

    #[test]
    fn inherited_character_style_width_survives_cjk_rounding_compensation() {
        let mut capture = capture();
        add_test_style(
            &mut capture,
            "NarrowChar",
            r#"<w:rPr><w:w w:val="80"/></w:rPr>"#,
        );
        add_test_style(
            &mut capture,
            "CustomChar",
            r#"<w:basedOn w:val="NarrowChar"/>"#,
        );
        let input = xml(
            r#"<w:p><w:r><w:rPr><w:rStyle w:val="CustomChar"/></w:rPr><w:t>日本ABC</w:t></w:r></w:p>"#,
        );
        let (out, count) = capture.apply(&input);
        assert_eq!(count, 1);
        let root = fromstring(&out).unwrap();
        let runs = root.iter(Some(&w("r")));
        assert_eq!(
            runs[0]
                .find_path(&[&w("rPr"), &w("w")])
                .unwrap()
                .get(&w("val")),
            Some("82")
        );
        assert!(runs[1].find_path(&[&w("rPr"), &w("w")]).is_none());
    }

    #[test]
    fn inherited_paragraph_style_width_survives_cjk_rounding_compensation() {
        let mut capture = capture();
        add_test_style(
            &mut capture,
            "NarrowBody",
            r#"<w:basedOn w:val="Normal"/><w:rPr><w:w w:val="80"/></w:rPr>"#,
        );
        add_test_style(
            &mut capture,
            "DerivedBody",
            r#"<w:basedOn w:val="NarrowBody"/>"#,
        );
        let input = xml(
            r#"<w:p><w:pPr><w:pStyle w:val="DerivedBody"/></w:pPr><w:r><w:t>日本ABC</w:t></w:r></w:p>"#,
        );
        let (out, count) = capture.apply(&input);
        assert_eq!(count, 1);
        let root = fromstring(&out).unwrap();
        let runs = root.iter(Some(&w("r")));
        assert_eq!(
            runs[0]
                .find_path(&[&w("rPr"), &w("w")])
                .unwrap()
                .get(&w("val")),
            Some("82")
        );
        assert!(runs[1].find(&w("rPr")).is_none());
    }
}
