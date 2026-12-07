//! Resolve LaTeX conditionals whose outcome is known without running TeX
//! (port of `frontend/conditionals.py`).
//!
//! Handled (the branch that TeX would take is kept, the other dropped):
//!
//! * primitive form: `\iftrue`/`\iffalse`, `\newif`-declared switches
//!   (`\newif\ifdraft \drafttrue ... \ifdraft A\else B\fi`),
//!   `\ifdefined\cs` and `\ifcsname name\endcsname`;
//! * ifthen: `\ifthenelse{\boolean{x}}{A}{B}` (also `\equal`, `\not`,
//!   `\isundefined`) with `\newboolean`/`\setboolean`;
//! * etoolbox: `\iftoggle`/`\nottoggle`, `\ifbool`/`\notbool`,
//!   `\ifdef`/`\ifundef`;
//! * `\IfFileExists`/`\InputIfFileExists`, `\@ifpackageloaded`,
//!   `\@ifclassloaded`, `\IfPackageLoadedTF`, `\@ifundefined`.
//!
//! Switch assignments are applied in document order, and the declarations
//! themselves are removed. Anything undecidable (`\ifnum`, `\ifx`, engine
//! tests such as `\ifxetex`) is left untouched. Verbatim text is never touched.

// With an external class or package, command-existence tests are preserved
// as whole source islands because the local macro inventory is incomplete.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use tex2word_ir::dict::Dict;
use tex2word_ir::pyos;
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

/// primitive conditionals that open an \if...\fi block (for nesting), besides
/// \newif switches; \iff (math) and \ifthenelse (a macro) are not among them
const PRIMITIVE_IFS: &[&str] = &[
    "if",
    "ifcat",
    "ifnum",
    "ifdim",
    "ifodd",
    "ifvmode",
    "ifhmode",
    "ifmmode",
    "ifinner",
    "ifvoid",
    "ifhbox",
    "ifvbox",
    "ifx",
    "ifeof",
    "iftrue",
    "iffalse",
    "ifcase",
    "ifdefined",
    "ifcsname",
    "iffontchar",
    "ifincsname",
    "ifpdfprimitive",
    "ifpdf",
    "ifxetex",
    "ifluatex",
    "ifPDFTeX",
    "ifXeTeX",
    "ifLuaTeX",
    "ifptex",
    "ifuptex",
];

/// commands every LaTeX document has (for \ifdefined / \ifdef / \@ifundefined)
const KERNEL: &[&str] = &[
    "section",
    "subsection",
    "subsubsection",
    "paragraph",
    "subparagraph",
    "textbf",
    "textit",
    "emph",
    "texttt",
    "label",
    "ref",
    "cite",
    "caption",
    "footnote",
    "item",
    "begin",
    "end",
    "newcommand",
    "renewcommand",
    "def",
    "let",
    "relax",
    "par",
    "today",
    "LaTeX",
    "TeX",
    "maketitle",
    "title",
    "author",
    "date",
    "includegraphics",
    "url",
    "href",
    "textcolor",
    "color",
    "frac",
    "sqrt",
    "mathbb",
    "mathbf",
    "mathrm",
];

const VERB_ENVS: &[&str] = &[
    "verbatim",
    "verbatim*",
    "Verbatim",
    "lstlisting",
    "minted",
    "comment",
    "filecontents",
    "spverbatim",
    "BVerbatim",
    "LVerbatim",
];

static MASK_RE: LazyLock<Regex> = LazyLock::new(|| {
    let envs: Vec<String> = VERB_ENVS.iter().map(|e| re::escape(e)).collect();
    Regex::with_flags(
        &format!(
            r"\\begin\{{({})\}}.*?\\end\{{\1\}}|\\verb\*?([^\sA-Za-z*]).*?\2",
            envs.join("|")
        ),
        Flags::S,
    )
});
macro_rules! cs {
    () => {
        "[A-Za-z@]+"
    };
}
lazy_re!(NEWIF_RE, concat!(r"\\newif\s*\\if(", cs!(), ")"));
lazy_re!(
    DEF_RE,
    concat!(
        r"\\(?:re)?(?:newcommand|providecommand|DeclareRobustCommand|DeclareMathOperator)\*?",
        r"\s*\{?\s*\\(",
        cs!(),
        ")",
        r"|\\(?:def|gdef|edef|xdef|let|newlength|newsavebox|newif)\s*\\(",
        cs!(),
        ")",
        r"|\\(?:NewDocumentCommand|RenewDocumentCommand|ProvideDocumentCommand)\s*\{?\s*\\(",
        cs!(),
        ")"
    )
);
lazy_re!(TOKEN_RE, concat!(r"\\(", cs!(), ")"));
const THUTHESIS_MATH_SWITCHES: &[&str] = &[
    "thu@math@style@TeX",
    "thu@math@style@GB",
    "thu@math@style@ISO",
];
lazy_re!(UNMASK_RE, r"\x00(\d+)\x00");
lazy_re!(TAIL_CS_RE, r"\\[A-Za-z@]+$");
lazy_re!(NEWIF_ARG_RE, concat!(r"\s*\\if(", cs!(), ")"));
lazy_re!(
    DOCUMENTCLASS_RE,
    r"\\documentclass\s*(?:\[([^\]]*)\])?\s*\{([^}]*)\}"
);
lazy_re!(IFDEFINED_ARG_RE, concat!(r"\s*\\(", cs!(), ")"));
lazy_re!(IFCSNAME_ARG_RE, concat!(r"\s*(", cs!(), r")\s*\\endcsname"));
lazy_re!(BOOLEAN_TEST_RE, r"\\boolean\s*\{([^{}]*)\}");
lazy_re!(EQUAL_TEST_RE, r"\\equal\s*\{([^{}]*)\}\s*\{([^{}]*)\}");
lazy_re!(
    ISUNDEFINED_TEST_RE,
    concat!(r"\\isundefined\s*\{?\s*\\(", cs!(), r")\s*\}?")
);

pub fn resolve_conditionals(source: &str, base_dir: &str) -> String {
    let external = has_unproven_external_definitions(source);
    if external {
        let mut sources = HashMap::new();
        let protected = isolate_definition_queries(source, &mut sources, true);
        let resolved = resolve_preserving_definitions(&protected, base_dir, true);
        return restore_conditional_sources(&resolved, &sources);
    }
    resolve_preserving_definitions(source, base_dir, false)
}

pub(crate) const CONDITIONAL_SOURCE_MACRO: &str = "texTwoWordConditionalSource";
const CONDITIONAL_TOKEN_PREFIX: &str = "\u{e002}tex2word-conditional-source:";
const CONDITIONAL_TOKEN_END: char = '\u{e003}';

fn conditional_token(id: &str) -> String {
    format!("{CONDITIONAL_TOKEN_PREFIX}{id}{CONDITIONAL_TOKEN_END}")
}

// Existence cannot be inferred from the pure expander's best-effort macro
// inventory. This is deliberately document-wide and conservative: it does
// not claim to execute a class or to know its load-time exports.
pub(crate) fn has_unproven_external_definitions(source: &str) -> bool {
    let (source, _) = protect_query_literals(source);
    let mut pos = 0;
    while let Some((_, end, name)) = query_control(&source, pos) {
        if matches!(
            name,
            "documentclass"
                | "LoadClass"
                | "LoadClassWithOptions"
                | "usepackage"
                | "RequirePackage"
                | "RequirePackageWithOptions"
        ) {
            return true;
        }
        pos = end;
    }
    false
}

// Unlike a regex search, this skips comments and escaped control symbols.
// Literal regions are hidden by callers, using the shared source protector.
fn query_control(source: &str, mut pos: usize) -> Option<(usize, usize, &str)> {
    let bytes = source.as_bytes();
    while pos < bytes.len() {
        if bytes[pos] == b'%' {
            pos = source[pos..]
                .find('\n')
                .map_or(source.len(), |n| pos + n + 1);
        } else if bytes[pos] == b'\\' {
            let start = pos;
            pos += 1;
            let name_start = pos;
            while bytes
                .get(pos)
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'@')
            {
                pos += 1;
            }
            if pos > name_start {
                return Some((start, pos, &source[name_start..pos]));
            }
            if let Some(c) = source[pos..].chars().next() {
                pos += c.len_utf8();
            }
        } else {
            pos += source[pos..].chars().next()?.len_utf8();
        }
    }
    None
}

