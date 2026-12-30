//! Render TikZ/PGF pictures by compiling them with a TeX engine (port of
//! `backend/tikz.py`, extended): each picture of a figure is wrapped in a
//! `standalone` document, compiled with the engine that suits the document,
//! and the cropped PDF is rasterised by `raster` (poppler's `pdftoppm`).
//! Without an engine or a rasteriser, `render*` return `None` (before
//! compiling, as the reference does) and the writer explains why.

use std::sync::LazyLock;

use tex2word_ir::re::Regex;
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::{el, preserve_space, sub, text_el, Element};

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const WPG_NS: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingGroup";
const WPS_NS: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";
const EMU_PER_BP: f64 = 12_700.0;

/// xelatex/lualatex first: they honour fontspec/xeCJK for CJK node text.
const ENGINES: &[&str] = &["xelatex", "lualatex", "pdflatex"];

/// drawing environments we try to compile
pub const DRAWING_ENVS: &[&str] = &[
    "tikzpicture",
    "pgfpicture",
    "circuitikz",
    "tikzcd",
    "forest",
    "pspicture",
];

static KEEP_MACRO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^\s*\\(usetikzlibrary|usepgflibrary|usepgfplotslibrary|tikzset|pgfplotsset|",
        r"pgfdeclare\w*|definecolor|colorlet|newcommand|renewcommand|providecommand|",
        r"def|let|newif|DeclareMathOperator|newcounter|setlength|tikzstyle)\b"
    ))
});
static KEEP_USEPACKAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^\s*\\usepackage\b[^\n]*\{[^}]*\b",
        r"(tikz|pgfplots|pgfplotstable|pgf|pgfgantt|circuitikz|tikz-cd|forest|",
        r"amsmath|amssymb|amsfonts|amsthm|mathtools|mathrsfs|dsfont|bbm|stmaryrd|",
        r"xcolor|color|bm|siunitx|graphicx|tcolorbox|xstring|xspace|tudacolors|anyfontsize|",
        r"pifont|wasysym|marvosym|textcomp|fontawesome5|fontawesome|",
        r"natbib|cite)\b"
    ))
});
// Keep the image search path from the source document.  TikZ figures often
// use `\input`-ed drawing files that contain `\includegraphics`; dropping
// `\graphicspath` here makes those assets disappear in the standalone
// compilation even when the main document resolved them correctly.
static KEEP_GRAPHICSPATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\\graphicspath\b"));
static KEEP_LOCAL_PACKAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\\usepackage\b[^\n]*\{[^}]*[/\\][^}]*\}"));
static KEEP_PACKAGE_OPTIONS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\\PassOptionsToPackage\b"));
/// Text-font/encoding packages: kept for pdflatex so node text uses the
/// paper's font (and so label widths match the original layout).
static KEEP_PDF_FONT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^\s*\\usepackage\b[^\n]*\{[^}]*\b",
        r"(times|mathptmx|newtxtext|newtxmath|txfonts|helvet|courier|palatino|mathpazo|",
        r"lmodern|libertine|libertinus|charter|bookman|avant|fontenc|inputenc)\b"
    ))
});
static KEEP_FONT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*\\(usepackage\b[^\n]*\{(fontspec|xeCJK)\}|set(main|CJK\w*)font\b)")
});
static DROP_LAYOUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^\s*\\(?:re|provide)?newcommand\*?\s*\{?\s*\\",
        r"(?:head|foot|plainhead|plainfoot)rule(?:width)?\b",
        r"|^\s*\\(?:let|def)\s*\\(?:head|foot|plainhead|plainfoot)rule(?:width)?\b",
        r"|^\s*\\(?:pagestyle|thispagestyle|fancypagestyle|fancyhf|fancyhead|fancyfoot|",
        r"lhead|chead|rhead|lfoot|cfoot|rfoot|fancyheadoffset|fancyfootoffset|",
        r"titleformat|titlespacing)\b"
    ))
});
static PICTURE_BEGIN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"\\begin\{{({})\}}", DRAWING_ENVS.join("|"))));
static LOCAL_DEF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^\s*\\(definecolor|colorlet|tikzset|pgfplotsset|tikzstyle|usetikzlibrary|",
        r"pgfdeclare\w*|newcommand|renewcommand|providecommand|newlength|setlength|newdimen|def|let)\b"
    ))
});

pub use crate::tools::which;

/// First available TeX engine on PATH (xelatex preferred).
pub fn find_engine() -> Option<&'static str> {
    ENGINES.iter().copied().find(|e| which(e).is_some())
}

/// TeX engines on PATH, in preference order.
pub fn available_engines() -> Vec<&'static str> {
    ENGINES
        .iter()
        .copied()
        .filter(|e| which(e).is_some())
        .collect()
}

/// Pull the first `tikzpicture` (etc.) out of a figure's LaTeX source.
pub fn extract_picture(source: &str) -> Option<String> {
    extract_pictures(source).into_iter().next()
}

/// Every top-level drawing environment in a figure's source, in order.
///
/// A figure may stack several pictures (e.g. two `\input` TikZ files in one
/// `figure*`); each is compiled on its own. Nesting of the same environment
/// (a `tikzpicture` inside a node) is balanced, so the outer picture stays
/// whole.
pub fn extract_pictures(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(m) = PICTURE_BEGIN_RE.search_from(source, pos) {
        let env = m.group_str(1);
        let begin = format!("\\begin{{{env}}}");
        let end = format!("\\end{{{env}}}");
        let mut depth = 0usize;
        let mut i = m.start();
        let mut close = None;
        while i < source.len() {
            let rest = &source[i..];
            if rest.starts_with(&begin) {
                depth += 1;
                i += begin.len();
            } else if rest.starts_with(&end) {
                depth -= 1;
                i += end.len();
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            } else {
                i += rest.chars().next().map_or(1, char::len_utf8);
            }
        }
        match close {
            Some(stop) => {
                out.push(source[m.start()..stop].to_string());
                pos = stop;
            }
            None => break, // unbalanced: nothing compilable from here on
        }
    }
    out
}

/// Figure-local style/colour definitions outside the pictures (e.g. a
/// `\definecolor` just before an `\input` TikZ file) that the pictures need.
fn figure_definitions(source: &str) -> String {
    let mut rest = source.to_string();
    for pic in extract_pictures(source) {
        rest = rest.replacen(&pic, "\n", 1);
    }
    let lines = splitlines(&rest);
    let mut keep: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if !LOCAL_DEF.is_match(lines[i]) {
            i += 1;
            continue;
        }
        keep.push(lines[i]);
        let mut depth = brace_delta(lines[i]);
        i += 1;
        while depth > 0 && i < lines.len() {
            keep.push(lines[i]);
            depth += brace_delta(lines[i]);
            i += 1;
        }
    }
    keep.join("\n")
}

/// Net `{` minus `}` on a line, ignoring escaped `\{`/`\}`.
fn brace_delta(line: &str) -> i64 {
    let b = line.as_bytes();
    let mut depth = 0;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => {
                i += 2;
                continue;
            }
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    depth
}

/// `str.splitlines()`.
fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if matches!(
            c,
            '\n' | '\r'
                | '\x0b'
                | '\x0c'
                | '\x1c'
                | '\x1d'
                | '\x1e'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        ) {
            out.push(&s[start..i]);
            let mut end = i + c.len_utf8();
            if c == '\r' && matches!(it.peek(), Some((_, '\n'))) {
                it.next();
                end += 1;
            }
            start = end;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

fn filtered_preamble(preamble: &str, unicode_engine: bool) -> String {
    let lines = splitlines(preamble);
    let mut keep: Vec<&str> = Vec::new();
    let n = lines.len();
    let mut i = 0;
    while i < n {
        let line = lines[i];
        if DROP_LAYOUT.is_match(line) {
            i += 1;
            continue;
        }
        let matched = KEEP_USEPACKAGE.is_match(line)
            || KEEP_GRAPHICSPATH.is_match(line)
            || KEEP_LOCAL_PACKAGE.is_match(line)
            || KEEP_PACKAGE_OPTIONS.is_match(line)
            || KEEP_MACRO.is_match(line)
            || (unicode_engine && KEEP_FONT.is_match(line))
            || (!unicode_engine && KEEP_PDF_FONT.is_match(line));
        if !matched {
            i += 1;
            continue;
        }
        // capture the whole (possibly multi-line) definition
        keep.push(line);
        let mut depth = brace_delta(line);
        i += 1;
        while depth > 0 && i < n {
            keep.push(lines[i]);
            depth += brace_delta(lines[i]);
            i += 1;
        }
    }
    keep.join("\n")
}

/// Wrap a picture in a minimal `standalone` document for compilation.
pub fn build_standalone(picture: &str, preamble: &str, unicode_engine: bool) -> String {
    [
        r"\documentclass[border=2pt]{standalone}",
        r"\usepackage{tikz}",
        concat!(
            r"\usetikzlibrary{calc,positioning,arrows,arrows.meta,shapes,",
            r"shapes.geometric,decorations.pathmorphing,patterns,shadows,fit,backgrounds}"
        ),
        &filtered_preamble(preamble, unicode_engine),
        r"\begin{document}",
        picture,
        r"\end{document}",
        "",
    ]
    .join("\n")
}

/// Compile the first picture in `source` to a cropped PNG: `(png bytes, w, h)`.
pub fn render(source: &str, preamble: &str) -> Option<(Vec<u8>, i64, i64)> {
    let picture = extract_picture(source)?;
    render_picture(&picture, source, preamble, ".")
}

/// Pictures using saved boxes or remembered/overlay coordinates form one
/// drawing program. Compile them together so definitions, nodes and page
/// coordinates remain shared. Ordinary independent pictures stay stacked.
pub fn render_figure(
    source: &str,
    preamble: &str,
    base_dir: &str,
    text_width_emu: i64,
) -> Vec<Option<(Vec<u8>, i64, i64)>> {
    if needs_composition(source) {
        vec![render_program(
            source,
            preamble,
            base_dir,
            Some(text_width_emu),
            false,
        )]
    } else {
        extract_pictures(source)
            .iter()
            .map(|picture| render_picture(picture, source, preamble, base_dir))
            .collect()
    }
}

pub(crate) fn needs_composition(source: &str) -> bool {
    [
        "remember picture",
        "\\newtcbox",
        "\\newtcolorbox",
        "\\newsavebox",
    ]
    .iter()
    .any(|token| source.contains(token))
}

/// Remove the floating wrapper and its top-level caption/label. Word writes
/// those itself. Drawing-local commands and all nested groups are retained.
fn figure_body(source: &str) -> String {
    let wrapper = Regex::new(r"^\s*\\begin\{(figure\*?|wrapfigure\*?)\}(?:\[[^\]]*\])?");
    let source = if let Some(found) = wrapper.search(source) {
        let end = format!("\\end{{{}}}", found.group_str(1));
        source[found.end()..]
            .strip_suffix(&end)
            .unwrap_or(&source[found.end()..])
    } else {
        source
    };
    let mut out = String::new();
    let mut depth = 0;
    let mut i = 0;
    while i < source.len() {
        let rest = &source[i..];
        if depth == 0 && (rest.starts_with("\\caption") || rest.starts_with("\\label")) {
            let name = if rest.starts_with("\\caption") {
                "\\caption"
            } else {
                "\\label"
            };
            let mut next = i + name.len();
            if !source[next..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                if source[next..].starts_with('*') {
                    next += 1;
                }
                while let Some(c) = source[next..].chars().next().filter(|c| c.is_whitespace()) {
                    next += c.len_utf8();
                }
                if source[next..].starts_with('[') {
                    next = skip_group(source, next, '[', ']');
                }
                while let Some(c) = source[next..].chars().next().filter(|c| c.is_whitespace()) {
                    next += c.len_utf8();
                }
                if source[next..].starts_with('{') {
                    i = skip_group(source, next, '{', '}');
                    continue;
                }
            }
        }
        let c = rest.chars().next().unwrap();
        if c == '\\' {
            out.push(c);
            i += 1;
            if let Some(c) = source[i..].chars().next() {
                out.push(c);
                i += c.len_utf8();
            }
            continue;
        }
        if c == '{' {
            depth += 1;
        } else if c == '}' {
            depth -= 1;
        }
        out.push(c);
        i += c.len_utf8();
    }
    out
}

fn skip_group(source: &str, start: usize, open: char, close: char) -> usize {
    let mut depth = 0;
    let mut escaped = false;
    for (off, c) in source[start..].char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' {
            escaped = true;
            continue;
        }
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return start + off + c.len_utf8();
            }
        }
    }
    source.len()
}

