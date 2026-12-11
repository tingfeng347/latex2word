//! Preserve explicit, statically readable font sizes from local TeX styles.

use std::collections::HashMap;

use tex2word_frontend::macros::{collect_macros, local_package_sources, read_balanced, Macros};
use tex2word_frontend::preprocess::strip_comments;
use tex2word_ir::re::Regex;
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::{serialize, Element};

#[derive(Clone, Copy)]
struct Size {
    points: f64,
    leading: f64,
}

#[derive(Clone, Copy, Default)]
struct HeadingFormat {
    size: Option<Size>,
    bold: Option<bool>,
    italic: Option<bool>,
}

struct Typography {
    normal: Size,
    title: Option<Size>,
    author: Option<Size>,
    headings: [Option<HeadingFormat>; 5],
    footnote: Option<Size>,
    font: Option<&'static str>,
    paragraph_after: Option<f64>,
}

fn atom(text: &str, start: usize) -> (&str, usize) {
    let start = start + text[start..].len() - text[start..].trim_start().len();
    if text.as_bytes().get(start) == Some(&b'{') {
        return read_balanced(text, start);
    }
    let mut end = start;
    if text.as_bytes().get(start) == Some(&b'\\') {
        end += 1;
        while text
            .as_bytes()
            .get(end)
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'@')
        {
            end += 1;
        }
    } else {
        while text
            .as_bytes()
            .get(end)
            .is_some_and(|b| b.is_ascii_digit() || *b == b'.')
        {
            end += 1;
        }
    }
    (&text[start..end], end)
}

fn points(value: &str) -> Option<f64> {
    let value = value.trim();
    let constant = match value {
        "\\@vpt" => Some(5.0),
        "\\@vipt" => Some(6.0),
        "\\@viipt" => Some(7.0),
        "\\@viiipt" => Some(8.0),
        "\\@ixpt" => Some(9.0),
        "\\@xpt" => Some(10.0),
        "\\@xipt" => Some(11.0),
        "\\@xiipt" => Some(12.0),
        "\\@xivpt" => Some(14.0),
        "\\@xviipt" => Some(17.0),
        "\\@xxpt" => Some(20.0),
        "\\@xxvpt" => Some(25.0),
        "\\z@" => Some(0.0),
        _ => None,
    };
    constant.or_else(|| {
        let value = value.trim_end_matches("\\p@").trim_end_matches("pt").trim();
        value
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && *n >= 0.0 && *n <= 200.0)
    })
}

fn size_definition(body: &str) -> Option<Size> {
    let start = body.find("\\@setfontsize")? + "\\@setfontsize".len();
    let (_, next) = atom(body, start);
    let (font, next) = atom(body, next);
    let (leading, _) = atom(body, next);
    let size = Size {
        points: points(font)?,
        leading: points(leading)?,
    };
    (size.points > 0.0 && size.leading > 0.0).then_some(size)
}

/// Track brace scope so a title's LARGE size does not leak into its authors.
fn size_at(body: &str, marker: &str, sizes: &HashMap<String, Size>, normal: Size) -> Option<Size> {
    let mut current = normal;
    let mut stack = Vec::new();
    let mut cursor = 0;
    while cursor < body.len() {
        match body.as_bytes()[cursor] {
            b'{' => {
                stack.push(current);
                cursor += 1;
            }
            b'}' => {
                current = stack.pop().unwrap_or(normal);
                cursor += 1;
            }
            b'\\' => {
                let (token, next) = atom(body, cursor);
                if token == marker {
                    return Some(current);
                }
                if let Some(size) = sizes.get(token.trim_start_matches('\\')) {
                    current = *size;
                }
                // Control symbols such as \\ are not word tokens.
                cursor = next.max(cursor + 1);
            }
            _ => cursor += body[cursor..].chars().next()?.len_utf8(),
        }
    }
    None
}