// Match preprocessing's inline-literal boundaries as well as the expander's
// environment/verb protection. This is temporary masking, never rewriting
// the literal spelling or using its printed commands as executable source.
fn protect_query_literals(source: &str) -> (String, Vec<(String, String)>) {
    let (protected, outer_literals) = crate::macros::protect_literal_regions(source);
    let mut prefix = "\u{e004}tex2word-query-literal:".to_string();
    while source.contains(&prefix) {
        prefix.push('x');
    }
    let mut literals = Vec::new();
    let mut out = String::with_capacity(protected.len());
    let (mut pos, mut copied) = (0usize, 0usize);
    while let Some((start, end, _)) = query_control(&protected, pos) {
        pos = end;
        let Some(stop) = crate::preprocess::inline_literal_end(&protected, start) else {
            continue;
        };
        let marker = format!("{prefix}{}\u{e005}", literals.len());
        out.push_str(&protected[copied..start]);
        out.push_str(&marker);
        literals.push((marker, protected[start..stop].to_string()));
        copied = stop;
        pos = stop;
    }
    out.push_str(&protected[copied..]);
    // An inline argument can contain an already-protected verb region.
    // Restore the containing literal first, then its nested saved regions.
    literals.extend(outer_literals);
    (out, literals)
}

fn query_space(source: &str, mut pos: usize) -> usize {
    loop {
        while source
            .as_bytes()
            .get(pos)
            .is_some_and(u8::is_ascii_whitespace)
        {
            pos += 1;
        }
        if source.as_bytes().get(pos) != Some(&b'%') {
            return pos;
        }
        pos = source[pos..]
            .find('\n')
            .map_or(source.len(), |n| pos + n + 1);
    }
}

fn query_token_end(source: &str, pos: usize) -> Option<usize> {
    let mut pos = query_space(source, pos);
    let c = source[pos..].chars().next()?;
    pos += c.len_utf8();
    if c == '\\' {
        let start = pos;
        while source
            .as_bytes()
            .get(pos)
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'@')
        {
            pos += 1;
        }
        if pos == start {
            pos += source[pos..].chars().next()?.len_utf8();
        }
    }
    Some(pos)
}

fn query_group_end(source: &str, pos: usize, open: u8, close: u8) -> Option<usize> {
    let mut pos = query_space(source, pos);
    if source.as_bytes().get(pos) != Some(&open) {
        return None;
    }
    pos += 1;
    let (mut depth, mut braces) = (1usize, 0usize);
    while pos < source.len() {
        match source.as_bytes()[pos] {
            b'\\' => pos = query_token_end(source, pos)?,
            b'%' => {
                pos = source[pos..]
                    .find('\n')
                    .map_or(source.len(), |n| pos + n + 1)
            }
            b'{' if open != b'{' => {
                braces += 1;
                pos += 1;
            }
            b'}' if open != b'{' => {
                braces = braces.checked_sub(1)?;
                pos += 1;
            }
            ch if ch == open && braces == 0 => {
                depth += 1;
                pos += 1;
            }
            ch if ch == close && braces == 0 => {
                depth -= 1;
                pos += 1;
                if depth == 0 {
                    return Some(pos);
                }
            }
            _ => pos += source[pos..].chars().next()?.len_utf8(),
        }
    }
    None
}

// A replacement body is data until its command is used. In particular a
// fragment such as \newcommand{\Start}{\ifdefined\external} must reach the
// expander intact, rather than matching a later invocation's \fi here.
fn query_definition_end(source: &str, end: usize, name: &str) -> Option<usize> {
    let command = matches!(
        name,
        "newcommand"
            | "renewcommand"
            | "providecommand"
            | "DeclareRobustCommand"
            | "DeclareMathOperator"
    );
    let xparse = matches!(
        name,
        "NewDocumentCommand"
            | "RenewDocumentCommand"
            | "ProvideDocumentCommand"
            | "DeclareDocumentCommand"
    );
    let environment = matches!(
        name,
        "newenvironment"
            | "renewenvironment"
            | "provideenvironment"
            | "NewEnviron"
            | "RenewEnviron"
            | "NewDocumentEnvironment"
            | "RenewDocumentEnvironment"
            | "ProvideDocumentEnvironment"
            | "DeclareDocumentEnvironment"
    );
    let mut pos = query_space(source, end);
    if source.as_bytes().get(pos) == Some(&b'*') {
        pos = query_space(source, pos + 1);
    }
    if matches!(name, "def" | "gdef" | "edef" | "xdef") {
        pos = query_token_end(source, pos)?;
        while pos < source.len() {
            match source.as_bytes()[pos] {
                b'{' => return query_group_end(source, pos, b'{', b'}'),
                b'\\' => pos = query_token_end(source, pos)?,
                b'%' => pos = query_space(source, pos),
                _ => pos += source[pos..].chars().next()?.len_utf8(),
            }
        }
        return None;
    }
    if !(command || xparse || environment) {
        return None;
    }
    pos = if source.as_bytes().get(pos) == Some(&b'{') {
        query_group_end(source, pos, b'{', b'}')?
    } else {
        query_token_end(source, pos)?
    };
    if xparse || name.contains("DocumentEnvironment") {
        pos = query_group_end(source, pos, b'{', b'}')?;
    } else {
        for _ in 0..2 {
            let next = query_space(source, pos);
            if source.as_bytes().get(next) != Some(&b'[') {
                break;
            }
            pos = query_group_end(source, next, b'[', b']')?;
        }
    }
    let bodies = if environment && !matches!(name, "NewEnviron" | "RenewEnviron") {
        2
    } else {
        1
    };
    for _ in 0..bodies {
        let next = query_space(source, pos);
        pos = if source.as_bytes().get(next) == Some(&b'{') {
            query_group_end(source, next, b'{', b'}')?
        } else {
            query_token_end(source, next)?
        };
    }
    Some(pos)
}

fn query_head_end(source: &str, mut pos: usize, name: &str) -> Option<usize> {
    let count = match name {
        "if" | "ifcat" | "ifx" => 2,
        "ifdefined" => 1,
        _ => 0,
    };
    for _ in 0..count {
        pos = query_token_end(source, pos)?;
    }
    if name == "ifcsname" {
        while let Some((_, end, token)) = query_control(source, pos) {
            pos = end;
            if token == "endcsname" {
                return Some(pos);
            }
        }
        return None;
    }
    Some(pos)
}

fn query_primitive_end(
    source: &str,
    end: usize,
    name: &str,
    switches: &HashSet<String>,
) -> Option<usize> {
    let mut pos = query_head_end(source, end, name)?;
    let mut depth = 1usize;
    while let Some((_, end, token)) = query_control(source, pos) {
        pos = end;
        if let Some(stop) = query_definition_end(source, end, token) {
            pos = stop;
            continue;
        }
        if token == "newif" {
            pos = query_token_end(source, pos)?;
            continue;
        }
        if token == "fi" {
            depth -= 1;
            if depth == 0 {
                return Some(end);
            }
        } else if token.starts_with("if")
            && (PRIMITIVE_IFS.contains(&token) || switches.contains(&token[2..]))
        {
            depth += 1;
            pos = query_head_end(source, pos, token)?;
        }
    }
    None
}

fn query_brace_end(source: &str, mut pos: usize) -> Option<usize> {
    for _ in 0..3 {
        pos = query_group_end(source, pos, b'{', b'}')?;
    }
    Some(pos)
}

