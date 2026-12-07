//! Source preprocessing: comment stripping, `\input`/`\include` flattening and
//! the source-level rewrites that run before macro expansion (port of
//! `frontend/preprocess.py`).

use std::collections::HashMap;
use std::io;
use std::sync::LazyLock;

use tex2word_ir::pyos::{self, Errors};
use tex2word_ir::pystr;
use tex2word_ir::re::{self, Flags, Regex};

macro_rules! lazy_re {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pat));
    };
    ($name:ident, $pat:expr, $flags:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::with_flags($pat, $flags));
    };
}

// \input{f}, \include{f}, and the plain-TeX \input f (ended by a space)
lazy_re!(
    INPUT_RE,
    r"\\(?:input|include)\s*\{([^}]+)\}|\\input[ \t]+(?![\\{])([^\s{}%\\]+)"
);
lazy_re!(GRAPHICSPATH_RE, r"\\graphicspath(?![A-Za-z@])");
// subfiles: \subfile{f} / \subfileinclude{f} inline the subfile's document body
lazy_re!(SUBFILE_RE, r"\\subfile(?:include)?\s*\{([^}]+)\}");
lazy_re!(ENDINPUT_RE, r"\\endinput(?![A-Za-z@])");
// shortvrb turns a delimiter into an active verbatim character. Handle the
// common MakeShortVerb/DeleteShortVerb form before macro expansion so
// commands printed as documentation (for example |\\appendix|) cannot be
// executed by the parser.
lazy_re!(
    SHORTVERB_DECL_RE,
    r"\\(?P<action>MakeShortVerb|DeleteShortVerb)\s*\*?\s*\{\s*\\?(?P<delim>[^\s{}])\s*\}"
);
lazy_re!(
    SHORTVERB_ENV_BEGIN_RE,
    r"\\begin\s*\{(?P<env>verbatim\*?|Verbatim\*?|BVerbatim|LVerbatim|lstlisting|minted|alltt|filecontents\*?|comment|spverbatim|boxedverbatim)\}"
);
// import package: \import{dir/}{file}, \subimport{dir/}{file} (and *from variants)
lazy_re!(
    IMPORT_RE,
    r"\\(?:sub)?(?:import|includefrom|inputfrom)\s*\{([^}]+)\}\s*\{([^}]+)\}"
);
lazy_re!(
    CMIDRULE_TRIM_RE,
    r"\\cmidrule(?![A-Za-z@])(?:\s*\[[^\]]*\])?\s*"
);

/// Word's partial cell borders do not have booktabs' end trimming. Consume
/// that layout argument completely, including dimension groups such as
/// l{\tabcolsep}r{\dimexpr 2pt+1pt\relax}, before the walker reads {a-b}.
fn strip_cmidrule_trims(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut pos = 0;
    for m in CMIDRULE_TRIM_RE.find_iter(source) {
        if source.as_bytes().get(m.end()) != Some(&b'(') {
            continue;
        }
        let (_, end) = read_balanced(source, m.end(), '(', ')');
        if !source[..end].ends_with(')') {
            continue;
        }
        out.push_str(&source[pos..m.end()]);
        pos = end;
    }
    out.push_str(&source[pos..]);
    out
}

/// environments whose body is verbatim: a `%` there is text, not a comment
const VERBATIM_ENVS: &[&str] = &[
    "verbatim",
    "verbatim*",
    "Verbatim",
    "Verbatim*",
    "BVerbatim",
    "LVerbatim",
    "lstlisting",
    "minted",
    "alltt",
    "filecontents",
    "filecontents*",
    "comment",
    "spverbatim",
    "boxedverbatim",
];

static COMMENT_SCAN_RE: LazyLock<Regex> = LazyLock::new(|| {
    let envs: Vec<String> = VERBATIM_ENVS.iter().map(|e| re::escape(e)).collect();
    Regex::new(&format!(
        concat!(
            r"\\begin\s*\{{(?P<env>{})\}}",
            r"|\\(?P<inline>verb\*?|Verb|lstinline|url|path|nolinkurl)(?![A-Za-z])",
            r"|\\[\\%]", // \\ and \% are not comment starts
            r"|%"
        ),
        envs.join("|")
    ))
});

/// Remove LaTeX line comments, preserving escaped `\%` and the bodies of
/// verbatim environments, `\verb`/`\lstinline` and `\url`/`\path`
/// arguments, where `%` is literal text.
pub fn strip_comments(source: &str) -> String {
    if !source.contains('%') {
        return source.to_string();
    }
    let mut out = String::with_capacity(source.len());
    let mut pos = 0;
    let n = source.len();
    loop {
        let Some(m) = COMMENT_SCAN_RE.search_from(source, pos) else {
            out.push_str(&source[pos..]);
            break;
        };
        let start = m.start();
        if let Some(env) = m.name("env").filter(|e| !e.is_empty()) {
            let end_tag = format!("\\end{{{env}}}");
            let stop = match source[m.end()..].find(&end_tag) {
                Some(k) => m.end() + k + end_tag.len(),
                None => n,
            };
            out.push_str(&source[pos..stop]);
            pos = stop;
        } else if let Some(cmd) = m.name("inline").filter(|c| !c.is_empty()) {
            let stop = inline_verbatim_end(source, m.end(), cmd);
            out.push_str(&source[pos..stop]);
            pos = stop;
        } else if m.as_str() == "%" {
            out.push_str(&source[pos..start]);
            let Some(k) = source[start..].find('\n') else {
                break;
            };
            // a comment eats its newline and the next line's indentation
            pos = start + k + 1;
            while pos < n && matches!(source.as_bytes()[pos], b' ' | b'\t') {
                pos += 1;
            }
        } else {
            // \\ or \%
            out.push_str(&source[pos..m.end()]);
            pos = m.end();
        }
    }
    out
}

fn escaped_at(source: &str, pos: usize) -> bool {
    source[..pos]
        .bytes()
        .rev()
        .take_while(|b| *b == b'\\')
        .count()
        % 2
        == 1
}

fn group_end(source: &str, start: usize, open: char, close: char) -> Option<usize> {
    if !source[start..].starts_with(open) {
        return None;
    }
    let mut depth = 0usize;
    let mut cursor = start;
    while cursor < source.len() {
        let c = source[cursor..].chars().next()?;
        if c == '%' && !escaped_at(source, cursor) {
            cursor = source[cursor..]
                .find('\n')
                .map(|offset| cursor + offset + 1)
                .unwrap_or(source.len());
            continue;
        }
        if !escaped_at(source, cursor) {
            if c == open {
                depth += 1;
            } else if c == close {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(cursor + c.len_utf8());
                }
            }
        }
        cursor += c.len_utf8();
    }
    None
}

fn skip_space(source: &str, mut cursor: usize) -> usize {
    while cursor < source.len() {
        let c = source[cursor..]
            .chars()
            .next()
            .expect("valid UTF-8 position");
        if !c.is_whitespace() {
            break;
        }
        cursor += c.len_utf8();
    }
    cursor
}

fn control_word_end(source: &str, start: usize) -> Option<usize> {
    if source.as_bytes().get(start) != Some(&b'\\') {
        return None;
    }
    let mut cursor = start + 1;
    while cursor < source.len() {
        let byte = source.as_bytes()[cursor];
        if !byte.is_ascii_alphabetic() && byte != b'@' {
            break;
        }
        cursor += 1;
    }
    (cursor > start + 1).then_some(cursor)
}

