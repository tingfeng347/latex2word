//! Extract common geometry package declarations into Word twips.

use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Geometry {
    pub page_size: Vec<(String, String)>,
    pub margins: Vec<(String, String)>,
}

const LETTER_W: i64 = 12_240;
const LETTER_H: i64 = 15_840;

fn balanced(text: &str, open: usize, left: u8, right: u8) -> Option<(&str, usize)> {
    let bytes = text.as_bytes();
    if bytes.get(open) != Some(&left) {
        return None;
    }
    let mut depth = 0i32;
    for i in open..bytes.len() {
        match bytes[i] {
            x if x == left => depth += 1,
            x if x == right => {
                depth -= 1;
                if depth == 0 {
                    return Some((&text[open + 1..i], i + 1));
                }
            }
            _ => {}
        }
    }
    None
}

fn dimension(value: &str) -> Option<i64> {
    let value = value.trim().trim_matches('{').trim_matches('}');
    let split = value
        .find(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(split);
    let number: f64 = number.trim().parse().ok()?;
    let inches = match unit.trim().to_ascii_lowercase().as_str() {
        "in" | "inch" | "inches" => number,
        "pt" => number / 72.27,
        "bp" => number / 72.0,
        "cm" => number / 2.54,
        "mm" => number / 25.4,
        _ => return None,
    };
    Some((inches * 1440.0).round() as i64)
}

fn options(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.split(',').filter_map(|part| {
        let mut pieces = part.splitn(2, '=');
        let key = pieces.next()?.trim();
        let value = pieces.next().unwrap_or("true").trim();
        (!key.is_empty()).then_some((key, value))
    })
}

fn apply_options(values: &mut HashMap<String, String>, text: &str) {
    for (key, value) in options(text) {
        values.insert(
            key.to_ascii_lowercase(),
            value.trim_matches('{').trim_matches('}').to_string(),
        );
    }
}

fn scan_usepackage_geometry(text: &str, values: &mut HashMap<String, String>) -> bool {
    let mut found = false;
    let mut cursor = 0;
    while let Some(rel) = text[cursor..].find("\\usepackage") {
        let start = cursor + rel;
        let mut i = start + "\\usepackage".len();
        while text
            .as_bytes()
            .get(i)
            .is_some_and(|b| b.is_ascii_whitespace())
        {
            i += 1;
        }
        let mut opts = None;
        if text.as_bytes().get(i) == Some(&b'[') {
            if let Some((body, next)) = balanced(text, i, b'[', b']') {
                opts = Some(body);
                i = next;
            }
        }
        while text
            .as_bytes()
            .get(i)
            .is_some_and(|b| b.is_ascii_whitespace())
        {
            i += 1;
        }
        if let Some((package, next)) = balanced(text, i, b'{', b'}') {
            if package.split(',').any(|p| p.trim() == "geometry") {
                found = true;
                if let Some(opts) = opts {
                    apply_options(values, opts);
                }
            }
            cursor = next;
        } else {
            cursor = i.saturating_add(1);
        }
    }
    found
}

fn scan_command_options(text: &str, command: &str, values: &mut HashMap<String, String>) -> bool {
    let mut found = false;
    let mut cursor = 0;
    while let Some(rel) = text[cursor..].find(command) {
        let start = cursor + rel;
        let mut i = start + command.len();
        if text
            .as_bytes()
            .get(i)
            .is_some_and(|b| b.is_ascii_alphanumeric())
        {
            cursor = i;
            continue;
        }
        while text
            .as_bytes()
            .get(i)
            .is_some_and(|b| b.is_ascii_whitespace())
        {
            i += 1;
        }
        if let Some((body, next)) = balanced(text, i, b'{', b'}') {
            found = true;
            if command == "\\newgeometry" {
                for key in [
                    "margin",
                    "hmargin",
                    "vmargin",
                    "left",
                    "right",
                    "top",
                    "bottom",
                    "textwidth",
                    "textheight",
                ] {
                    values.remove(key);
                }
            }
            apply_options(values, body);
            cursor = next;
        } else {
            cursor = i.saturating_add(1);
        }
    }
    found
}

pub(crate) fn from_source(source: &str, base_dir: &str) -> Option<Geometry> {
    let packages = tex2word_frontend::macros::local_package_sources(source, base_dir);
    let source = tex2word_frontend::preprocess::strip_comments(source);
    let mut text = String::with_capacity(source.len() + packages.len() + 1);
    text.push_str(&source);
    text.push('\n');
    text.push_str(&packages);
    let mut values = HashMap::new();
    let found = scan_usepackage_geometry(&text, &mut values)
        | scan_command_options(&text, "\\geometry", &mut values)
        | scan_command_options(&text, "\\newgeometry", &mut values);
    if !found {
        return None;
    }

    let paper = values.get("paper").map(String::as_str);
    let mut width = if paper == Some("a4paper") {
        11_906
    } else {
        LETTER_W
    };
    let mut height = if paper == Some("a4paper") {
        16_838
    } else {
        LETTER_H
    };
    if let Some(v) = values.get("paperwidth").and_then(|v| dimension(v)) {
        width = v;
    }
    if let Some(v) = values.get("paperheight").and_then(|v| dimension(v)) {
        height = v;
    }
    let all = values.get("margin").and_then(|v| dimension(v));
    let h = values.get("hmargin").and_then(|v| dimension(v));
    let v = values.get("vmargin").and_then(|v| dimension(v));
    let mut left = values.get("left").and_then(|v| dimension(v)).or(h).or(all);
    let mut right = values.get("right").and_then(|v| dimension(v)).or(h).or(all);
    let mut top = values.get("top").and_then(|v| dimension(v)).or(v).or(all);
    let mut bottom = values
        .get("bottom")
        .and_then(|v| dimension(v))
        .or(v)
        .or(all);
    if let Some(w) = values.get("textwidth").and_then(|v| dimension(v)) {
        let m = (width - w) / 2;
        left.get_or_insert(m);
        right.get_or_insert(m);
    }
    if let Some(hh) = values.get("textheight").and_then(|v| dimension(v)) {
        let m = (height - hh) / 2;
        top.get_or_insert(m);
        bottom.get_or_insert(m);
    }
    let default = dimension("1in").unwrap();
    let attr = |key: &str, value: i64| (format!("w:{key}"), value.to_string());
    Some(Geometry {
        page_size: vec![attr("w", width), attr("h", height)],
        margins: vec![
            attr("top", top.unwrap_or(default)),
            attr("right", right.unwrap_or(default)),
            attr("bottom", bottom.unwrap_or(default)),
            attr("left", left.unwrap_or(default)),
            attr("header", 720),
            attr("footer", 720),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::{dimension, from_source};
    fn val<'a>(values: &'a [(String, String)], key: &str) -> Option<&'a str> {
        values
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    #[test]
    fn tex_points_and_big_points_convert_to_one_inch() {
        for length in ["1in", "72.27pt", "72bp", "2.54cm", "25.4mm"] {
            assert_eq!(dimension(length), Some(1440), "{length}");
        }
    }

    #[test]
    fn reads_neurips_geometry_from_the_real_local_style() {
        let source = include_str!("../../../examples/detikzify/detikzify.tex");
        let base_dir = format!("{}/../../examples/detikzify", env!("CARGO_MANIFEST_DIR"));
        let geometry = from_source(source, &base_dir).expect("geometry from local style");
        assert_eq!(val(&geometry.page_size, "w:w"), Some("12240"));
        assert_eq!(val(&geometry.page_size, "w:h"), Some("15840"));
        assert_eq!(val(&geometry.margins, "w:left"), Some("2160"));
        assert_eq!(val(&geometry.margins, "w:right"), Some("2160"));
        assert_eq!(val(&geometry.margins, "w:top"), Some("1440"));
        assert_eq!(val(&geometry.margins, "w:bottom"), Some("1440"));
    }

    #[test]
    fn reads_explicit_geometry_from_the_main_source() {
        let source = r"\usepackage[paperwidth=7in,paperheight=10in]{geometry}\geometry{left=1in,right=2in,top=1.25in,bottom=.75in}";
        let geometry = from_source(source, ".").expect("inline geometry");
        assert_eq!(val(&geometry.page_size, "w:w"), Some("10080"));
        assert_eq!(val(&geometry.page_size, "w:h"), Some("14400"));
        assert_eq!(val(&geometry.margins, "w:left"), Some("1440"));
        assert_eq!(val(&geometry.margins, "w:right"), Some("2880"));
        assert_eq!(val(&geometry.margins, "w:top"), Some("1800"));
        assert_eq!(val(&geometry.margins, "w:bottom"), Some("1080"));
        assert_eq!(val(&geometry.margins, "w:header"), Some("720"));
        assert_eq!(val(&geometry.margins, "w:footer"), Some("720"));
    }

    #[test]
    fn applies_newgeometry_options_after_package_options() {
        let source = r"\usepackage[letterpaper,margin=.8in]{geometry}\newgeometry{textwidth=5.5in,textheight=9in,top=1in}";
        let geometry = from_source(source, ".").expect("newgeometry");
        assert_eq!(val(&geometry.margins, "w:left"), Some("2160"));
        assert_eq!(val(&geometry.margins, "w:right"), Some("2160"));
        assert_eq!(val(&geometry.margins, "w:top"), Some("1440"));
        assert_eq!(val(&geometry.margins, "w:bottom"), Some("1440"));
    }
}
