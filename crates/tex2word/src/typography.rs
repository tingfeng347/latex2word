//! Preserve explicit, statically readable font sizes from local TeX styles.

use std::collections::HashMap;
use std::path::Path;

use tex2word_frontend::conditionals::resolve_conditionals;
use tex2word_frontend::macros::{collect_macros, local_package_sources, read_balanced, Macros};
use tex2word_frontend::preprocess::{normalize_shortverbs, strip_comments};
use tex2word_ir::re::Regex;
use tex2word_ir::DocumentMeta;
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::{serialize, Element};

use crate::resolved_layout::{ResolvedFont, ResolvedTypography};

#[derive(Clone, Copy, PartialEq)]
struct Size {
    points: f64,
    leading: f64,
}

#[derive(Clone, Copy, Default, PartialEq)]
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

/// Keep examples and comments from changing the chapter-based heading map.
/// The literal forms match the frontend's protected command vocabulary.
pub(crate) fn book_source(source: &str) -> bool {
    let normalized = normalize_shortverbs(source);
    let source = normalized.as_str();
    let literal = Regex::new(concat!(
        r"\\begin\s*\{(?P<env>verbatim\*?|Verbatim\*?|lstlisting|minted|BVerbatim|LVerbatim)\}",
        r"|\\(?P<inline>verb\*?|Verb)(?![A-Za-z@])"
    ));
    let mut masked = String::with_capacity(source.len());
    let mut copied = 0;
    let mut scan = 0;
    while let Some(m) = literal.search_from(source, scan) {
        let escaped = source[..m.start()]
            .bytes()
            .rev()
            .take_while(|b| *b == b'\\')
            .count()
            % 2
            != 0;
        let line_start = source[..m.start()].rfind('\n').map_or(0, |i| i + 1);
        let commented = source[line_start..m.start()]
            .char_indices()
            .any(|(offset, ch)| {
                ch == '%'
                    && source[line_start..line_start + offset]
                        .bytes()
                        .rev()
                        .take_while(|b| *b == b'\\')
                        .count()
                        % 2
                        == 0
            });
        if escaped || commented {
            scan = m.end();
            continue;
        }
        let end = if let Some(env) = m.name("env").filter(|s| !s.is_empty()) {
            let closing = format!("\\end{{{env}}}");
            source[m.end()..]
                .find(&closing)
                .map(|i| m.end() + i + closing.len())
        } else {
            source[m.end()..].chars().next().and_then(|delimiter| {
                if delimiter.is_whitespace() || delimiter.is_alphabetic() {
                    return None;
                }
                let start = m.end() + delimiter.len_utf8();
                let close = source[start..].find(delimiter)?;
                (!source[start..start + close].contains('\n'))
                    .then_some(start + close + delimiter.len_utf8())
            })
        };
        let Some(end) = end else {
            scan = m.end();
            continue;
        };
        masked.push_str(&source[copied..m.start()]);
        masked.push('\n');
        copied = end;
        scan = end;
    }
    masked.push_str(&source[copied..]);
    Regex::new(
        r"\\documentclass(?:\[[^\]]*\])?\{(?:book|report|memoir|scrbook|scrreprt)\}|\\chapter\b",
    )
    .is_match(&strip_comments(&masked))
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
        let book = book_source(source);
        let mut headings = [None; 5];
        let mut ambiguous = [false; 5];
        for (name, level) in [
            ("section", if book { 2 } else { 1 }),
            ("subsection", if book { 3 } else { 2 }),
            ("subsubsection", if book { 4 } else { 3 }),
            ("paragraph", if book { 5 } else { 4 }),
            ("subparagraph", if book { 5 } else { 4 }),
        ] {
            if let Some(format) = macros
                .get(name)
                .and_then(|m| section_format(&m.body, &sizes, &macros))
            {
                if headings[level - 1].is_some_and(|existing| existing != format) {
                    ambiguous[level - 1] = true;
                }
                if !ambiguous[level - 1] {
                    headings[level - 1] = Some(format);
                } else {
                    headings[level - 1] = None;
                }
            }
        }
        let title = macros.get("@maketitle").or_else(|| macros.get("maketitle"));
        let font = declared_main_font(&definitions, &macros);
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
            font,
            paragraph_after,
        })
    }
}

fn declared_main_font(definitions: &str, macros: &Macros) -> Option<&'static str> {
    let times_package =
        Regex::new(r"\\(?:usepackage|RequirePackage)\s*(?:\[[^\]]*\])?\s*\{(?P<names>[^}]+)\}")
            .find_iter(definitions)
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
    (times_package || times_family).then_some("Times New Roman")
}

fn source_main_font(source: &str, base_dir: &str) -> Option<&'static str> {
    let definitions = format!(
        "{}\n{}",
        local_package_sources(source, base_dir),
        strip_comments(source)
    );
    let (macros, _) = collect_macros(&definitions);
    declared_main_font(&definitions, &macros)
}