fn build_composite(source: &str, preamble: &str, unicode_engine: bool, width_emu: i64) -> String {
    format!(
        concat!(
            "\\documentclass{{article}}\n\\usepackage{{tikz}}\n{}\n",
            "\\pagestyle{{empty}}\n\\setlength{{\\textwidth}}{{{:.6}bp}}\n",
            "\\setlength{{\\oddsidemargin}}{{\\dimexpr.5\\paperwidth-.5\\textwidth-1in\\relax}}\n",
            "\\begin{{document}}\n\\noindent\\begin{{minipage}}{{\\textwidth}}\\centering\n{}\n",
            "\\end{{minipage}}\n\\end{{document}}\n"
        ),
        filtered_preamble(preamble, unicode_engine),
        width_emu as f64 * 72.0 / 914_400.0,
        figure_body(source)
    )
}

/// Extract only metadata belonging to the outer float. Keep nested environments,
/// comments, local groups and definitions in their original execution order.
fn native_figure_body(source: &str) -> Result<String, String> {
    fn trivia(s: &str, mut at: usize) -> usize {
        loop {
            while at < s.len() && s.as_bytes()[at].is_ascii_whitespace() {
                at += 1;
            }
            if s.as_bytes().get(at) == Some(&b'%') {
                at = s[at..].find('\n').map_or(s.len(), |n| at + n + 1);
            } else {
                return at;
            }
        }
    }
    fn group(s: &str, start: usize, open: u8, close: u8) -> Result<usize, String> {
        if s.as_bytes().get(start) != Some(&open) {
            return Err("missing native figure argument".into());
        }
        let mut at = start + 1;
        let mut depth = 1;
        while at < s.len() {
            match s.as_bytes()[at] {
                b'\\' => {
                    at += 1;
                    if at < s.len() {
                        at += s[at..].chars().next().unwrap().len_utf8();
                    }
                }
                b'%' => at = s[at..].find('\n').map_or(s.len(), |n| at + n + 1),
                c if c == open => {
                    depth += 1;
                    at += 1;
                }
                c if c == close => {
                    depth -= 1;
                    at += 1;
                    if depth == 0 {
                        return Ok(at);
                    }
                }
                _ => at += s[at..].chars().next().unwrap().len_utf8(),
            }
        }
        Err("unbalanced native figure argument".into())
    }
    let mut at = trivia(source, 0);
    let mut outer = None;
    for name in ["figure", "figure*"] {
        let begin = format!("\\begin{{{name}}}");
        if source[at..].starts_with(&begin) {
            outer = Some(name);
            at = trivia(source, at + begin.len());
            if source.as_bytes().get(at) == Some(&b'[') {
                at = group(source, at, b'[', b']')?;
            }
            break;
        }
    }
    let mut body = String::new();
    let mut braces = 0usize;
    let mut envs: Vec<(String, usize)> = Vec::new();
    while at < source.len() {
        let start = at;
        let c = source[at..].chars().next().unwrap();
        if c == '%' {
            at = source[at..].find('\n').map_or(source.len(), |n| at + n + 1);
        } else if c == '\\' {
            at += 1;
            let name_start = at;
            while at < source.len() && source.as_bytes()[at].is_ascii_alphabetic() {
                at += 1;
            }
            if at == name_start {
                if at < source.len() {
                    at += source[at..].chars().next().unwrap().len_utf8();
                }
            } else {
                let name = &source[name_start..at];
                if matches!(name, "verb" | "Verb" | "catcode") {
                    return Err(
                        "native figure composition cannot prove literal or catcode syntax".into(),
                    );
                }
                if matches!(name, "begin" | "end") {
                    let arg = trivia(source, at);
                    let end = group(source, arg, b'{', b'}')?;
                    let env = &source[arg + 1..end - 1];
                    if env.contains(['{', '}', '\\', '%']) {
                        return Err("dynamic native figure environment".into());
                    }
                    if name == "end" && envs.is_empty() && braces == 0 && outer == Some(env) {
                        if trivia(source, end) != source.len() {
                            return Err("content after outer native figure".into());
                        }
                        return Ok(body);
                    }
                    if name == "begin" {
                        if matches!(
                            env,
                            "verbatim"
                                | "Verbatim"
                                | "lstlisting"
                                | "minted"
                                | "comment"
                                | "document"
                        ) {
                            return Err("unsupported native figure environment".into());
                        }
                        envs.push((env.to_string(), braces));
                    } else if envs.pop().as_ref().map(|(n, b)| (n.as_str(), *b))
                        != Some((env, braces))
                    {
                        return Err("unbalanced native figure environment".into());
                    }
                    at = end;
                } else if braces == 0 && envs.is_empty() && matches!(name, "caption" | "label") {
                    if source.as_bytes().get(at) == Some(&b'*') {
                        at += 1;
                    }
                    at = trivia(source, at);
                    if source.as_bytes().get(at) == Some(&b'[') {
                        at = trivia(source, group(source, at, b'[', b']')?);
                    }
                    at = group(source, at, b'{', b'}')?;
                    continue;
                }
            }
        } else {
            if c == '{' {
                braces += 1;
            }
            if c == '}' {
                braces = braces
                    .checked_sub(1)
                    .ok_or("unbalanced native figure braces")?;
            }
            at += c.len_utf8();
        }
        body.push_str(&source[start..at]);
    }
    if outer.is_some() || braces != 0 || !envs.is_empty() {
        return Err("incomplete native figure body".into());
    }
    Ok(body)
}

/// A DVI trailer reports the complete page count; never accept just its first SVG.
fn require_one_dvi_page(data: &[u8]) -> Result<(), String> {
    let id = data
        .iter()
        .rposition(|b| *b != 223)
        .ok_or("empty native TikZ DVI")?;
    if id < 5 || data[id] != 2 || data[id - 5] != 249 {
        return Err("invalid native TikZ DVI trailer".into());
    }
    let post = u32::from_be_bytes(data[id - 4..id].try_into().unwrap()) as usize;
    if data.get(post) != Some(&248) || post.checked_add(29).is_none_or(|end| end > id - 5) {
        return Err("invalid native TikZ DVI postamble".into());
    }
    let pages = u16::from_be_bytes(data[post + 27..post + 29].try_into().unwrap());
    if pages != 1 {
        return Err(format!(
            "native TikZ composition requires one complete DVI page, found {pages}"
        ));
    }
    Ok(())
}

/// Preserve the entire drawing program, including paragraph and vertical glue.
/// Metadata is stripped once and local definitions are never hoisted or repeated.
pub fn render_native_figure(
    source: &str,
    preamble: &str,
    base_dir: &str,
    width_emu: i64,
) -> Result<NativeTikzFigure, String> {
    if width_emu <= 0 {
        return Err("native TikZ composition has no active text width".into());
    }
    if needs_composition(source) {
        return Err(
            "shared saved boxes and remembered drawing state require the composed raster fallback"
                .into(),
        );
    }
    let body = native_figure_body(source)?;
    // Preserve TeX's logical box, including blank margins, rather than letting
    // --exact-bbox crop away alignment and interline glue. The bbox special adds
    // no visible object and can only enlarge the computed ink bounding box.
    let program = format!(concat!(
        "\\newsavebox{{\\texToWordNativeFigureBox}}\n",
        "\\sbox{{\\texToWordNativeFigureBox}}{{\\begin{{minipage}}{{{:.6}bp}}\n{}\n\\end{{minipage}}}}\n",
        "\\noindent\\special{{dvisvgm:bbox \\the\\wd\\texToWordNativeFigureBox \\the\\ht\\texToWordNativeFigureBox \\the\\dp\\texToWordNativeFigureBox}}",
        "\\usebox{{\\texToWordNativeFigureBox}}"
    ), width_emu as f64 / EMU_PER_BP, body);
    let document =
        build_standalone(&program, preamble, false).replacen("[border=2pt]", "[border=0pt]", 1);
    let native = compile_native_document(&document, base_dir)?;
    if native.width_emu > width_emu + 100 {
        return Err("native TikZ composition exceeds the active text width".into());
    }
    Ok(native)
}

pub(crate) fn render_composed_fallback(
    source: &str,
    preamble: &str,
    base_dir: &str,
    width_emu: i64,
) -> Option<(Vec<u8>, i64, i64)> {
    render_program(source, preamble, base_dir, Some(width_emu), false)
}

pub(crate) fn render_composed_with_verbatim_listings(
    source: &str,
    preamble: &str,
    base_dir: &str,
    width_emu: i64,
) -> Option<(Vec<u8>, i64, i64)> {
    if !preamble.lines().any(|line| {
        KEEP_PACKAGE_OPTIONS.is_match(line)
            && line.contains("frozencache")
            && line.contains("{minted}")
    }) || !(source.contains("minted language") || source.contains("\\inputminted"))
    {
        return None;
    }
    // A frozen cache can belong to another minted version or to a different
    // listing sequence in the full document. Read the actual listing source.
    let preamble = format!("\\PassOptionsToPackage{{verbatim}}{{minted}}\n{preamble}");
    render_program(source, &preamble, base_dir, Some(width_emu), true)
}

static UNICODE_PREAMBLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\\usepackage\b[^\n]*\{[^}]*\b(fontspec|xeCJK|unicode-math|polyglossia)\b")
});

/// Engines to try for this document, best first: a document written for
/// pdflatex (no fontspec & co., ASCII picture) compiles with pdflatex so its
/// text fonts and metrics match the paper; Unicode documents prefer
/// xelatex/lualatex. Later engines are fallbacks when a compile fails.
pub fn engine_order(picture: &str, preamble: &str) -> Vec<&'static str> {
    let mut engines = available_engines();
    let unicode = UNICODE_PREAMBLE.is_match(preamble) || !picture.is_ascii();
    if !unicode {
        if let Some(i) = engines.iter().position(|e| *e == "pdflatex") {
            let e = engines.remove(i);
            engines.insert(0, e);
        }
    }
    engines
}

/// Compile one `picture` (taken from the figure `source`) to a cropped PNG.
///
/// Writes a `standalone` document into a private temp dir, runs the TeX
/// engines from `engine_order` until one succeeds (with `base_dir` on
/// `TEXINPUTS`, so pictures can `\input` sibling files), then rasterises the
/// cropped PDF (`raster`). `None` on any failure — the writer reports the
/// reason. Set `TEX2WORD_TIKZ_DEBUG=1` to keep the compile directory and print
/// the engine log to stderr.
pub fn render_picture(
    picture: &str,
    source: &str,
    preamble: &str,
    base_dir: &str,
) -> Option<(Vec<u8>, i64, i64)> {
    let local = figure_definitions(source);
    let preamble = if local.is_empty() {
        preamble.to_string()
    } else {
        format!("{preamble}\n{local}")
    };
    render_program(picture, &preamble, base_dir, None, false)
}