fn optional_group_end(source: &str, start: usize) -> Option<usize> {
    if !source[start..].starts_with('[') {
        return None;
    }
    let mut depth = 0usize;
    let mut cursor = start;
    while cursor < source.len() {
        let c = source[cursor..].chars().next()?;
        if !escaped_at(source, cursor) {
            if c == '[' {
                depth += 1;
            } else if c == ']' {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(cursor + 1);
                }
            }
        }
        cursor += c.len_utf8();
    }
    None
}

/// Skip common macro definitions so declarations in replacement text are not
/// mistaken for commands executed at the definition site.
fn macro_definition_end(source: &str, start: usize) -> Option<usize> {
    if escaped_at(source, start) {
        return None;
    }
    let command_end = control_word_end(source, start)?;
    let command = &source[start + 1..command_end];
    let mut cursor = command_end;
    match command {
        "newcommand" | "renewcommand" | "providecommand" | "DeclareRobustCommand" => {
            if source[cursor..].starts_with('*') {
                cursor += 1;
            }
            cursor = skip_space(source, cursor);
            if source[cursor..].starts_with('{') {
                cursor = group_end(source, cursor, '{', '}')?;
            } else if source[cursor..].starts_with('\\') {
                cursor = control_word_end(source, cursor)?;
            } else {
                return None;
            }
            cursor = skip_space(source, cursor);
            if let Some(end) = optional_group_end(source, cursor) {
                cursor = skip_space(source, end);
                if let Some(end) = optional_group_end(source, cursor) {
                    cursor = skip_space(source, end);
                }
            }
            group_end(source, cursor, '{', '}')
        }
        "newenvironment" | "renewenvironment" | "provideenvironment" => {
            if source[cursor..].starts_with('*') {
                cursor += 1;
            }
            cursor = skip_space(source, cursor);
            cursor = group_end(source, cursor, '{', '}')?;
            cursor = skip_space(source, cursor);
            if let Some(end) = optional_group_end(source, cursor) {
                cursor = skip_space(source, end);
                if let Some(end) = optional_group_end(source, cursor) {
                    cursor = skip_space(source, end);
                }
            }
            cursor = group_end(source, cursor, '{', '}')?;
            cursor = skip_space(source, cursor);
            group_end(source, cursor, '{', '}')
        }
        "def" | "gdef" | "edef" | "xdef" => {
            cursor = skip_space(source, cursor);
            cursor = control_word_end(source, cursor)?;
            while cursor < source.len() {
                let c = source[cursor..].chars().next()?;
                if c == '%' && !escaped_at(source, cursor) {
                    cursor = source[cursor..]
                        .find('\n')
                        .map(|offset| cursor + offset + 1)
                        .unwrap_or(source.len());
                    continue;
                }
                if c == '{' && !escaped_at(source, cursor) {
                    return group_end(source, cursor, '{', '}');
                }
                cursor += c.len_utf8();
            }
            None
        }
        _ => None,
    }
}

fn shortverb_environment_end(source: &str, pos: usize) -> Option<usize> {
    let begin = SHORTVERB_ENV_BEGIN_RE.match_at(source, pos)?;
    let env = begin.name("env")?;
    let close = format!(r"\end{{{env}}}");
    source[begin.end()..]
        .find(&close)
        .map(|off| begin.end() + off + close.len())
}

/// Protect the same literal arguments during input expansion, shortverb
/// normalization, and comment stripping. Commands inside them are text.
pub(crate) fn inline_literal_end(source: &str, pos: usize) -> Option<usize> {
    let command_end = control_word_end(source, pos)?;
    let mut command = &source[pos + 1..command_end];
    if !matches!(
        command,
        "verb" | "Verb" | "lstinline" | "mintinline" | "url" | "path" | "nolinkurl"
    ) {
        return None;
    }
    let mut argument_start = command_end;
    if command == "mintinline" {
        argument_start = skip_space(source, argument_start);
        if let Some(end) = optional_group_end(source, argument_start) {
            argument_start = skip_space(source, end);
        }
        argument_start = group_end(source, argument_start, '{', '}')?;
    }
    if command == "verb" && source[argument_start..].starts_with('*') {
        command = "verb*";
        argument_start += 1;
    }
    let end = inline_verbatim_end(source, argument_start, command);
    (end > argument_start).then_some(end)
}

fn shortverb_close(source: &str, start: usize, delimiter: char) -> Option<usize> {
    let mut cursor = start + delimiter.len_utf8();
    while cursor < source.len() {
        let c = source[cursor..].chars().next()?;
        if c == '\n' {
            return None;
        }
        if c == delimiter {
            return Some(cursor);
        }
        cursor += c.len_utf8();
    }
    None
}

/// Rewrite active shortvrb delimiters to ordinary \\verb commands.
pub fn normalize_shortverbs(source: &str) -> String {
    normalize_shortverbs_with_state(source, &mut std::collections::HashSet::new())
}

fn normalize_shortverbs_with_state(
    source: &str,
    active: &mut std::collections::HashSet<char>,
) -> String {
    let mut out = String::with_capacity(source.len());
    let mut pos = 0;
    while pos < source.len() {
        if source.as_bytes()[pos] == b'%' && !escaped_at(source, pos) {
            let end = source[pos..]
                .find('\n')
                .map(|offset| pos + offset)
                .unwrap_or(source.len());
            out.push_str(&source[pos..end]);
            pos = end;
            continue;
        }
        if source.as_bytes()[pos] == b'\\' && !escaped_at(source, pos) {
            if let Some(end) = macro_definition_end(source, pos) {
                out.push_str(&source[pos..end]);
                pos = end;
                continue;
            }
            if let Some(end) = shortverb_environment_end(source, pos) {
                out.push_str(&source[pos..end]);
                pos = end;
                continue;
            }
            if let Some(end) = inline_literal_end(source, pos) {
                out.push_str(&source[pos..end]);
                pos = end;
                continue;
            }
            if let Some(decl) = SHORTVERB_DECL_RE.match_at(source, pos) {
                let delimiter = decl.name("delim").and_then(|d| d.chars().next());
                out.push_str(&source[pos..decl.end()]);
                if let Some(delimiter) = delimiter {
                    if decl.name("action") == Some("MakeShortVerb") {
                        active.insert(delimiter);
                    } else {
                        active.remove(&delimiter);
                    }
                }
                pos = decl.end();
                continue;
            }
        }
        let c = source[pos..].chars().next().expect("valid UTF-8 position");
        if active.contains(&c) && !escaped_at(source, pos) {
            if let Some(close) = shortverb_close(source, pos, c) {
                out.push_str(r"\verb");
                out.push_str(&source[pos..close + c.len_utf8()]);
                pos = close + c.len_utf8();
                continue;
            }
        }
        out.push(c);
        pos += c.len_utf8();
    }
    out
}

/// End index of the argument of `\verb|..|`, `\lstinline[..]{..}`,
/// `\url{..}` & co. that starts at `i` (`i` itself if there is none).
fn inline_verbatim_end(s: &str, mut i: usize, cmd: &str) -> usize {
    let n = s.len();
    let b = s.as_bytes();
    while i < n && matches!(b[i], b' ' | b'\t') {
        i += 1;
    }
    if cmd == "lstinline" && i < n && b[i] == b'[' {
        i = match s[i..].find(']') {
            Some(k) => i + k + 1,
            None => n,
        };
        while i < n && matches!(b[i], b' ' | b'\t') {
            i += 1;
        }
    }
    if i >= n {
        return n;
    }
    if b[i] == b'{' && !matches!(cmd, "verb" | "verb*" | "Verb") {
        let mut depth = 0i64;
        for (j, &c) in b.iter().enumerate().skip(i) {
            match c {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return j + 1;
                    }
                }
                // never let a broken \url swallow the document
                b'\n' if matches!(cmd, "url" | "path" | "nolinkurl") => return j,
                _ => {}
            }
        }
        return n;
    }
    let delim = s[i..].chars().next().unwrap();
    if pystr::is_space(delim) || pystr::is_alpha(delim) {
        return i;
    }
    let after = i + delim.len_utf8();
    let close = s[after..].find(delim).map(|k| after + k);
    let line_end = s[after..].find('\n').map(|k| after + k);
    match close {
        // not a well-formed inline verbatim: treat normally
        None => i,
        Some(c) if line_end.is_some_and(|l| l < c) => i,
        Some(c) => c + delim.len_utf8(),
    }
}