/// Stock PSNFSS times selects pcr (Courier) for typewriter text as well as
/// ptm for prose. Keep that declaration instead of leaving generated code
/// runs in an unrelated, potentially unavailable Consolas family. Unknown
/// classes/packages and explicit font redefinitions retain the old fallback.
pub(crate) fn source_mono_font(source: &str, base_dir: &str) -> Option<&'static str> {
    let source = strip_comments(source);
    // Package-looking examples in the body and unevaluated macro arguments
    // cannot establish an import. Collect definitions without executing their
    // bodies, and inspect only top-level preamble declarations. An invoked
    // user macro or conditional is outside this small proof and fails closed.
    let begin = Regex::new(r"\\begin\s*\{document\}").search(&source)?;
    let (macros, program) = collect_macros(&source[..begin.start()]);
    let declaration =
        Regex::new(r"\\(?:documentclass|usepackage|RequirePackage)\s*(?:\[[^\]]*\])?\s*\{[^}]*\}");
    let mut active = String::new();
    let mut cursor = 0;
    while cursor < program.len() {
        if program.as_bytes()[cursor] == b'{' {
            let (_, end) = read_balanced(&program, cursor);
            if end <= cursor {
                return None;
            }
            cursor = end;
            continue;
        }
        if program.as_bytes()[cursor] != b'\\' {
            cursor += program[cursor..].chars().next()?.len_utf8();
            continue;
        }
        let start = cursor;
        cursor += 1;
        let name_start = cursor;
        while program
            .as_bytes()
            .get(cursor)
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'@')
        {
            cursor += 1;
        }
        let name = &program[name_start..cursor];
        if name.is_empty() {
            cursor += program[cursor..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if macros.contains_key(name)
            || name.starts_with("if")
            || matches!(
                name,
                "else"
                    | "fi"
                    | "begin"
                    | "end"
                    | "verb"
                    | "Verb"
                    | "catcode"
                    | "let"
                    | "begingroup"
                    | "endgroup"
                    | "endinput"
                    | "input"
                    | "include"
                    | "InputIfFileExists"
                    | "IfFileExists"
            )
        {
            return None;
        }
        if let Some(matched) = declaration.match_at(&program, start) {
            active.push_str(&program[start..matched.end()]);
            active.push('\n');
            cursor = matched.end();
        }
    }
    let class = Regex::new(r"\\documentclass\s*(?:\[[^\]]*\])?\s*\{([^}]*)\}").search(&active)?;
    let class = class.group_str(1).trim();
    if !matches!(class, "article" | "report" | "book")
        || Path::new(base_dir).join(format!("{class}.cls")).exists()
        || !local_package_sources(&source, base_dir).is_empty()
        || Regex::new(r"\\(?:ttdefault|setmonofont|newfontfamily|fontspec|AtBeginDocument|AddToHook|patchcmd|pretocmd|apptocmd|csname)\b").is_match(&source)
    {
        return None;
    }
    let packages = Regex::new(r"\\(?:usepackage|RequirePackage)\s*(?:\[[^\]]*\])?\s*\{([^}]*)\}");
    let mut times = false;
    for package in packages.find_iter(&active) {
        for name in package.group_str(1).split(',').map(str::trim) {
            if !matches!(
                name,
                "geometry"
                    | "times"
                    | "xcolor"
                    | "color"
                    | "natbib"
                    | "url"
                    | "booktabs"
                    | "amsmath"
                    | "amssymb"
                    | "amsfonts"
                    | "graphicx"
                    | "tikz"
                    | "pgf"
                    | "balance"
                    | "hyperref"
                    | "fontenc"
                    | "inputenc"
                    | "textcomp"
            ) {
                return None;
            }
            times |= name == "times";
        }
    }
    times.then_some("Courier New")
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

fn paragraph_spacing(ppr: &mut Element) -> &mut Element {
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
    child(ppr, "spacing")
}

fn set_leading(ppr: &mut Element, size: Size) {
    let spacing = paragraph_spacing(ppr);
    spacing.set(
        &w("line"),
        ((size.leading * 20.0).round() as i64).to_string(),
    );
    // A minimum lets tall native equations expand instead of clipping.
    spacing.set(&w("lineRule"), "atLeast");
}

/// Source-generated captions and quotations use upright text. Apply each
/// bundled default only when its native style is used; callers retain reference-doc
/// ownership and apply any source-resolved role overrides afterwards.
pub(crate) fn apply_used_upright_defaults(styles: &[u8], document: &[u8]) -> Vec<u8> {
    let upright_styles = ["Caption", "Quote"];
    if !upright_styles
        .iter()
        .any(|id| document.windows(id.len()).any(|text| text == id.as_bytes()))
    {
        return styles.to_vec();
    }
    let Ok(document) = fromstring(document) else {
        return styles.to_vec();
    };
    let used: Vec<_> = upright_styles
        .into_iter()
        .filter(|id| {
            document
                .iter(Some(&w("pStyle")))
                .iter()
                .any(|style| style.get(&w("val")) == Some(*id))
        })
        .collect();
    if used.is_empty() {
        return styles.to_vec();
    }
    let Ok(mut root) = fromstring(styles) else {
        return styles.to_vec();
    };
    let mut changed = false;
    for id in used {
        let Some(style) = root
            .children
            .iter_mut()
            .find(|style| style.get(&w("styleId")) == Some(id))
        else {
            continue;
        };
        if let Some(properties) = style.find_mut(&w("rPr")) {
            let before = properties.children.len();
            properties.children.retain(|property| !property.is(&w("i")));
            changed |= properties.children.len() != before;
        }
    }
    if changed {
        serialize(&root).unwrap_or_else(|_| styles.to_vec())
    } else {
        styles.to_vec()
    }
}

/// The standard article class has fixed maketitle and caption skips. Apply
/// them only with executed font/layout evidence and a narrowly audited stock
/// source: arbitrary classes, title packages, layout patches and richer title
/// metadata must not inherit these assumptions. Dimensions use Word points,
/// so callers supply the validated normal em rather than a rounded style size.
pub(crate) fn apply_standard_article_title_skips(
    document: &[u8],
    source: &str,
    base_dir: &str,
    meta: &DocumentMeta,
    normal_points: f64,
) -> Vec<u8> {
    if !normal_points.is_finite()
        || !(1.0..=100.0).contains(&normal_points)
        || meta.authors.len() != 1
        || !meta.affiliations.is_empty()
        || !meta.front_notes.is_empty()
        || meta.subtitle.as_ref().is_some_and(|s| !s.is_empty())
        || !meta.date.as_ref().is_some_and(Vec::is_empty)
        || Path::new(base_dir).join("article.cls").is_file()
    {
        return document.to_vec();
    }
    let source = strip_comments(source);
    let Some(class) =
        Regex::new(r"\\documentclass\s*(?:\[([^\]]*)\])?\s*\{([^}]*)\}").search(&source)
    else {
        return document.to_vec();
    };
    if class.group_str(2).trim() != "article"
        || class
            .group_str(1)
            .split(',')
            .any(|option| option.trim() == "titlepage")
    {
        return document.to_vec();
    }
    let local = local_package_sources(&source, base_dir);
    let definitions = format!("{local}\n{source}");
    let (macros, _) = collect_macros(&definitions);
    if ["maketitle", "@maketitle", "@makecaption", "center", "trivlist"]
        .iter().any(|name| macros.contains_key(*name))
        || Regex::new(r"\\(?:patchcmd|pretocmd|apptocmd|AddToHook|abovecaptionskip|belowcaptionskip|topsep|partopsep|parsep|parskip|baselinestretch|linespread)\b").is_match(&definitions)
    {
        return document.to_vec();
    }
    // These packages are audited not to redefine article's title/caption
    // layout. Unknown packages conservatively keep the existing native form.
    let packages = Regex::new(r"\\(?:usepackage|RequirePackage)\s*(?:\[[^\]]*\])?\s*\{([^}]*)\}");
    if packages.find_iter(&definitions).iter().any(|package| {
        package.group_str(1).split(',').map(str::trim).any(|name| {
            !matches!(
                name,
                "geometry"
                    | "times"
                    | "xcolor"
                    | "color"
                    | "natbib"
                    | "url"
                    | "booktabs"
                    | "amsmath"
                    | "amssymb"
                    | "amsfonts"
                    | "graphicx"
                    | "tikz"
                    | "pgf"
                    | "balance"
                    | "hyperref"
                    | "fontenc"
                    | "inputenc"
                    | "textcomp"
            )
        })
    }) {
        return document.to_vec();
    }
    let Ok(mut root) = fromstring(document) else {
        return document.to_vec();
    };
    let Some(body) = root.find_mut(&w("body")) else {
        return document.to_vec();
    };
    let role = |paragraph: &Element| {
        paragraph
            .find_path(&[&w("pPr"), &w("pStyle")])
            .and_then(|style| style.get(&w("val")))
            .map(str::to_owned)
    };
    let titles: Vec<_> = body
        .children
        .iter()
        .enumerate()
        .filter(|(_, paragraph)| role(paragraph).as_deref() == Some("Title"))
        .map(|(index, _)| index)
        .collect();
    let authors: Vec<_> = body
        .children
        .iter()
        .enumerate()
        .filter(|(_, paragraph)| role(paragraph).as_deref() == Some("Subtitle"))
        .map(|(index, _)| index)
        .collect();
    let ([title], [author]) = (titles.as_slice(), authors.as_slice()) else {
        return document.to_vec();
    };
    if title >= author {
        return document.to_vec();
    }
    let twips = |points: f64| ((points * 20.0).round() as i64).to_string();
    let spacing = paragraph_spacing(child(&mut body.children[*title], "pPr"));
    spacing.set(&w("before"), twips(2.0 * normal_points));
    spacing.set(&w("after"), twips(1.5 * normal_points));
    let spacing = paragraph_spacing(child(&mut body.children[*author], "pPr"));
    // Explicit empty date: the source still executes its preceding 1em skip
    // and the final 1.5em maketitle skip. No blank native paragraph is needed.
    spacing.set(&w("after"), twips(2.5 * normal_points));
    for block in &mut body.children {
        let top_table = block
            .find_path(&[&w("sdtPr"), &w("tag")])
            .and_then(|tag| tag.get(&w("val")))
            .is_some_and(|tag| tag.starts_with(tex2word_backend::document::TOP_TABLE_SDT_PREFIX));
        if !top_table {
            continue;
        }
        if let Some(caption) = block
            .find_mut(&w("sdtContent"))
            .and_then(|content| content.children.first_mut())
        {
            if role(caption).as_deref() == Some("Caption") {
                let spacing = paragraph_spacing(child(caption, "pPr"));
                spacing.set(&w("before"), twips(10.0 * 72.0 / 72.27));
                spacing.set(&w("after"), "0");
            }
        }
    }
    serialize(&root).unwrap_or_else(|_| document.to_vec())
}

/// The source-aware typography path follows TeX's ordinary justified prose.
/// Pass this as a paragraph fallback rather than changing Normal: table cells
/// and explicitly aligned environments must keep their own alignment.
pub(crate) fn body_alignment(source: &str, base_dir: &str) -> Option<String> {
    Typography::from_source(source, base_dir).map(|_| "justify".into())
}

/// Override only the evaluated normal size/leading, preserving independent
/// title/heading decisions and all font-family choices. TeX font names are
/// deliberately not guessed as installed Word font-family names.
pub(crate) fn apply_resolved_normal(
    styles: &[u8],
    points: f64,
    leading: f64,
    paragraph_after: Option<i64>,
) -> Vec<u8> {
    let Ok(mut root) = fromstring(styles) else {
        return styles.to_vec();
    };
    let Some(defaults) = root.find_mut(&w("docDefaults")) else {
        return styles.to_vec();
    };
    let size = Size { points, leading };
    set_size(child(child(defaults, "rPrDefault"), "rPr"), size);
    set_leading(child(child(defaults, "pPrDefault"), "pPr"), size);
    if let Some(after) = paragraph_after {
        child(child(child(defaults, "pPrDefault"), "pPr"), "spacing")
            .set(&w("after"), after.to_string());
    }
    serialize(&root).unwrap_or_else(|_| styles.to_vec())
}

pub(crate) fn role_style(role: &str, book: bool) -> Option<&'static str> {
    match role {
        "footnote" => Some("FootnoteText"),
        "title" => Some("Title"),
        "author" => Some("Subtitle"),
        "part" | "chapter" => Some("Heading1"),
        "section" => Some(if book { "Heading2" } else { "Heading1" }),
        "subsection" => Some(if book { "Heading3" } else { "Heading2" }),
        "subsubsection" => Some(if book { "Heading4" } else { "Heading3" }),
        "paragraph" | "subparagraph" => Some(if book { "Heading5" } else { "Heading4" }),
        _ => None,
    }
}