fn add_conditional_source(
    source: &str,
    raw: String,
    sources: &mut HashMap<String, String>,
) -> String {
    let mut next = sources.len();
    let id = loop {
        let id = format!("conditional-{next}");
        if !sources.contains_key(&id) && !source.contains(&id) && !raw.contains(&id) {
            break id;
        }
        next += 1;
    };
    let token = conditional_token(&id);
    sources.insert(id, raw);
    token
}

pub(crate) fn restore_conditional_sources(
    source: &str,
    sources: &HashMap<String, String>,
) -> String {
    let mut output = source.to_string();
    for _ in 0..=sources.len() {
        let previous = output.clone();
        for (id, raw) in sources {
            output = output.replace(&conditional_token(id), raw);
        }
        if previous == output {
            break;
        }
    }
    output
}

/// Hide whole unproved tests before any branch is selected. The private
/// tokens contain no control sequence, so even an explicit user definition
/// of the eventual parser marker cannot consume a protected source island.
pub(crate) fn isolate_definition_queries(
    source: &str,
    sources: &mut HashMap<String, String>,
    external: bool,
) -> String {
    if !external {
        return source.to_string();
    }
    let (protected, literals) = protect_query_literals(source);
    let switches: HashSet<String> = NEWIF_RE
        .findall(&protected)
        .into_iter()
        .map(str::to_string)
        .collect();
    let first_opaque = sources
        .keys()
        .filter_map(|id| protected.find(&conditional_token(id)))
        .min();
    let (mut pos, mut copied, mut opaque_seen) = (0usize, 0usize, false);
    let mut out = String::new();
    while let Some((start, mut end, mut name)) = query_control(&protected, pos) {
        if first_opaque.is_some_and(|offset| offset < start) {
            opaque_seen = true;
        }
        if let Some(stop) = query_definition_end(&protected, end, name) {
            pos = stop;
            continue;
        }
        if name == "newif" {
            pos = query_token_end(&protected, end).unwrap_or(end);
            continue;
        }
        if name == "unless" {
            if let Some((test_start, test_end, test)) = query_control(&protected, end) {
                if query_space(&protected, end) == test_start {
                    name = test;
                    end = test_end;
                }
            }
        }
        let existence = matches!(
            name,
            "ifdefined"
                | "ifcsname"
                | "ifdef"
                | "ifundef"
                | "ifdefmacro"
                | "ifcsdef"
                | "ifcsundef"
                | "@ifundefined"
        ) || (name == "ifthenelse"
            && query_group_end(&protected, end, b'{', b'}')
                .is_some_and(|stop| protected[end..stop].contains("\\isundefined")));
        let primitive = PRIMITIVE_IFS.contains(&name)
            || name
                .strip_prefix("if")
                .is_some_and(|n| switches.contains(n));
        let brace = matches!(
            name,
            "ifthenelse"
                | "iftoggle"
                | "nottoggle"
                | "ifbool"
                | "notbool"
                | "ifdef"
                | "ifundef"
                | "ifdefmacro"
                | "ifcsdef"
                | "ifcsundef"
                | "IfFileExists"
                | "InputIfFileExists"
                | "@ifpackageloaded"
                | "IfPackageLoadedTF"
                | "@ifclassloaded"
                | "IfClassLoadedTF"
                | "@ifundefined"
        );
        if !existence
            && !(opaque_seen && (primitive || brace) && !matches!(name, "iftrue" | "iffalse"))
        {
            pos = end;
            continue;
        }
        let stop = if primitive {
            query_primitive_end(&protected, end, name, &switches)
        } else {
            query_brace_end(&protected, end)
        }
        .unwrap_or(protected.len());
        let raw =
            crate::macros::restore_literal_regions(protected[start..stop].to_string(), &literals);
        let raw = restore_conditional_sources(&raw, sources);
        out.push_str(&protected[copied..start]);
        out.push_str(&add_conditional_source(&protected, raw, sources));
        copied = stop;
        pos = stop;
        opaque_seen = true;
    }
    out.push_str(&protected[copied..]);
    crate::macros::restore_literal_regions(out, &literals)
}

/// Only expose native marker macros after expansion has finished. Existing
/// user-written marker calls are source, never authority to look up an ID.
pub(crate) fn materialize_conditional_sources(
    source: &str,
    sources: &mut HashMap<String, String>,
) -> String {
    let (protected, mut literals) = protect_query_literals(source);
    let (mut pos, mut copied) = (0usize, 0usize);
    let mut out = String::new();
    while let Some((start, end, name)) = query_control(&protected, pos) {
        pos = end;
        if name != CONDITIONAL_SOURCE_MACRO {
            continue;
        }
        let stop = query_group_end(&protected, end, b'{', b'}').unwrap_or(end);
        let raw =
            crate::macros::restore_literal_regions(protected[start..stop].to_string(), &literals);
        out.push_str(&protected[copied..start]);
        out.push_str(&add_conditional_source(&protected, raw, sources));
        copied = stop;
        pos = stop;
    }
    out.push_str(&protected[copied..]);
    for id in sources.keys() {
        out = out.replace(
            &conditional_token(id),
            &format!("\\{CONDITIONAL_SOURCE_MACRO}{{{id}}}"),
        );
    }
    // A macro argument may have moved an existing island into printed code.
    // Its source belongs to that literal, not to an executable marker call.
    for (_, raw) in &mut literals {
        *raw = restore_conditional_sources(raw, sources);
    }
    crate::macros::restore_literal_regions(out, &literals)
}

pub(crate) fn resolve_preserving_definitions(
    source: &str,
    base_dir: &str,
    preserve: bool,
) -> String {
    if !source.contains("\\if")
        && !source.contains("\\If")
        && !source.contains("@if")
        && !source.contains("toggle")
        && !source.contains("bool")
    {
        return source.to_string();
    }
    let (source, literals) = protect_query_literals(source);
    let (masked, saved) = mask(&source);
    let mut r = Resolver::new(&masked, base_dir);
    r.preserve_definition_bodies = preserve;
    let out = r.run();
    crate::macros::restore_literal_regions(unmask(&out, &saved), &literals)
}