fn render_program(
    picture: &str,
    preamble: &str,
    base_dir: &str,
    composite_width: Option<i64>,
    disable_shell_escape: bool,
) -> Option<(Vec<u8>, i64, i64)> {
    if !crate::raster::has_pdf_support() {
        return None;
    }
    if composite_width.is_some() && which("pdfcrop").is_none() {
        return None;
    }
    let debug = std::env::var("TEX2WORD_TIKZ_DEBUG").as_deref() == Ok("1");
    let texinputs = {
        let base = std::fs::canonicalize(base_dir)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| base_dir.to_string());
        let sep = if cfg!(windows) { ";" } else { ":" };
        // the trailing empty entry keeps the engine's default search path
        format!("{base}{sep}")
    };
    for engine in engine_order(picture, preamble) {
        let doc = match composite_width {
            Some(width) => build_composite(picture, preamble, engine != "pdflatex", width),
            None => build_standalone(picture, preamble, engine != "pdflatex"),
        };
        // unique per call: several converts (or tests) may run in one process
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("tex2word-tikz-{}-{}", std::process::id(), seq));
        std::fs::create_dir_all(&dir).ok()?;
        let tex = dir.join("figure.tex");
        std::fs::write(&tex, doc).ok()?;
        let mut cmd = std::process::Command::new(engine);
        if disable_shell_escape {
            cmd.arg("-no-shell-escape");
        }
        cmd.arg("-interaction=nonstopmode")
            .arg("-halt-on-error")
            .arg("-output-directory")
            .arg(&dir)
            .arg(&tex)
            .current_dir(base_dir)
            .env("TEXINPUTS", &texinputs);
        if !debug {
            cmd.stdin(std::process::Stdio::null());
            cmd.stdout(std::process::Stdio::null());
            cmd.stderr(std::process::Stdio::null());
        }
        let mut ok = cmd.status().map(|s| s.success()).unwrap_or(false);
        // Remembered TikZ positions are read from the previous run's aux.
        if ok && composite_width.is_some() {
            for _ in 0..2 {
                ok = cmd.status().map(|s| s.success()).unwrap_or(false);
                if !ok {
                    break;
                }
            }
        }
        let out = if ok {
            let mut pdf = dir.join("figure.pdf");
            if composite_width.is_some() {
                let cropped = dir.join("cropped.pdf");
                let crop_ok = std::process::Command::new("pdfcrop")
                    .arg(&pdf)
                    .arg(&cropped)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                if crop_ok {
                    pdf = cropped;
                } else {
                    ok = false;
                }
            }
            if ok {
                crate::raster::rasterize_pdf(&pdf.display().to_string(), crate::raster::DEFAULT_DPI)
            } else {
                None
            }
        } else {
            if debug {
                eprintln!("tex2word: {engine} failed on {}", tex.display());
                if let Ok(log) = std::fs::read_to_string(dir.join("figure.log")) {
                    eprint!("{log}");
                }
            }
            None
        };
        if !debug {
            let _ = std::fs::remove_dir_all(&dir);
        }
        if out.is_some() {
            return out;
        }
    }
    None
}

/// One editable TikZ figure represented by a single inline DrawingML group.
#[derive(Debug, Clone)]
pub struct NativeTikzFigure {
    pub drawing: Element,
    pub width_emu: i64,
    pub height_emu: i64,
}

impl NativeTikzFigure {
    /// Set the document-wide drawing identifier allocated by the writer.
    pub fn set_drawing_id(&mut self, id: u32) {
        if let Some(doc_pr) = self.drawing.find_mut(&tex2word_ooxml::xml::qn("wp:docPr")) {
            doc_pr.set("id", id.to_string());
        }
    }

    /// Number of editable WPS shapes in this figure.
    pub fn shape_count(&self) -> usize {
        self.drawing.iter(Some(&format!("{{{WPS_NS}}}cNvPr"))).len()
    }

    /// Assign a writer-reserved, document-wide ID range to this figure's WPS shapes.
    ///
    /// Newly rendered figures use IDs starting at 1 so their output is deterministic.
    /// A document writer must call this when inserting figures and reserve
    /// non-overlapping ranges across the document's non-visual shape IDs.
    pub fn set_shape_id_start(&mut self, first_id: u32) -> Result<u32, String> {
        let count = u32::try_from(self.shape_count())
            .map_err(|_| "too many native TikZ shapes for DrawingML IDs".to_string())?;
        if count > 0 && first_id == 0 {
            return Err("native TikZ shape IDs must be positive".into());
        }
        if count > 0 && first_id.checked_add(count - 1).is_none() {
            return Err("native TikZ shape ID range exceeds DrawingML limits".into());
        }

        fn assign_ids(node: &mut Element, first_id: u32, index: &mut usize) {
            if node.ns.as_deref() == Some(WPS_NS) && node.local == "cNvPr" {
                let id = first_id + *index as u32;
                node.set("id", id.to_string());
                let old_name = node
                    .attrs
                    .iter()
                    .find(|attribute| attribute.local == "name")
                    .map(|attribute| attribute.value.clone());
                if let Some((stem, suffix)) = old_name.as_deref().and_then(|n| n.rsplit_once(' ')) {
                    if suffix.parse::<u32>().is_ok() {
                        node.set("name", format!("{stem} {id}"));
                    }
                }
                *index += 1;
            }
            for child in &mut node.children {
                assign_ids(child, first_id, index);
            }
        }

        let mut index = 0;
        assign_ids(&mut self.drawing, first_id, &mut index);
        Ok(count)
    }
}

#[derive(Debug, Clone, Copy)]
struct SvgMatrix {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
}

impl SvgMatrix {
    fn parse(value: Option<&str>) -> Result<Self, String> {
        let Some(value) = value else {
            return Ok(Self {
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: 1.0,
                e: 0.0,
                f: 0.0,
            });
        };
        let body = value
            .strip_prefix("matrix(")
            .and_then(|v| v.strip_suffix(')'))
            .ok_or_else(|| format!("unsupported SVG transform {value:?}"))?;
        let nums = body
            .split(|c: char| c == ',' || c.is_ascii_whitespace())
            .filter(|v| !v.is_empty())
            .map(|v| {
                v.parse::<f64>()
                    .map_err(|_| format!("invalid SVG transform {value:?}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let [a, b, c, d, e, f] = nums.as_slice() else {
            return Err(format!("invalid SVG transform {value:?}"));
        };
        if !nums.iter().all(|value| value.is_finite()) {
            return Err(format!("nonfinite SVG transform {value:?}"));
        }
        if b.abs() > 1e-7 || c.abs() > 1e-7 || (a - 1.0).abs() > 1e-7 || (d - 1.0).abs() > 1e-7 {
            return Err(format!(
                "rotated or scaled SVG transforms are not supported: {value}"
            ));
        }
        Ok(Self {
            a: *a,
            b: *b,
            c: *c,
            d: *d,
            e: *e,
            f: *f,
        })
    }
    /// SVG applies a child's local transform inside its ancestors' transforms.
    fn compose(self, local: Self) -> Result<Self, String> {
        let matrix = Self {
            a: self.a * local.a + self.c * local.b,
            b: self.b * local.a + self.d * local.b,
            c: self.a * local.c + self.c * local.d,
            d: self.b * local.c + self.d * local.d,
            e: self.a * local.e + self.c * local.f + self.e,
            f: self.b * local.e + self.d * local.f + self.f,
        };
        if ![matrix.a, matrix.b, matrix.c, matrix.d, matrix.e, matrix.f]
            .iter()
            .all(|value| value.is_finite())
        {
            return Err("composed SVG transform is nonfinite".into());
        }
        Ok(matrix)
    }
    fn point(self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }
}

/// Compile TikZ through DVI/SVG, then translate paths and labels to native
/// DrawingML. Unsupported constructs return a reason so the caller can use
/// its raster fallback without silently losing visible content.
pub fn render_native_picture(
    picture: &str,
    source: &str,
    preamble: &str,
    base_dir: &str,
) -> Result<NativeTikzFigure, String> {
    let local = figure_definitions(source);
    let preamble = if local.is_empty() {
        preamble.to_string()
    } else {
        format!("{preamble}\n{local}")
    };
    compile_native_document(&build_standalone(picture, &preamble, false), base_dir)
}

fn compile_native_document(document: &str, base_dir: &str) -> Result<NativeTikzFigure, String> {
    let latex =
        which("latex").ok_or_else(|| "latex is required for native TikZ conversion".to_string())?;
    let dvisvgm = which("dvisvgm")
        .ok_or_else(|| "dvisvgm is required for native TikZ conversion".to_string())?;
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("tex2word-tikz-native-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("could not create native TikZ work directory: {e}"))?;
    let cleanup = std::env::var("TEX2WORD_TIKZ_DEBUG").as_deref() != Ok("1");
    let result = (|| {
        let tex = dir.join("figure.tex");
        std::fs::write(&tex, document)
            .map_err(|e| format!("could not write native TikZ source: {e}"))?;
        let base =
            std::fs::canonicalize(base_dir).unwrap_or_else(|_| std::path::PathBuf::from(base_dir));
        let sep = if cfg!(windows) { ";" } else { ":" };
        let texinputs = format!("{}{sep}", base.display());
        let compile = std::process::Command::new(latex)
            .arg("-interaction=nonstopmode")
            .arg("-halt-on-error")
            .arg("-output-directory")
            .arg(&dir)
            .arg(&tex)
            .current_dir(base_dir)
            .env("TEXINPUTS", texinputs)
            .output()
            .map_err(|e| format!("could not run latex for native TikZ: {e}"))?;
        if !compile.status.success() {
            let log = std::fs::read_to_string(dir.join("figure.log")).unwrap_or_default();
            return Err(format!(
                "latex failed while compiling native TikZ: {}",
                tail(&log, 1800)
            ));
        }
        let dvi = std::fs::read(dir.join("figure.dvi"))
            .map_err(|e| format!("could not read native TikZ DVI: {e}"))?;
        require_one_dvi_page(&dvi)?;
        let convert = std::process::Command::new(dvisvgm)
            .arg("--exact-bbox")
            .arg("--output=figure.svg")
            .arg("figure.dvi")
            .current_dir(&dir)
            .output()
            .map_err(|e| format!("could not run dvisvgm: {e}"))?;
        if !convert.status.success() {
            return Err(format!(
                "dvisvgm failed: {}",
                tail(&String::from_utf8_lossy(&convert.stderr), 1800)
            ));
        }
        let svg = std::fs::read(dir.join("figure.svg"))
            .map_err(|e| format!("could not read generated TikZ SVG: {e}"))?;
        let root =
            fromstring(&svg).map_err(|e| format!("could not parse generated TikZ SVG: {e}"))?;
        svg_to_drawing(&root)
    })();
    if cleanup {
        let _ = std::fs::remove_dir_all(&dir);
    }
    result
}

fn tail(text: &str, max: usize) -> String {
    let start = text.char_indices().rev().nth(max).map_or(0, |(i, _)| i);
    text[start..].to_string()
}

fn svg_attr<'a>(node: &'a Element, name: &str) -> Option<&'a str> {
    node.attrs
        .iter()
        .find(|a| a.ns.is_none() && a.local == name)
        .map(|a| a.value.as_str())
}

fn svg_nodes<'a>(node: &'a Element, local: &str, out: &mut Vec<&'a Element>) {
    if node.ns.as_deref() == Some(SVG_NS) && node.local == local {
        out.push(node);
    }
    for child in node.elements() {
        svg_nodes(child, local, out);
    }
}

fn svg_paint_nodes<'a>(
    node: &'a Element,
    inherited: SvgMatrix,
    out: &mut Vec<(&'a Element, SvgMatrix)>,
) -> Result<(), String> {
    if node.ns.as_deref() == Some(SVG_NS) && node.local == "defs" {
        return Ok(()); // Definitions do not paint without a supported <use>.
    }
    let mut matrix = inherited;
    if node.ns.as_deref() == Some(SVG_NS)
        && matches!(node.local.as_str(), "svg" | "g" | "path" | "text")
    {
        if matches!(node.local.as_str(), "svg" | "g") {
            for attribute in &node.attrs {
                if attribute.ns.is_none()
                    && !matches!(
                        attribute.local.as_str(),
                        "id" | "version" | "width" | "height" | "viewBox" | "transform"
                    )
                {
                    return Err(format!(
                        "unsupported SVG ancestor attribute {}",
                        attribute.local
                    ));
                }
            }
        }
        // Validate every contributing transform with the same restricted
        // parser as a leaf. Unsupported ancestor geometry must not vanish.
        matrix = inherited.compose(SvgMatrix::parse(svg_attr(node, "transform"))?)?;
        if matches!(node.local.as_str(), "path" | "text") {
            out.push((node, matrix));
        }
    }
    for child in node.elements() {
        if child.ns.as_deref() == Some(SVG_NS) && child.local == "svg" {
            return Err("nested SVG viewports are outside the native conversion subset".into());
        }
        svg_paint_nodes(child, matrix, out)?;
    }
    Ok(())
}

fn custom_sub<'a>(parent: &'a mut Element, prefix: &str, local: &str) -> &'a mut Element {
    let ns = match prefix {
        "wpg" => WPG_NS,
        "wps" => WPS_NS,
        _ => unreachable!("only extension namespaces use custom_sub"),
    };
    let mut child = Element::new(&format!("{{{ns}}}{local}"));
    child.prefix = Some(prefix.to_string());
    parent.append(child);
    parent.children.last_mut().unwrap()
}