fn same_role_font(a: &ResolvedFont, b: &ResolvedFont) -> bool {
    a.font_size_sp == b.font_size_sp
        && a.cjk_font_size_sp == b.cjk_font_size_sp
        && a.series == b.series
        && a.shape == b.shape
        && (a.baseline_skip_sp == 0
            || b.baseline_skip_sp == 0
            || a.baseline_skip_sp == b.baseline_skip_sp)
}

/// Executed samples are stronger evidence than static macro inspection, but
/// only uniform roles can safely update a document-wide Word style.
pub(crate) fn apply_resolved_roles(
    styles: &[u8],
    source: &str,
    typography: &ResolvedTypography,
    has_date: bool,
) -> (Vec<u8>, Vec<String>) {
    let mut warnings = Vec::new();
    let book = book_source(source);
    let mut blocked = Vec::new();
    for role in &typography.mixed_roles {
        warnings.push(format!(
            "mixed executed font samples for {role}; role typography was not applied"
        ));
        if let Some(id) = role_style(role, book) {
            blocked.push(id);
        }
    }
    for role in &typography.incomplete_roles {
        warnings.push(format!(
            "incomplete executed font observation for {role}; role typography was not applied"
        ));
        if let Some(id) = role_style(role, book) {
            blocked.push(id);
        }
    }
    let find = |role| {
        typography
            .uniform_roles
            .iter()
            .find(|(name, _)| name == role)
            .map(|(_, font)| font)
    };
    if has_date
        && find("date")
            .zip(find("author"))
            .is_some_and(|(a, b)| !same_role_font(a, b))
    {
        warnings.push("date and author typography differ but share Subtitle; only author typography was applied".into());
    }
    let Ok(mut root) = fromstring(styles) else {
        return (styles.to_vec(), warnings);
    };
    for id in [
        "Title",
        "Subtitle",
        "Heading1",
        "Heading2",
        "Heading3",
        "Heading4",
        "Heading5",
        "FootnoteText",
    ] {
        let samples: Vec<_> = typography
            .uniform_roles
            .iter()
            .filter(|(role, _)| role_style(role, book) == Some(id))
            .collect();
        let Some((_, font)) = samples.first().copied() else {
            continue;
        };
        if blocked.contains(&id)
            || samples
                .iter()
                .any(|(_, other)| !same_role_font(font, other))
        {
            warnings.push(format!(
                "executed roles sharing {id} have ambiguous typography; style was not changed"
            ));
            continue;
        }
        let Some(style) = root
            .children
            .iter_mut()
            .find(|e| e.get(&w("styleId")) == Some(id))
        else {
            continue;
        };
        let leading = samples
            .iter()
            .find_map(|(_, sample)| sample.leading_points());
        let size = Size {
            points: font.font_points(),
            leading: leading.unwrap_or(0.0),
        };
        set_size(child(style, "rPr"), size);
        if leading.is_some() {
            set_leading(child(style, "pPr"), size);
        }
        let bold = match font.series.as_str() {
            "m" => Some(false),
            "b" | "bx" => Some(true),
            other => {
                warnings.push(format!("unmapped executed font series {other} for {id}; existing bold property was preserved"));
                None
            }
        };
        let italic = match font.shape.as_str() {
            "n" => Some(false),
            "it" | "sl" => Some(true),
            other => {
                warnings.push(format!("unmapped executed font shape {other} for {id}; existing italic property was preserved"));
                None
            }
        };
        for (property, value) in [("b", bold), ("i", italic)] {
            if let Some(value) = value {
                set_toggle(child(style, "rPr"), property, value);
            }
        }
    }
    (
        serialize(&root).unwrap_or_else(|_| styles.to_vec()),
        warnings,
    )
}