/// Inline `\input`/`\include` (and import-package `\import`) files.
///
/// As in TeX, a nested `\input` resolves against the main document's
/// directory first and only then against the including file's directory
/// (`gen/outer.tex` doing `\input{gen/inner}` means `gen/inner.tex`).
/// Inside an `\import`-ed file, the import directory comes first.
pub fn flatten_inputs(source: &str, base_dir: &str) -> io::Result<String> {
    flatten_shortverb_stream(
        &control_chars(source),
        base_dir,
        0,
        &[],
        None,
        &mut std::collections::HashSet::new(),
    )
}

fn find_input(name: &str, search: &[String]) -> Option<String> {
    let candidates = if name.ends_with(".tex") {
        vec![name.to_string()]
    } else {
        vec![name.to_string(), format!("{name}.tex")]
    };
    for directory in search {
        for candidate in &candidates {
            let path = pyos::join2(directory, candidate);
            if pyos::isfile(&path) {
                return Some(path);
            }
        }
    }
    None
}

fn flatten_shortverb_file(
    path: &str,
    nested: Vec<String>,
    body_only: bool,
    base_dir: &str,
    depth: usize,
    inherited_encoding: Option<pyos::TexEncoding>,
    shortverbs: &mut std::collections::HashSet<char>,
) -> io::Result<String> {
    let (mut source, file_encoding) =
        pyos::read_tex_source_with_encoding(path, Errors::Strict, inherited_encoding)?;
    source = control_chars(&source);
    if body_only {
        if let Some(begin) = source.find("\\begin{document}") {
            let end = source.rfind("\\end{document}");
            let from = begin + "\\begin{document}".len();
            let to = match end {
                Some(end) if end > begin => end,
                _ => source.len(),
            };
            source = source[from..to.max(from)].to_string();
        }
    }
    flatten_shortverb_stream(
        &source,
        base_dir,
        depth + 1,
        &dedupe(&nested),
        Some(file_encoding),
        shortverbs,
    )
}

/// Expand files and normalize shortverb in source order so state changes in
/// the caller and included files take effect at the actual input point.
fn flatten_shortverb_stream(
    source: &str,
    base_dir: &str,
    depth: usize,
    dirs: &[String],
    inherited_encoding: Option<pyos::TexEncoding>,
    shortverbs: &mut std::collections::HashSet<char>,
) -> io::Result<String> {
    if depth > 20 {
        return Ok(normalize_shortverbs_with_state(source, shortverbs));
    }
    let encoding = pyos::tex_source_encoding(source)?.or(inherited_encoding);
    let dirs: Vec<String> = if dirs.is_empty() {
        vec![base_dir.to_string()]
    } else {
        dirs.to_vec()
    };
    let mut search_dirs = graphicspath_dirs(source, base_dir);
    search_dirs.extend(dirs);
    let search_dirs = dedupe(&search_dirs);
    let mut out = String::with_capacity(source.len());
    let mut pos = 0;

    while pos < source.len() {
        let c = source[pos..].chars().next().expect("valid UTF-8 position");

        if shortverbs.contains(&c) && !escaped_at(source, pos) {
            if let Some(close) = shortverb_close(source, pos, c) {
                out.push_str(r"\verb");
                out.push_str(&source[pos..close + c.len_utf8()]);
                pos = close + c.len_utf8();
                continue;
            }
        }

        if c == '%' && !escaped_at(source, pos) {
            let newline = source[pos..].find('\n').map(|offset| pos + offset);
            if let Some(newline) = newline {
                pos = newline + 1;
                while pos < source.len() && matches!(source.as_bytes()[pos], b' ' | b'\t') {
                    pos += 1;
                }
            } else {
                break;
            }
            continue;
        }

        if c == '\\' && !escaped_at(source, pos) {
            if let Some(end) = macro_definition_end(source, pos) {
                out.push_str(&strip_comments(&source[pos..end]));
                pos = end;
                continue;
            }
            if let Some(end) = shortverb_environment_end(source, pos) {
                out.push_str(&source[pos..end]);
                pos = end;
                continue;
            }
            if let Some(end) = inline_literal_end(source, pos) {
                out.push_str(&source[pos..end]);
                pos = end;
                continue;
            }
            if let Some(decl) = SHORTVERB_DECL_RE.match_at(source, pos) {
                if let Some(delimiter) = decl.name("delim").and_then(|d| d.chars().next()) {
                    if decl.name("action") == Some("MakeShortVerb") {
                        shortverbs.insert(delimiter);
                    } else {
                        shortverbs.remove(&delimiter);
                    }
                }
                out.push_str(&source[pos..decl.end()]);
                pos = decl.end();
                continue;
            }

            if let Some(input) = IMPORT_RE.match_at(source, pos) {
                let directory = pystr::strip(input.group_str(1));
                let name = pystr::strip(input.group_str(2));
                let search: Vec<String> = search_dirs
                    .iter()
                    .map(|dir| pyos::join2(dir, directory))
                    .collect();
                if let Some(path) = find_input(name, &search) {
                    let mut nested = vec![pyos::dirname(&path), search_dirs[0].clone()];
                    nested.extend(search_dirs.iter().skip(1).cloned());
                    let text = flatten_shortverb_file(
                        &path, nested, false, base_dir, depth, encoding, shortverbs,
                    )?;
                    out.push_str(&text);
                }
                pos = input.end();
                continue;
            }

            if let Some(subfile) = SUBFILE_RE.match_at(source, pos) {
                let name = pystr::strip(subfile.group_str(1));
                if let Some(path) = find_input(name, &search_dirs) {
                    let mut nested = vec![pyos::dirname(&path), search_dirs[0].clone()];
                    nested.extend(search_dirs.iter().skip(1).cloned());
                    let text = flatten_shortverb_file(
                        &path, nested, true, base_dir, depth, encoding, shortverbs,
                    )?;
                    out.push_str(&text);
                }
                pos = subfile.end();
                continue;
            }

            if let Some(input) = INPUT_RE.match_at(source, pos) {
                let raw = match input.group(1) {
                    Some(group) if !group.is_empty() => group,
                    _ => input.group_str(2),
                };
                if let Some(path) = find_input(pystr::strip(raw), &search_dirs) {
                    let mut nested = search_dirs.clone();
                    nested.push(pyos::dirname(&path));
                    let text = flatten_shortverb_file(
                        &path, nested, false, base_dir, depth, encoding, shortverbs,
                    )?;
                    let head = &source[..pos];
                    let mut from = pos;
                    for (count, (index, _)) in head.char_indices().rev().enumerate() {
                        if count == 64 {
                            break;
                        }
                        from = index;
                    }
                    if CONTROL_WORD_END_RE.search(&head[from..]).is_some() {
                        out.push(' ');
                    }
                    out.push_str(&text);
                }
                pos = input.end();
                continue;
            }

            if let Some(endinput) = ENDINPUT_RE.match_at(source, pos) {
                out.push_str(
                    &source[endinput.end()
                        ..source[endinput.end()..]
                            .find('\n')
                            .map(|offset| endinput.end() + offset)
                            .unwrap_or(source.len())],
                );
                break;
            }
        }

        out.push(c);
        pos += c.len_utf8();
    }
    Ok(out)
}