/// Only interpret declarations whose effect is independent of counters,
/// conditionals or arbitrary TeX execution. Unknown commands leave the
/// complete heading style untouched instead of choosing a branch.
fn heading_format(
    body: &str,
    sizes: &HashMap<String, Size>,
    macros: &Macros,
    format: &mut HeadingFormat,
    depth: usize,
) -> Option<()> {
    if depth > 8 {
        return None;
    }
    let mut cursor = 0;
    let mut pending_size = None;
    while cursor < body.len() {
        let (token, next) = atom(body, cursor);
        if token.is_empty() {
            return body[cursor..].trim().is_empty().then_some(());
        }
        cursor = next;
        let name = token.strip_prefix('\\')?;
        if let Some(size) = sizes.get(name) {
            format.size = Some(*size);
            continue;
        }
        match name {
            "normalfont" | "rm" | "sf" | "tt" => {
                format.bold = Some(false);
                format.italic = Some(false);
            }
            "bf" => {
                format.bold = Some(true);
                format.italic = Some(false);
            }
            "it" | "sl" => {
                format.bold = Some(false);
                format.italic = Some(true);
            }
            "bfseries" => format.bold = Some(true),
            "mdseries" => format.bold = Some(false),
            "itshape" | "slshape" => format.italic = Some(true),
            "upshape" => format.italic = Some(false),
            "fontsize" => {
                let (font, next) = atom(body, cursor);
                let (leading, next) = atom(body, next);
                let size = Size {
                    points: points(font)?,
                    leading: points(leading)?,
                };
                if size.points <= 0.0 || size.leading <= 0.0 {
                    return None;
                }
                pending_size = Some(size);
                cursor = next;
            }
            "selectfont" => {
                if let Some(size) = pending_size.take() {
                    format.size = Some(size);
                }
            }
            // These declarations do not change the properties handled here.
            "raggedright" | "raggedleft" | "centering" | "rmfamily" | "sffamily" | "ttfamily"
            | "normalcolor" | "protect" | "relax" => {}
            _ => {
                let definition = macros.get(name).filter(|m| m.nargs == 0)?;
                heading_format(&definition.body, sizes, macros, format, depth + 1)?;
            }
        }
    }
    Some(())
}

fn section_format(
    body: &str,
    sizes: &HashMap<String, Size>,
    macros: &Macros,
) -> Option<HeadingFormat> {
    let body = body.trim().strip_prefix("\\@startsection")?;
    let mut cursor = 0;
    let mut style = "";
    for _ in 0..6 {
        let (argument, next) = atom(body, cursor);
        if next == cursor {
            return None;
        }
        style = argument;
        cursor = next;
    }
    if !body[cursor..].trim().is_empty() {
        return None;
    }
    let mut format = HeadingFormat::default();
    heading_format(style, sizes, macros, &mut format, 0)?;
    Some(format)
}

impl Typography {
    fn from_source(source: &str, base_dir: &str) -> Option<Self> {
        let definitions = format!(
            "{}\n{}",
            local_package_sources(source, base_dir),
            strip_comments(source)
        );
        let (macros, _) = collect_macros(&definitions);
        let normal = size_definition(&macros.get("normalsize")?.body)?;
        let sizes: HashMap<_, _> = macros
            .iter()
            .filter_map(|(name, definition)| {
                size_definition(&definition.body).map(|size| (name.clone(), size))
            })
            .collect();
        // Match the frontend's Word heading levels for chapter-based classes.
        let book = Regex::new(
            r"\\documentclass(?:\[[^\]]*\])?\{(?:book|report|memoir|scrbook|scrreprt)\}|\\chapter\b",
        )
        .is_match(source);
        let mut headings = [None; 5];
        for (name, level) in [
            ("section", if book { 2 } else { 1 }),
            ("subsection", if book { 3 } else { 2 }),
            ("subsubsection", if book { 4 } else { 3 }),
            ("paragraph", 4),
            ("subparagraph", 5),
        ] {
            if let Some(format) = macros
                .get(name)
                .and_then(|m| section_format(&m.body, &sizes, &macros))
            {
                headings[level - 1] = Some(format);
            }
        }
        let title = macros.get("@maketitle").or_else(|| macros.get("maketitle"));
        let times_package =
            Regex::new(r"\\(?:usepackage|RequirePackage)\s*(?:\[[^\]]*\])?\s*\{(?P<names>[^}]+)\}")
                .find_iter(&definitions)
                .into_iter()
                .any(|m| {
                    m.name("names")
                        .unwrap()
                        .split(',')
                        .any(|p| p.trim() == "times")
                });
        let times_family = macros
            .get("rmdefault")
            .is_some_and(|m| m.body.trim() == "ptm");
        let paragraph_after =
            Regex::new(r"\\setlength\s*\{\s*\\parskip\s*\}\s*\{(?P<value>[^}]+)\}")
                .find_iter(&definitions)
                .into_iter()
                .filter_map(|m| points(m.name("value").unwrap()))
                .next_back();
        Some(Self {
            normal,
            title: title.and_then(|m| size_at(&m.body, "\\@title", &sizes, normal)),
            author: title.and_then(|m| size_at(&m.body, "\\@author", &sizes, normal)),
            headings,
            footnote: sizes.get("footnotesize").copied(),
            font: (times_package || times_family).then_some("Times New Roman"),
            paragraph_after,
        })
    }
}