/// Resolve the small part of thuthesis state that affects the differential
/// operator. The class evaluates this state when a macro is used, so doing
/// this before user macro expansion is too early. Only top-level literal
/// \thusetup{...} calls in the preamble are safe to evaluate here.
pub(crate) fn resolve_thuthesis_math_style(
    source: &str,
    expanded: &str,
    base_dir: &str,
) -> (String, bool) {
    let (source, _) = mask(&crate::preprocess::strip_comments(source));
    let Some(class) = DOCUMENTCLASS_RE.search(&source) else {
        return (expanded.to_string(), false);
    };
    if class.group_str(2).trim() != "thuthesis" {
        return (expanded.to_string(), false);
    }
    let (mut output, saved) = mask(expanded);
    if !TOKEN_RE.find_iter(&output).iter().any(|m| {
        matches!(
            m.group_str(1),
            "ifthu@math@style@TeX" | "ifthu@math@style@GB" | "ifthu@math@style@ISO"
        )
    }) {
        return (expanded.to_string(), false);
    }
    let preamble_end = source.find(r"\begin{document}").unwrap_or(source.len());
    let mut state = "GB";
    let mut uncertain = apply_thusetup_keys(class.group_str(1), &mut state).is_none();
    // Local packages are not executed by this restricted state model. A
    // package that can alter the state must not be hidden by a class default.
    let packages = crate::macros::local_package_sources(&source, base_dir);
    let (packages, _) = mask(&packages);
    if TOKEN_RE.find_iter(&packages).iter().any(|m| {
        if m.group_str(1) == "thusetup" {
            let Some((args, _)) = groups(&packages, m.end(), 1) else {
                return true;
            };
            // Metadata and citation settings do not alter math-style, even
            // when a package stores them in a hook or a generated command.
            apply_thusetup_keys(args[0], &mut "GB") != Some(false)
        } else {
            is_thuthesis_math_assignment(m.group_str(1))
        }
    }) {
        uncertain = true;
    }
    let mut cursor = 0;
    let mut depth = 0i32;
    let mut conditional_depth = 0usize;
    while cursor < source.len() {
        let c = source[cursor..].chars().next().unwrap();
        if c == '\\' {
            // Read a complete token, including control symbols such as \{.
            let Some(token) = TOKEN_RE.match_at(&source, cursor) else {
                cursor += 1;
                if let Some(c) = source[cursor..].chars().next() {
                    cursor += c.len_utf8();
                }
                continue;
            };
            let name = token.group_str(1);
            cursor = token.end();
            if name == "newif" {
                // Its following if-token declares a switch; it does not
                // open a conditional. Preserve it for the assignment audit.
                if let Some(argument) = NEWIF_ARG_RE.match_at(&source, cursor) {
                    cursor = argument.end();
                }
            } else if name == "begingroup" {
                depth += 1;
            } else if name == "endgroup" {
                depth -= 1;
            } else if name == "fi" && depth == 0 {
                conditional_depth = conditional_depth.saturating_sub(1);
            } else if name.starts_with("if") && depth == 0 {
                conditional_depth += 1;
            } else if name == "thusetup" {
                let Some((args, end)) = groups(&source, cursor, 1) else {
                    uncertain = true;
                    continue;
                };
                let mut next_state = state;
                match apply_thusetup_keys(args[0], &mut next_state) {
                    Some(false) => {}
                    Some(true)
                        if depth == 0 && conditional_depth == 0 && token.start() < preamble_end =>
                    {
                        state = next_state;
                    }
                    // Related settings in hooks, groups, unknown conditionals
                    // or the body cannot be flattened to one global style.
                    Some(true) | None => uncertain = true,
                }
                cursor = end;
            } else if is_thuthesis_math_assignment(name) {
                uncertain = true;
            }
        } else {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
            cursor += c.len_utf8();
        }
    }
    if uncertain {
        return (expanded.to_string(), true);
    }
    output = TOKEN_RE.sub_fn(&output, |m| {
        if let Some(style) = m.group_str(1).strip_prefix("ifthu@math@style@") {
            if matches!(style, "TeX" | "GB" | "ISO") {
                return if style == state {
                    r"\iftrue"
                } else {
                    r"\iffalse"
                }
                .to_string();
            }
        }
        m.as_str().to_string()
    });
    (
        unmask(&resolve_conditionals(&output, base_dir), &saved),
        false,
    )
}

fn is_thuthesis_math_assignment(name: &str) -> bool {
    THUTHESIS_MATH_SWITCHES.iter().any(|switch| {
        name.strip_suffix("true") == Some(*switch) || name.strip_suffix("false") == Some(*switch)
    })
}

/// Some(false) means literal unrelated keys, Some(true) means supported
/// math-style keys, and None means the setting cannot be proved harmless.
fn apply_thusetup_keys(content: &str, state: &mut &'static str) -> Option<bool> {
    let mut related = false;
    for item in split_top_level(content, ',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let Some((key, value)) = split_key_value(item) else {
            if item.contains('\\') || matches!(item, "math-style" | "language" | "main-language") {
                return None;
            }
            continue;
        };
        let value = value.trim();
        if key.is_empty()
            || !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '*'))
        {
            return None;
        }
        match key {
            "math-style" => match value {
                "GB" => {
                    *state = "GB";
                    related = true;
                }
                "ISO" => {
                    *state = "ISO";
                    related = true;
                }
                "TeX" => {
                    *state = "TeX";
                    related = true;
                }
                _ => return None,
            },
            "language" | "main-language" => match value {
                "chinese" => {
                    *state = "GB";
                    related = true;
                }
                "english" => {
                    *state = "TeX";
                    related = true;
                }
                _ => return None,
            },
            _ => {
                // Literal metadata keys cannot change the style themselves.
                // A nested state-changing program in their value still can.
                if TOKEN_RE.find_iter(value).iter().any(|m| {
                    m.group_str(1) == "thusetup" || is_thuthesis_math_assignment(m.group_str(1))
                }) {
                    return None;
                }
            }
        }
    }
    Some(related)
}

fn split_key_value(item: &str) -> Option<(&str, &str)> {
    let mut depth = 0i32;
    for (i, c) in item.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            '=' if depth == 0 => return Some((item[..i].trim(), item[i + 1..].trim())),
            _ => {}
        }
    }
    None
}

fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut result = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (i, c) in text.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            c if c == separator && depth == 0 => {
                result.push(&text[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    result.push(&text[start..]);
    result
}

/// Evaluate a macro body with switch assignments already made by local
/// packages. Definitions and inactive package options are removed by the
/// caller before this context is scanned. Unknown tests stay in the body.
pub(crate) fn resolve_in_context(source: &str, context: &str, base_dir: &str) -> String {
    let (source, literals) = protect_query_literals(source);
    let (context, _) = protect_query_literals(context);
    let (masked, saved) = mask(&source);
    let combined = format!("{context}\n{masked}");
    let mut resolver = Resolver::new(&combined, base_dir);
    resolver.strict_unknown = true;
    resolver.scan(&context);
    crate::macros::restore_literal_regions(unmask(&resolver.scan(&masked), &saved), &literals)
}

pub(crate) fn mask(source: &str) -> (String, Vec<String>) {
    let mut saved: Vec<String> = Vec::new();

    let keep = |m: &re::Match| -> String {
        saved.push(m.as_str().to_string());
        format!("\x00{}\x00", saved.len() - 1)
    };

    let masked = MASK_RE.sub_fn(source, keep);
    (masked, saved)
}

pub(crate) fn unmask(source: &str, saved: &[String]) -> String {
    // Python indexes `saved` unchecked (an out-of-range index raises); a
    // placeholder that does not name a saved region is left as it is
    UNMASK_RE.sub_fn(source, |m| {
        pystr::parse_int(m.group_str(1))
            .and_then(|k| usize::try_from(k).ok())
            .and_then(|k| saved.get(k))
            .cloned()
            .unwrap_or_else(|| m.as_str().to_string())
    })
}

struct Resolver<'a> {
    src: &'a str,
    base_dir: &'a str,
    switches: Dict<bool>,
    booleans: HashMap<String, bool>, // ifthen \newboolean / etoolbox \newbool
    toggles: HashMap<String, bool>,
    defined: HashSet<String>,
    packages: HashSet<String>,
    classes: HashSet<String>,
    strict_unknown: bool,
    preserve_definition_bodies: bool,
}

impl<'a> Resolver<'a> {
    fn new(src: &'a str, base_dir: &'a str) -> Self {
        let classes = loaded(src, "documentclass|LoadClass");
        let mut switches = Dict::new();
        for n in NEWIF_RE.findall(src) {
            // thuthesis math switches are use-time state. Leave declarations,
            // assignments and their tests intact until macro expansion ends.
            if !(classes.contains("thuthesis") && THUTHESIS_MATH_SWITCHES.contains(&n)) {
                switches.insert(n, false);
            }
        }
        let mut defined = HashSet::new();
        let packages = loaded(src, "usepackage|RequirePackage");
        if let Some(document_class) = DOCUMENTCLASS_RE
            .search(src)
            .filter(|m| pystr::strip(m.group_str(2)) == "IEEEtran")
        {
            let options = document_class.group_str(1);
            let captions_off = options
                .split(',')
                .any(|option| pystr::strip(option) == "captionsoff");
            // IEEEtran declares this \newif switch in its class file, which
            // is not part of the preprocessed document source. Seed the
            // class option here so ordinary document conditionals resolve
            // with the same default/option value as the class.
            switches.insert("CLASSOPTIONcaptionsoff", captions_off);
        }
        if ["book", "report", "memoir", "scrbook", "scrreprt", "amsbook"]
            .iter()
            .any(|c| classes.contains(*c))
        {
            defined.insert("chapter".to_string());
        }
        Resolver {
            src,
            base_dir,
            switches,
            booleans: HashMap::new(),
            toggles: HashMap::new(),
            defined,
            packages,
            classes,
            strict_unknown: false,
            preserve_definition_bodies: false,
        }
    }

    // -- scanning ----------------------------------------------------------- //

    fn run(&mut self) -> String {
        self.scan(self.src)
    }

    fn scan(&mut self, s: &str) -> String {
        let mut out: Vec<Cow<str>> = Vec::new();
        let (mut i, n) = (0, s.len());
        while i < n {
            let Some(m) = TOKEN_RE.search_from(s, i) else {
                out.push(Cow::Borrowed(&s[i..]));
                break;
            };
            out.push(Cow::Borrowed(&s[i..m.start()]));
            let name = m.group_str(1);
            let j = m.end();
            if self.preserve_definition_bodies {
                if let Some(stop) = query_definition_end(s, j, name) {
                    out.push(Cow::Borrowed(&s[m.start()..stop]));
                    i = stop;
                    continue;
                }
            }
            // remember definitions in document order (for \ifdefined & co.)
            if let Some(d) = DEF_RE.match_at(s, m.start()) {
                if let Some(g) = d.groups().into_iter().flatten().find(|g| !g.is_empty()) {
                    self.defined.insert(g.to_string());
                }
            }
            match self.handle(s, m.start(), j, name) {
                None => {
                    out.push(Cow::Borrowed(&s[m.start()..j]));
                    i = j;
                }
                Some((mut text, next)) => {
                    i = next;
                    // never glue the kept text onto a preceding control word
                    let tail = out[out.len().saturating_sub(3)..].concat();
                    if text.chars().next().is_some_and(pystr::is_alpha)
                        && TAIL_CS_RE.is_match(&tail)
                    {
                        text = format!(" {text}");
                    }
                    out.push(Cow::Owned(text));
                }
            }
        }
        out.concat()
    }

    fn handle(&mut self, s: &str, _start: usize, j: usize, name: &str) -> Option<(String, usize)> {
        if self.classes.contains("thuthesis")
            && name
                .strip_prefix("if")
                .is_some_and(|switch| THUTHESIS_MATH_SWITCHES.contains(&switch))
        {
            let switches: HashSet<_> = THUTHESIS_MATH_SWITCHES.iter().copied().collect();
            let (_, _, end) = match_fi(s, j, &switches)?;
            return Some((s[_start..end].to_string(), end));
        }
        if name == "unless" {
            let token = TOKEN_RE.search_from(s, j)?;
            if !s[j..token.start()].trim().is_empty() {
                return None;
            }
            let test = token.group_str(1);
            if !test.starts_with("if")
                || !(PRIMITIVE_IFS.contains(&test) || self.switches.contains_key(&test[2..]))
            {
                return None;
            }
            return self.primitive(s, _start, token.end(), test, true);
        }
        // -- declarations and assignments -------------------------------------- //
        if name == "newif" {
            if let Some(m) = NEWIF_ARG_RE.match_at(s, j) {
                if self.classes.contains("thuthesis")
                    && THUTHESIS_MATH_SWITCHES.contains(&m.group_str(1))
                {
                    return Some((s[_start..m.end()].to_string(), m.end()));
                }
                self.switches.set_default(m.group_str(1), false);
                return Some((String::new(), m.end()));
            }
            return None;
        }
        let hit = self.switches.keys().find(|sw| {
            name.strip_suffix("true") == Some(sw.as_str())
                || name.strip_suffix("false") == Some(sw.as_str())
        });
        if let Some(sw) = hit.cloned() {
            self.switches.insert(sw, name.ends_with("true"));
            return Some((String::new(), skip_space(s, j)));
        }
        if matches!(
            name,
            "newboolean"
                | "provideboolean"
                | "newbool"
                | "providebool"
                | "newtoggle"
                | "providetoggle"
        ) {
            if let Some((args, end)) = groups(s, j, 1) {
                let key = pystr::strip(args[0]);
                let table = if name.contains("toggle") {
                    &mut self.toggles
                } else {
                    &mut self.booleans
                };
                if !name.starts_with("provide") || !table.contains_key(key) {
                    table.insert(key.to_string(), false);
                }
                return Some((String::new(), end));
            }
            return None;
        }
        if matches!(name, "setboolean" | "setbool" | "settoggle") {
            if let Some((args, end)) = groups(s, j, 2) {
                let (key, val) = (args[0], args[1]);
                let table = if name == "settoggle" {
                    &mut self.toggles
                } else {
                    &mut self.booleans
                };
                table.insert(
                    pystr::strip(key).to_string(),
                    pystr::lower(pystr::strip(val)) == "true",
                );
                return Some((String::new(), end));
            }
            return None;
        }
        if matches!(
            name,
            "booltrue" | "boolfalse" | "toggletrue" | "togglefalse"
        ) {
            if let Some((args, end)) = groups(s, j, 1) {
                let key = args[0];
                let table = if name.starts_with("toggle") {
                    &mut self.toggles
                } else {
                    &mut self.booleans
                };
                table.insert(pystr::strip(key).to_string(), name.ends_with("true"));
                return Some((String::new(), end));
            }
            return None;
        }
        // -- brace-form conditionals ------------------------------------------- //
        if self.strict_unknown
            && matches!(
                name,
                "ifthenelse"
                    | "iftoggle"
                    | "nottoggle"
                    | "ifbool"
                    | "notbool"
                    | "ifdef"
                    | "ifundef"
                    | "ifdefmacro"
                    | "ifcsdef"
                    | "ifcsundef"
                    | "IfFileExists"
                    | "InputIfFileExists"
                    | "@ifpackageloaded"
                    | "IfPackageLoadedTF"
                    | "@ifclassloaded"
                    | "IfClassLoadedTF"
                    | "@ifundefined"
            )
        {
            let (_, argument_end) = groups(s, j, 1)?;
            let (_, stop) = groups(s, argument_end, 2)?;
            self.invalidate_switches(&s[argument_end..stop]);
            return Some((s[_start..stop].to_string(), stop));
        }
        if let Some((value, _nargs_before, end)) = self.brace_condition(s, j, name) {
            let (branches, stop) = groups(s, end, 2)?;
            let (yes, no) = (branches[0], branches[1]);
            return Some((self.scan(if value { yes } else { no }), stop));
        }
        // -- primitive \if...\else...\fi --------------------------------------- //
        if name.starts_with("if")
            && (PRIMITIVE_IFS.contains(&name) || self.switches.contains_key(&name[2..]))
        {
            return self.primitive(s, _start, j, name, false);
        }
        None
    }

    /// (value, -, index after the condition argument(s)) for brace-form tests.
    fn brace_condition(&self, s: &str, j: usize, name: &str) -> Option<(bool, usize, usize)> {
        if name == "ifthenelse" {
            let (args, end) = groups(s, j, 1)?;
            let test = args[0];
            let value = self.ifthen_test(test);
            return value.map(|value| (value, 1, end));
        }
        if matches!(name, "iftoggle" | "nottoggle" | "ifbool" | "notbool") {
            let (args, end) = groups(s, j, 1)?;
            let key = args[0];
            let table = if name.contains("toggle") {
                &self.toggles
            } else {
                &self.booleans
            };
            let value = *table.get(pystr::strip(key))?;
            return Some((
                if name.starts_with("not") {
                    !value
                } else {
                    value
                },
                1,
                end,
            ));
        }
        if matches!(
            name,
            "ifdef" | "ifundef" | "ifdefmacro" | "ifcsdef" | "ifcsundef"
        ) {
            let (args, end) = groups(s, j, 1)?;
            let cs = args[0];
            let value = self.is_defined(pystr::lstrip_chars(pystr::strip(cs), "\\"));
            return Some((
                if name.contains("undef") {
                    !value
                } else {
                    value
                },
                1,
                end,
            ));
        }
        if matches!(name, "IfFileExists" | "InputIfFileExists") {
            let (args, end) = groups(s, j, 1)?;
            let fname = args[0];
            return Some((self.file_exists(pystr::strip(fname)), 1, end));
        }
        if matches!(
            name,
            "@ifpackageloaded" | "IfPackageLoadedTF" | "@ifclassloaded" | "IfClassLoadedTF"
        ) {
            let (args, end) = groups(s, j, 1)?;
            let pkg = args[0];
            let pool = if name.to_lowercase().contains("class") {
                &self.classes
            } else {
                &self.packages
            };
            return Some((pool.contains(pystr::strip(pkg)), 1, end));
        }
        if name == "@ifundefined" {
            let (args, end) = groups(s, j, 1)?;
            let cs = args[0];
            return Some((
                !self.is_defined(pystr::lstrip_chars(pystr::strip(cs), "\\")),
                1,
                end,
            ));
        }
        None
    }

    fn primitive(
        &mut self,
        s: &str,
        start: usize,
        j: usize,
        name: &str,
        invert: bool,
    ) -> Option<(String, usize)> {
        let value: Option<bool>;
        let mut cond_end = j;
        if name == "iftrue" {
            value = Some(true);
        } else if name == "iffalse" {
            value = Some(false);
        } else if let Some(&v) = self.switches.get(&name[2..]) {
            value = Some(v);
        } else if name == "ifdefined" {
            let m = IFDEFINED_ARG_RE.match_at(s, j)?;
            value = (!self.strict_unknown).then(|| self.is_defined(m.group_str(1)));
            cond_end = m.end();
        } else if name == "ifcsname" {
            let m = IFCSNAME_ARG_RE.match_at(s, j)?;
            value = (!self.strict_unknown).then(|| self.is_defined(m.group_str(1)));
            cond_end = m.end();
        } else {
            value = None;
        }
        let mut switches: HashSet<&str> = self.switches.keys().map(String::as_str).collect();
        if self.classes.contains("thuthesis") {
            switches.extend(THUTHESIS_MATH_SWITCHES.iter().copied());
        }
        let (else_at, fi_start, fi_end) = match_fi(s, cond_end, &switches)?;
        let Some(value) = value else {
            if self.strict_unknown {
                // Neither branch can establish a switch value. Discard any
                // prior value if this undecidable block could assign it.
                self.invalidate_switches(&s[cond_end..fi_start]);
                return Some((s[start..fi_end].to_string(), fi_end));
            }
            // undecidable: keep the whole block, but resolve what is inside it
            let head = &s[start..cond_end];
            let inner = self.scan(&s[cond_end..fi_start]);
            return Some((format!("{head}{inner}{}", &s[fi_start..fi_end]), fi_end));
        };
        let chosen = if value != invert {
            match else_at {
                Some((else_start, _)) => &s[cond_end..else_start],
                None => &s[cond_end..fi_start],
            }
        } else {
            match else_at {
                Some((_, else_end)) => &s[else_end..fi_start],
                None => "",
            }
        };
        Some((self.scan(chosen), fi_end))
    }

    fn invalidate_switches(&mut self, text: &str) {
        let tokens = TOKEN_RE.find_iter(text);
        let uncertain: Vec<String> = self
            .switches
            .keys()
            .filter(|name| {
                tokens.iter().any(|token| {
                    token.group_str(1).strip_suffix("true") == Some(name.as_str())
                        || token.group_str(1).strip_suffix("false") == Some(name.as_str())
                })
            })
            .cloned()
            .collect();
        for name in uncertain {
            self.switches.remove(&name);
        }
    }

    // -- tests ----------------------------------------------------------------- //

    fn ifthen_test(&self, test: &str) -> Option<bool> {
        let mut t = pystr::strip(test);
        let mut neg = false;
        while let Some(rest) = t.strip_prefix("\\not") {
            neg = !neg;
            t = pystr::strip(rest);
        }
        if let Some(m) = BOOLEAN_TEST_RE.fullmatch(t) {
            let v = *self.booleans.get(pystr::strip(m.group_str(1)))?;
            return Some(if neg { !v } else { v });
        }
        if let Some(m) = EQUAL_TEST_RE.fullmatch(t) {
            let v = pystr::strip(m.group_str(1)) == pystr::strip(m.group_str(2));
            return Some(if neg { !v } else { v });
        }
        if let Some(m) = ISUNDEFINED_TEST_RE.fullmatch(t) {
            let v = !self.is_defined(m.group_str(1));
            return Some(if neg { !v } else { v });
        }
        None
    }

    fn is_defined(&self, cs: &str) -> bool {
        self.defined.contains(cs)
            || KERNEL.contains(&cs)
            || self.switches.contains_key(cs)
            || self
                .switches
                .keys()
                .any(|sw| cs.strip_prefix("if") == Some(sw.as_str()))
    }

    fn file_exists(&self, name: &str) -> bool {
        for cand in [name.to_string(), format!("{name}.tex")] {
            if pyos::isfile(&pyos::join2(self.base_dir, &cand)) {
                return true;
            }
        }
        false
    }
}

fn loaded(src: &str, cmds: &str) -> HashSet<String> {
    let mut out: HashSet<String> = HashSet::new();
    let pat = format!(r"\\(?:{cmds})\s*(?:\[[^\]]*\])?\s*\{{([^}}]*)\}}");
    for m in re::compile(&pat, Flags::NONE).find_iter(src) {
        out.extend(
            m.group_str(1)
                .split(',')
                .filter(|p| !pystr::strip(p).is_empty())
                .map(|p| pystr::strip(p).to_string()),
        );
    }
    out
}

fn skip_space(s: &str, mut i: usize) -> usize {
    let b = s.as_bytes();
    while i < b.len() && matches!(b[i], b' ' | b'\t') {
        i += 1;
    }
    i
}

/// Read `count` balanced `{...}` groups starting at `i` (whitespace and
/// newlines between them allowed).
fn groups(s: &str, mut i: usize, count: usize) -> Option<(Vec<&str>, usize)> {
    // byte-wise: every character tested is ASCII, and a UTF-8 continuation
    // byte never equals one, so this matches Python's per-character loop
    let b = s.as_bytes();
    let mut out: Vec<&str> = Vec::new();
    for _ in 0..count {
        while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\n') {
            i += 1;
        }
        if i >= b.len() || b[i] != b'{' {
            return None;
        }
        let mut depth = 0i64;
        let mut closed = false;
        for (k, &c) in b.iter().enumerate().skip(i) {
            if c == b'\\' {
                continue;
            }
            if c == b'{' && (k == 0 || b[k - 1] != b'\\') {
                depth += 1;
            } else if c == b'}' && (k == 0 || b[k - 1] != b'\\') {
                depth -= 1;
                if depth == 0 {
                    out.push(&s[i + 1..k]);
                    i = k + 1;
                    closed = true;
                    break;
                }
            }
        }
        if !closed {
            return None;
        }
    }
    Some((out, i))
}