lazy_re!(CONTROL_WORD_END_RE, r"\\[A-Za-z@]+$");

fn dedupe(dirs: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for d in dirs {
        let norm = pyos::normpath(if d.is_empty() { "." } else { d });
        if !out.contains(&norm) {
            out.push(norm);
        }
    }
    out
}

/// Resolve every `\graphicspath` declaration against the main document
/// directory. The same resolver is used for input flattening and backend
/// image lookup so nested declarations cannot drift apart.
pub fn graphicspath_dirs(source: &str, base_dir: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for command in GRAPHICSPATH_RE.find_iter(source) {
        let mut open = command.end();
        while open < source.len() {
            let ch = source[open..].chars().next().unwrap();
            if !ch.is_whitespace() {
                break;
            }
            open += ch.len_utf8();
        }
        if open >= source.len() || !source[open..].starts_with('{') {
            continue;
        }
        let (body, _) = read_balanced(source, open, '{', '}');
        let mut i = 0;
        while i < body.len() {
            let ch = body[i..].chars().next().unwrap();
            if ch.is_whitespace() {
                i += ch.len_utf8();
                continue;
            }
            if ch != '{' {
                // Ignore invalid/nonstandard material between directory groups.
                i += ch.len_utf8();
                continue;
            }
            let (path, next) = read_balanced(body, i, '{', '}');
            let path = path.trim();
            if !path.is_empty() {
                paths.push(if path.starts_with('/') {
                    pyos::normpath(path)
                } else {
                    pyos::normpath(&pyos::join2(base_dir, path))
                });
            }
            i = next;
        }
    }
    dedupe(&paths)
}

// \verb* (show-spaces form) -> \verb, which pylatexenc parses natively.
lazy_re!(VERBSTAR_RE, r"\\verb\*");
// Delimiter-form inline listings -> \verb<delim>…<delim>.
lazy_re!(
    LSTINLINE_DELIM_RE,
    r"\\lstinline\s*(?:\[[^\]]*\])?\s*([^\s{[*])"
);
lazy_re!(
    MINTINLINE_DELIM_RE,
    r"\\mintinline\s*(?:\[[^\]]*\])?\s*\{[^}]*\}\s*([^\s{[*])"
);
// \lstinputlisting[opts]{file} / \verbatiminput{file}: embed an external
// source file verbatim (after flattening, so it is never comment-stripped).
lazy_re!(
    LSTINPUT_RE,
    concat!(
        r"\\(?:lstinputlisting|verbatiminput)\s*(?:\[(?P<opts>(?:[^\[\]{}]|\{[^{}]*\})*)\])?",
        r"\s*\{([^}]+)\}"
    )
);

/// `key=value` pairs of a listings option list (top-level commas only).
pub(crate) fn split_options(opts: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut depth = 0i64;
    let mut buf = String::new();
    let mut parts: Vec<String> = Vec::new();
    for c in opts.chars() {
        depth += match c {
            '{' | '[' => 1,
            '}' | ']' => -1,
            _ => 0,
        };
        if c == ',' && depth == 0 {
            parts.push(std::mem::take(&mut buf));
        } else {
            buf.push(c);
        }
    }
    parts.push(buf);
    for part in parts {
        if let Some((key, value)) = part.split_once('=') {
            let mut value = pystr::strip(value);
            if value.starts_with('{') && value.ends_with('}') && value.len() >= 2 {
                value = pystr::strip(&value[1..value.len() - 1]);
            }
            let key = pystr::lower(pystr::strip(key));
            match out.iter_mut().find(|(k, _)| *k == key) {
                Some(slot) => slot.1 = value.to_string(),
                None => out.push((key, value.to_string())),
            }
        }
    }
    out
}

/// `\twlistingcaption{label}{caption}{1|0}` for a listing's
/// `caption=`/`title=`/`label=` options (empty if it has none).
fn listing_marker(opts: Option<&str>) -> String {
    let Some(opts) = opts.filter(|o| !o.is_empty()) else {
        return String::new();
    };
    let kv = split_options(opts);
    let get = |k: &str| kv.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
    let (mut caption, mut numbered) = (get("caption"), "1");
    if caption.is_none() {
        if let Some(title) = get("title") {
            caption = Some(title);
            numbered = "0";
        }
    }
    if let Some(c) = caption.as_ref().filter(|c| c.starts_with('[')) {
        // caption={[short]long}
        caption = Some(match c.find(']') {
            Some(close) => pystr::strip(&c[close + 1..]).to_string(),
            None => c.clone(),
        });
    }
    let label = get("label").unwrap_or_default();
    if caption.as_deref().unwrap_or("").is_empty() && label.is_empty() {
        return String::new();
    }
    format!(
        "\\twlistingcaption{{{label}}}{{{}}}{{{numbered}}}",
        caption.unwrap_or_default()
    )
}

/// Replace `\lstinputlisting{file}`/`\verbatiminput{file}` by the file body
/// in a `verbatim` environment.
pub fn inline_listing_files(source: &str, base_dir: &str) -> io::Result<String> {
    let mut err = None;
    let out = LSTINPUT_RE.sub_fn(source, |m| {
        let path = pyos::join2(base_dir, pystr::strip(m.group_str(2)));
        if pyos::isfile(&path) {
            match pyos::read_text(&path, Errors::Strict) {
                Ok(text) => {
                    return format!(
                        "{}\\begin{{verbatim}}\n{}\n\\end{{verbatim}}",
                        listing_marker(m.name("opts")),
                        pystr::rstrip_chars(&text, "\n")
                    )
                }
                Err(e) => {
                    err.get_or_insert(e);
                }
            }
        }
        String::new() // missing source file -> drop (graceful degradation)
    });
    match err {
        Some(e) => Err(e),
        None => Ok(out),
    }
}

// Code-listing environments pylatexenc has no verbatim spec for: normalise
// them to `verbatim` (which it captures literally), dropping [options] and a
// minted {lang}. The backreference ties \end to the same environment name.
lazy_re!(
    LISTING_ENV_RE,
    concat!(
        r"\\begin\{(lstlisting|minted|Verbatim\*?|verbatim\*)\}",
        r"[ \t]*(?:\[(?P<opts>(?:[^\[\]{}]|\{(?:[^{}]|\{[^{}]*\})*\}|\[[^\]]*\])*)\])?",
        r"[ \t]*(?:\{[^}]*\})?",
        r"(?P<body>.*?)",
        r"\\end\{\1\}"
    ),
    Flags::S
);

/// Rewrite `lstlisting`/`minted`/`Verbatim` blocks to `verbatim`.
pub fn normalize_listing_envs(source: &str) -> String {
    // lstlisting's caption=/label= become a marker the parser attaches to the
    // code block (a numbered, referenceable "Listing N")
    LISTING_ENV_RE.sub_fn(source, |m| {
        let marker = if m.group_str(1) == "lstlisting" {
            listing_marker(m.name("opts"))
        } else {
            String::new()
        };
        format!(
            "{marker}\\begin{{verbatim}}{}\\end{{verbatim}}",
            m.name("body").unwrap_or("")
        )
    })
}