fn svg_len(value: Option<&str>, label: &str) -> Result<f64, String> {
    let value = value.ok_or_else(|| format!("TikZ SVG has no {label}"))?;
    value
        .trim_end_matches("pt")
        .trim_end_matches("px")
        .parse::<f64>()
        .map_err(|_| format!("unsupported TikZ SVG {label}: {value:?}"))
}

fn svg_to_drawing(root: &Element) -> Result<NativeTikzFigure, String> {
    if root.ns.as_deref() != Some(SVG_NS) || root.local != "svg" {
        return Err("generated TikZ document is not SVG".into());
    }
    let view_str =
        svg_attr(root, "viewBox").ok_or_else(|| "TikZ SVG has no viewBox".to_string())?;
    let view = view_str
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|v| !v.is_empty())
        .map(|v| {
            v.parse::<f64>()
                .map_err(|_| format!("invalid TikZ SVG viewBox {view_str:?}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let [vx, vy, vw, vh] = view.as_slice() else {
        return Err(format!("invalid TikZ SVG viewBox {view_str:?}"));
    };
    if *vw <= 0.0 || *vh <= 0.0 {
        return Err("TikZ SVG has an empty viewBox".into());
    }
    let width_emu = (vw * EMU_PER_BP).round() as i64;
    let height_emu = (vh * EMU_PER_BP).round() as i64;
    if width_emu <= 0 || height_emu <= 0 {
        return Err("TikZ SVG has zero physical size".into());
    }
    // DrawingML group children paint in order, just like SVG. Separating
    // paths from labels would incorrectly bring every label above later
    // paths and change the visible result when source objects overlap.
    let mut paint_nodes = Vec::new();
    svg_paint_nodes(root, SvgMatrix::parse(None)?, &mut paint_nodes)?;
    if paint_nodes.is_empty() {
        return Err("TikZ SVG contains no editable paths or text".into());
    }
    for child in root.iter(None) {
        if child.ns.as_deref() != Some(SVG_NS) {
            continue;
        }
        match child.local.as_str() {
            "svg" | "defs" | "font" | "font-face" | "glyph" | "missing-glyph" | "style"
            | "metadata" | "title" | "desc" | "g" | "path" | "text" | "tspan" => {}
            name => {
                return Err(format!(
                    "TikZ SVG element <{name}> is outside the native conversion subset"
                ));
            }
        }
    }
    let mut drawing = el("w:drawing", &[]);
    let inline = sub(
        &mut drawing,
        "wp:inline",
        &[
            ("distT", "0"),
            ("distB", "0"),
            ("distL", "0"),
            ("distR", "0"),
        ],
    );
    sub(
        inline,
        "wp:extent",
        &[
            ("cx", &width_emu.to_string()),
            ("cy", &height_emu.to_string()),
        ],
    );
    sub(
        inline,
        "wp:docPr",
        &[
            ("id", "1"),
            ("name", "Editable TikZ figure"),
            ("descr", "Native editable TikZ paths and labels"),
        ],
    );
    let frame = sub(inline, "wp:cNvGraphicFramePr", &[]);
    sub(frame, "a:graphicFrameLocks", &[("noChangeAspect", "1")]);
    let graphic = sub(inline, "a:graphic", &[]);
    let data = sub(graphic, "a:graphicData", &[("uri", WPG_NS)]);
    data.nsdefs.extend([
        (Some("wpg".into()), WPG_NS.into()),
        (Some("wps".into()), WPS_NS.into()),
    ]);
    let group = custom_sub(data, "wpg", "wgp");
    custom_sub(group, "wpg", "cNvGrpSpPr");
    let gp = custom_sub(group, "wpg", "grpSpPr");
    let xf = sub(gp, "a:xfrm", &[]);
    sub(xf, "a:off", &[("x", "0"), ("y", "0")]);
    sub(
        xf,
        "a:ext",
        &[
            ("cx", &width_emu.to_string()),
            ("cy", &height_emu.to_string()),
        ],
    );
    sub(xf, "a:chOff", &[("x", "0"), ("y", "0")]);
    sub(
        xf,
        "a:chExt",
        &[
            ("cx", &width_emu.to_string()),
            ("cy", &height_emu.to_string()),
        ],
    );
    let canvas = SvgCanvas {
        vx: *vx,
        vy: *vy,
        width: width_emu,
        height: height_emu,
    };
    for (index, (node, matrix)) in paint_nodes.into_iter().enumerate() {
        let id = index + 1;
        let style = svg_style(node, root)?;
        if node.local == "path" {
            let d = svg_attr(node, "d").ok_or_else(|| "TikZ SVG path has no data".to_string())?;
            append_path_shape(group, id, d, matrix, canvas, &style)?;
        } else {
            let x = svg_len(svg_attr(node, "x"), "text x")?;
            let y = svg_len(svg_attr(node, "y"), "text y")?;
            let label = svg_text_label(node, &style, root)?;
            append_text_shape(group, id, &label, (x, y), matrix, canvas, &style)?;
        }
    }
    Ok(NativeTikzFigure {
        drawing,
        width_emu,
        height_emu,
    })
}

#[derive(Debug, Clone)]
struct SvgStyle {
    stroke: Option<String>,
    fill: Option<String>,
    stroke_width: f64,
    dash_pattern: Vec<(i64, i64)>,
    line_cap: &'static str,
    line_join: &'static str,
    miter_limit: i64,
    font_size: f64,
    svg_font_family: String,
    font_family: String,
    bold: bool,
    italic: bool,
}

fn svg_style(node: &Element, root: &Element) -> Result<SvgStyle, String> {
    fn property(key: &str) -> bool {
        matches!(
            key,
            "stroke"
                | "fill"
                | "stroke-width"
                | "stroke-dasharray"
                | "stroke-linecap"
                | "stroke-linejoin"
                | "stroke-miterlimit"
                | "font-size"
                | "font-family"
                | "font-weight"
                | "font-style"
                | "opacity"
                | "fill-opacity"
                | "stroke-opacity"
                | "display"
                | "visibility"
                | "fill-rule"
                | "clip-rule"
                | "stroke-dashoffset"
                | "text-anchor"
                | "letter-spacing"
                | "word-spacing"
                | "font-variant"
                | "vector-effect"
        )
    }
    fn declarations(css: &str) -> Result<Vec<(&str, &str)>, String> {
        css.split(';')
            .filter(|field| !field.trim().is_empty())
            .map(|field| {
                let (key, value) = field
                    .split_once(':')
                    .ok_or("invalid SVG style declaration")?;
                let (key, value) = (key.trim(), value.trim());
                if !property(key) || value.is_empty() || value.contains('!') {
                    return Err(format!("unsupported SVG style property {key}: {value}"));
                }
                Ok((key, value))
            })
            .collect()
    }
    let mut values = std::collections::BTreeMap::<String, String>::new();
    for attribute in &node.attrs {
        if attribute.ns.is_none() {
            let key = attribute.local.as_str();
            if property(key) {
                values.insert(key.into(), attribute.value.clone());
            } else if !matches!(
                (node.local.as_str(), key),
                (_, "id" | "class" | "style" | "transform") | ("path", "d") | ("text", "x" | "y")
            ) {
                return Err(format!("unsupported SVG {} attribute {key}", node.local));
            }
        } else if !(attribute.ns.as_deref() == Some("http://www.w3.org/XML/1998/namespace")
            && attribute.local == "space")
        {
            return Err(format!(
                "unsupported namespaced SVG {} attribute {}",
                node.local, attribute.local
            ));
        }
    }
    // Presentation attributes have lower precedence than stylesheet rules,
    // which in turn have lower precedence than an inline style declaration.
    // Only simple class/type selectors emitted by dvisvgm are accepted.
    let classes: Vec<_> = svg_attr(node, "class")
        .unwrap_or("")
        .split_ascii_whitespace()
        .collect();
    let mut style_nodes = Vec::new();
    svg_nodes(root, "style", &mut style_nodes);
    let mut css_values = std::collections::BTreeMap::<String, (usize, String)>::new();
    for style in style_nodes {
        let css = style.text.as_deref().unwrap_or("");
        for rule in css.split('}').filter(|rule| !rule.trim().is_empty()) {
            let (selectors, body) = rule
                .split_once('{')
                .ok_or("unsupported SVG stylesheet syntax")?;
            for selector in selectors.split(',').map(str::trim) {
                let (tag, class) = selector
                    .split_once('.')
                    .map_or((selector, None), |(tag, class)| (tag, Some(class)));
                if (!tag.is_empty() && !matches!(tag, "text" | "path"))
                    || class.is_some_and(|class| {
                        class.is_empty()
                            || !class
                                .chars()
                                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                    })
                    || (tag.is_empty() && class.is_none())
                {
                    return Err(format!("unsupported SVG stylesheet selector {selector}"));
                }
                if (!tag.is_empty() && tag != node.local)
                    || class.is_some_and(|class| !classes.contains(&class))
                {
                    continue;
                }
                let specificity = usize::from(!tag.is_empty()) + 10 * usize::from(class.is_some());
                for (key, value) in declarations(body)? {
                    if css_values
                        .get(key)
                        .is_none_or(|(previous, _)| specificity >= *previous)
                    {
                        css_values.insert(key.into(), (specificity, value.into()));
                    }
                }
            }
        }
    }
    for (key, (_, value)) in css_values {
        values.insert(key, value);
    }
    if let Some(style) = svg_attr(node, "style") {
        for (key, value) in declarations(style)? {
            values.insert(key.into(), value.into());
        }
    }
    // These effects have no native representation in this bounded subset.
    // Accept their neutral defaults only; an opaque approximation is unsafe.
    for (key, value) in &values {
        let neutral = match key.as_str() {
            "opacity" | "fill-opacity" | "stroke-opacity" => value.parse::<f64>().ok() == Some(1.0),
            "display" => value == "inline",
            "visibility" => value == "visible",
            "fill-rule" | "clip-rule" => value == "nonzero",
            "stroke-dashoffset" => value.parse::<f64>().ok() == Some(0.0),
            "text-anchor" => value == "start",
            "letter-spacing" | "word-spacing" => {
                value == "normal" || value.parse::<f64>().ok() == Some(0.0)
            }
            "font-variant" => value == "normal",
            "vector-effect" => value == "none",
            _ => true,
        };
        if !neutral {
            return Err(format!("unsupported SVG visual effect {key}: {value}"));
        }
    }
    let color = |key: &str| -> Result<Option<String>, String> {
        values
            .get(key)
            .map(|v| svg_color(v))
            .transpose()
            .map(Option::flatten)
    };
    let stroke = color("stroke")?;
    let fill = match values.get("fill") {
        Some(value) => svg_color(value)?,
        None => Some("000000".to_string()),
    };
    let stroke_width = values
        .get("stroke-width")
        .map(|v| svg_len(Some(v), "stroke width"))
        .transpose()?
        .unwrap_or(1.0);
    if !stroke_width.is_finite()
        || stroke_width <= 0.0
        || stroke_width * EMU_PER_BP > i32::MAX as f64
    {
        return Err("TikZ SVG stroke width is not positive".into());
    }
    let font_size = values
        .get("font-size")
        .map(|v| svg_len(Some(v), "font size"))
        .transpose()?
        .unwrap_or(10.0);
    if !font_size.is_finite() || font_size <= 0.0 {
        return Err("TikZ SVG font size is not positive and finite".into());
    }
    let svg_font_family = values
        .get("font-family")
        .cloned()
        .unwrap_or_else(|| "Times New Roman".into());
    let (font_family, inferred_bold, inferred_italic) = word_font(&svg_font_family);
    let bold = inferred_bold
        | match values
            .get("font-weight")
            .map(String::as_str)
            .unwrap_or("normal")
        {
            "normal" | "400" => false,
            "bold" | "700" => true,
            value => return Err(format!("unsupported SVG font-weight {value}")),
        };
    let italic = inferred_italic
        | match values
            .get("font-style")
            .map(String::as_str)
            .unwrap_or("normal")
        {
            "normal" => false,
            "italic" => true,
            value => return Err(format!("unsupported SVG font-style {value}")),
        };
    let line_cap = match values
        .get("stroke-linecap")
        .map(String::as_str)
        .unwrap_or("butt")
    {
        "butt" => "flat",
        "round" => "rnd",
        "square" => "sq",
        value => return Err(format!("unsupported SVG stroke-linecap {value}")),
    };
    let line_join = match values
        .get("stroke-linejoin")
        .map(String::as_str)
        .unwrap_or("miter")
    {
        "miter" => "miter",
        "round" => "round",
        "bevel" => "bevel",
        value => return Err(format!("unsupported SVG stroke-linejoin {value}")),
    };
    // DrawingML percentages use 100000 for 100%; SVG specifies this as a
    // dimensionless ratio to stroke width (SVG 1.1, painting section 11.4).
    let miter = values
        .get("stroke-miterlimit")
        .map(String::as_str)
        .unwrap_or("4")
        .parse::<f64>()
        .map_err(|_| "invalid SVG stroke-miterlimit")?;
    if !miter.is_finite() || miter < 1.0 || miter * 100_000.0 > i32::MAX as f64 {
        return Err("unsupported SVG stroke-miterlimit".into());
    }
    let mut dash_pattern = Vec::new();
    if let Some(value) = values
        .get("stroke-dasharray")
        .filter(|value| value.as_str() != "none")
    {
        let mut lengths = value
            .split(|c: char| c == ',' || c.is_ascii_whitespace())
            .filter(|value| !value.is_empty())
            .map(|value| svg_len(Some(value), "stroke dash length"))
            .collect::<Result<Vec<_>, _>>()?;
        if lengths.is_empty()
            || lengths.iter().any(|value| {
                !value.is_finite()
                    || *value <= 0.0
                    || *value / stroke_width * 100_000.0 > i32::MAX as f64
            })
        {
            return Err("unsupported SVG stroke-dasharray".into());
        }
        if lengths.len() % 2 == 1 {
            lengths.extend_from_within(..);
        }
        for pair in lengths.chunks_exact(2) {
            dash_pattern.push((
                (pair[0] / stroke_width * 100_000.0).round() as i64,
                (pair[1] / stroke_width * 100_000.0).round() as i64,
            ));
        }
    }
    Ok(SvgStyle {
        stroke,
        fill,
        stroke_width,
        dash_pattern,
        line_cap,
        line_join,
        miter_limit: (miter * 100_000.0).round() as i64,
        font_size,
        svg_font_family,
        font_family,
        bold,
        italic,
    })
}

/// Map TeX's private SVG font names to fonts commonly available in Word, while
/// keeping the original SVG family separately for glyph-advance lookup.
fn word_font(svg_font_family: &str) -> (String, bool, bool) {
    let family = svg_font_family
        .split(',')
        .next()
        .unwrap_or(svg_font_family)
        .trim()
        .trim_matches(['\'', '\"']);
    let normalized = family.to_ascii_lowercase();
    let bold = normalized.starts_with("ptmb")
        || normalized.starts_with("cmbx")
        || normalized.starts_with("cmssbx")
        || normalized.starts_with("cmttb");
    let italic = normalized.starts_with("ptmri")
        || normalized.starts_with("ptmbi")
        || normalized.starts_with("cmti")
        || normalized.starts_with("cmitt")
        || normalized.starts_with("cmssi")
        || normalized.starts_with("cmsl");
    let word_family = if normalized.starts_with("ptm")
        || normalized.starts_with("cmr")
        || normalized.starts_with("cmbx")
        || normalized.starts_with("cmti")
        || normalized.starts_with("cmitt")
        || normalized.starts_with("cmsl")
    {
        "Times New Roman"
    } else if normalized.starts_with("cmss") {
        "Arial"
    } else if normalized.starts_with("cmtt") {
        "Courier New"
    } else if ["cmsy", "cmmi", "cmex", "msam", "msbm", "rsfs"]
        .iter()
        .any(|prefix| normalized.starts_with(prefix))
    {
        "Cambria Math"
    } else {
        family
    };
    (word_family.into(), bold, italic)
}

fn svg_text_label(node: &Element, style: &SvgStyle, root: &Element) -> Result<String, String> {
    let mut fragments: Vec<(f64, String)> = Vec::new();
    let base_x = svg_len(svg_attr(node, "x"), "text x")?;
    if let Some(text) = node.text.as_deref().filter(|text| !text.is_empty()) {
        fragments.push((base_x, text.to_string()));
    }
    for child in node.elements() {
        if child.ns.as_deref() != Some(SVG_NS)
            || child.local != "tspan"
            || child.elements().next().is_some()
        {
            return Err("unsupported nested SVG text content".into());
        }
        for attribute in &child.attrs {
            if !((attribute.ns.is_none() && matches!(attribute.local.as_str(), "id" | "x"))
                || (attribute.ns.as_deref() == Some("http://www.w3.org/XML/1998/namespace")
                    && attribute.local == "space"))
            {
                return Err(format!(
                    "unsupported SVG tspan attribute {}",
                    attribute.local
                ));
            }
        }
        let text = child.text.clone().unwrap_or_default();
        let x = svg_attr(child, "x")
            .map(|value| svg_len(Some(value), "tspan x"))
            .transpose()?
            .unwrap_or_else(|| {
                fragments.last().map_or(base_x, |(x, previous)| {
                    *x + svg_text_advance(previous, style, root)
                })
            });
        if !text.is_empty() {
            fragments.push((x, text));
        }
        if let Some(tail) = child.tail.as_deref().filter(|tail| !tail.is_empty()) {
            let next_x = fragments.last().map_or(x, |(x, previous)| {
                *x + svg_text_advance(previous, style, root)
            });
            fragments.push((next_x, tail.to_string()));
        }
    }
    if fragments.is_empty() {
        return Err("TikZ SVG contains an empty text node".into());
    }
    let mut label = String::new();
    for (index, (x, text)) in fragments.iter().enumerate() {
        if index > 0 {
            let (previous_x, previous) = &fragments[index - 1];
            let gap = x - previous_x - svg_text_advance(previous, style, root);
            if gap > style.font_size * 0.22
                && !label.chars().last().is_some_and(char::is_whitespace)
            {
                label.push(' ');
            }
        }
        label.push_str(text);
    }
    Ok(label)
}

fn svg_text_advance(text: &str, style: &SvgStyle, root: &Element) -> f64 {
    let mut fonts = Vec::new();
    svg_nodes(root, "font", &mut fonts);
    fonts.retain(|font| svg_attr(font, "id") == Some(style.svg_font_family.as_str()));
    let Some(font) = fonts.first() else {
        return text.chars().count() as f64 * style.font_size * 0.5;
    };
    let mut advances = std::collections::BTreeMap::new();
    for glyph in font
        .elements()
        .filter(|child| child.ns.as_deref() == Some(SVG_NS) && child.local == "glyph")
    {
        if let (Some(unicode), Some(advance)) =
            (svg_attr(glyph, "unicode"), svg_attr(glyph, "horiz-adv-x"))
        {
            if let (Some(character), Ok(advance)) = (unicode.chars().next(), advance.parse::<f64>())
            {
                advances.insert(character, advance / 1000.0 * style.font_size);
            }
        }
    }
    text.chars()
        .map(|character| {
            advances
                .get(&character)
                .copied()
                .unwrap_or(style.font_size * 0.5)
        })
        .sum()
}

fn svg_color(value: &str) -> Result<Option<String>, String> {
    if value == "none" || value == "transparent" {
        return Ok(None);
    }
    let hex = value
        .strip_prefix('#')
        .ok_or_else(|| format!("unsupported TikZ SVG color {value:?}"))?;
    let hex = match hex.len() {
        3 => hex.chars().flat_map(|c| [c, c]).collect::<String>(),
        6 => hex.to_string(),
        _ => return Err(format!("unsupported TikZ SVG color {value:?}")),
    };
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("invalid TikZ SVG color {value:?}"));
    }
    Ok(Some(hex.to_ascii_uppercase()))
}