/// Preserve statically declared run-in headings without guessing at arbitrary
/// TeX dimensions. A negative after-skip means horizontal space; the backend
/// currently supports the common one-em form only.
pub(crate) fn run_in_heading_levels(source: &str, base_dir: &str) -> Vec<i64> {
    let class_source = local_class_source(source, base_dir);
    let definitions = format!(
        "{}\n{}\n{}",
        local_package_sources(source, base_dir),
        class_source,
        strip_comments(source)
    );
    let (macros, _) = collect_macros(&definitions);
    let book = book_source(source);
    let mut states = Vec::new();
    for (name, level) in [
        ("section", if book { 2 } else { 1 }),
        ("subsection", if book { 3 } else { 2 }),
        ("subsubsection", if book { 4 } else { 3 }),
        ("paragraph", if book { 5 } else { 4 }),
        ("subparagraph", if book { 5 } else { 4 }),
    ] {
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
        states.push((
            level,
            matches!(
                after.split_whitespace().collect::<String>().as_str(),
                "-1em" | "-1\\zw"
            ),
        ));
    }
    // Paragraph and subparagraph share an IR level. If their declarations
    // disagree, do not turn a block heading into a run-in heading by style.
    let mut levels: Vec<_> = states
        .iter()
        .filter(|(level, run_in)| {
            *run_in && states.iter().all(|(other, state)| other != level || *state)
        })
        .map(|(level, _)| *level)
        .collect();
    levels.sort_unstable();
    levels.dedup();
    levels
}