// beamer overlay specifications: \item<2->, \alert<1>{..}, \only<2-3>{..}, ...
lazy_re!(
    OVERLAY_RE,
    concat!(
        r"(\\(?:item|only|uncover|visible|invisible|onslide|alt|temporal|alert|textbf|",
        r"textit|emph|color|textcolor|includegraphics|pause|structure|frame|column|",
        r"hyperlink|action)\*?)\s*<[^<>\n]*>"
    )
);
// overlay-only commands: \pause, \onslide<2-> (no argument) carry no content
lazy_re!(
    OVERLAY_ONLY_RE,
    r"\\(?:pause|onslide)(?![A-Za-z])(?:\s*\[[^\]]*\])?"
);

/// Remove beamer overlay specifications (the slides are flattened).
fn strip_overlays(source: &str) -> String {
    OVERLAY_ONLY_RE.sub("", &OVERLAY_RE.sub(r"\1", source))
}

/// LaTeX reads a form feed (^^L) as `\par`; other C0 control characters
/// have no output (and cannot be written to XML).
fn control_chars(source: &str) -> String {
    source
        .replace('\x0c', "\n\n")
        .chars()
        .filter(|&c| !matches!(c, '\x00'..='\x08' | '\x0b' | '\x0e'..='\x1f' | '\x7f'))
        .collect()
}

lazy_re!(
    BEAMER_CLASS_RE,
    r"\\documentclass\s*(?:\[[^\]]*\])?\s*\{beamer\}"
);

// amsmath \DeclareMathOperator{\name}{body} (and starred) -> a \newcommand
// wrapping the body in \operatorname (bodies may nest two levels of braces).
lazy_re!(
    DECLAREMATHOP_RE,
    concat!(
        r"\\DeclareMathOperator\s*(\*?)\s*\{\s*\\([A-Za-z]+)\s*\}\s*",
        r"\{((?:[^{}]|\{(?:[^{}]|\{[^{}]*\})*\})*)\}"
    )
);

/// `\DeclareMathOperator` -> `\newcommand{\name}{\operatorname{body}}`.
pub fn rewrite_mathoperators(source: &str) -> String {
    DECLAREMATHOP_RE.sub_fn(source, |m| {
        format!(
            "\\newcommand{{\\{}}}{{\\operatorname{}{{{}}}}}",
            m.group_str(2),
            m.group_str(1),
            m.group_str(3)
        )
    })
}

lazy_re!(IFFALSE_RE, r"\\iffalse(?![a-zA-Z@])");
// An \if… opener is a control word; \fi closes; \else splits. The lookaheads
// keep \fi from matching \fill/\final and \else from \elsewhere.
lazy_re!(
    IFFI_RE,
    r"\\(if[a-zA-Z@]*|else(?![a-zA-Z@])|fi(?![a-zA-Z@]))"
);

/// Resolve `\iffalse … \fi` blocks: drop the false branch, keep an `\else`
/// branch, tracking nested `\if…`/`\fi`.
pub fn strip_iffalse(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let n = source.len();
    let mut i = 0;
    while i < n {
        let Some(m) = IFFALSE_RE.search_from(source, i) else {
            out.push_str(&source[i..]);
            break;
        };
        out.push_str(&source[i..m.start()]);
        let mut depth: i64 = 1;
        let mut else_at: Option<usize> = None;
        let mut j = n; // unbalanced -> drop to end of source
        for cm in IFFI_RE.find_iter_from(source, m.end()) {
            let tok = cm.group_str(1);
            if tok == "else" {
                if depth == 1 && else_at.is_none() {
                    else_at = Some(cm.end());
                }
                continue;
            }
            depth += if tok == "fi" { -1 } else { 1 };
            if depth == 0 {
                if let Some(e) = else_at {
                    out.push_str(&source[e..cm.start()]);
                }
                j = cm.end();
                break;
            }
        }
        i = j;
    }
    out
}

// \begin*{figure} (a common typo) -> \begin{figure*}
lazy_re!(BEGINEND_STAR_RE, r"\\(begin|end)\*\s*\{([^}]*)\}");

#[doc(hidden)]
pub fn normalize_begin_star(source: &str) -> String {
    BEGINEND_STAR_RE.sub_fn(source, |m| {
        format!(
            "\\{}{{{}*}}",
            m.group_str(1),
            pystr::rstrip_chars(pystr::strip(m.group_str(2)), "*")
        )
    })
}

// exam class: question/part markers (optional [points]) and environments.
lazy_re!(
    EXAM_ITEM_RE,
    r"\\(?:miquestion|question|subpart|part)\b\s*(?:\[[^\]]*\])?"
);
const EXAM_ENVS: [&str; 3] = ["questions", "parts", "subparts"];
const EXAM_SOLUTION_ENVS: [&str; 4] = [
    "solution",
    "solutionorbox",
    "solutionorlines",
    "solutionordottedlines",
];

/// True if the document is (directly or via a local `.cls`) the exam class.
pub fn uses_exam_class(source: &str, base_dir: &str) -> bool {
    if re::search(r"\\documentclass(?:\[[^\]]*\])?\{exam\}", source).is_some() {
        return true;
    }
    let Some(m) = re::search(r"\\documentclass(?:\[[^\]]*\])?\{([^}]+)\}", source) else {
        return false;
    };
    let path = pyos::join2(base_dir, &format!("{}.cls", pystr::strip(m.group_str(1))));
    match pyos::read_text(&path, Errors::Ignore) {
        Ok(content) => re::search(
            r"\\LoadClass(?:WithOptions)?(?:\[[^\]]*\])?\{exam\}",
            &content,
        )
        .is_some(),
        Err(_) => false,
    }
}

/// Rewrite the `exam` class's structure into nested `enumerate`/`\item`.
fn rewrite_exam_class(source: &str, base_dir: &str) -> String {
    if !uses_exam_class(source, base_dir) {
        return source.to_string();
    }
    let mut source = source.to_string();
    if re::search(r"\\printanswers\b", &source).is_none() {
        for env in EXAM_SOLUTION_ENVS {
            let pat = format!(r"\\begin\{{{env}\}}.*?\\end\{{{env}\}}");
            source = re::compile(&pat, Flags::S).sub("", &source);
        }
    }
    for env in EXAM_ENVS {
        source = re::sub(
            &format!(r"\\begin\{{{env}\}}"),
            r"\\begin{enumerate}",
            &source,
        );
        source = re::sub(&format!(r"\\end\{{{env}\}}"), r"\\end{enumerate}", &source);
    }
    EXAM_ITEM_RE.sub(r"\\item ", &source)
}

// TikZ drawing primitives: a real diagram, left for the image/compile path.
lazy_re!(
    TIKZ_DRAW_RE,
    r"\\(draw|fill|filldraw|path|clip|shade|shadedraw|pgf|coordinate|foreach|pic)\b"
);
// a \tikzstyle{name} = [ ... ] declaration (produces no content)
lazy_re!(
    TIKZSTYLE_RE,
    r"\\tikzstyle\s*\{[^}]*\}\s*=\s*\[[^\]]*\]",
    Flags::S
);

/// Each `\node[style] … {content}`'s (style, content).
fn extract_tikz_nodes(body: &str) -> Vec<(String, String)> {
    let mut nodes = Vec::new();
    for m in re::compile(r"\\node\b", Flags::NONE).find_iter(body) {
        let mut i = m.end();
        while i < body.len() && matches!(body.as_bytes()[i], b' ' | b'\t' | b'\n' | b'\r') {
            i += 1;
        }
        let mut style = String::new();
        if body[i..].starts_with('[') {
            let (s, j) = read_balanced(body, i, '[', ']');
            style = s.to_string();
            i = j;
        }
        let Some(off) = body[i..].find('{') else {
            continue;
        };
        let (content, _) = read_balanced(body, i + off, '{', '}');
        nodes.push((style, content.to_string()));
    }
    nodes
}