fn w(name: &str) -> String {
    format!("{{http://schemas.openxmlformats.org/wordprocessingml/2006/main}}{name}")
}

fn child<'a>(parent: &'a mut Element, name: &str) -> &'a mut Element {
    if parent.find(&w(name)).is_none() {
        parent.append(Element::new(&w(name)));
    }
    parent.find_mut(&w(name)).unwrap()
}

fn set_size(rpr: &mut Element, size: Size) {
    for name in ["sz", "szCs"] {
        child(rpr, name).set(&w("val"), ((size.points * 2.0).round() as i64).to_string());
    }
}

fn set_toggle(rpr: &mut Element, property: &str, value: bool) {
    if rpr.find(&w(property)).is_none() {
        let preceding: &[&str] = if property == "b" {
            &["rStyle", "rFonts"]
        } else {
            &["rStyle", "rFonts", "b", "bCs"]
        };
        let position = rpr
            .children
            .iter()
            .position(|e| !preceding.iter().any(|name| e.tag() == w(name)))
            .unwrap_or(rpr.children.len());
        // Keep the run property order: bold/italic precede font size.
        rpr.insert(position, Element::new(&w(property)));
    }
    child(rpr, property).set(&w("val"), if value { "1" } else { "0" });
}

fn set_leading(ppr: &mut Element, size: Size) {
    if ppr.find(&w("spacing")).is_none() {
        // pPr is an ordered sequence. In particular, centered title styles
        // already contain jc, so appending spacing would make Word repair
        // the style even though permissive renderers display it.
        let following = [
            "ind",
            "contextualSpacing",
            "mirrorIndents",
            "suppressOverlap",
            "jc",
            "textDirection",
            "textAlignment",
            "textboxTightWrap",
            "outlineLvl",
            "divId",
            "cnfStyle",
            "rPr",
            "sectPr",
            "pPrChange",
        ];
        let position = ppr
            .children
            .iter()
            .position(|node| following.iter().any(|name| node.tag() == w(name)))
            .unwrap_or(ppr.children.len());
        ppr.insert(position, Element::new(&w("spacing")));
    }
    let spacing = child(ppr, "spacing");
    spacing.set(
        &w("line"),
        ((size.leading * 20.0).round() as i64).to_string(),
    );
    // A minimum lets tall native equations expand instead of clipping.
    spacing.set(&w("lineRule"), "atLeast");
}

/// The source-aware typography path follows TeX's ordinary justified prose.
/// Pass this as a paragraph fallback rather than changing Normal: table cells
/// and explicitly aligned environments must keep their own alignment.
pub(crate) fn body_alignment(source: &str, base_dir: &str) -> Option<String> {
    Typography::from_source(source, base_dir).map(|_| "justify".into())
}