fn drawing_shape<'a>(
    parent: &'a mut Element,
    id: usize,
    name: &str,
    x: i64,
    y: i64,
    cx: i64,
    cy: i64,
) -> &'a mut Element {
    let shape = custom_sub(parent, "wps", "wsp");
    let mut non_visual = Element::new(&format!("{{{WPS_NS}}}cNvPr"));
    non_visual.prefix = Some("wps".to_string());
    non_visual.set("id", id.to_string());
    non_visual.set("name", format!("{name} {id}"));
    shape.insert(0, non_visual);
    custom_sub(shape, "wps", "cNvSpPr").set("txBox", "0");
    let props = custom_sub(shape, "wps", "spPr");
    let xf = sub(props, "a:xfrm", &[]);
    sub(xf, "a:off", &[("x", &x.to_string()), ("y", &y.to_string())]);
    sub(
        xf,
        "a:ext",
        &[
            ("cx", &cx.max(1).to_string()),
            ("cy", &cy.max(1).to_string()),
        ],
    );
    sub(props, "a:prstGeom", &[("prst", "rect")]);
    shape
}

#[derive(Clone, Copy)]
struct SvgCanvas {
    vx: f64,
    vy: f64,
    width: i64,
    height: i64,
}

fn append_path_shape(
    parent: &mut Element,
    id: usize,
    path: &str,
    matrix: SvgMatrix,
    canvas: SvgCanvas,
    style: &SvgStyle,
) -> Result<(), String> {
    let SvgCanvas {
        vx,
        vy,
        width,
        height,
    } = canvas;
    let commands = parse_path(path, matrix, vx, vy)?;
    if commands.is_empty() {
        return Err("TikZ SVG contains an empty path".into());
    }
    let shape = drawing_shape(parent, id, "Editable TikZ path", 0, 0, width, height);
    let props = shape.find_mut(&format!("{{{WPS_NS}}}spPr")).unwrap();
    props
        .children
        .retain(|c| !c.is(&tex2word_ooxml::xml::qn("a:prstGeom")));
    let geom = sub(props, "a:custGeom", &[]);
    sub(geom, "a:avLst", &[]);
    sub(geom, "a:gdLst", &[]);
    sub(geom, "a:ahLst", &[]);
    sub(geom, "a:cxnLst", &[]);
    sub(
        geom,
        "a:rect",
        &[
            ("l", "0"),
            ("t", "0"),
            ("r", &width.to_string()),
            ("b", &height.to_string()),
        ],
    );
    let list = sub(geom, "a:pathLst", &[]);
    let fill = if style.fill.is_some() { "norm" } else { "none" };
    let p = sub(
        list,
        "a:path",
        &[
            ("w", &width.to_string()),
            ("h", &height.to_string()),
            ("fill", fill),
            ("stroke", if style.stroke.is_some() { "1" } else { "0" }),
        ],
    );
    for (command, points) in commands {
        let node = sub(p, &command, &[]);
        for (x, y) in points {
            sub(
                node,
                "a:pt",
                &[("x", &x.round().to_string()), ("y", &y.round().to_string())],
            );
        }
    }
    if let Some(fill) = &style.fill {
        let f = sub(props, "a:solidFill", &[]);
        sub(f, "a:srgbClr", &[("val", fill)]);
    }
    let line = sub(
        props,
        "a:ln",
        &[(
            "w",
            &((style.stroke_width * EMU_PER_BP).round() as i64)
                .max(1)
                .to_string(),
        )],
    );
    if let Some(stroke) = &style.stroke {
        let f = sub(line, "a:solidFill", &[]);
        sub(f, "a:srgbClr", &[("val", stroke)]);
        line.set("cap", style.line_cap);
        if !style.dash_pattern.is_empty() {
            let dash = sub(line, "a:custDash", &[]);
            for (length, space) in &style.dash_pattern {
                sub(
                    dash,
                    "a:ds",
                    &[("d", &length.to_string()), ("sp", &space.to_string())],
                );
            }
        }
        if style.line_join == "miter" {
            sub(line, "a:miter", &[("lim", &style.miter_limit.to_string())]);
        } else {
            sub(line, &format!("a:{}", style.line_join), &[]);
        }
    } else {
        sub(line, "a:noFill", &[]);
    }
    Ok(())
}