/// Recover content from the "cheatsheet" TikZ idiom: a `tikzpicture` of
/// `\node{…minipage…}` content boxes plus a `\node[fancytitle]{Title}`, with
/// no drawing. A `title`-styled node becomes a `\subsection*`.
#[doc(hidden)]
pub fn recover_tikz_boxes(source: &str) -> String {
    let title_re = re::compile("title", Flags::I);
    re::compile(r"\\begin\{tikzpicture\}(.*?)\\end\{tikzpicture\}", Flags::S).sub_fn(source, |m| {
        let body = m.group_str(1);
        if TIKZ_DRAW_RE.is_match(body) {
            return m.as_str().to_string();
        }
        if !body.contains("\\begin{minipage}") && !title_re.is_match(body) {
            return m.as_str().to_string();
        }
        let nodes = extract_tikz_nodes(body);
        if nodes.is_empty() {
            return m.as_str().to_string();
        }
        let mut out: Vec<String> = Vec::new();
        for (style, content) in nodes {
            if title_re.is_match(&style) {
                let title = pystr::strip(&content);
                if !title.is_empty() {
                    out.push(format!("\n\n\\subsection*{{{title}}}\n"));
                }
            } else {
                out.push(content);
            }
        }
        out.join("\n") + "\n"
    })
}

/// Convert a plain-TeX `\halign` system inside `\[ … \]` into an `array`.
#[doc(hidden)]
pub fn rewrite_halign(source: &str) -> String {
    fn to_array(inner: &str) -> String {
        let Some(h) = inner.find(r"\halign") else {
            return inner.to_string();
        };
        let Some(brace) = inner[h..].find('{').map(|k| h + k) else {
            return inner.to_string();
        };
        let (body, _) = read_balanced(inner, brace, '{', '}');
        // the template precedes the first \cr; the rest are the data rows
        let data = match body.find(r"\cr") {
            Some(cr) => &body[cr + 3..],
            None => body,
        };
        let rows: Vec<&str> = data
            .split(r"\cr")
            .map(pystr::strip)
            .filter(|r| !r.is_empty())
            .collect();
        if rows.is_empty() {
            return inner.to_string();
        }
        let ncols = rows
            .iter()
            .map(|r| r.matches('&').count())
            .max()
            .unwrap_or(0)
            + 1;
        format!(
            "\\begin{{array}}{{{}}}{}\\end{{array}}",
            "c".repeat(ncols),
            rows.join(r" \\ ")
        )
    }
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    while i < source.len() {
        if source[i..].starts_with(r"\[") {
            if let Some(off) = source[i + 2..].find(r"\]") {
                let end = i + 2 + off;
                if source[i + 2..end].contains(r"\halign") {
                    out.push_str(r"\[");
                    out.push_str(&to_array(&source[i + 2..end]));
                    out.push_str(r"\]");
                    i = end + 2;
                    continue;
                }
            }
        }
        let c = source[i..].chars().next().unwrap();
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// Recover an Oxford-style problem-sheet title block from
/// `\course`/`\sheetnumber`/`\oxfordterm`/`\sheettitle`.
#[doc(hidden)]
pub fn inject_exam_title(source: &str) -> String {
    let val = |cmd: &str| -> String {
        re::search(&format!(r"\\{cmd}\s*\{{([^}}]*)\}}"), source)
            .map(|m| pystr::strip(m.group_str(1)).to_string())
            .unwrap_or_default()
    };
    let (course, num, term, title) = (
        val("course"),
        val("sheetnumber"),
        val("oxfordterm"),
        val("sheettitle"),
    );
    if course.is_empty() && title.is_empty() {
        return source.to_string();
    }
    let mut lines: Vec<String> = Vec::new();
    if !course.is_empty() {
        lines.push(format!(r"{{\Large\bfseries {course}}}"));
    }
    let mut sheet = if num.is_empty() {
        String::new()
    } else {
        format!("Sheet {num}")
    };
    if !term.is_empty() {
        sheet = if sheet.is_empty() {
            term.clone()
        } else {
            format!("{sheet} --- {term}")
        };
    }
    if !sheet.is_empty() {
        lines.push(sheet);
    }
    if !title.is_empty() {
        lines.push(title);
    }
    let block = format!(
        "\n\\begin{{center}}\n{}\n\\end{{center}}\n",
        lines.join(r"\\")
    );
    re::compile(r"\\begin\{document\}", Flags::NONE)
        .subn_fn(source, 1, |m| format!("{}{block}", m.as_str()))
        .0
}

/// The full preprocessing pass (`preprocess(source, base_dir)`).
pub fn preprocess(source: &str, base_dir: &str) -> io::Result<String> {
    let result = preprocess_with_conditionals(source, base_dir)?;
    Ok(crate::conditionals::restore_conditional_sources(
        &result.source,
        &result.conditional_sources,
    ))
}

pub(crate) struct Preprocessed {
    pub source: String,
    pub conditional_sources: HashMap<String, String>,
    pub unproven_external_definitions: bool,
}

/// Carry unresolved conditional sources separately so later expansion cannot
/// turn an unknown command-existence test into a silently selected branch.
pub(crate) fn preprocess_with_conditionals(
    source: &str,
    base_dir: &str,
) -> io::Result<Preprocessed> {
    let mut conditional_sources = HashMap::new();
    let mut external = crate::conditionals::has_unproven_external_definitions(source);
    let source =
        crate::conditionals::isolate_definition_queries(source, &mut conditional_sources, external);
    // Protect unknown branches first, then flatten inputs before content
    // rewrites so an unresolved arm cannot execute its input commands.
    let mut source = flatten_inputs(&source, base_dir)?;
    external |= crate::conditionals::has_unproven_external_definitions(&source);
    source = crate::conditionals::isolate_definition_queries(
        &source,
        &mut conditional_sources,
        external,
    );
    if BEAMER_CLASS_RE.search(&source).is_some() {
        source = strip_overlays(&source); // \item<2-> \only<1>{..} -> no overlay spec
    }
    if uses_exam_class(&source, base_dir) {
        source = rewrite_exam_class(&source, base_dir);
        source = inject_exam_title(&source);
    }
    source = rewrite_halign(&source);
    source = TIKZSTYLE_RE.sub("", &source);
    source = recover_tikz_boxes(&source);
    source = normalize_begin_star(&source);
    source = crate::conditionals::resolve_preserving_definitions(&source, base_dir, external);
    source = inline_listing_files(&source, base_dir)?;
    source = rewrite_mathoperators(&source);
    source = VERBSTAR_RE.sub(r"\\verb", &source);
    source = MINTINLINE_DELIM_RE.sub_fn(&source, |m| format!(r"\verb{}", m.group_str(1)));
    source = LSTINLINE_DELIM_RE.sub_fn(&source, |m| format!(r"\verb{}", m.group_str(1)));
    source = strip_cmidrule_trims(&source);
    Ok(Preprocessed {
        source: normalize_listing_envs(&source),
        conditional_sources,
        unproven_external_definitions: external,
    })
}

/// Read a balanced `open..close` group starting at byte `i` (which must hold
/// `open`); returns `(inner, end_index)`.
pub fn read_balanced(s: &str, i: usize, open: char, close: char) -> (&str, usize) {
    debug_assert!(s[i..].starts_with(open));
    let mut depth = 0i64;
    for (off, c) in s[i..].char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                let j = i + off;
                return (&s[i + open.len_utf8()..j], j + close.len_utf8());
            }
        }
    }
    (&s[i + open.len_utf8()..], s.len())
}

