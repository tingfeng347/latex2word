//! Render TikZ/PGF pictures by compiling them with a TeX engine (port of
//! `backend/tikz.py`, extended): each picture of a figure is wrapped in a
//! `standalone` document, compiled with the engine that suits the document,
//! and the cropped PDF is rasterised by `raster` (poppler's `pdftoppm`).
//! Without an engine or a rasteriser, `render*` return `None` (before
//! compiling, as the reference does) and the writer explains why.

use std::sync::LazyLock;

use tex2word_ir::re::Regex;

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

/// `shutil.which(name)`: an executable file of that name on `PATH`.
pub fn which(name: &str) -> Option<String> {
    if std::env::var_os("TEX2WORD_NO_EXTERNAL_TOOLS").is_some() {
        return None;
    }
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let cand = dir.join(name);
        if let Ok(meta) = std::fs::metadata(&cand) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if meta.is_file() && meta.permissions().mode() & 0o111 != 0 {
                    return Some(cand.to_string_lossy().into_owned());
                }
            }
            #[cfg(not(unix))]
            {
                if meta.is_file() {
                    return Some(cand.to_string_lossy().into_owned());
                }
            }
        }
    }
    None
}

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
    render_program(picture, &preamble, base_dir, None)
}

fn render_program(
    picture: &str,
    preamble: &str,
    base_dir: &str,
    composite_width: Option<i64>,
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

#[cfg(test)]
mod tests {
    use super::*;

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