/// Load the document's local class so heading declarations supplied by a
/// Japanese class are available to the conservative typography scanner.
/// Fixed class options are applied before resolving conditionals and collecting
/// macros. Unprovable option programs are excluded from this style inference.
fn local_class_source(source: &str, base_dir: &str) -> String {
    let preamble = source.split(r"\begin{document}").next().unwrap_or(source);
    let preamble = strip_comments(preamble);
    let class = Regex::new(r"\\documentclass\s*(?:\[(?P<options>[^\]]*)\])?\s*\{(?P<name>[^}]+)\}")
        .search(&preamble);
    let Some(class) = class else {
        return String::new();
    };
    let name = class.name("name").unwrap_or("").trim();
    if name.is_empty() || name.contains(['/', '\\']) {
        return String::new();
    }
    let path = Path::new(base_dir).join(format!("{name}.cls"));
    let Ok(class_source) = std::fs::read_to_string(path) else {
        return String::new();
    };
    let class_source = strip_comments(&class_source);
    let Some(prepared) =
        apply_local_class_options(&class_source, class.name("options").unwrap_or(""))
    else {
        return String::new();
    };
    resolve_conditionals(&prepared, base_dir)
}

/// A class option handler is a deferred program, not an assignment at its
/// declaration. Support fixed literal names and run selected handlers only
/// at ProcessOptions; unsupported option programs cannot establish headings.
fn apply_local_class_options(source: &str, supplied: &str) -> Option<String> {
    fn group(source: &str, position: usize) -> Option<(&str, usize)> {
        let start = position + source[position..].len() - source[position..].trim_start().len();
        if source.as_bytes().get(start) != Some(&b'{') {
            return None;
        }
        let (body, end) = read_balanced(source, start);
        (source.as_bytes().get(end.checked_sub(1)?) == Some(&b'}')).then_some((body, end))
    }
    fn static_scope(text: &str, depth: &mut usize) -> bool {
        let mut chars = text.chars().peekable();
        let mut newif_argument = false;
        while let Some(ch) = chars.next() {
            match ch {
                '{' => *depth += 1,
                '}' => {
                    let Some(next) = depth.checked_sub(1) else {
                        return false;
                    };
                    *depth = next;
                }
                '\\' => {
                    let name: String = std::iter::from_fn(|| {
                        chars
                            .peek()
                            .is_some_and(|c| c.is_ascii_alphabetic() || *c == '@')
                            .then(|| chars.next().unwrap())
                    })
                    .collect();
                    if name.is_empty() {
                        chars.next();
                    }
                    if newif_argument {
                        newif_argument = false;
                    } else if *depth == 0 {
                        if name == "newif" {
                            newif_argument = true;
                        } else if name.starts_with("if")
                            || name.starts_with("If")
                            || name.starts_with("@if")
                        {
                            return false;
                        }
                    }
                }
                _ => {}
            }
        }
        true
    }
    fn append_body(out: &mut String, body: &str) -> Option<()> {
        if !static_scope(body, &mut 0) {
            return None;
        }
        out.push_str(body);
        out.push(' ');
        Some(())
    }

    let tokens = Regex::new(r"\\(DeclareOption|ExecuteOptions|ProcessOptions)(?![A-Za-z@])\*?");
    let literal = Regex::new(r"^[A-Za-z0-9][A-Za-z0-9.*=-]*$");
    let options: Vec<_> = supplied
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if options.iter().any(|name| !literal.is_match(name)) {
        return None;
    }
    let mut declarations: Vec<(&str, &str)> = Vec::new();
    let mut out = String::new();
    let mut cursor = 0;
    let mut depth = 0;
    while let Some(token) = tokens.search_from(source, cursor) {
        if !static_scope(&source[cursor..token.start()], &mut depth) || depth != 0 {
            return None;
        }
        out.push_str(&source[cursor..token.start()]);
        cursor = token.end();
        match token.group_str(1) {
            "DeclareOption" => {
                if token.as_str().ends_with('*') {
                    return None;
                }
                let (name, end) = group(source, cursor)?;
                let (body, end) = group(source, end)?;
                if !literal.is_match(name.trim()) || declarations.len() >= 256 {
                    return None;
                }
                if let Some(declaration) =
                    declarations.iter_mut().find(|(old, _)| *old == name.trim())
                {
                    declaration.1 = body;
                } else {
                    declarations.push((name.trim(), body));
                }
                cursor = end;
            }
            "ExecuteOptions" => {
                let (defaults, end) = group(source, cursor)?;
                for name in defaults.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    let (_, body) = declarations
                        .iter()
                        .find(|(declared, _)| *declared == name)?;
                    append_body(&mut out, body)?;
                }
                cursor = end;
            }
            "ProcessOptions" => {
                if options
                    .iter()
                    .any(|name| !declarations.iter().any(|(declared, _)| name == declared))
                {
                    return None;
                }
                if token.as_str().ends_with('*') {
                    for name in &options {
                        append_body(
                            &mut out,
                            declarations
                                .iter()
                                .find(|(declared, _)| name == declared)?
                                .1,
                        )?;
                    }
                } else {
                    for (name, body) in &declarations {
                        if options.contains(name) {
                            append_body(&mut out, body)?;
                        }
                    }
                }
            }
            _ => unreachable!(),
        }
    }
    out.push_str(&source[cursor..]);
    Some(out)
}