fn circled(number: i64) -> Option<String> {
    match number {
        0 => Some("⓪".into()),
        1..=20 => char::from_u32(0x2460 + number as u32 - 1).map(String::from),
        _ => None,
    }
}

/// An inline TikZ snippet's fallback: a circled number, else nothing.
fn tikz_replacement(content: &str) -> String {
    let nums = re::findall(r"\{\s*(\d+)\s*\}", content);
    match nums.last() {
        Some(last) => {
            let n = pystr::parse_int(last).unwrap_or(0);
            circled(n).unwrap_or_else(|| format!("({last})"))
        }
        None => String::new(),
    }
}

/// Replace inline `\tikz ...;` / `\tikz{...}` constructs (pylatexenc cannot
/// scope them) with a circled number for the circled-number idiom, else
/// nothing.
pub fn replace_inline_tikz(source: &str) -> String {
    let n = source.len();
    let mut out = String::with_capacity(n);
    let mut i = 0;
    while i < n {
        let next_is_alpha = source[i..]
            .strip_prefix("\\tikz")
            .map(|rest| rest.chars().next().is_some_and(pystr::is_alpha));
        if next_is_alpha == Some(false) {
            let mut j = i + 5;
            let skip_ws = |j: &mut usize| {
                while *j < n && matches!(source.as_bytes()[*j], b' ' | b'\t' | b'\n') {
                    *j += 1;
                }
            };
            skip_ws(&mut j);
            if source[j..].starts_with('[') {
                j = read_balanced(source, j, '[', ']').1;
            }
            skip_ws(&mut j);
            let content: String;
            if source[j..].starts_with('{') {
                let (c, k) = read_balanced(source, j, '{', '}');
                content = c.to_string();
                j = k;
            } else {
                let end = source[j..].find(';').map_or(n, |k| j + k);
                content = source[j..end].to_string();
                j = (end + 1).min(n);
            }
            out.push_str(&tikz_replacement(&content));
            i = j;
        } else {
            let c = source[i..].chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

// -- TeX spacing primitives and icon fonts (applied after macro expansion) -- //

const GLUE_UNIT: &str = r"(?:pt|mm|cm|in|em|ex|bp|pc|sp|dd|cc|mu|fil{1,3}|true\s*(?:pt|mm|cm|in))";

fn dimen() -> String {
    format!(r"(?:[-+]\s*)?(?:(?:\d+(?:\.\d*)?|\.\d+)\s*(?:{GLUE_UNIT}|\\[A-Za-z@]+)|\\[A-Za-z@]+)")
}

static SPACING_PRIM_RE: LazyLock<Regex> = LazyLock::new(|| {
    let d = dimen();
    let glue = format!(r"{d}(?:\s*plus\s*{d})?(?:\s*minus\s*{d})?");
    Regex::new(&format!(
        r"\\(?:vskip|hskip|mskip|kern|mkern)(?![A-Za-z@])\s*{glue}"
    ))
});

/// fontawesome icons with a sensible Unicode stand-in; the rest are dropped.
fn fa_glyph(name: &str) -> &'static str {
    match name {
        "Envelope" | "EnvelopeOpen" => "✉",
        "Phone" | "PhoneAlt" => "☎",
        "Check" => "✓",
        "CheckCircle" => "✔",
        "CheckSquare" => "☑",
        "Times" | "TimesCircle" | "Close" => "✗",
        "Star" | "StarHalf" => "★",
        "Heart" => "♥",
        "ArrowRight" => "→",
        "ArrowLeft" => "←",
        "ArrowUp" => "↑",
        "ArrowDown" => "↓",
        "LongArrowAltRight" => "⟶",
        "InfoCircle" | "Info" => "ℹ",
        "ExclamationTriangle" => "⚠",
        "Exclamation" => "!",
        "Question" => "?",
        "Copyright" => "©",
        "Music" => "♪",
        "Sun" => "☀",
        "Cloud" => "☁",
        "Plus" => "+",
        "Minus" => "−",
        "Bars" => "≡",
        "Square" => "□",
        "Circle" => "●",
        "Flag" => "⚑",
        _ => "",
    }
}

lazy_re!(
    FA_RE,
    r"\\fa([A-Z][A-Za-z]*)\*?(?:\s*\[[^\]]*\])?(?![A-Za-z@])"
);
lazy_re!(FAICON_RE, r"\\faIcon\*?(?:\s*\[[^\]]*\])?\s*\{([^}]*)\}");
lazy_re!(
    VERBATIM_BLOCK_RE,
    r"\\begin\{verbatim\}.*?\\end\{verbatim\}",
    Flags::S
);

fn fa_name_glyph(name: &str) -> &'static str {
    // \faIcon{arrow-right} -> ArrowRight
    let camel: String = re::split(r"[-_\s]+", pystr::strip(name))
        .into_iter()
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut cs = p.chars();
            let first = cs
                .next()
                .map(|c| c.to_uppercase().collect::<String>())
                .unwrap_or_default();
            first + cs.as_str()
        })
        .collect();
    fa_glyph(&camel)
}

fn clean_spacing_and_icons(text: &str) -> String {
    let text = SPACING_PRIM_RE.sub("", text);
    let text = FAICON_RE.sub_fn(&text, |m| fa_name_glyph(m.group_str(1)).to_string());
    FA_RE.sub_fn(&text, |m| fa_glyph(m.group_str(1)).to_string())
}