/// Preserve statically declared run-in headings without guessing at arbitrary
/// TeX dimensions. A negative after-skip means horizontal space; the backend
/// currently supports the common one-em form only.
pub(crate) fn run_in_heading_levels(source: &str, base_dir: &str) -> Vec<i64> {
    let definitions = format!(
        "{}\n{}",
        local_package_sources(source, base_dir),
        strip_comments(source)
    );
    let (macros, _) = collect_macros(&definitions);
    let book = Regex::new(
        r"\\documentclass(?:\[[^\]]*\])?\{(?:book|report|memoir|scrbook|scrreprt)\}|\\chapter\b",
    )
    .is_match(source);
    let mut levels = Vec::new();
    for (name, level) in [
        ("section", if book { 2 } else { 1 }),
        ("subsection", if book { 3 } else { 2 }),
        ("subsubsection", if book { 4 } else { 3 }),
        ("paragraph", 4),
        ("subparagraph", 5),
    ] {
        // In chapter-based classes the current IR maps both subsubsection and
        // paragraph to level 4. Do not hide either kind without an unambiguous
        // source-command identity.
        if book && level == 4 {
            continue;
        }
        let Some(definition) = macros.get(name) else {
            continue;
        };
        let Some(body) = definition.body.trim().strip_prefix("\\@startsection") else {
            continue;
        };
        let mut cursor = 0;
        let mut after = "";
        for index in 0..5 {
            let (argument, next) = atom(body, cursor);
            if next == cursor {
                break;
            }
            if index == 4 {
                after = argument;
            }
            cursor = next;
        }
        if after.split_whitespace().collect::<String>() == "-1em" {
            levels.push(level);
        }
    }
    levels.sort_unstable();
    levels.dedup();
    levels
}

pub(crate) fn apply_styles(styles: &[u8], source: &str, base_dir: &str) -> Vec<u8> {
    let Some(typography) = Typography::from_source(source, base_dir) else {
        return styles.to_vec();
    };
    let Ok(mut root) = fromstring(styles) else {
        return styles.to_vec();
    };
    let Some(defaults) = root.find_mut(&w("docDefaults")) else {
        return styles.to_vec();
    };
    let rpr = child(child(defaults, "rPrDefault"), "rPr");
    set_size(rpr, typography.normal);
    if let Some(font) = typography.font {
        for name in ["ascii", "hAnsi", "cs"] {
            child(rpr, "rFonts").set(&w(name), font);
        }
    }
    let ppr = child(child(defaults, "pPrDefault"), "pPr");
    set_leading(ppr, typography.normal);
    if let Some(after) = typography.paragraph_after {
        child(ppr, "spacing").set(&w("after"), ((after * 20.0).round() as i64).to_string());
    }
    for (id, size) in [("Title", typography.title), ("Subtitle", typography.author)] {
        let Some(size) = size else {
            continue;
        };
        let Some(style) = root
            .children
            .iter_mut()
            .find(|e| e.get(&w("styleId")) == Some(id))
        else {
            continue;
        };
        let rpr = child(style, "rPr");
        set_size(rpr, size);
        if id == "Subtitle" {
            child(rpr, "i").set(&w("val"), "0");
        }
        set_leading(child(style, "pPr"), size);
    }
    for (index, format) in typography.headings.iter().enumerate() {
        let Some(format) = format else {
            continue;
        };
        let id = format!("Heading{}", index + 1);
        let Some(style) = root
            .children
            .iter_mut()
            .find(|e| e.get(&w("styleId")) == Some(id.as_str()))
        else {
            continue;
        };
        if let Some(size) = format.size {
            set_size(child(style, "rPr"), size);
            set_leading(child(style, "pPr"), size);
        }
        for (property, value) in [("b", format.bold), ("i", format.italic)] {
            if let Some(value) = value {
                set_toggle(child(style, "rPr"), property, value);
            }
        }
    }
    if let Some(size) = typography.footnote {
        if let Some(style) = root
            .children
            .iter_mut()
            .find(|e| e.get(&w("styleId")) == Some("FootnoteText"))
        {
            set_size(child(style, "rPr"), size);
            set_leading(child(style, "pPr"), size);
        }
    }
    serialize(&root).unwrap_or_else(|_| styles.to_vec())
}
