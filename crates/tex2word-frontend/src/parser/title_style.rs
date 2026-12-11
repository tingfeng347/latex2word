//! Bounded extraction of explicitly declared title-page presentation.

use std::collections::HashMap;

use tex2word_ir::re::Regex;

use crate::macros::{collect_macros, local_package_sources, read_balanced, Macros};
use crate::preprocess::strip_comments;

#[derive(Debug, Clone, Default)]
pub struct SourceTitleStyle {
    /// Rule width and distance from the title text, in points.
    pub top_rule: Option<(f64, f64)>,
    pub bottom_rule: Option<(f64, f64)>,
    pub abstract_heading: Option<String>,
    pub(crate) footnote_symbols: bool,
    /// A supported author separator; true means a forced new row.
    pub(crate) author_breaks: HashMap<String, bool>,
}

fn expand_static(text: &str, macros: &Macros, depth: usize) -> String {
    if depth == 8 || text.len() > 65536 {
        return text.to_string();
    }
    let commands = Regex::new(r"\\[A-Za-z@]+");
    let mut out = String::new();
    let mut pos = 0;
    for token in commands.find_iter(text) {
        out.push_str(&text[pos..token.start()]);
        match macros.get(&token.as_str()[1..]) {
            Some(definition) if definition.nargs == 0 && !definition.body.contains('#') => {
                out.push_str(&expand_static(&definition.body, macros, depth + 1));
            }
            _ => out.push_str(token.as_str()),
        }
        pos = token.end();
        if out.len() > 65536 {
            return text.to_string();
        }
    }
    out.push_str(&text[pos..]);
    out
}

fn gap_points(text: &str) -> f64 {
    Regex::new(r"\\(?:vskip\s*|vspace\*?\s*\{)\s*([0-9.]+)\s*(in|cm|mm|pt|\\p@)")
        .find_iter(text)
        .into_iter()
        .filter_map(|m| {
            let value = m.group_str(1).parse::<f64>().ok()?;
            let factor = match m.group_str(2) {
                "in" => 72.0,
                "cm" => 72.0 / 2.54,
                "mm" => 72.0 / 25.4,
                _ => 1.0,
            };
            Some(value * factor)
        })
        .sum::<f64>()
        .clamp(0.0, 31.0)
}

fn rule(text: &str, above: bool) -> Option<(f64, f64)> {
    let rule = Regex::new(r"\\hrule(?:\s+height\s+([0-9.]+)\s*(pt|\\p@))?");
    let matches = rule.find_iter(text);
    let found = if above {
        matches.last()
    } else {
        matches.first()
    }?;
    let width = if found.group_str(1).is_empty() {
        0.4
    } else {
        found.group_str(1).parse::<f64>().ok()?
    };
    if !(0.0..=12.0).contains(&width) || !width.is_finite() {
        return None;
    }
    let gap = gap_points(if above {
        &text[found.end()..]
    } else {
        &text[..found.start()]
    });
    Some((width, gap))
}

fn abstract_heading(definitions: &str, macros: &Macros) -> Option<String> {
    let declaration = Regex::new(r"\\(?:newenvironment|renewenvironment)\s*\{abstract\}");
    let mut heading = None;
    for found in declaration.find_iter(definitions) {
        let rest = &definitions[found.end()..];
        let start = found.end() + rest.len() - rest.trim_start().len();
        if definitions.as_bytes().get(start) != Some(&b'{') {
            continue;
        }
        let (begin, _) = read_balanced(definitions, start);
        let label = Regex::new(r"\\(?:centerline|textbf)\s*\{").search(begin);
        let Some(label) = label else { continue };
        let (content, _) = read_balanced(begin, label.end() - 1);
        let content = Regex::new(r"\\(?:tiny|scriptsize|footnotesize|small|normalsize|large|Large|LARGE|bf|bfseries|normalfont)(?![A-Za-z@])").sub("", content);
        let content = expand_static(&content, macros, 0);
        let content = content.trim().trim_matches(['{', '}']).trim();
        if !content.is_empty() && content.len() <= 128 && !content.contains('\\') {
            heading = Some(content.to_string());
        }
    }
    heading
}

pub fn from_source(source: &str, base_dir: &str) -> SourceTitleStyle {
    let definitions = strip_comments(&format!(
        "{}\n{source}",
        local_package_sources(source, base_dir)
    ));
    let (macros, _) = collect_macros(&definitions);
    let mut style = SourceTitleStyle {
        abstract_heading: abstract_heading(&definitions, &macros),
        ..SourceTitleStyle::default()
    };
    let title = macros.get("@maketitle").or_else(|| macros.get("maketitle"));
    if let Some(title) = title {
        if let Some(pos) = title.body.find("\\@title") {
            style.top_rule = rule(&expand_static(&title.body[..pos], &macros, 0), true);
            style.bottom_rule = rule(&expand_static(&title.body[pos + 7..], &macros, 0), false);
        }
        let (local, _) = collect_macros(&title.body);
        let breaks = Regex::new(r"\\linebreak\s*\[\s*([0-4])\s*\]");
        for name in ["and", "And", "AND"] {
            if let Some(definition) = local.get(name).or_else(|| macros.get(name)) {
                if let Some(found) = breaks.search(&definition.body) {
                    style
                        .author_breaks
                        .insert(name.into(), found.group_str(1) == "4");
                }
            }
        }
    }
    let mut footnote_definition = macros.get("thefootnote").map(|m| m.body.clone());
    if let Some(make) = macros.get("maketitle") {
        let (local, _) = collect_macros(&make.body);
        if let Some(definition) = local.get("thefootnote") {
            footnote_definition = Some(definition.body.clone());
        }
    }
    style.footnote_symbols = footnote_definition.is_some_and(|body| {
        Regex::new(r"^\s*\\fnsymbol\s*\{\s*footnote\s*\}\s*$")
            .search(&body)
            .is_some()
    });
    style
}