/// Drop TeX spacing primitives with their glue (`\vskip -1mm`, `\kern2pt`) and
/// replace fontawesome icons by a Unicode stand-in (or nothing); verbatim
/// bodies are left untouched.
pub fn normalize_spacing_and_icons(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut pos = 0;
    for m in VERBATIM_BLOCK_RE.find_iter(source) {
        out.push_str(&clean_spacing_and_icons(&source[pos..m.start()]));
        out.push_str(m.as_str());
        pos = m.end();
    }
    out.push_str(&clean_spacing_and_icons(&source[pos..]));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_literal_boundaries_include_options_language_and_code() {
        for literal in [
            r"\lstinline|\ifdefined\external A\else B\fi|",
            r"\lstinline[language=TeX]{\ifdefined\external A\else B\fi}",
            r"\mintinline{tex}|\ifdefined\external A\else B\fi|",
            r"\mintinline[breaklines]{tex}{\ifdefined\external A\else B\fi}",
            r"\url{\ifdefined\external A\else B\fi}",
            r"\path|\ifdefined\external A\else B\fi|",
        ] {
            let source = format!("{literal}After.");
            assert_eq!(
                inline_literal_end(&source, 0),
                Some(literal.len()),
                "{literal}"
            );
        }
    }

    #[test]
    fn preprocessing_keeps_unknown_input_arms_and_public_output_has_no_private_tokens() {
        let query = r"\ifdefined\external\input{does-not-exist}TRUE\else FALSE\fi";
        let source = format!(
            r"\documentclass{{article}}\begin{{document}}Before.{query} After.\end{{document}}"
        );
        let detailed = preprocess_with_conditionals(&source, "/nonexistent-base-dir").unwrap();
        assert!(detailed.unproven_external_definitions);
        assert_eq!(detailed.conditional_sources.len(), 1);
        assert_eq!(detailed.conditional_sources.values().next().unwrap(), query);
        assert_eq!(
            crate::conditionals::restore_conditional_sources(
                &detailed.source,
                &detailed.conditional_sources
            ),
            source
        );
        assert_eq!(
            preprocess(&source, "/nonexistent-base-dir").unwrap(),
            source
        );
    }

    #[test]
    fn preprocessing_defers_a_definition_query_fragment_until_its_macro_is_used() {
        let source = r"\documentclass{article}\newcommand{\StartDefinitionQuery}{\ifdefined}\begin{document}Before.\StartDefinitionQuery\external TRUE\else FALSE\fi After.\end{document}";
        let detailed = preprocess_with_conditionals(source, "/nonexistent-base-dir").unwrap();
        assert!(detailed.unproven_external_definitions);
        assert!(detailed.conditional_sources.is_empty());
        assert_eq!(detailed.source, source);
    }

    #[test]
    fn comment_stripping_eats_the_newline() {
        assert_eq!(strip_comments("a % c\n  b \\% d"), "a b \\% d");
    }

    #[test]
    fn shortverb_text_is_protected_before_comments_and_macro_expansion() {
        let source = "\\MakeShortVerb{\\|}% |commented \\appendix|\n|literal % text \\appendix|";
        let normalized = normalize_shortverbs(source);
        assert!(
            normalized.contains(r"\verb|literal % text \appendix|"),
            "{normalized}"
        );
        assert_eq!(
            strip_comments(&normalized),
            r"\MakeShortVerb{\|}\verb|literal % text \appendix|"
        );
    }

    #[test]
    fn shortverb_delimiters_follow_make_delete_state_and_skip_verbatim() {
        let source = r"\MakeShortVerb{\|}|before|\begin{verbatim}|literal \appendix|\end{verbatim}\DeleteShortVerb{\|}|after|";
        let normalized = normalize_shortverbs(source);
        assert!(normalized.contains(r"\verb|before|"), "{normalized}");
        assert!(
            normalized.contains(r"\begin{verbatim}|literal \appendix|\end{verbatim}"),
            "{normalized}"
        );
        assert!(normalized.ends_with("|after|"), "{normalized}");
    }

    #[test]
    fn shortverb_scanner_does_not_treat_escaped_commands_as_real() {
        let source = r"\MakeShortVerb{\|}\\verb|literal \appendix|";
        let normalized = normalize_shortverbs(source);
        assert!(
            normalized.contains(r"\\verb\verb|literal \appendix|"),
            "escaped command must not hide the active delimiter: {normalized}"
        );
    }

    #[test]
    fn shortverb_state_obeys_input_position_and_flows_back_to_parent() {
        let dir = std::env::temp_dir().join(format!(
            "t2w-shortverb-order-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("chapter.tex"), r"Child |\appendix|").unwrap();
        let base = dir.to_str().unwrap();

        let before = flatten_inputs(
            r"\MakeShortVerb{\|}\input{chapter}\DeleteShortVerb{\|} |plain|",
            base,
        )
        .unwrap();
        assert!(before.contains(r"\verb|\appendix|"), "{before}");
        assert!(before.ends_with(" |plain|"), "{before}");

        let after = flatten_inputs(r"\input{chapter}\MakeShortVerb{\|}", base).unwrap();
        assert!(after.contains(r"Child |\appendix|"), "{after}");

        std::fs::write(dir.join("comment.tex"), r"|left % right|").unwrap();
        let comments = flatten_inputs(r"\MakeShortVerb{\|}\input{comment}", base).unwrap();
        assert!(comments.contains(r"\verb|left % right|"), "{comments}");

        std::fs::write(
            dir.join("enable.tex"),
            r"\MakeShortVerb{\|}Child |\appendix|",
        )
        .unwrap();
        let returned = flatten_inputs(r"\input{enable} |parent|", base).unwrap();
        assert!(returned.contains(r"\verb|\appendix|"), "{returned}");
        assert!(returned.ends_with(r" \verb|parent|"), "{returned}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shortverb_declarations_inside_macro_definitions_do_not_change_state() {
        let source = r"\newcommand{\enableShortverb}{\MakeShortVerb{\|}} |plain text|";
        let normalized = normalize_shortverbs(source);
        assert!(normalized.ends_with(" |plain text|"), "{normalized}");
    }

    #[test]
    fn iffalse_keeps_else_branch() {
        assert_eq!(strip_iffalse(r"x\iffalse A \else B\fi y"), "x B y");
        assert_eq!(strip_iffalse(r"x\iffalse A \ifnum1>0 C\fi \fi y"), "x y");
    }

    #[test]
    fn inline_tikz_circled_number() {
        assert_eq!(
            replace_inline_tikz(r"see \tikz\node[circle]{3}; here"),
            "see ③ here"
        );
    }

    #[test]
    fn nested_inputs_resolve_like_tex() {
        let dir = std::env::temp_dir().join(format!("t2w-flatten-{}", std::process::id()));
        let gen = dir.join("generated");
        std::fs::create_dir_all(&gen).unwrap();
        // generated/outer.tex inputs generated/inner (relative to the main
        // file, as TeX does) and a sibling by its bare name (fallback)
        std::fs::write(
            gen.join("outer.tex"),
            "A \\input{generated/inner} \\input{sibling}",
        )
        .unwrap();
        std::fs::write(gen.join("inner.tex"), "B").unwrap();
        std::fs::write(gen.join("sibling.tex"), "C").unwrap();
        std::fs::write(gen.join("cap.tex"), "Quality").unwrap();
        let base = dir.to_str().unwrap();
        let out = flatten_inputs(r"\input{generated/outer}", base).unwrap();
        assert_eq!(out, "A B C");
        // \protect\input{x} must not glue into \protectQuality
        let out = flatten_inputs(r"\caption{\protect\input{generated/cap}}", base).unwrap();
        assert_eq!(out, r"\caption{\protect Quality}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn input_searches_graphicspath_directories() {
        let dir = std::env::temp_dir().join(format!("t2w-graphicspath-{}", std::process::id()));
        let graphics = dir.join("graphics");
        std::fs::create_dir_all(&graphics).unwrap();
        std::fs::write(
            graphics.join("architecture.tex"),
            r"before \input{diagram-body} after",
        )
        .unwrap();
        // An inherited graphics path must win over a same-named file in the
        // main document directory.
        std::fs::write(dir.join("architecture.tex"), "WRONG-BASE").unwrap();
        std::fs::write(
            graphics.join("diagram-body.tex"),
            r"\begin{tikzpicture}\draw (0,0)--(1,1);\end{tikzpicture}",
        )
        .unwrap();
        let source = r"\graphicspath{{graphics/}}\input{architecture}";
        let out = flatten_inputs(source, dir.to_str().unwrap()).unwrap();
        assert!(
            out.contains(r"\begin{tikzpicture}"),
            "flattened source: {out}"
        );
        assert!(out.contains("before") && out.contains("after"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn input_graphics_path_precedes_including_file_sibling_fallback() {
        let dir = std::env::temp_dir().join(format!("t2w-input-collision-{}", std::process::id()));
        let sections = dir.join("sections");
        let graphics = dir.join("graphics");
        std::fs::create_dir_all(&sections).unwrap();
        std::fs::create_dir_all(&graphics).unwrap();
        std::fs::write(
            sections.join("mcts.tex"),
            r"Section text \begin{figure}\input{mcts.tex}\end{figure} $V$",
        )
        .unwrap();
        std::fs::write(graphics.join("mcts.tex"), "DRAWING").unwrap();
        let source = r"\graphicspath{{graphics/}}\input{sections/mcts}";
        let out = flatten_inputs(source, dir.to_str().unwrap()).unwrap();
        assert_eq!(out.matches("Section text").count(), 1, "{out}");
        assert!(out.contains(r"\begin{figure}DRAWING\end{figure}"), "{out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn spacing_primitives_are_dropped() {
        assert_eq!(
            normalize_spacing_and_icons(r"a\vskip -1mm b \faEnvelope c"),
            "a b ✉ c"
        );
    }
}