type SvgPathCommand = (String, Vec<(f64, f64)>);

fn parse_path(
    path: &str,
    matrix: SvgMatrix,
    vx: f64,
    vy: f64,
) -> Result<Vec<SvgPathCommand>, String> {
    let re = Regex::new(r"[A-Za-z]|[-+]?(?:\d*\.)?\d+(?:[eE][-+]?\d+)?");
    let tokens: Vec<String> = re
        .find_iter(path)
        .iter()
        .map(|m| m.group_str(0).to_string())
        .collect();
    let compact: String = path
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && *c != ',')
        .collect();
    if compact != tokens.concat() {
        return Err(format!("unsupported TikZ SVG path syntax: {path}"));
    }
    let mut out = Vec::new();
    let mut i = 0;
    let mut cmd = ' ';
    let mut cur = (0.0, 0.0);
    let mut start = (0.0, 0.0);
    let mut cubic_control = None;
    while i < tokens.len() {
        if tokens[i].len() == 1 && tokens[i].as_bytes()[0].is_ascii_alphabetic() {
            cmd = tokens[i].chars().next().unwrap();
            i += 1;
        }
        if cmd == 'Z' || cmd == 'z' {
            out.push(("a:close".into(), vec![]));
            cur = start;
            cubic_control = None;
            cmd = ' ';
            continue;
        }
        let rel = cmd.is_ascii_lowercase();
        let upper = cmd.to_ascii_uppercase();
        let read = |i: &mut usize| -> Result<f64, String> {
            let v = tokens
                .get(*i)
                .ok_or_else(|| format!("truncated TikZ SVG path: {path}"))?
                .parse::<f64>()
                .map_err(|_| format!("invalid TikZ SVG path: {path}"))?;
            *i += 1;
            Ok(v)
        };
        let old = cur;
        let (name, points) = match upper {
            'M' | 'L' => {
                let x = read(&mut i)?;
                let y = read(&mut i)?;
                let p = (
                    if rel { old.0 + x } else { x },
                    if rel { old.1 + y } else { y },
                );
                cur = p;
                cubic_control = None;
                if upper == 'M' {
                    start = p;
                    ("a:moveTo", vec![p])
                } else {
                    ("a:lnTo", vec![p])
                }
            }
            'H' => {
                let x = read(&mut i)?;
                cur = (if rel { old.0 + x } else { x }, old.1);
                cubic_control = None;
                ("a:lnTo", vec![cur])
            }
            'V' => {
                let y = read(&mut i)?;
                cur = (old.0, if rel { old.1 + y } else { y });
                cubic_control = None;
                ("a:lnTo", vec![cur])
            }
            'C' => {
                let mut p = Vec::new();
                for _ in 0..3 {
                    let x = read(&mut i)?;
                    let y = read(&mut i)?;
                    p.push((
                        if rel { old.0 + x } else { x },
                        if rel { old.1 + y } else { y },
                    ));
                }
                cur = p[2];
                cubic_control = Some(p[1]);
                ("a:cubicBezTo", p)
            }
            'S' => {
                let reflected = cubic_control
                    .map(|(x, y)| (2.0 * old.0 - x, 2.0 * old.1 - y))
                    .unwrap_or(old);
                let x = read(&mut i)?;
                let y = read(&mut i)?;
                let control = (
                    if rel { old.0 + x } else { x },
                    if rel { old.1 + y } else { y },
                );
                let x = read(&mut i)?;
                let y = read(&mut i)?;
                let end = (
                    if rel { old.0 + x } else { x },
                    if rel { old.1 + y } else { y },
                );
                cur = end;
                cubic_control = Some(control);
                ("a:cubicBezTo", vec![reflected, control, end])
            }
            'Q' => {
                let mut p = Vec::new();
                for _ in 0..2 {
                    let x = read(&mut i)?;
                    let y = read(&mut i)?;
                    p.push((
                        if rel { old.0 + x } else { x },
                        if rel { old.1 + y } else { y },
                    ));
                }
                cur = p[1];
                cubic_control = None;
                ("a:quadBezTo", p)
            }
            other => return Err(format!("SVG path command {other} is not supported")),
        };
        let mapped = points
            .into_iter()
            .map(|(x, y)| {
                let (x, y) = matrix.point(x, y);
                ((x - vx) * EMU_PER_BP, (y - vy) * EMU_PER_BP)
            })
            .collect();
        out.push((name.into(), mapped));
        if upper == 'M' {
            cmd = if rel { 'l' } else { 'L' };
        }
    }
    Ok(out)
}