pub(crate) fn apply_styles(styles: &[u8], source: &str, base_dir: &str) -> Vec<u8> {
    let typography = Typography::from_source(source, base_dir);
    let font = typography
        .as_ref()
        .and_then(|typography| typography.font)
        .or_else(|| source_main_font(source, base_dir));
    if typography.is_none() && font.is_none() {
        return styles.to_vec();
    }
    let Ok(mut root) = fromstring(styles) else {
        return styles.to_vec();
    };
    let Some(defaults) = root.find_mut(&w("docDefaults")) else {
        return styles.to_vec();
    };
    let rpr = child(child(defaults, "rPrDefault"), "rPr");
    if let Some(typography) = &typography {
        set_size(rpr, typography.normal);
    }
    if let Some(font) = font {
        for name in ["ascii", "hAnsi", "cs"] {
            child(rpr, "rFonts").set(&w(name), font);
        }
    }
    if let Some(typography) = &typography {
        let ppr = child(child(defaults, "pPrDefault"), "pPr");
        set_leading(ppr, typography.normal);
        if let Some(after) = typography.paragraph_after {
            child(ppr, "spacing").set(&w("after"), ((after * 20.0).round() as i64).to_string());
        }
    }
    for (id, size) in typography
        .as_ref()
        .into_iter()
        .flat_map(|typography| [("Title", typography.title), ("Subtitle", typography.author)])
    {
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
    for (index, format) in typography
        .as_ref()
        .map(|typography| typography.headings.iter())
        .into_iter()
        .flatten()
        .enumerate()
    {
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
    if let Some(size) = typography
        .as_ref()
        .and_then(|typography| typography.footnote)
    {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_article_title_skips_preserve_text_fields_and_section_ownership() {
        use tex2word_backend::{DocumentWriter, WriterOptions};
        use tex2word_ir::{
            AbstractSection, Block, ConversionReport, Document, Inline, Paragraph, Table,
        };
        let source = r"\documentclass[10pt,twocolumn]{article}\usepackage{times,booktabs}\title{Title}\author{Author}\date{}\begin{document}\maketitle\end{document}";
        let document = Document {
            meta: DocumentMeta {
                title: Some(vec![Inline::text("Title")]),
                authors: vec![vec![Inline::text("Author")]],
                date: Some(vec![]),
                columns: 2,
                ..Default::default()
            },
            blocks: vec![
                Block::AbstractSection(AbstractSection {
                    source_environment: "abstract".into(),
                    title: Some(vec![Inline::text("Abstract")]),
                    blocks: vec![Block::Paragraph(Paragraph {
                        inlines: vec![Inline::text("Summary")],
                        ..Default::default()
                    })],
                    ..Default::default()
                }),
                Block::Table(Table {
                    float_placement: Some("t".into()),
                    caption: Some(vec![Inline::text("Caption")]),
                    ..Default::default()
                }),
            ],
            ..Default::default()
        };
        let mut report = ConversionReport::default();
        let original = DocumentWriter::new(
            &mut report,
            WriterOptions {
                columns: 2,
                ..Default::default()
            },
        )
        .build(&document)
        .unwrap();
        let applied = apply_standard_article_title_skips(
            &original,
            source,
            ".",
            &document.meta,
            10.0 * 72.0 / 72.27,
        );
        let before = fromstring(&original).unwrap();
        let after = fromstring(&applied).unwrap();
        let by_style = |id: &str| {
            after
                .iter(Some(&w("p")))
                .into_iter()
                .find(|paragraph| {
                    paragraph
                        .find_path(&[&w("pPr"), &w("pStyle")])
                        .and_then(|style| style.get(&w("val")))
                        == Some(id)
                })
                .unwrap()
        };
        let spacing = |id: &str| by_style(id).find_path(&[&w("pPr"), &w("spacing")]).unwrap();
        assert_eq!(spacing("Title").get(&w("before")), Some("399"));
        assert_eq!(spacing("Title").get(&w("after")), Some("299"));
        assert_eq!(spacing("Subtitle").get(&w("after")), Some("498"));
        assert_eq!(spacing("Caption").get(&w("before")), Some("199"));
        assert_eq!(spacing("Caption").get(&w("after")), Some("0"));
        for tag in ["t", "instrText", "fldChar", "sectPr", "tbl"] {
            assert_eq!(
                before.iter(Some(&w(tag))),
                after.iter(Some(&w(tag))),
                "{tag} must remain unchanged"
            );
        }
        for unsupported in [
            source.replace("times,booktabs", "titling"),
            source.replace("{article}", "{report}"),
            format!("{source}{}", r"\renewcommand{\@maketitle}{Custom}"),
            source.replace("twocolumn", "twocolumn,titlepage"),
        ] {
            assert_eq!(
                apply_standard_article_title_skips(
                    &original,
                    &unsupported,
                    ".",
                    &document.meta,
                    10.0
                ),
                original
            );
        }
    }

    #[test]
    fn source_font_package_applies_even_when_class_sizes_are_not_statically_readable() {
        let source = r"\documentclass[10pt]{article}
\usepackage{times}
\begin{document}Text.\end{document}";
        let styles = tex2word_backend::templates::load_styles_xml();
        let applied = fromstring(&apply_styles(&styles, source, ".")).unwrap();
        let fonts = applied
            .find_path(&[&w("docDefaults"), &w("rPrDefault"), &w("rPr"), &w("rFonts")])
            .unwrap();
        for slot in ["ascii", "hAnsi", "cs"] {
            assert_eq!(fonts.get(&w(slot)), Some("Times New Roman"));
        }
        let size = applied
            .find_path(&[&w("docDefaults"), &w("rPrDefault"), &w("rPr"), &w("sz")])
            .unwrap();
        assert_eq!(size.get(&w("val")), Some("22"));
    }

    #[test]
    fn class_option_program_preserves_execution_order_and_defaults() {
        let declarations =
            r"\DeclareOption{first}{A}\DeclareOption{second}{B}\ExecuteOptions{first}";
        assert_eq!(
            apply_local_class_options(
                &format!(r"{declarations}X\ProcessOptions Y"),
                "second,first"
            )
            .map(|s| s.split_whitespace().collect::<String>()),
            Some("AXABY".to_string()),
        );
        assert_eq!(
            apply_local_class_options(
                &format!(r"{declarations}X\ProcessOptions* Y"),
                "second,first"
            )
            .map(|s| s.split_whitespace().collect::<String>()),
            Some("AXBAY".to_string()),
        );
    }

    #[test]
    fn uncertain_class_option_program_cannot_establish_heading_state() {
        for program in [
            r"\DeclareOption*{\@slidetrue}\ProcessOptions",
            r"\DeclareOption{\optionname}{\@slidetrue}\ProcessOptions",
            r"\ifunknown\DeclareOption{slide}{\@slidetrue}\fi\ProcessOptions",
            r"\newcommand{\configure}{\DeclareOption{slide}{\@slidetrue}}\ProcessOptions",
            r"\DeclareOption{slide}{\ifunknown\@slidetrue\fi}\ProcessOptions",
        ] {
            assert!(
                apply_local_class_options(program, "slide").is_none(),
                "{program}"
            );
        }
    }

    #[test]
    fn shared_paragraph_levels_keep_conflicting_formats_and_run_in_states_conservative() {
        for (class, level) in [("article", 4), ("book", 5)] {
            let declarations = format!(
                r"\documentclass{{{class}}}
\renewcommand{{\normalsize}}{{\@setfontsize\normalsize{{10}}{{12}}}}
\renewcommand{{\paragraph}}{{\@startsection{{paragraph}}{{4}}{{0pt}}{{1ex}}{{-1em}}{{\fontsize{{13}}{{15}}\selectfont}}}}"
            );
            assert_eq!(run_in_heading_levels(&declarations, "."), vec![level]);
            let conflicting = format!(
                r"{declarations}
\renewcommand{{\subparagraph}}{{\@startsection{{subparagraph}}{{5}}{{0pt}}{{1ex}}{{1ex}}{{\fontsize{{11}}{{13}}\selectfont}}}}"
            );
            assert!(run_in_heading_levels(&conflicting, ".").is_empty());
            let defaults = tex2word_backend::templates::load_styles_xml();
            let bytes = apply_styles(&defaults, &conflicting, ".");
            let styles = fromstring(&bytes).unwrap();
            let defaults = fromstring(&defaults).unwrap();
            let id = format!("Heading{level}");
            let get = |root: &Element| {
                root.children
                    .iter()
                    .find(|n| n.get(&w("styleId")) == Some(id.as_str()))
                    .cloned()
                    .unwrap()
            };
            assert_eq!(
                get(&styles),
                get(&defaults),
                "{class} shared heading formats must not overwrite one another"
            );
        }
    }

    #[test]
    fn literal_and_commented_chapters_do_not_shift_typography_or_run_in_levels() {
        let declarations = r"\documentclass{article}
\renewcommand{\normalsize}{\@setfontsize\normalsize{10}{12}}
\renewcommand{\section}{\@startsection{section}{1}{0pt}{1ex}{-1em}{\fontsize{13}{15}\selectfont\bfseries}}";
        for example in [
            "\n% \\chapter{commented}\n",
            r"\verb|\chapter{inline}|",
            r"\verb*+\documentclass{book}+",
            r"\Verb!\chapter{fancy}!",
            r"\MakeShortVerb{\|}|\chapter{short verb}|",
            r"\MakeShortVerb{\!}!\documentclass{book}!",
            r"\begin{verbatim}\chapter{example}\end{verbatim}",
            r"\begin{Verbatim*}\documentclass{report}\end{Verbatim*}",
            r"\begin{lstlisting}\chapter{example}\end{lstlisting}",
            r"\begin{minted}{tex}\chapter{example}\end{minted}",
            r"\begin{BVerbatim}\chapter{example}\end{BVerbatim}",
            r"\begin{LVerbatim}\chapter{example}\end{LVerbatim}",
        ] {
            let source = format!("{declarations}\n\\begin{{document}}{example}\\end{{document}}");
            assert!(!book_source(&source), "{example}");
            assert_eq!(run_in_heading_levels(&source, "."), vec![1], "{example}");
            let bytes = apply_styles(
                &tex2word_backend::templates::load_styles_xml(),
                &source,
                ".",
            );
            let styles = fromstring(&bytes).unwrap();
            let heading = styles
                .children
                .iter()
                .find(|n| n.get(&w("styleId")) == Some("Heading1"))
                .unwrap();
            assert_eq!(
                heading
                    .find_path(&[&w("rPr"), &w("sz")])
                    .unwrap()
                    .get(&w("val")),
                Some("26"),
                "{example}"
            );
        }
        assert!(book_source(
            r"\documentclass{report}\begin{document}Body.\end{document}"
        ));
        assert!(book_source(
            r"\documentclass{article}\begin{document}\chapter{Real}\end{document}"
        ));
    }
}