lazy_re!(IF_TOKEN_RE, concat!(r"\\(", cs!(), ")"));

type ElseSpan = Option<(usize, usize)>;

/// Find this conditional's `\else` (start, end) and `\fi` (start, end).
fn match_fi(s: &str, start: usize, switches: &HashSet<&str>) -> Option<(ElseSpan, usize, usize)> {
    let mut depth = 1;
    let mut else_at: ElseSpan = None;
    // the pattern never matches empty, so searching on from each match's end
    // equals `finditer`
    let mut pos = start;
    while let Some(m) = IF_TOKEN_RE.search_from(s, pos) {
        pos = m.end();
        let name = m.group_str(1);
        if name == "fi" {
            depth -= 1;
            if depth == 0 {
                return Some((else_at, m.start(), m.end()));
            }
        } else if name == "else" {
            if depth == 1 && else_at.is_none() {
                else_at = Some((m.start(), m.end()));
            }
        } else if name.starts_with("if")
            && (PRIMITIVE_IFS.contains(&name) || switches.contains(&name[2..]))
        {
            depth += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    // expected strings are the Python reference's output
    use super::*;

    fn rc(s: &str) -> String {
        resolve_conditionals(s, "/nonexistent-base-dir")
    }

    #[test]
    fn external_definition_queries_remain_complete_source_islands() {
        for query in [
            r"\ifdefined\external TRUE\else FALSE\fi",
            r"\ifcsname external\endcsname TRUE\else FALSE\fi",
            r"\ifdef{\external}{TRUE}{FALSE}",
            r"\ifundef{\external}{TRUE}{FALSE}",
            r"\ifdefmacro{\external}{TRUE}{FALSE}",
            r"\ifcsdef{external}{TRUE}{FALSE}",
            r"\ifcsundef{external}{TRUE}{FALSE}",
            r"\@ifundefined{external}{TRUE}{FALSE}",
            r"\ifthenelse{\isundefined{\external}}{TRUE}{FALSE}",
        ] {
            let source = format!(r"\documentclass{{article}}Before.{query} After.");
            let mut sources = HashMap::new();
            let protected = isolate_definition_queries(&source, &mut sources, true);
            assert_eq!(sources.len(), 1, "{query}");
            assert_eq!(sources.values().next().unwrap(), query);
            assert_eq!(restore_conditional_sources(&protected, &sources), source);
            assert_eq!(rc(&source), source);
        }
    }

    #[test]
    fn external_load_detection_skips_comments_literals_and_escaped_commands() {
        for source in [
            "% \\documentclass{article}\nplain",
            r"\verb|\usepackage{example}|",
            r"\begin{verbatim}\LoadClass{book}\end{verbatim}",
            r"\\usepackage{example}",
        ] {
            assert!(!has_unproven_external_definitions(source), "{source}");
        }
        assert!(has_unproven_external_definitions(
            "% ignored\n\\RequirePackage{example}"
        ));
        let source = r"\ifdefined\external TRUE\else FALSE\fi";
        let mut sources = HashMap::new();
        assert_eq!(
            isolate_definition_queries(source, &mut sources, false),
            source
        );
        assert!(sources.is_empty());
    }

    #[test]
    fn inline_literal_forms_do_not_execute_printed_definition_queries() {
        let query = r"\ifdefined\section TRUE\else FALSE\fi";
        let literals = [
            format!(r"\lstinline|{query}|"),
            format!(r"\lstinline[language=TeX]{{{query}}}"),
            format!(r"\mintinline{{tex}}|{query}|"),
            format!(r"\mintinline[breaklines]{{tex}}{{{query}}}"),
            format!(r"\url{{{query}}}"),
            format!(r"\url|{query}|"),
            format!(r"\path{{{query}}}"),
            format!(r"\path|{query}|"),
            format!(r"\nolinkurl{{{query}}}"),
        ];
        for literal in literals {
            let source = format!(r"\documentclass{{article}}Before.{literal}After.");
            let mut sources = HashMap::new();
            assert_eq!(
                isolate_definition_queries(&source, &mut sources, true),
                source
            );
            assert!(sources.is_empty(), "{literal}");
            assert_eq!(rc(&source), source);
            assert_eq!(
                resolve_in_context(&literal, r"\documentclass{article}", "."),
                literal
            );
            assert_eq!(
                materialize_conditional_sources(&source, &mut sources),
                source
            );
            assert!(sources.is_empty());
        }
    }

    #[test]
    fn a_source_island_moved_into_literal_code_restores_its_printed_source() {
        let query = r"\ifdefined\external TRUE\else FALSE\fi";
        let mut sources = HashMap::new();
        let island = isolate_definition_queries(query, &mut sources, true);
        for (literal, expected) in [
            (format!(r"\verb|{island}|"), format!(r"\verb|{query}|")),
            (
                format!(r"\lstinline|{island}|"),
                format!(r"\lstinline|{query}|"),
            ),
            (
                format!(r"\mintinline{{tex}}{{{island}}}"),
                format!(r"\mintinline{{tex}}{{{query}}}"),
            ),
            (format!(r"\url{{{island}}}"), format!(r"\url{{{query}}}")),
            (format!(r"\path{{{island}}}"), format!(r"\path{{{query}}}")),
        ] {
            let materialized = materialize_conditional_sources(&literal, &mut sources);
            assert_eq!(materialized, expected);
            assert!(!materialized.contains(CONDITIONAL_TOKEN_PREFIX));
            assert!(!materialized.contains(CONDITIONAL_SOURCE_MACRO));
        }
        assert_eq!(sources.len(), 1);
    }

    #[test]
    fn island_boundaries_skip_primitive_operands_and_unless_stays_attached() {
        let query = r"\unless\ifdefined\fi TRUE\ifx\iftrue\fi nested\else other\fi\else FALSE\fi";
        let source = format!("Before.{query} After.");
        let mut sources = HashMap::new();
        let protected = isolate_definition_queries(&source, &mut sources, true);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources.values().next().unwrap(), query);
        assert_eq!(restore_conditional_sources(&protected, &sources), source);
        assert!(protected.ends_with("After."));
    }

    #[test]
    fn island_boundaries_do_not_end_at_fi_inside_a_replacement_body() {
        for definition in [
            r"\def\saved{\fi}",
            r"\newcommand{\saved}{\fi}",
            r"\NewDocumentCommand{\saved}{m}{\fi #1}",
        ] {
            let query = format!(r"\ifdefined\external {definition}TRUE\else FALSE\fi");
            let source = format!("Before.{query} After.");
            let mut sources = HashMap::new();
            let protected = isolate_definition_queries(&source, &mut sources, true);
            assert_eq!(sources.len(), 1);
            assert_eq!(sources.values().next().unwrap(), &query);
            assert!(protected.ends_with("After."));
        }
    }

    #[test]
    fn unused_definition_bodies_are_not_resolved_or_isolated() {
        let definition = r"\newcommand{\unused}{\ifdefined\external TRUE\else FALSE\fi}";
        let source =
            format!(r"\documentclass{{article}}{definition}\iftrue selected\else dropped\fi");
        let mut sources = HashMap::new();
        let protected = isolate_definition_queries(&source, &mut sources, true);
        assert!(sources.is_empty());
        assert_eq!(protected, source);
        assert_eq!(
            rc(&source),
            format!(r"\documentclass{{article}}{definition} selected")
        );
    }

    #[test]
    fn a_definition_fragment_is_isolated_only_after_macro_expansion() {
        let query = r"\ifdefined\ExternalDefinition TRUE_BRANCH\else FALSE_BRANCH\fi";
        let source = r"\documentclass{article}\newcommand{\StartDefinitionQuery}{\ifdefined}\begin{document}Before.\StartDefinitionQuery\ExternalDefinition TRUE_BRANCH\else FALSE_BRANCH\fi After.\end{document}";
        let mut sources = HashMap::new();
        let protected = isolate_definition_queries(source, &mut sources, true);
        assert!(sources.is_empty());
        let preserved = resolve_preserving_definitions(&protected, ".", true);
        let expanded = crate::macros::expand_macros(&preserved, ".");
        let isolated = isolate_definition_queries(&expanded, &mut sources, true);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources.values().next().unwrap(), query);
        assert!(isolated.contains("Before."));
        assert!(isolated.contains(" After."));
    }

    #[test]
    fn opaque_assignments_cannot_choose_a_later_switch_but_literals_resolve() {
        let first = r"\ifdefined\external\selectedtrue TRUE\else\selectedtrue FALSE\fi";
        let later = r"\ifselected YES\else NO\fi";
        let source = format!(
            r"\documentclass{{article}}\newif\ifselected\selectedfalse{first}{later}\iftrue stable\else unstable\fi"
        );
        let mut sources = HashMap::new();
        let protected = isolate_definition_queries(&source, &mut sources, true);
        assert_eq!(sources.len(), 2);
        assert!(sources.values().any(|raw| raw == first));
        assert!(sources.values().any(|raw| raw == later));
        let resolved = resolve_preserving_definitions(&protected, ".", true);
        assert_eq!(
            restore_conditional_sources(&resolved, &sources),
            format!(r"\documentclass{{article}}{first}{later} stable")
        );
    }

    #[test]
    fn repeated_isolation_and_materialization_do_not_trust_user_marker_ids() {
        let first_query = r"\ifdefined\first A\else B\fi";
        let second_query = r"\ifcsname second\endcsname C\else D\fi";
        let mut sources = HashMap::new();
        let first = isolate_definition_queries(first_query, &mut sources, true);
        let first_id = sources.keys().next().unwrap().clone();
        let second =
            isolate_definition_queries(&format!("{first}{second_query}"), &mut sources, true);
        assert_eq!(sources.len(), 2);
        let forged = format!(r"\{CONDITIONAL_SOURCE_MACRO}{{{first_id}}}");
        let materialized =
            materialize_conditional_sources(&format!("{second}{forged}"), &mut sources);
        assert_eq!(sources.len(), 3);
        assert!(sources.values().any(|raw| raw == &forged));
        assert!(sources.values().any(|raw| raw == first_query));
        assert!(sources.values().any(|raw| raw == second_query));
        assert!(!materialized.contains(CONDITIONAL_TOKEN_PREFIX));
        assert_eq!(materialized.matches(CONDITIONAL_SOURCE_MACRO).count(), 3);
    }

    #[test]
    fn newif_switch_follows_assignments() {
        assert_eq!(
            rc(r"\newif\ifdraft \ifdraft A\else B\fi \drafttrue \ifdraft C\else D\fi"),
            r"  B  C"
        );
        assert_eq!(
            rc("\\newif\\ifdraft\n\\drafttrue\n\\ifdraft\nA\n\\else\nB\n\\fi\n"),
            "\n\n\nA\n\n"
        );
        assert_eq!(rc(r"\drafttrue\newif\ifdraft\ifdraft A\else B\fi"), r" A");
    }

    #[test]
    fn iftrue_iffalse_and_nesting() {
        assert_eq!(rc(r"\iftrue A\else B\fi"), r" A");
        assert_eq!(rc(r"\iffalse A\else B\fi"), r" B");
        assert_eq!(rc(r"x \iffalse dropped \section{y} \fi z"), r"x  z");
        assert_eq!(rc(r"\iffalse $a \iff b$ \fi kept"), r" kept");
        assert_eq!(
            rc(r"\newif\ifa\atrue \ifa X \iffalse no \else yes \fi Y\else Z\fi"),
            r" X  yes  Y"
        );
        assert_eq!(rc(r"\iffalse a\else b\else c\fi"), r" b\else c");
    }

    #[test]
    fn undecidable_tests_keep_the_block() {
        assert_eq!(
            rc(r"\ifnum\value{page}>1 A \iftrue B\fi \else C\fi"),
            r"\ifnum\value{page}>1 A  B \else C\fi"
        );
        assert_eq!(rc(r"\ifx\a\b A\else B\fi"), r"\ifx\a\b A\else B\fi");
        assert_eq!(rc(r"\ifxetex A\else B\fi"), r"\ifxetex A\else B\fi");
        assert_eq!(rc(r"\iffalse \ifnum1=1 x\else y\fi\else z\fi"), r" z");
    }

    #[test]
    fn ifdefined_and_ifcsname() {
        assert_eq!(
            rc(r"\newcommand{\foo}{x}\ifdefined\foo A\else B\fi \ifdefined\nope C\else D\fi"),
            r"\newcommand{\foo}{x} A  D"
        );
        assert_eq!(rc(r"\ifcsname section\endcsname S\else T\fi"), r" S");
        assert_eq!(
            rc(r"\documentclass{book}\ifdefined\chapter A\else B\fi"),
            r"\documentclass{book}\ifdefined\chapter A\else B\fi"
        );
    }

    #[test]
    fn ifthenelse() {
        assert_eq!(
            rc(
                r"\newboolean{long}\setboolean{long}{true}\ifthenelse{\boolean{long}}{L}{S} \ifthenelse{\not\boolean{long}}{N}{Y} \ifthenelse{\equal{a}{a}}{E}{F}"
            ),
            r"L Y E"
        );
        assert_eq!(rc(r"\ifthenelse{\isundefined{\foo}}{U}{D}"), r"U");
        assert_eq!(
            rc(r"\ifthenelse{\boolean{zz}}{A}{B}"),
            r"\ifthenelse{\boolean{zz}}{A}{B}"
        );
    }

    #[test]
    fn etoolbox() {
        assert_eq!(
            rc(
                r"\newtoggle{ans}\toggletrue{ans}\iftoggle{ans}{T}{F} \nottoggle{ans}{N}{Y} \newbool{b}\ifbool{b}{B}{C} \ifdef{\section}{D}{E} \ifundef{\zzz}{U}{V}"
            ),
            r"T Y C D U"
        );
        assert_eq!(rc("\\newtoggle{t}\\iftoggle{t} {A}\n{B} tail"), r"B tail");
        assert_eq!(rc(r"\newtoggle{t}\iftoggle{t}{A\{}{B}after"), r"Bafter");
    }

    #[test]
    fn packages_and_classes() {
        assert_eq!(
            rc(
                r"\usepackage{a, b ,c}\@ifpackageloaded{b}{Y}{N}\IfPackageLoadedTF{c}{Y}{N}\@ifpackageloaded{d}{Y}{N}"
            ),
            r"\usepackage{a, b ,c}YYN"
        );
        assert_eq!(
            rc(r"\documentclass{amsbook}\@ifclassloaded{amsbook}{Y}{N}\@ifundefined{zz}{A}{B}"),
            r"\documentclass{amsbook}Y\@ifundefined{zz}{A}{B}"
        );
    }

    #[test]
    fn kept_text_is_not_glued_to_a_control_word() {
        assert_eq!(rc(r"\foo\iftrue bar\fi"), r"\foo bar");
        assert_eq!(rc(r"\foo\iftrue 日本\fi"), r"\foo 日本");
        assert_eq!(rc(r"\x\iftrue ébar\fi"), r"\x ébar");
        assert_eq!(rc(r"\textbf{}\iftrue X\fi"), r"\textbf{} X");
    }

    #[test]
    fn verbatim_is_untouched() {
        assert_eq!(
            rc("\\begin{verbatim}\n\\iftrue A\\else B\\fi\n\\end{verbatim} \\verb|\\iffalse| C"),
            "\\begin{verbatim}\n\\iftrue A\\else B\\fi\n\\end{verbatim} \\verb|\\iffalse| C"
        );
        assert_eq!(
            rc(r"\begin{comment}\iftrue\end{comment}\iffalse A\fi B"),
            r"\begin{comment}\iftrue\end{comment} B"
        );
    }

    #[test]
    fn non_ascii_and_unbalanced() {
        assert_eq!(rc(r"é \iftrue ü\else 日本\fi 中文"), r"é  ü 中文");
        assert_eq!(rc(r""), r"");
        assert_eq!(rc(r"\iftrue never closed"), r"\iftrue never closed");
        assert_eq!(
            rc(r"\ifthenelse{\boolean{x}}{A}"),
            r"\ifthenelse{\boolean{x}}{A}"
        );
        assert_eq!(rc(r"\fi\iftrue x\fi"), r"\fi x");
    }

    #[test]
    fn file_tests_look_in_base_dir() {
        let dir = std::env::temp_dir().join(format!("t2w-cond-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::create_dir_all(dir.join("adir.tex")).unwrap(); // a directory
        for f in ["here.tex", "sub/x.tex", "é.tex"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let src = concat!(
            r"\IfFileExists{here}{F}{G} \IfFileExists{gone.tex}{H}{I} \IfFileExists{sub/x}{J}{K}",
            r" \IfFileExists{adir}{L}{M} \InputIfFileExists{é}{N}{O}"
        );
        let out = resolve_conditionals(src, dir.to_str().unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(out, "F I J M N");
    }
}