fn append_text_shape(
    parent: &mut Element,
    id: usize,
    text: &str,
    position: (f64, f64),
    matrix: SvgMatrix,
    canvas: SvgCanvas,
    style: &SvgStyle,
) -> Result<(), String> {
    if text.is_empty() {
        return Err("TikZ SVG contains an empty text node".into());
    }
    let SvgCanvas {
        vx,
        vy,
        width,
        height,
    } = canvas;
    let (x, y) = matrix.point(position.0, position.1);
    let size = style.font_size;
    let px = ((x - vx) * EMU_PER_BP).round() as i64;
    let py = ((y - vy - size * 0.82) * EMU_PER_BP).round() as i64;
    let cx = ((text.chars().count().max(1) as f64 * size * 0.72) * EMU_PER_BP).round() as i64;
    let cy = (size * 1.25 * EMU_PER_BP).round() as i64;
    let shape = drawing_shape(
        parent,
        id,
        "Editable TikZ label",
        px,
        py,
        cx.min(width.max(1)),
        cy.min(height.max(1)),
    );
    shape
        .find_mut(&format!("{{{WPS_NS}}}cNvSpPr"))
        .unwrap()
        .set("txBox", "1");
    let props = shape.find_mut(&format!("{{{WPS_NS}}}spPr")).unwrap();
    props
        .children
        .retain(|c| !c.is(&tex2word_ooxml::xml::qn("a:prstGeom")));
    sub(props, "a:prstGeom", &[("prst", "rect")]);
    sub(props, "a:noFill", &[]);
    let ln = sub(props, "a:ln", &[]);
    sub(ln, "a:noFill", &[]);
    let txbx = custom_sub(shape, "wps", "txbx");
    let content = sub(txbx, "w:txbxContent", &[]);
    let p = sub(content, "w:p", &[]);
    let ppr = sub(p, "w:pPr", &[]);
    sub(
        ppr,
        "w:spacing",
        &[
            ("w:before", "0"),
            ("w:after", "0"),
            ("w:line", &((size * 24.0).round() as i64).max(1).to_string()),
            ("w:lineRule", "exact"),
        ],
    );
    let r = sub(p, "w:r", &[]);
    let rpr = sub(r, "w:rPr", &[]);
    sub(
        rpr,
        "w:rFonts",
        &[
            ("w:ascii", &style.font_family),
            ("w:hAnsi", &style.font_family),
            ("w:eastAsia", &style.font_family),
        ],
    );
    if style.bold {
        sub(rpr, "w:b", &[]);
    }
    if style.italic {
        sub(rpr, "w:i", &[]);
    }
    let color = style.fill.as_deref().unwrap_or("000000");
    sub(rpr, "w:color", &[("w:val", color)]);
    sub(
        rpr,
        "w:sz",
        &[("w:val", &((size * 2.0).round() as i64).max(1).to_string())],
    );
    let t = text_el("w:t", text, &[]);
    let mut t = t;
    preserve_space(&mut t);
    r.append(t);
    let body = custom_sub(shape, "wps", "bodyPr");
    for (key, value) in [
        ("wrap", "none"),
        ("lIns", "0"),
        ("tIns", "0"),
        ("rIns", "0"),
        ("bIns", "0"),
        ("anchor", "t"),
    ] {
        body.set(key, value);
    }
    sub(body, "a:noAutofit", &[]);
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn native_svg_smooth_cubic_paths_reflect_the_previous_control_point() {
        let commands = super::parse_path(
            "M0 0 C10 0 20 10 30 10 S50 20 60 10",
            super::SvgMatrix::parse(None).unwrap(),
            0.0,
            0.0,
        )
        .unwrap();
        assert_eq!(commands[1].0, "a:cubicBezTo");
        assert_eq!(commands[2].0, "a:cubicBezTo");
        assert_eq!(
            commands[2].1[0],
            (40.0 * super::EMU_PER_BP, 10.0 * super::EMU_PER_BP)
        );
        assert_eq!(
            commands[2].1[1],
            (50.0 * super::EMU_PER_BP, 20.0 * super::EMU_PER_BP)
        );
        assert_eq!(
            commands[2].1[2],
            (60.0 * super::EMU_PER_BP, 10.0 * super::EMU_PER_BP)
        );
    }

    #[test]
    fn native_composite_body_keeps_comments_nested_labels_and_definition_order() {
        let source = concat!(
            "% { \\caption{fake}\n\\begin{figure*}[t]\n",
            "\\def\\mark{first}\n\\begin{tikzpicture}\\label{inside}\\node{\\mark};\\end{tikzpicture}\n",
            "\\def\\mark{second}\\par\\vspace{2mm}\n",
            "\\begin{tikzpicture}\\node{\\mark};\\end{tikzpicture}\n",
            "\\caption[short {nested}]{Outer {nested}}\\label{outside}\\end{figure*} \n% tail\n"
        );
        let body = super::native_figure_body(source).unwrap();
        assert!(body.contains("\\label{inside}"));
        assert!(!body.contains("outside") && !body.contains("Outer"));
        assert!(body.find("first").unwrap() < body.find("second").unwrap());
        assert_eq!(body.matches("\\def\\mark").count(), 2);
        for invalid in [
            "\\begin{figure}text",
            "\\begin{figure}\\caption{bad\\end{figure}",
            "\\begin{figure}\\end{tikzpicture}\\end{figure}",
            "\\begin{figure}\\end{figure}extra",
        ] {
            assert!(super::native_figure_body(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn native_svg_does_not_paint_definitions_or_ignore_ancestor_styles() {
        let root = super::fromstring(br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><defs><path d="M0 0L5 5"/></defs><path d="M0 0L10 10"/></svg>"##).unwrap();
        assert_eq!(super::svg_to_drawing(&root).unwrap().shape_count(), 1);
        for attributes in [
            "fill='#ff0000'",
            "style='font-size:7px'",
            "opacity='0.5'",
            "class='red'",
        ] {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><g {attributes}><path d="M0 0L10 10"/></g></svg>"#
            );
            assert!(
                super::svg_to_drawing(&super::fromstring(svg.as_bytes()).unwrap()).is_err(),
                "{attributes}"
            );
        }
    }

    #[test]
    fn native_svg_refuses_unrepresented_leaf_visual_effects() {
        for attributes in [
            "display='none'",
            "visibility='hidden'",
            "opacity='0'",
            "fill-opacity='0'",
            "clip-path='url(#clip)'",
            "style='opacity:0'",
            "font-weight='500'",
            "font-style='oblique'",
        ] {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><path {attributes} d="M0 0L10 10"/></svg>"#
            );
            assert!(
                super::svg_to_drawing(&super::fromstring(svg.as_bytes()).unwrap()).is_err(),
                "leaf effect must not vanish: {attributes}"
            );
        }
    }

    #[test]
    fn native_svg_refuses_tspan_layout_and_preserves_tail_text() {
        for attributes in [
            "dy='-5'",
            "y='5'",
            "style='fill:red'",
            "transform='matrix(1 0 0 1 0 2)'",
        ] {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><text x="0" y="10">A<tspan {attributes}>B</tspan></text></svg>"#
            );
            assert!(
                super::svg_to_drawing(&super::fromstring(svg.as_bytes()).unwrap()).is_err(),
                "tspan effect must not vanish: {attributes}"
            );
        }
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><text x="0" y="10">A<tspan>B</tspan>C</text></svg>"#;
        let native = super::svg_to_drawing(&super::fromstring(svg).unwrap()).unwrap();
        let xml =
            String::from_utf8(tex2word_ooxml::xml::serialize(&native.drawing).unwrap()).unwrap();
        assert!(xml.contains(">ABC<"), "tspan tail was lost: {xml}");
    }

    #[test]
    fn native_svg_preserves_stroke_caps_joins_and_miter_limit() {
        for (cap, expected_cap, join, expected_join) in [
            ("butt", "flat", "miter", "miter"),
            ("round", "rnd", "round", "round"),
            ("square", "sq", "bevel", "bevel"),
        ] {
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><path stroke="#000000" fill="none" stroke-linecap="{cap}" stroke-linejoin="{join}" stroke-miterlimit="10" d="M0 0L10 10"/></svg>"##
            );
            let native =
                super::svg_to_drawing(&super::fromstring(svg.as_bytes()).unwrap()).unwrap();
            let xml = String::from_utf8(tex2word_ooxml::xml::serialize(&native.drawing).unwrap())
                .unwrap();
            assert!(xml.contains(&format!("cap=\"{expected_cap}\"")), "{xml}");
            assert!(xml.contains(&format!("<a:{expected_join}")), "{xml}");
            if join == "miter" {
                assert!(xml.contains("lim=\"1000000\""), "{xml}");
            }
        }
    }

    #[test]
    fn native_svg_preserves_custom_dash_lengths_and_default_stroke_width() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><path stroke="#000000" fill="none" stroke-width="2" stroke-dasharray="3, 4, 5" d="M0 0L10 10"/></svg>"##;
        let native = super::svg_to_drawing(&super::fromstring(svg).unwrap()).unwrap();
        let xml =
            String::from_utf8(tex2word_ooxml::xml::serialize(&native.drawing).unwrap()).unwrap();
        for dash in [
            "d=\"150000\" sp=\"200000\"",
            "d=\"250000\" sp=\"150000\"",
            "d=\"200000\" sp=\"250000\"",
        ] {
            assert!(
                xml.contains(dash),
                "dash length or phase was changed: {xml}"
            );
        }
        let root = super::fromstring(br##"<svg xmlns="http://www.w3.org/2000/svg"><path stroke="#000000" d="M0 0L10 10"/></svg>"##).unwrap();
        assert_eq!(
            super::svg_style(root.elements().next().unwrap(), &root)
                .unwrap()
                .stroke_width,
            1.0
        );
    }

    #[test]
    fn native_svg_resolves_css_specificity_class_tokens_and_inline_precedence() {
        let root = super::fromstring(
            br##"<svg xmlns="http://www.w3.org/2000/svg"><style>
            .line {stroke:#333333} path {stroke:#111111} path.line {stroke:#444444}
            .line {stroke:#555555} .line-extra {fill:#abcdef}
            </style><path class="line-extra line" stroke="#222222" fill="none" d="M0 0L10 10"/>
            <path class="line-extra" stroke="#222222" d="M0 0L10 10" style="stroke:#666666"/>
            <path class="line-extra" d="M0 0L10 10"/></svg>"##,
        )
        .unwrap();
        let paths: Vec<_> = root
            .elements()
            .filter(|node| node.local == "path")
            .collect();
        assert_eq!(
            super::svg_style(paths[0], &root).unwrap().stroke.as_deref(),
            Some("444444")
        );
        assert_eq!(
            super::svg_style(paths[1], &root).unwrap().stroke.as_deref(),
            Some("666666")
        );
        assert_eq!(
            super::svg_style(paths[2], &root).unwrap().stroke.as_deref(),
            Some("111111")
        );
        for css in [
            "path {opacity:0}",
            "path {filter:url(#blur)}",
            "g path {fill:red}",
        ] {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><style>{css}</style><path d="M0 0L10 10"/></svg>"#
            );
            assert!(
                super::svg_to_drawing(&super::fromstring(svg.as_bytes()).unwrap()).is_err(),
                "{css}"
            );
        }
    }

    #[test]
    fn native_dvi_requires_a_valid_single_page_trailer() {
        let make = |pages: u16| {
            let mut data = vec![248];
            data.resize(27, 0);
            data.extend(pages.to_be_bytes());
            data.extend([249, 0, 0, 0, 0, 2, 223, 223, 223, 223]);
            data
        };
        assert!(super::require_one_dvi_page(&make(1)).is_ok());
        assert!(super::require_one_dvi_page(&make(0)).is_err());
        assert!(super::require_one_dvi_page(&make(2)).is_err());
        assert!(super::require_one_dvi_page(&[249, 255, 255, 255, 255, 2, 223]).is_err());
    }

    #[test]
    fn native_document_does_not_discard_later_dvi_pages() {
        if super::which("latex").is_none() || super::which("dvisvgm").is_none() {
            return;
        }
        let result = super::compile_native_document(
            concat!(
                "\\documentclass{article}\\pagestyle{empty}\\begin{document}",
                "first\\newpage second\\end{document}"
            ),
            ".",
        );
        assert!(result.unwrap_err().contains("found 2"));
    }

    use super::*;

    #[test]
    fn native_svg_composes_ancestor_and_leaf_translations() {
        let nested = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 60" transform="matrix(1 0 0 1 3 4)">
          <g transform="matrix(1 0 0 1 10 5)">
            <path d="M 1 2 L 21 2 L 21 12 Z" fill="#123456"/>
            <g transform="matrix(1 0 0 1 -2 7)">
              <text x="2" y="12" transform="matrix(1 0 0 1 1 -3)" font-size="10">front</text>
            </g>
          </g>
          <path d="M 1 2 L 21 2" transform="matrix(1 0 0 1 -1 2)" stroke="#654321" fill="none"/>
        </svg>"##;
        let flat = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 60">
          <path d="M 1 2 L 21 2 L 21 12 Z" transform="matrix(1 0 0 1 13 9)" fill="#123456"/>
          <text x="2" y="12" transform="matrix(1 0 0 1 12 13)" font-size="10">front</text>
          <path d="M 1 2 L 21 2" transform="matrix(1 0 0 1 2 6)" stroke="#654321" fill="none"/>
        </svg>"##;
        let draw = |source: &str| {
            let root = fromstring(source.as_bytes()).unwrap();
            let figure = svg_to_drawing(&root).unwrap();
            tex2word_ooxml::xml::serialize(&figure.drawing).unwrap()
        };
        assert_eq!(
            draw(nested),
            draw(flat),
            "nested SVG translations must match their equivalent flattened coordinates"
        );
    }

    #[test]
    fn native_svg_rejects_unsupported_ancestor_transforms() {
        for transform in ["matrix(2 0 0 1 0 0)", "matrix(1 1 0 1 0 0)", "rotate(15)"] {
            let source = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 40">
                <g transform="{transform}"><text x="2" y="12">label</text></g></svg>"#
            );
            let result = svg_to_drawing(&fromstring(source.as_bytes()).unwrap());
            assert!(
                result.is_err(),
                "unsupported ancestor {transform} must not be silently ignored"
            );
        }
    }

    #[test]
    fn native_svg_rejects_nonfinite_or_overflowing_translations() {
        for (outer, inner) in [
            ("matrix(1 0 0 1 NaN 0)", "matrix(1 0 0 1 0 0)"),
            ("matrix(1 0 0 1 0 0)", "matrix(1 0 0 1 inf 0)"),
            ("matrix(1 0 0 1 1e308 0)", "matrix(1 0 0 1 1e308 0)"),
        ] {
            let source = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 40">
                <g transform="{outer}"><text x="2" y="12" transform="{inner}">label</text></g></svg>"#
            );
            let result = svg_to_drawing(&fromstring(source.as_bytes()).unwrap());
            assert!(
                result.is_err(),
                "nonfinite composed geometry must be refused: {outer}, {inner}"
            );
        }
    }

    #[test]
    fn native_text_properties_use_wordprocessingml_attribute_namespaces() {
        let source = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 40">
          <text x="2" y="12" font-family="Times New Roman" font-size="10" fill="#123456">sample</text>
        </svg>"##;
        let figure = svg_to_drawing(&fromstring(source.as_bytes()).unwrap()).unwrap();
        let xml = tex2word_ooxml::xml::serialize(&figure.drawing).unwrap();
        let drawing = fromstring(&xml).unwrap();
        let expected = [
            (
                "w:spacing",
                vec![
                    ("before", "0"),
                    ("after", "0"),
                    ("line", "240"),
                    ("lineRule", "exact"),
                ],
            ),
            (
                "w:rFonts",
                vec![
                    ("ascii", "Times New Roman"),
                    ("hAnsi", "Times New Roman"),
                    ("eastAsia", "Times New Roman"),
                ],
            ),
            ("w:color", vec![("val", "123456")]),
            ("w:sz", vec![("val", "20")]),
        ];
        for (tag, attributes) in expected {
            let nodes = drawing.iter(Some(&tex2word_ooxml::xml::qn(tag)));
            assert_eq!(nodes.len(), 1, "expected one {tag}");
            let node = nodes[0];
            for (name, value) in attributes {
                assert_eq!(
                    node.get(&tex2word_ooxml::xml::qn(&format!("w:{name}"))),
                    Some(value),
                    "{tag} needs a qualified WordprocessingML {name} attribute"
                );
                assert_eq!(
                    node.get(name),
                    None,
                    "{tag} must not emit unqualified {name}"
                );
            }
        }
        // DrawingML geometry attributes have different namespace rules.
        let offsets = drawing.iter(Some(&tex2word_ooxml::xml::qn("a:off")));
        assert!(!offsets.is_empty());
        assert!(offsets
            .iter()
            .all(|node| node.get("x").is_some()
                && node.get(&tex2word_ooxml::xml::qn("w:x")).is_none()));
    }

    #[test]
    fn native_svg_keeps_interleaved_path_and_text_paint_order() {
        let source = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 40">
          <text x="2" y="12" font-size="10">behind</text>
          <g><path d="M 0 0 L 70 0 L 70 25 L 0 25 Z" fill="#ffffff"/></g>
          <text x="2" y="12" font-size="10">front</text>
        </svg>"##;
        let figure = svg_to_drawing(&fromstring(source.as_bytes()).unwrap()).unwrap();
        let shapes = figure.drawing.iter(Some(&format!("{{{WPS_NS}}}wsp")));
        let labels: Vec<_> = shapes
            .iter()
            .map(|shape| {
                let labels = shape.iter(Some(&tex2word_ooxml::xml::qn("w:t")));
                if labels.is_empty() {
                    "[path]".to_string()
                } else {
                    labels.iter().map(|label| label.itertext()).collect()
                }
            })
            .collect();
        assert_eq!(
            labels,
            ["behind", "[path]", "front"],
            "DrawingML child order must retain SVG paint order for overlapping paths and text"
        );
        let ids: Vec<_> = figure
            .drawing
            .iter(Some(&format!("{{{WPS_NS}}}cNvPr")))
            .iter()
            .map(|node| {
                node.attrs
                    .iter()
                    .find(|attr| attr.local == "id")
                    .unwrap()
                    .value
                    .as_str()
            })
            .collect();
        assert_eq!(ids, ["1", "2", "3"]);
    }

    #[test]
    fn native_shapes_have_stable_unique_nonvisual_properties() {
        let mut drawing = el("w:drawing", &[]);
        let inline = sub(&mut drawing, "wp:inline", &[]);
        sub(inline, "wp:docPr", &[("id", "7"), ("name", "container")]);
        let graphic = sub(inline, "a:graphic", &[]);
        let graphic_data = sub(graphic, "a:graphicData", &[]);
        let group = custom_sub(graphic_data, "wpg", "wgp");
        for (id, name) in [(1, "TikZ path"), (2, "TikZ label"), (3, "TikZ label")] {
            drawing_shape(group, id, name, 0, 0, 100, 100);
        }
        let mut figure = NativeTikzFigure {
            drawing,
            width_emu: 100,
            height_emu: 100,
        };

        let props = figure.drawing.iter(Some(&format!("{{{WPS_NS}}}cNvPr")));
        fn attr<'a>(element: &'a Element, name: &str) -> Option<&'a str> {
            element
                .attrs
                .iter()
                .find(|attribute| attribute.local == name)
                .map(|attribute| attribute.value.as_str())
        }
        assert_eq!(props.len(), 3);
        assert_eq!(
            props.iter().map(|p| attr(p, "id")).collect::<Vec<_>>(),
            [Some("1"), Some("2"), Some("3"),]
        );
        assert_eq!(
            props.iter().map(|p| attr(p, "name")).collect::<Vec<_>>(),
            [
                Some("TikZ path 1"),
                Some("TikZ label 2"),
                Some("TikZ label 3"),
            ]
        );
        assert_eq!(figure.shape_count(), 3);

        assert_eq!(figure.set_shape_id_start(20).unwrap(), 3);
        let ids = figure
            .drawing
            .iter(Some(&format!("{{{WPS_NS}}}cNvPr")))
            .iter()
            .map(|p| attr(p, "id").unwrap())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["20", "21", "22"]);
        let names = figure
            .drawing
            .iter(Some(&format!("{{{WPS_NS}}}cNvPr")))
            .iter()
            .map(|p| attr(p, "name").unwrap())
            .collect::<Vec<_>>();
        assert_eq!(names, ["TikZ path 20", "TikZ label 21", "TikZ label 22"]);
        let doc_pr = figure
            .drawing
            .find_path(&[
                &tex2word_ooxml::xml::qn("wp:inline"),
                &tex2word_ooxml::xml::qn("wp:docPr"),
            ])
            .unwrap();
        assert_eq!(attr(doc_pr, "id"), Some("7"));
        assert!(figure.set_shape_id_start(u32::MAX - 1).is_err());
    }

    #[test]
    fn tex_svg_fonts_map_to_word_faces_without_losing_style_or_glyph_metrics() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="60pt" height="30pt" viewBox="0 0 60 30">
          <defs><style type="text/css"><![CDATA[
            .regular {font-family:ptmr8r;font-size:10px}
            .bold {font-family:ptmb8r;font-size:10px}
            .italic {font-family:ptmri8r;font-size:10px}
            .bolditalic {font-family:ptmbi8r;font-size:10px}
            .symbol {font-family:cmsy8;font-size:10px}
            .cssface {font-family:'Times New Roman';font-size:10px;font-weight:700;font-style:italic}
          ]]></style>
          <font id="ptmr8r"><glyph unicode="A" horiz-adv-x="750"/></font>
          </defs>
          <text class="regular" x="1" y="5">A</text>
          <text class="bold" x="1" y="10">B</text>
          <text class="italic" x="1" y="15">C</text>
          <text class="bolditalic" x="1" y="20">D</text>
          <text class="symbol" x="1" y="25">↑</text>
          <text class="cssface" x="1" y="30">E</text>
        </svg>"#;
        let root = fromstring(svg.as_bytes()).unwrap();
        let figure = svg_to_drawing(&root).unwrap();
        let xml =
            String::from_utf8(tex2word_ooxml::xml::serialize(&figure.drawing).unwrap()).unwrap();

        assert!(xml.contains("ascii=\"Times New Roman\""), "{xml}");
        assert!(xml.contains("ascii=\"Cambria Math\""), "{xml}");
        assert_eq!(xml.matches("<w:b/>").count(), 3, "{xml}");
        assert_eq!(xml.matches("<w:i/>").count(), 3, "{xml}");
        let mut texts = Vec::new();
        svg_nodes(&root, "text", &mut texts);
        let regular = svg_style(texts.first().unwrap(), &root).unwrap();
        assert_eq!(svg_text_advance("A", &regular, &root), 7.5);
    }

    #[test]
    fn composite_keeps_drawing_definitions_and_removes_outer_caption() {
        let source = concat!(
            r"\begin{figure}[t]\newsavebox\icon\sbox{\icon}{x}",
            r"\begin{tikzpicture}[remember picture]\node(a){\usebox\icon};\end{tikzpicture}",
            r"\begin{tikzpicture}[overlay]\draw (a)--(1,0);\end{tikzpicture}",
            r"\caption[Short]{Outer {caption}}\label{fig:x}\end{figure}"
        );
        assert!(needs_composition(source));
        let document = build_composite(source, r"\usepackage[most]{tcolorbox}", false, 5_029_200);
        assert!(document.contains(r"\newsavebox\icon"));
        assert_eq!(document.matches(r"\begin{tikzpicture}").count(), 2);
        assert!(document.contains(r"\setlength{\textwidth}{396.000000bp}"));
        assert!(!document.contains(r"\begin{figure}"));
        assert!(!document.contains(r"\caption"));
        assert!(!document.contains(r"\label{fig:x}"));
        assert!(document.contains(r"\usepackage[most]{tcolorbox}"));
    }

    #[test]
    fn extracts_every_picture_in_order() {
        let src = concat!(
            r"\centering\begin{tikzpicture}\node{a};\end{tikzpicture}\par",
            r"\begin{tikzpicture}\node{\begin{tikzpicture}\node{in};\end{tikzpicture}};",
            r"\end{tikzpicture}\caption{x}"
        );
        let pics = extract_pictures(src);
        assert_eq!(pics.len(), 2);
        assert_eq!(pics[0], r"\begin{tikzpicture}\node{a};\end{tikzpicture}");
        // the nested picture stays inside the outer one
        assert!(pics[1].ends_with(r"\end{tikzpicture}};\end{tikzpicture}"));
        assert_eq!(extract_picture(src).as_deref(), Some(pics[0].as_str()));
        assert!(extract_pictures(r"\begin{tikzpicture} unclosed").is_empty());
    }

    #[test]
    fn keeps_figure_local_definitions() {
        let src = concat!(
            "\\centering\n\\definecolor{bar}{RGB}{1,2,3}\n",
            "\\begin{tikzpicture}\n\\definecolor{inner}{RGB}{4,5,6}\n\\end{tikzpicture}\n"
        );
        // the picture's own definitions travel with the picture
        assert_eq!(figure_definitions(src), r"\definecolor{bar}{RGB}{1,2,3}");
    }

    #[test]
    fn keeps_local_forest_commands_and_decorations() {
        let source = concat!(
            "\\pgfdeclaredecoration{line}{initial}{\\state{final}{}}\n",
            "\\newcommand{\\reward}{+}\n",
            r"\begin{forest}[\reward]\end{forest}"
        );
        let definitions = figure_definitions(source);
        assert!(definitions.contains(r"\pgfdeclaredecoration{line}"));
        assert!(definitions.contains(r"\newcommand{\reward}"));
        assert!(!definitions.contains(r"\begin{forest}"));
    }

    #[test]
    fn text_fonts_follow_the_engine() {
        let pre = "\\usepackage{times}\n\\usepackage{fontspec}\n\\usepackage{hyperref}";
        let pdf = filtered_preamble(pre, false);
        assert!(pdf.contains("{times}") && !pdf.contains("fontspec"));
        let uni = filtered_preamble(pre, true);
        assert!(uni.contains("fontspec") && !uni.contains("{times}"));
        assert!(!pdf.contains("hyperref") && !uni.contains("hyperref"));
        assert!(filtered_preamble("\\usepackage{anyfontsize}", false).contains("anyfontsize"));
    }

    #[test]
    fn pdflatex_documents_prefer_pdflatex() {
        let order = engine_order("\\begin{tikzpicture}\\end{tikzpicture}", "");
        if order.contains(&"pdflatex") {
            assert_eq!(order[0], "pdflatex");
        }
        let order = engine_order("x", "\\usepackage{fontspec}");
        if let Some(first) = order.first() {
            assert_ne!(*first, "pdflatex", "{order:?}");
        }
    }
}
