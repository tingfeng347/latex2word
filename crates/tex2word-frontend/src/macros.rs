//! Expansion of user-defined `\newcommand`/`\def`/`\NewDocumentCommand`
//! (port of `frontend/macros.py`).
//!
//! This is a deliberately bounded expander -- *not* a TeX engine. It handles
//! the common forms: fixed arity with `#1..#9` parameters and one optional
//! argument (`\newcommand`/`\def`), plus the xparse argspec grammar
//! (`\NewDocumentCommand` with `s`/`m`/`o`/`O{}`/`r`/`d` arguments and the
//! `\IfValueTF`/`\IfNoValueTF`/`\IfBooleanTF` conditionals). Arbitrary
//! macro/catcode trickery remains out of scope.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use tex2word_ir::pyos::{self, Errors};
use tex2word_ir::pystr;
use tex2word_ir::re::{self, Flags, Regex};

use crate::preprocess::{rewrite_mathoperators, strip_comments};

macro_rules! lazy_re {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pat));
    };
    ($name:ident, $pat:expr, $flags:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::with_flags($pat, $flags));
    };
}

lazy_re!(
    NEWCOMMAND_RE,
    concat!(
        r"\\(?P<kind>newcommand|renewcommand|providecommand|DeclareRobustCommand",
        r"|DeclareTextFontCommand)\s*\*?\s*",
        r"\{?\\(?P<name>[A-Za-z@]+)\}?",
        r"(?:\[(?P<nargs>\d+)\])?",
        r"(?:\[(?P<default>[^\]]*)\])?"
    )
);
// \def\x{..}, \def\x#1#2{..} and delimited \def\x(#1,#2){..} (also \gdef/\edef/\xdef)
lazy_re!(
    DEF_RE,
    r"\\[gex]?def\s*\\(?P<name>[A-Za-z@]+)(?P<params>[^{}\n\\]*?)\{"
);
// \let\a\b, \let\a=\b
lazy_re!(
    LET_RE,
    r"\\let\s*\\(?P<name>[A-Za-z@]+)\s*=?\s*(?P<target>\\[A-Za-z@]+|\\.|[^\s\\])"
);
// Length/savebox names remain control tokens: an unbraced target must survive
// in commands such as setlength, otherwise its value becomes the first arg
// and the walker consumes the following table as the missing second arg.
lazy_re!(
    NEWLENGTH_RE,
    r"\\(?:newlength|newsavebox)\s*\{?\s*\\(?P<name>[A-Za-z@]+)\s*\}?"
);
lazy_re!(PLAIN_PARAMS_RE, r"\s*(?:#\d\s*)*");
lazy_re!(PARAM_SPLIT_RE, r"(#\d)");
/// a reference to a command the expander must not expand again (see `\let`)
const NOEXPAND: &str = "\\\x01";
// xparse: \NewDocumentCommand{\name}{argspec}{body}
lazy_re!(
    XPARSE_RE,
    r"\\(?:New|Renew|Provide|Declare)DocumentCommand\s*\{?\s*\\(?P<name>[A-Za-z]+)\}?\s*"
);

// sentinels for xparse argument conditionals (chosen not to appear in source)
const NOVALUE: &str = "\x00NoValue\x00";
const BOOL_T: &str = "\x00BoolTrue\x00";
const BOOL_F: &str = "\x00BoolFalse\x00";

/// One xparse argument: its kind (`s`, `m`, `o`, `O`) and default.
pub type ArgSpec = (char, Option<String>);

/// A user macro definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Macro {
    pub name: String,
    pub nargs: i64,
    pub default: Option<String>,
    pub body: String,
    /// xparse argument spec; `None` for `\newcommand`/`\def`.
    pub argspec: Option<Vec<ArgSpec>>,
    /// delimited `\def` parameter text, tokenised: `["(", "#1", ",", "#2", ")"]`
    pub pattern: Option<Vec<String>>,
}

impl Macro {
    fn simple(name: &str, nargs: i64, default: Option<String>, body: &str) -> Macro {
        Macro {
            name: name.to_string(),
            nargs,
            default,
            body: body.to_string(),
            argspec: None,
            pattern: None,
        }
    }
}

/// A macro table (name -> definition).
pub type Macros = HashMap<String, Macro>;

fn char_at(s: &str, i: usize) -> Option<char> {
    s.get(i..).and_then(|t| t.chars().next())
}

fn skip_blanks(text: &str, mut i: usize) -> usize {
    let b = text.as_bytes();
    while i < b.len() && matches!(b[i], b' ' | b'\n' | b'\t') {
        i += 1;
    }
    i
}

/// Read a `{...}` group starting at `text[start] == '{'` (a backslash escapes
/// the next character); return the body and the index after the group.
pub fn read_balanced(text: &str, start: usize) -> (&str, usize) {
    debug_assert_eq!(text.as_bytes()[start], b'{');
    // Byte scanning is equivalent to Python's code-point scan here: after a
    // backslash skips one byte of a multi-byte character, the remaining
    // continuation bytes never match `{`, `}` or `\`.
    let b = text.as_bytes();
    let mut depth = 0i64;
    let mut i = start;
    while i < b.len() {
        match b[i] {
            b'\\' => {
                i += 2;
                continue;
            }
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return (&text[start + 1..i], i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    (&text[start + 1..], text.len())
}

/// Find macro definitions, returning the table and the source with the
/// definitions removed.
pub fn collect_macros(source: &str) -> (Macros, String) {
    collect_macros_known(source, &HashSet::new())
}

/// [`collect_macros`]; `known` holds commands the converter handles itself:
/// `\providecommand` leaves those alone (it only defines a command that does
/// not exist yet).
pub fn collect_macros_known(source: &str, known: &HashSet<String>) -> (Macros, String) {
    collect_macros_in_context(source, known, &Macros::new())
}

fn collect_macros_in_context(
    source: &str,
    known: &HashSet<String>,
    inherited: &Macros,
) -> (Macros, String) {
    let mut macros = inherited.clone();
    let mut out = String::with_capacity(source.len());
    let n = source.len();
    let mut i = 0;
    while i < n {
        if source[i..].starts_with("\\let") {
            if let Some(lt) = LET_RE.match_at(source, i) {
                let name = lt.name("name").unwrap().to_string();
                let target = lt.name("target").unwrap();
                let tname = &target[1.min(target.len())..];
                let mac = if let Some(src) = macros.get(tname) {
                    // snapshot the current definition
                    Macro {
                        name: name.clone(),
                        ..src.clone()
                    }
                } else if target.starts_with('\\') && target.chars().count() > 2 {
                    // the (built-in) command itself, protected from a later
                    // user redefinition of it (\let\oldsection\section ...)
                    Macro::simple(&name, 0, None, &format!("{NOEXPAND}{tname}"))
                } else {
                    Macro::simple(&name, 0, None, target)
                };
                macros.insert(name, mac);
                i = lt.end();
                continue;
            }
        }
        if source[i..].starts_with("\\new") {
            if let Some(nl) = NEWLENGTH_RE.match_at(source, i) {
                let name = nl.name("name").unwrap();
                macros.insert(
                    name.to_string(),
                    Macro::simple(name, 0, None, &format!("{NOEXPAND}{name}")),
                );
                i = nl.end();
                continue;
            }
        }
        if let Some(x) = XPARSE_RE.match_at(source, i) {
            if pystr::lstrip(&source[x.end()..]).starts_with('{') {
                let spec_start = x.end() + source[x.end()..].find('{').unwrap();
                let (argspec_str, pos) = read_balanced(source, spec_start);
                if pos < n && pystr::lstrip(&source[pos..]).starts_with('{') {
                    let body_start = pos + source[pos..].find('{').unwrap();
                    let (body, end) = read_balanced(source, body_start);
                    let name = x.name("name").unwrap().to_string();
                    macros.insert(
                        name.clone(),
                        Macro {
                            argspec: Some(parse_argspec(argspec_str)),
                            ..Macro::simple(&name, 0, None, body)
                        },
                    );
                    i = end;
                    continue;
                }
            }
        }
        let m = NEWCOMMAND_RE.match_at(source, i);
        if let Some(m) = &m {
            if pystr::lstrip(&source[m.end()..]).starts_with('{') {
                let brace_start = m.end() + source[m.end()..].find('{').unwrap();
                let (body, end) = read_balanced(source, brace_start);
                let nargs = m
                    .name("nargs")
                    .map_or(0, |s| pystr::parse_int(s).unwrap_or(0));
                let name = m.name("name").unwrap().to_string();
                let provide = m.name("kind") == Some("providecommand");
                if !(provide && (macros.contains_key(&name) || known.contains(&name))) {
                    macros.insert(
                        name.clone(),
                        Macro::simple(&name, nargs, m.name("default").map(str::to_string), body),
                    );
                }
                i = end;
                continue;
            }
            if m.name("nargs").is_none() {
                // Unbraced single-token body: `\newcommand\BE\textbf` (a common
                // preamble idiom -- \CAL\mathcal, \BB\mathbb, …). The definition
                // is the next single control sequence or character.
                let (body, end) = read_arg(source, m.end());
                if !body.is_empty() {
                    let name = m.name("name").unwrap().to_string();
                    macros.insert(name.clone(), Macro::simple(&name, 0, None, body));
                    i = end;
                    continue;
                }
            }
        }
        if let Some(d) = DEF_RE.match_at(source, i) {
            let brace_start = d.end() - 1;
            let (body, end) = read_balanced(source, brace_start);
            let params = d.name("params").unwrap_or("");
            let nargs = re::findall(r"#\d", params).len() as i64;
            let mut pattern = None;
            if !pystr::strip(params).is_empty() && PLAIN_PARAMS_RE.fullmatch(params).is_none() {
                // delimited parameters: \def\pt(#1,#2){...}
                pattern = Some(
                    PARAM_SPLIT_RE
                        .split(params, 0)
                        .into_iter()
                        .flatten()
                        .filter(|t| !t.is_empty())
                        .map(str::to_string)
                        .collect(),
                );
            }
            let name = d.name("name").unwrap().to_string();
            macros.insert(
                name.clone(),
                Macro {
                    pattern,
                    ..Macro::simple(&name, nargs, None, body)
                },
            );
            i = end;
            continue;
        }
        let c = char_at(source, i).unwrap();
        out.push(c);
        i += c.len_utf8();
    }
    (macros, out)
}

/// Parse an xparse argument specification into `[(kind, default)]`.
pub fn parse_argspec(spec: &str) -> Vec<ArgSpec> {
    let mut out = Vec::new();
    let n = spec.len();
    let mut i = 0;
    while i < n {
        let c = char_at(spec, i).unwrap();
        let next_is_brace = spec.as_bytes().get(i + c.len_utf8()) == Some(&b'{');
        match c {
            // spaces, long (+), required-token (!): no extra arg
            ' ' | '+' | '!' => i += 1,
            // >{processor} -- ignore the processor group
            '>' => {
                if next_is_brace {
                    i = read_balanced(spec, i + 1).1;
                } else {
                    i += 1;
                }
            }
            's' | 'm' | 'o' | 'g' => {
                out.push((c, None));
                i += 1;
            }
            // O{default}
            'O' | 'G' => {
                if next_is_brace {
                    let (default, j) = read_balanced(spec, i + 1);
                    out.push((c, Some(default.to_string())));
                    i = j;
                } else {
                    out.push((if c == 'G' { 'g' } else { 'o' }, None));
                    i += 1;
                }
            }
            // required delimited r<d1><d2> -> treat as mandatory
            'r' | 'R' => {
                out.push(('m', None));
                i = advance_chars(spec, i, 3);
            }
            // optional delimited d<d1><d2> -> treat as optional
            'd' | 'D' => {
                out.push(('o', None));
                i = advance_chars(spec, i, 3);
            }
            _ => i += c.len_utf8(),
        }
    }
    out
}

/// `i + k` in code points (clamped past the end like a Python index).
fn advance_chars(s: &str, i: usize, k: usize) -> usize {
    match s[i..].char_indices().nth(k) {
        Some((off, _)) => i + off,
        None => s.len(),
    }
}

fn read_xparse_args(argspec: &[ArgSpec], text: &str, mut i: usize) -> (Vec<String>, usize) {
    let mut values = Vec::with_capacity(argspec.len());
    for (kind, default) in argspec {
        i = skip_blanks(text, i);
        match kind {
            's' => {
                if text.as_bytes().get(i) == Some(&b'*') {
                    values.push(BOOL_T.to_string());
                    i += 1;
                } else {
                    values.push(BOOL_F.to_string());
                }
            }
            'o' => {
                let (opt, j) = read_optional(text, i);
                i = j;
                values.push(opt.unwrap_or(NOVALUE).to_string());
            }
            'O' => {
                let (opt, j) = read_optional(text, i);
                i = j;
                values.push(opt.unwrap_or(default.as_deref().unwrap_or("")).to_string());
            }
            'g' | 'G' => {
                if text.as_bytes().get(i) == Some(&b'{') {
                    let (arg, j) = read_balanced(text, i);
                    i = j;
                    values.push(arg.to_string());
                } else {
                    values.push(default.as_deref().unwrap_or(NOVALUE).to_string());
                }
            }
            // 'm' (mandatory)
            _ => {
                let (arg, j) = read_arg(text, i);
                i = j;
                values.push(arg.to_string());
            }
        }
    }
    (values, i)
}

/// The xparse conditionals: number of branch groups, and the branch chosen
/// for a condition value (`-1` = none).
fn cond(name: &str) -> (usize, fn(&str) -> i64) {
    match name {
        "IfValueTF" => (2, |v| if v != NOVALUE { 0 } else { 1 }),
        "IfValueT" => (1, |v| if v != NOVALUE { 0 } else { -1 }),
        "IfValueF" => (1, |v| if v == NOVALUE { 0 } else { -1 }),
        "IfNoValueTF" => (2, |v| if v == NOVALUE { 0 } else { 1 }),
        "IfNoValueT" => (1, |v| if v == NOVALUE { 0 } else { -1 }),
        "IfNoValueF" => (1, |v| if v != NOVALUE { 0 } else { -1 }),
        "IfBooleanTF" => (2, |v| if v == BOOL_T { 0 } else { 1 }),
        "IfBooleanT" => (1, |v| if v == BOOL_T { 0 } else { -1 }),
        "IfBooleanF" => (1, |v| if v != BOOL_T { 0 } else { -1 }),
        _ => unreachable!("{name}"),
    }
}

lazy_re!(
    COND_RE,
    concat!(
        r"\\(IfValueTF|IfValueT|IfValueF|IfNoValueTF|IfNoValueT|IfNoValueF",
        r"|IfBooleanTF|IfBooleanT|IfBooleanF)(?![A-Za-z])"
    )
);

// The xstring package is commonly used by local author macros. These tests
// have fixed, brace-delimited inputs, so their selected branch can be decided
// after the containing macro's arguments have been substituted.
lazy_re!(
    XSTRING_COND_RE,
    r"\\(IfStrEq|IfInteger|IfEqCase|IfSubStr)(?![A-Za-z])"
);

lazy_re!(IFX_RE, r"\\ifx(?![A-Za-z@])");

/// Read the small token subset needed by the bounded ifx-empty idiom.
fn read_conditional_token(text: &str, start: usize) -> (&str, usize) {
    let i = skip_blanks(text, start);
    if text.as_bytes().get(i) == Some(&b'#')
        && text.as_bytes().get(i + 1).is_some_and(u8::is_ascii_digit)
    {
        return (&text[i..i + 2], i + 2);
    }
    read_arg(text, i)
}

/// Find a control word such as else or fi from start, ignoring groups.
fn find_control_word(text: &str, start: usize, name: &str) -> Option<(usize, usize)> {
    let mut i = start;
    while i < text.len() {
        if text.as_bytes()[i] == b'{' {
            i = read_balanced(text, i).1;
        } else if text.as_bytes()[i] == b'\\' {
            let token_start = i;
            i += 1;
            while let Some(ch) = char_at(text, i) {
                if !pystr::is_alpha(ch) && ch != '@' {
                    break;
                }
                i += ch.len_utf8();
            }
            if &text[token_start + 1..i] == name {
                return Some((token_start, i));
            }
            if token_start + 1 == i {
                i += char_at(text, i).map_or(0, char::len_utf8);
            }
        } else {
            i += char_at(text, i).map_or(1, char::len_utf8);
        }
    }
    None
}

/// Match a conditional primitive prefix after argument substitution.
fn find_control_primitive(text: &str, start: usize, name: &str) -> Option<(usize, usize)> {
    let mut i = start;
    while i < text.len() {
        if text.as_bytes()[i] == b'{' {
            i = read_balanced(text, i).1;
        } else if text.as_bytes()[i] == b'\\' {
            let token_start = i;
            i += 1;
            while let Some(ch) = char_at(text, i) {
                if !pystr::is_alpha(ch) && ch != '@' {
                    break;
                }
                i += ch.len_utf8();
            }
            if text[token_start + 1..i].starts_with(name) {
                return Some((token_start, token_start + 1 + name.len()));
            }
            if token_start + 1 == i {
                i += char_at(text, i).map_or(0, char::len_utf8);
            }
        } else {
            i += char_at(text, i).map_or(1, char::len_utf8);
        }
    }
    None
}

/// Strip only the statically decidable ifx-empty parameter form.
fn strip_supported_ifx(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    while let Some(m) = IFX_RE.search_from(text, cursor) {
        out.push_str(&text[cursor..m.start()]);
        let (left, after_left) = read_conditional_token(text, m.end());
        let (right, after_right) = read_conditional_token(text, after_left);
        if left != r"\empty"
            || right.len() != 2
            || right.as_bytes().first() != Some(&b'#')
            || !right.as_bytes()[1].is_ascii_digit()
        {
            return None;
        }
        let (_else_start, else_end) = find_control_word(text, after_right, "else")?;
        let (fi_start, fi_end) = find_control_word(text, else_end, "fi")?;
        let body = &text[m.end()..fi_start];
        if IFX_RE.is_match(body) || re::Regex::new(r"\\if[A-Za-z@]*").is_match(body) {
            return None;
        }
        cursor = fi_end;
    }
    out.push_str(&text[cursor..]);
    Some(out)
}

/// Resolve the supported ifx-empty branch after argument substitution.
fn resolve_ifx_conditionals(text: &str) -> String {
    let mut text = text.to_string();
    for _ in 0..=40 {
        let Some(m) = IFX_RE.search(&text) else { break };
        let (left, after_left) = read_conditional_token(&text, m.end());
        let (right, after_right) = read_conditional_token(&text, after_left);
        let Some((else_start, else_end)) = find_control_primitive(&text, after_right, "else")
        else {
            break;
        };
        let Some((fi_start, fi_end)) = find_control_primitive(&text, else_end, "fi") else {
            break;
        };
        let yes = text[after_right..else_start].trim();
        let no = text[else_end..fi_start].trim();
        let chosen = if left == right { yes } else { no };
        text = format!("{}{}{}", &text[..m.start()], chosen, &text[fi_end..]);
    }
    text
}

/// Resolve the xparse `\IfValueTF` / `\IfBooleanTF` family in `text`.
fn conditional_group(text: &str, start: usize) -> Option<(&str, usize)> {
    let start = skip_blanks(text, start);
    if text.as_bytes().get(start) != Some(&b'{') {
        return None;
    }
    let (body, end) = read_balanced(text, start);
    // read_balanced deliberately tolerates EOF elsewhere in the parser; a
    // conditional must have every delimiter before it may consume branches.
    (end == start + body.len() + 2).then_some((body, end))
}

fn conditional_groups(text: &str, start: usize, count: usize) -> Option<(Vec<&str>, usize)> {
    let mut groups = Vec::new();
    let mut cursor = start;
    for _ in 0..count {
        let (body, end) = conditional_group(text, cursor)?;
        groups.push(body);
        cursor = end;
    }
    Some((groups, cursor))
}

fn resolve_conditionals(text: &str) -> String {
    resolve_conditional_family(text, true)
}

fn resolve_conditional_family(text: &str, xparse: bool) -> String {
    let mut text = text.to_string();
    'resolve: for _ in 0..=40 {
        if let Some(m) = xparse.then(|| COND_RE.search(&text)).flatten() {
            let (nbranches, predicate) = cond(m.group_str(1));
            let Some((arguments, i)) = conditional_groups(&text, m.end(), nbranches + 1) else {
                break;
            };
            let cond_value = arguments[0];
            let branches = &arguments[1..];
            let choice = predicate(cond_value);
            let chosen = if choice >= 0 && (choice as usize) < branches.len() {
                branches[choice as usize]
            } else {
                ""
            };
            text = format!("{}{}{}", &text[..m.start()], chosen, &text[i..]);
            continue;
        }
        let Some(m) = XSTRING_COND_RE.search(&text) else {
            break;
        };
        let command = m.group_str(1);
        let count = match command {
            "IfSubStr" | "IfStrEq" => 4,
            "IfInteger" => 3,
            _ => 2,
        };
        let Some((arguments, mut i)) = conditional_groups(&text, m.end(), count) else {
            break;
        };
        let value = arguments[0];
        let test_arguments = if matches!(command, "IfStrEq" | "IfSubStr") {
            &arguments[..2]
        } else {
            &arguments[..1]
        };
        if test_arguments
            .iter()
            .any(|value| value.contains(['\\', '#']))
        {
            break;
        }
        let chosen = match command {
            "IfSubStr" => {
                let (needle, yes, no) = (arguments[1], arguments[2], arguments[3]);
                if value.contains(needle) {
                    yes
                } else {
                    no
                }
            }
            "IfStrEq" => {
                let (other, yes, no) = (arguments[1], arguments[2], arguments[3]);
                if value == other {
                    yes
                } else {
                    no
                }
            }
            "IfInteger" => {
                let (yes, no) = (arguments[1], arguments[2]);
                let candidate = pystr::strip(value);
                let digits = candidate.strip_prefix(['+', '-']).unwrap_or(candidate);
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                    yes
                } else {
                    no
                }
            }
            "IfEqCase" => {
                let cases = arguments[1];
                let mut cursor = 0;
                let mut result = "";
                let mut matched = false;
                loop {
                    cursor = skip_blanks(cases, cursor);
                    if cursor >= cases.len() {
                        break;
                    }
                    let Some((case_value, next)) = conditional_group(cases, cursor) else {
                        break 'resolve;
                    };
                    if case_value.contains(['\\', '#']) {
                        break 'resolve;
                    }
                    let Some((case_result, next)) = conditional_group(cases, next) else {
                        break 'resolve;
                    };
                    if !matched && value == case_value {
                        result = case_result;
                        matched = true;
                    }
                    cursor = next;
                }
                let (default, next) = read_optional(&text, skip_blanks(&text, i));
                if let Some(default) = default {
                    i = next;
                    if matched {
                        result
                    } else {
                        default
                    }
                } else {
                    result
                }
            }
            _ => unreachable!(),
        };
        text = format!("{}{}{}", &text[..m.start()], chosen, &text[i..]);
    }
    resolve_ifx_conditionals(&text)
}

/// Read one macro argument: a `{...}` group, a control word, or one char.
pub fn read_arg(text: &str, i: usize) -> (&str, usize) {
    let i = skip_blanks(text, i);
    match char_at(text, i) {
        Some('{') => read_balanced(text, i),
        Some('\\') => {
            let mut j = i + 1;
            while let Some(c) = char_at(text, j) {
                if !pystr::is_alpha(c) {
                    break;
                }
                j += c.len_utf8();
            }
            (&text[i..j], j)
        }
        Some(c) => (&text[i..i + c.len_utf8()], i + c.len_utf8()),
        None => ("", i),
    }
}

/// Read a `[...]` optional argument (nested brackets balance) at `i`.
pub fn read_optional(text: &str, i: usize) -> (Option<&str>, usize) {
    let b = text.as_bytes();
    if b.get(i) == Some(&b'[') {
        let mut depth = 0i64;
        for j in i..b.len() {
            if b[j] == b'[' {
                depth += 1;
            } else if b[j] == b']' {
                depth -= 1;
                if depth == 0 {
                    return (Some(&text[i + 1..j]), j + 1);
                }
            }
        }
    }
    (None, i)
}

lazy_re!(
    LITERAL_REGION_RE,
    concat!(
        r"\\begin\s*\{(?P<env>verbatim\*?|Verbatim\*?|lstlisting|minted|BVerbatim|LVerbatim)\}",
        r"|\\(?P<inline>verb\*?|Verb)(?![A-Za-z@])",
        r"|\\(?P<string>string)(?![A-Za-z@])"
    )
);

/// Literal code is not a stream of TeX commands. Hide it from definition
/// collection and recursive expansion, then restore its exact source bytes.
pub(crate) fn protect_literal_regions(source: &str) -> (String, Vec<(String, String)>) {
    let mut prefix = "\u{e000}tex2word-literal:".to_string();
    while source.contains(&prefix) {
        prefix.push('x');
    }
    let mut saved = Vec::new();
    let mut out = String::with_capacity(source.len());
    let mut pos = 0;
    let mut scan = 0;
    while let Some(m) = LITERAL_REGION_RE.search_from(source, scan) {
        // A backslash escaped by another backslash does not start a command.
        let slashes = source[..m.start()]
            .bytes()
            .rev()
            .take_while(|b| *b == b'\\')
            .count();
        if slashes % 2 != 0 {
            scan = m.end();
            continue;
        }
        let end = if let Some(env) = m.name("env").filter(|s| !s.is_empty()) {
            let closing = format!("\\end{{{env}}}");
            source[m.end()..]
                .find(&closing)
                .map(|i| m.end() + i + closing.len())
        } else if m.name("string").is_some_and(|name| !name.is_empty()) {
            let operand = source[m.end()..].trim_start();
            static_control(source, source.len() - operand.len()).map(|(_, end)| end)
        } else {
            source[m.end()..].chars().next().and_then(|delimiter| {
                if delimiter.is_whitespace() || delimiter.is_alphabetic() {
                    return None;
                }
                let start = m.end() + delimiter.len_utf8();
                let rest = &source[start..];
                let close = rest.find(delimiter)?;
                if rest[..close].contains('\n') {
                    return None;
                }
                Some(start + close + delimiter.len_utf8())
            })
        };
        let Some(end) = end else {
            scan = m.end();
            continue;
        };
        out.push_str(&source[pos..m.start()]);
        let marker = format!("{prefix}{}\u{e001}", saved.len());
        out.push_str(&marker);
        saved.push((marker, source[m.start()..end].to_string()));
        pos = end;
        scan = end;
    }
    out.push_str(&source[pos..]);
    (out, saved)
}

pub(crate) fn restore_literal_regions(mut source: String, saved: &[(String, String)]) -> String {
    for (marker, literal) in saved {
        source = source.replace(marker, literal);
    }
    source
}

/// Expand known macros in `source` (bounded recursion).
pub fn expand(source: &str, macros: &Macros) -> String {
    let (source, saved) = protect_literal_regions(source);
    restore_literal_regions(expand_unprotected(&source, macros), &saved)
}

fn expand_unprotected(source: &str, macros: &Macros) -> String {
    if macros.is_empty() {
        return source.to_string();
    }
    // longest names first so e.g. \EE wins over \E at the same position
    let mut keys: Vec<&str> = macros.keys().map(String::as_str).collect();
    keys.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
    let alternation: Vec<String> = keys.iter().map(|k| re::escape(k)).collect();
    let pattern = Regex::new(&format!(r"\\({})(?![A-Za-z@])", alternation.join("|")));

    let original = source;
    let mut budget = ExpansionBudget::new(source.len());
    let mut source = source.to_string();
    for _depth in 0..=32 {
        let mut out = Pieces::default();
        let n = source.len();
        if budget.spend(n).is_none() {
            return original.to_string();
        }
        let mut i = 0;
        let mut changed = false;
        while i < n {
            let Some(m) = pattern.search_from(&source, i) else {
                if budget.push(&mut out, &source[i..]).is_none() {
                    return original.to_string();
                }
                break;
            };
            if budget.push(&mut out, &source[i..m.start()]).is_none() {
                return original.to_string();
            }
            let mac = &macros[m.group_str(1)];
            let mut j = m.end();
            if let Some(pat) = &mac.pattern {
                let Some((args, k)) = match_pattern(&source, j, pat) else {
                    // the delimiters don't match: leave it alone
                    if budget.push(&mut out, m.as_str()).is_none() {
                        return original.to_string();
                    }
                    i = j;
                    continue;
                };
                j = k;
                let Some(mut body) = budget.substitute(&mac.body, &args) else {
                    return original.to_string();
                };
                if has_static_program(&body) {
                    let Some(evaluated) = evaluate_static_program(&body) else {
                        if budget.push(&mut out, &source[m.start()..j]).is_none() {
                            return original.to_string();
                        }
                        i = j;
                        continue;
                    };
                    body = evaluated;
                }
                let next = source[j..].chars().next();
                if budget.push_joined(&mut out, &body, next).is_none() {
                    return original.to_string();
                }
                i = j;
                changed = true;
                continue;
            }
            let mut body = if let Some(argspec) = &mac.argspec {
                let (args, k) = read_xparse_args(argspec, &source, j);
                j = k;
                let Some(body) = budget.substitute(&mac.body, &args) else {
                    return original.to_string();
                };
                resolve_conditionals(&body)
            } else {
                let mut args: Vec<String> = Vec::new();
                if mac.nargs != 0 {
                    let remaining = if let Some(default) = &mac.default {
                        let (opt, k) = read_optional(&source, j);
                        j = k;
                        args.push(opt.unwrap_or(default).to_string());
                        mac.nargs - 1
                    } else {
                        mac.nargs
                    };
                    for _ in 0..remaining.max(0) {
                        let (arg, k) = read_arg(&source, j);
                        j = k;
                        args.push(arg.to_string());
                    }
                }
                let Some(body) = budget.substitute(&mac.body, &args) else {
                    return original.to_string();
                };
                resolve_conditional_family(&body, false)
            };
            if has_static_program(&body) {
                let Some(evaluated) = evaluate_static_program(&body) else {
                    if budget.push(&mut out, &source[m.start()..j]).is_none() {
                        return original.to_string();
                    }
                    i = j;
                    continue;
                };
                body = evaluated;
            }
            let next = source[j..].chars().next();
            if budget.push_joined(&mut out, &body, next).is_none() {
                return original.to_string();
            }
            i = j;
            changed = true;
        }
        if !changed || out.text == source {
            return out.text;
        }
        source = out.text;
    }
    if pattern.is_match(&source) {
        original.to_string()
    } else {
        source
    }
}

/// Bound growth before allocating replacement strings. A malformed recursive
/// macro can otherwise duplicate itself billions of times within 33 passes.
/// Exhaustion returns the original input in expand(), so its caller can keep
/// the unsupported macro visible and report it instead of losing its content.
struct ExpansionBudget {
    max_output: usize,
    remaining_work: usize,
}

impl ExpansionBudget {
    fn new(input_len: usize) -> Self {
        let growth = input_len.saturating_mul(32).clamp(65_536, 1_048_576);
        Self {
            max_output: input_len.saturating_add(growth),
            remaining_work: input_len
                .saturating_mul(96)
                .saturating_add(growth.saturating_mul(16)),
        }
    }

    fn spend(&mut self, bytes: usize) -> Option<()> {
        self.remaining_work = self.remaining_work.checked_sub(bytes)?;
        Some(())
    }

    fn check_size(&self, bytes: usize) -> Option<()> {
        (bytes <= self.max_output).then_some(())
    }

    fn substitute(&mut self, body: &str, args: &[String]) -> Option<String> {
        self.check_size(body.len())?;
        self.spend(body.len())?;
        let mut body = body.to_string();
        for (idx, arg) in args.iter().enumerate() {
            let parameter = format!("#{}", idx + 1);
            self.spend(body.len())?;
            let count = body.matches(&parameter).count();
            if count == 0 {
                continue;
            }
            let replaced_len = body
                .len()
                .checked_sub(count.checked_mul(parameter.len())?)?
                .checked_add(count.checked_mul(arg.len().checked_add(2)?)?)?;
            self.check_size(replaced_len)?;
            self.spend(replaced_len)?;
            let mut replaced = String::with_capacity(replaced_len);
            let mut previous = 0;
            for (start, _) in body.match_indices(&parameter) {
                replaced.push_str(&body[previous..start]);
                // Macro parameters splice token lists, not source strings:
                // \textbackslash#1 with #1=begin must not become a new
                // \textbackslashbegin control word.
                if arg
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphabetic() || c == '@')
                    && CONTROL_WORD_END_RE.is_match(&replaced)
                {
                    replaced.push(' ');
                }
                replaced.push_str(arg);
                previous = start + parameter.len();
                if body[previous..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphabetic() || c == '@')
                    && CONTROL_WORD_END_RE.is_match(arg)
                {
                    replaced.push(' ');
                }
            }
            replaced.push_str(&body[previous..]);
            body = replaced;
        }
        Some(body)
    }

    fn push(&mut self, out: &mut Pieces, text: &str) -> Option<()> {
        self.check_size(out.text.len().checked_add(text.len())?)?;
        self.spend(text.len())?;
        out.push(text);
        Some(())
    }

    fn push_joined(&mut self, out: &mut Pieces, body: &str, next: Option<char>) -> Option<()> {
        self.check_size(body.len())?;
        self.spend(body.len().checked_add(out.tail().len())?)?;
        self.push(out, &join(out, body, next))
    }
}

/// The expander's output, remembering where its last two pieces start (as
/// Python's list of pieces does, for [`join`]).
#[derive(Default)]
struct Pieces {
    text: String,
    starts: [usize; 2],
}

impl Pieces {
    fn push(&mut self, piece: &str) {
        self.starts = [self.starts[1], self.text.len()];
        self.text.push_str(piece);
    }

    /// `"".join(out[-2:])`.
    fn tail(&self) -> &str {
        &self.text[self.starts[0]..]
    }
}

/// `body` as inserted after `out`: a space separates it from a control word
/// just before it (TeX had already ended that word).
fn join(out: &Pieces, body: &str, next: Option<char>) -> String {
    let first = body.chars().next();
    if first.is_some_and(|c| pystr::is_alpha(c) || c == '@')
        && CONTROL_WORD_END_RE.search(out.tail()).is_some()
    {
        return format!(" {body}");
    }
    // A replacement body can itself end in a control word (most notably
    // xspace). TeX terminates that generated control word before tokenising
    // the following source character; the string expander must preserve the
    // same boundary or xspace becomes xspaceAlgorithm.
    if next.is_some_and(|c| pystr::is_alpha(c) || c == '@')
        && CONTROL_WORD_END_RE.search(body).is_some()
    {
        return format!("{body} ");
    }
    body.to_string()
}

lazy_re!(CONTROL_WORD_END_RE, r"\\[A-Za-z@]+$");

/// Match a delimited `\def` parameter text at `j`; `(args, end)` or `None`.
fn match_pattern(text: &str, j: usize, pattern: &[String]) -> Option<(Vec<String>, usize)> {
    let mut args: Vec<String> = Vec::new();
    let mut i = j;
    let b = text.as_bytes();
    for (idx, tok) in pattern.iter().enumerate() {
        if !tok.starts_with('#') {
            if !text[i..].starts_with(tok.as_str()) {
                return None;
            }
            i += tok.len();
            continue;
        }
        let nxt = pattern.get(idx + 1);
        let Some(nxt) = nxt.filter(|t| !t.starts_with('#')) else {
            // undelimited: one argument
            let (arg, k) = read_arg(text, i);
            args.push(arg.to_string());
            i = k;
            continue;
        };
        let mut depth = 0i64;
        let mut k = i;
        let mut found = false;
        while k < b.len() {
            match b[k] {
                b'\\' => {
                    // skip the backslash and the (whole) character it escapes
                    k += 1 + text[k + 1..].chars().next().map_or(1, char::len_utf8);
                    continue;
                }
                b'{' => depth += 1,
                b'}' => {
                    if depth == 0 {
                        return None;
                    }
                    depth -= 1;
                }
                _ if depth == 0 && text[k..].starts_with(nxt.as_str()) => {
                    found = true;
                    break;
                }
                _ => {}
            }
            k += 1;
            // keep k on a character boundary (multi-byte text between delimiters)
            while k < b.len() && !text.is_char_boundary(k) {
                k += 1;
            }
        }
        if !found {
            return None;
        }
        let mut arg = &text[i..k];
        if arg.starts_with('{') && arg.ends_with('}') && read_balanced(arg, 0).1 == arg.len() {
            arg = &arg[1..arg.len() - 1]; // TeX strips one pair of braces around an argument
        }
        args.push(arg.to_string());
        i = k;
    }
    Some((args, i))
}

// ----------------------------------------------------------------------------
// Local package (.sty) macro loading
// ----------------------------------------------------------------------------
// Real papers split their custom commands into a local style file pulled in
// via `\usepackage{style}`. We read any `<name>.sty` next to the source
// (system packages won't be found and are skipped) and harvest its
// definitions -- including the `\@for ... \do{...}` generator idiom common in
// ML papers (`\cA..\cZ` calligraphic, `\bA..\bZ` blackboard, etc.).

/// A closed group, unlike `read_balanced`'s best-effort truncated fallback.
fn class_group(source: &str, start: usize) -> Option<(&str, usize)> {
    if source.as_bytes().get(start) != Some(&b'{') {
        return None;
    }
    let (body, end) = read_balanced(source, start);
    (end == start + body.len() + 2).then_some((body, end))
}

/// An optional argument is also an unevaluated scope for this scanner.
/// Brackets inside brace groups or control tokens cannot close it early.
fn class_optional(source: &str, start: usize) -> Option<(&str, usize)> {
    if source.as_bytes().get(start) != Some(&b'[') {
        return None;
    }
    let mut depth = 1usize;
    let mut i = start + 1;
    while i < source.len() {
        match char_at(source, i)? {
            '{' => {
                i = class_group(source, i)?.1;
                continue;
            }
            '\\' => {
                i = static_control(source, i)?.1;
                continue;
            }
            '[' => {
                depth = depth.checked_add(1)?;
                if depth > 64 {
                    return None;
                }
            }
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&source[start + 1..i], i + 1));
                }
            }
            '}' => return None,
            _ => {}
        }
        i += char_at(source, i)?.len_utf8();
    }
    None
}

fn class_token_end(source: &str, start: usize) -> Option<usize> {
    let start = skip_blanks(source, start);
    match char_at(source, start)? {
        '\\' => static_control(source, start).map(|(_, end)| end),
        '{' | '}' => None,
        c => Some(start + c.len_utf8()),
    }
}

/// Select the actual preamble declaration, never an example in an argument
/// or macro body. Conditional/dynamic class selection stays unsupported.
fn selected_local_class(source: &str) -> Option<String> {
    let source = strip_comments(source);
    let mut i = 0;
    while i < source.len() {
        if source.as_bytes()[i] == b'{' {
            i = class_group(&source, i)?.1;
            continue;
        }
        if source.as_bytes()[i] == b'[' {
            i = class_optional(&source, i)?.1;
            continue;
        }
        let Some((name, end)) = static_control(&source, i) else {
            i += char_at(&source, i)?.len_utf8();
            continue;
        };
        if let Some(definition) = DEF_RE.match_at(&source, i) {
            i = class_group(&source, definition.end() - 1)?.1;
            continue;
        }
        if name == "documentclass" {
            let options_start = skip_blanks(&source, end);
            let after_options = if source.as_bytes().get(options_start) == Some(&b'[') {
                class_optional(&source, options_start)?.1
            } else {
                options_start
            };
            let (class, _) = class_group(&source, skip_blanks(&source, after_options))?;
            let class = class.trim();
            return (!class.is_empty()
                && class
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-._/".contains(c)))
            .then(|| class.to_string());
        }
        if name == "begin" || name.starts_with("if") {
            return None;
        }
        if name == "newif" {
            i = class_token_end(&source, end)?;
        } else {
            i = end;
        }
    }
    None
}

/// Class files contain executable setup programs. Only explicit robust
/// declarations at unconditional top level enter the pure expander. Groups,
/// hooks and unknown conditionals cannot establish document macro meanings.
fn block_class_definitions(source: &str, blocked: &mut HashSet<String>) {
    // Scan every declaration prefix, including declarations nested inside an
    // installer body. Collecting only the outer macro would hide the names
    // that the installer can redefine later when it executes.
    for pattern in [&*NEWCOMMAND_RE, &*DEF_RE, &*LET_RE, &*XPARSE_RE] {
        for declaration in pattern.find_iter(source) {
            if let Some(name) = declaration.name("name") {
                blocked.insert(name.to_string());
            }
        }
    }
    for declaration in NAMEDEF_RE.find_iter(source) {
        blocked.insert(declaration.group_str(1).to_string());
    }
}

fn unconditional_class_declarations(source: &str) -> Option<String> {
    // Once character categories change, even a literal #1 may no longer be
    // a macro parameter. Do not infer token meanings or guess a later reset.
    if Regex::new(r"\\catcode(?![A-Za-z@])").is_match(source) {
        return None;
    }
    let mut out = String::new();
    let mut blocked = HashSet::new();
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    let mut conditional_depth = 0usize;
    let mut group_depth = 0usize;
    let mut i = 0;
    while i < source.len() {
        if source.as_bytes()[i] == b'{' {
            let (group, end) = class_group(source, i)?;
            block_class_definitions(group, &mut blocked);
            i = end;
            continue;
        }
        if source.as_bytes()[i] == b'[' {
            let (group, end) = class_optional(source, i)?;
            block_class_definitions(group, &mut blocked);
            i = end;
            continue;
        }
        if source.as_bytes()[i] == b'}' {
            return None;
        }
        let Some((name, end)) = static_control(source, i) else {
            i += char_at(source, i)?.len_utf8();
            continue;
        };
        if let Some(declaration) = NEWCOMMAND_RE.match_at(source, i) {
            let body_start = skip_blanks(source, declaration.end());
            let stop = if source.as_bytes().get(body_start) == Some(&b'{') {
                class_group(source, body_start)?.1
            } else if declaration.name("nargs").is_none() {
                class_token_end(source, body_start)?
            } else {
                return None;
            };
            let declared = declaration.name("name")?.to_string();
            if !seen.insert(declared.clone()) {
                blocked.insert(declared.clone());
            }
            if conditional_depth == 0
                && group_depth == 0
                && declaration.name("kind") == Some("DeclareRobustCommand")
            {
                candidates.push((declared, &source[i..stop]));
            } else {
                blocked.insert(declared);
            }
            block_class_definitions(&source[body_start..stop], &mut blocked);
            i = stop;
            continue;
        }
        if let Some(definition) = DEF_RE.match_at(source, i) {
            blocked.insert(definition.name("name")?.to_string());
            let (body, stop) = class_group(source, definition.end() - 1)?;
            block_class_definitions(body, &mut blocked);
            i = stop;
            continue;
        }
        if let Some(alias) = LET_RE.match_at(source, i) {
            blocked.insert(alias.name("name")?.to_string());
            i = alias.end();
            continue;
        }
        if let Some(definition) = NAMEDEF_RE.match_at(source, i) {
            blocked.insert(definition.group_str(1).to_string());
            i = definition.end();
            continue;
        }
        match name {
            "newif" => {
                i = class_token_end(source, end)?;
                continue;
            }
            "begingroup" | "bgroup" => group_depth = group_depth.checked_add(1)?,
            "endgroup" | "egroup" => group_depth = group_depth.checked_sub(1)?,
            "fi" => conditional_depth = conditional_depth.checked_sub(1)?,
            "else" | "or" if conditional_depth == 0 => return None,
            "endinput" if conditional_depth == 0 && group_depth == 0 => break,
            _ if name.starts_with("if") => {
                conditional_depth = conditional_depth.checked_add(1)?;
                if conditional_depth > 64 {
                    return None;
                }
                // These conditionals compare raw tokens: an operand named
                // \fi is not a branch terminator (nor is \ifx a nested test).
                let operands = match name {
                    "if" | "ifx" | "ifcat" => 2,
                    "ifdefined" => 1,
                    _ => 0,
                };
                i = end;
                for _ in 0..operands {
                    i = class_token_end(source, i)?;
                }
                continue;
            }
            _ => {}
        }
        if conditional_depth > 64 || group_depth > 64 {
            return None;
        }
        i = end;
    }
    if conditional_depth != 0 || group_depth != 0 {
        return None;
    }
    for (name, declaration) in candidates {
        if !blocked.contains(&name) {
            out.push_str(declaration);
            out.push('\n');
        }
    }
    Some(out)
}

fn load_local_class_macros(source: &str, base_dir: &str, known: &HashSet<String>) -> Macros {
    let Some(class) = selected_local_class(source) else {
        return Macros::new();
    };
    let path = pyos::join(base_dir, &[&format!("{class}.cls")]);
    let Ok(source) = pyos::read_text(&path, Errors::Replace) else {
        return Macros::new();
    };
    if source.len() > 1_048_576 {
        return Macros::new();
    }
    let (source, _) = protect_literal_regions(&source);
    let source = strip_comments(&source);
    let Some(declarations) = unconditional_class_declarations(&source) else {
        return Macros::new();
    };
    safe_only(collect_macros(&declarations).0)
        .into_iter()
        .filter(|(name, _)| !known.contains(name))
        .collect()
}

lazy_re!(
    USEPKG_RE,
    r"\\(?:usepackage|RequirePackage)\s*(?:\[(?P<options>[^\]]*)\])?\s*\{(?P<names>[^}]+)\}"
);
lazy_re!(
    FOR_RE,
    r"\\@for\s*\\(?P<var>[A-Za-z@]+)\s*:=\s*\\(?P<list>[A-Za-z@]+)\s*\\do\s*"
);
lazy_re!(CSNAME_RE, r"\\csname\s*(?P<body>.*?)\\endcsname", Flags::S);

// A package macro is only safe to expand statically if its body is free of
// TeX-engine machinery (conditionals, \csname/\expandafter gymnastics, counter
// and group manipulation, nested \def).
lazy_re!(
    UNSAFE_BODY_RE,
    concat!(
        r"\\(?:if[A-Za-z@]*|else|fi|or|csname|endcsname|expandafter|noexpand",
        r"|@for|@ifnextchar|@ifstar|loop|repeat|global|let|edef|xdef|gdef|def",
        r"|newcommand|renewcommand|providecommand|DeclareRobustCommand",
        r"|begingroup|endgroup|protect|stepcounter|addtocounter|setcounter",
        r"|newcounter|the|value|lowercase|uppercase|futurelet|aftergroup)",
        r"(?![A-Za-z])"
    )
);

// Structural / front-matter commands the parser handles natively -- a package
// is free to redefine them, but harvesting that definition would clobber the
// real heading with raw markup.
const PROTECTED_NAMES: &[&str] = &[
    "section",
    "subsection",
    "subsubsection",
    "paragraph",
    "subparagraph",
    "chapter",
    "part",
    "title",
    "author",
    "date",
    "thanks",
    "maketitle",
    "caption",
    "captionof",
    "label",
    "ref",
    "cref",
    "Cref",
    "autoref",
    "eqref",
    "pageref",
    "cite",
    "citep",
    "citet",
    "item",
    "footnote",
    "begin",
    "end",
    "abstract",
    "appendix",
    "bibliography",
    "tableofcontents",
    "includegraphics",
    "newpage",
    "clearpage",
    "input",
    "include",
    "today",
];

// A control sequence containing `@` is package-internal machinery.
lazy_re!(AT_COMMAND_RE, r"\\[A-Za-z]*@|@[A-Za-z]");

// The pure expander does not execute expl3 programs. Treating \tl_set:Nn as
// ordinary text expands an author-facing wrapper into package implementation
// tokens in the Word document. Keep the original call for the parser's
// explicit unsupported-command diagnostic. Require the colon signature: a
// math token such as \alpha_i is not an expl3 program.
lazy_re!(EXPL_FUNCTION_RE, r"\\[A-Za-z_]+:[A-Za-z]*");

fn contains_expl_program(body: &str) -> bool {
    EXPL_FUNCTION_RE.is_match(body)
        || body.contains("\\ExplSyntaxOn")
        || body.contains("\\ProvidesExplPackage")
}

lazy_re!(MULTICOLUMN_RE, r"\\multicolumn(?![A-Za-z@])");

/// The second multicolumn argument is column layout, consumed as metadata
/// by the table parser. Internal array/dcolumn commands there never become
/// visible content and do not make the surrounding author macro unsafe.
fn without_table_column_layout(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut pos = 0;
    for m in MULTICOLUMN_RE.find_iter(body) {
        if m.start() < pos {
            continue;
        }
        let (_, first_end) = read_arg(body, m.end());
        let second_start = skip_blanks(body, first_end);
        if body.as_bytes().get(second_start) != Some(&b'{') {
            continue;
        }
        let (_, second_end) = read_balanced(body, second_start);
        out.push_str(&body[pos..second_start]);
        out.push_str("{c}");
        pos = second_end;
    }
    out.push_str(&body[pos..]);
    out
}

/// True if a harvested package macro is safe for the pure expander.
fn is_safe_macro(mac: &Macro) -> bool {
    if mac.name.contains('@') || PROTECTED_NAMES.contains(&mac.name.as_str()) {
        return false;
    }
    let visible_body = without_table_column_layout(&mac.body);
    let Some(body_without_ifx) = strip_supported_ifx(&visible_body) else {
        return false;
    };
    let checked_body = if has_static_program(&body_without_ifx) {
        // Validate the small program before harvesting it. Actual arguments
        // are evaluated independently at each call; failed/oversized calls
        // retain their original macro so the parser can report the fallback.
        let probe = Regex::new(r"#\d").sub("1", &body_without_ifx);
        let Some(evaluated) = evaluate_static_program(&probe) else {
            return false;
        };
        evaluated
    } else {
        body_without_ifx
    };
    if UNSAFE_BODY_RE.is_match(&checked_body)
        || AT_COMMAND_RE.is_match(&checked_body)
        || contains_expl_program(&checked_body)
    {
        return false;
    }
    // reject self-reference (direct recursion the expander can't terminate)
    let self_ref = re::compile(
        &format!(r"\\{}(?![A-Za-z])", re::escape(&mac.name)),
        Flags::NONE,
    );
    !self_ref.is_match(&mac.body)
}

fn has_static_program(body: &str) -> bool {
    body.contains("\\@for") || body.contains("\\@fnsymbol")
}

fn static_control(text: &str, start: usize) -> Option<(&str, usize)> {
    if text.as_bytes().get(start) != Some(&b'\\') {
        return None;
    }
    let mut end = start + 1;
    while let Some(c) = char_at(text, end) {
        if !c.is_ascii_alphabetic() && c != '@' {
            break;
        }
        end += c.len_utf8();
    }
    if end == start + 1 {
        end += char_at(text, end)?.len_utf8();
    }
    Some((&text[start + 1..end], end))
}

fn static_list(text: &str) -> Option<Vec<&str>> {
    let mut items = Vec::new();
    let mut start = 0;
    let mut depth = 0;
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '{' => depth += 1,
            '}' => depth -= 1,
            ',' if depth == 0 => {
                items.push(text[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    if !text.is_empty() {
        items.push(text[start..].trim());
    }
    (depth == 0 && items.len() <= 256).then_some(items)
}

/// Evaluate only the bounded, local string-building subset used by author
/// macros. This is intentionally separate from the global macro table:
/// assignments cannot leak into later document content.
fn evaluate_static_program(body: &str) -> Option<String> {
    static_expression(body, &mut HashMap::new(), &mut 65_536, 0, true)
}

fn push_static_expansion(out: &mut String, value: &str) {
    if value
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '@')
        && CONTROL_WORD_END_RE.search(out).is_some()
    {
        // Preserve a TeX token boundary without introducing visible spacing.
        out.push_str("{}");
    }
    out.push_str(value);
}

fn static_expression(
    text: &str,
    locals: &mut HashMap<String, String>,
    remaining: &mut usize,
    depth: usize,
    expand_gobble: bool,
) -> Option<String> {
    if depth > 16 || text.len() > 1_048_576 {
        return None;
    }
    let mut out = String::new();
    let mut i = 0;
    while i < text.len() {
        *remaining = remaining.checked_sub(1)?;
        let Some((name, end)) = static_control(text, i) else {
            let c = char_at(text, i)?;
            if c == '{' {
                let (group, next) = read_balanced(text, i);
                let mut group_locals = locals.clone();
                out.push('{');
                out.push_str(&static_expression(
                    group,
                    &mut group_locals,
                    remaining,
                    depth + 1,
                    expand_gobble,
                )?);
                out.push('}');
                i = next;
                continue;
            }
            out.push(c);
            i += c.len_utf8();
            continue;
        };
        if let Some(value) = locals.get(name).cloned() {
            push_static_expansion(
                &mut out,
                &static_expression(&value, locals, remaining, depth + 1, expand_gobble)?,
            );
            i = skip_blanks(text, end);
            if char_at(text, i).is_some_and(|c| c.is_ascii_alphabetic() || c == '@')
                && CONTROL_WORD_END_RE.search(&out).is_some()
            {
                out.push_str("{}");
            }
            continue;
        }
        i = end;
        match name {
            "def" | "edef" => {
                // An edef/list expression expands values; it must never run
                // an assignment hidden inside one of those values.
                if !expand_gobble {
                    return None;
                }
                let (variable, after_variable) = static_control(text, skip_blanks(text, i))?;
                let open = skip_blanks(text, after_variable);
                if text.as_bytes().get(open) != Some(&b'{') {
                    return None;
                }
                let (value, next) = read_balanced(text, open);
                let value = if name == "edef" {
                    static_expression(value, locals, remaining, depth + 1, false)?
                } else {
                    value.to_string()
                };
                locals.insert(variable.to_string(), value);
                i = next;
            }
            "@for" => {
                if !expand_gobble {
                    return None;
                }
                let (variable, next) = static_control(text, skip_blanks(text, i))?;
                let list_start = skip_blanks(text, next);
                let list_start = list_start + text[list_start..].starts_with(":=").then_some(2)?;
                let (list_end, after_do) = find_control_word(text, list_start, "do")?;
                let list = static_expression(
                    &text[list_start..list_end],
                    locals,
                    remaining,
                    depth + 1,
                    false,
                )?;
                let open = skip_blanks(text, after_do);
                if text.as_bytes().get(open) != Some(&b'{') {
                    return None;
                }
                let (body, next) = read_balanced(text, open);
                for item in static_list(list.trim())? {
                    locals.insert(variable.to_string(), item.to_string());
                    out.push_str(&static_expression(
                        body,
                        locals,
                        remaining,
                        depth + 1,
                        expand_gobble,
                    )?);
                }
                i = next;
            }
            "noexpand" => {
                if expand_gobble {
                    return None;
                }
                let start = skip_blanks(text, i);
                let (_, next) = static_control(text, start)?;
                out.push_str(&text[start..next]);
                i = next;
            }
            "unexpanded" => {
                if expand_gobble {
                    return None;
                }
                let mut open = skip_blanks(text, i);
                let expand_first =
                    static_control(text, open).filter(|(name, _)| *name == "expandafter");
                if let Some((_, next)) = expand_first {
                    open = skip_blanks(text, next);
                }
                if text.as_bytes().get(open) != Some(&b'{') {
                    return None;
                }
                let (value, next) = read_balanced(text, open);
                if expand_first.is_some() {
                    let value = value.trim();
                    let (variable, end) = static_control(value, 0)?;
                    if end != value.len() {
                        return None;
                    }
                    out.push_str(locals.get(variable)?);
                } else {
                    out.push_str(value);
                }
                i = next;
            }
            "@fnsymbol" => {
                let start = skip_blanks(text, i);
                let (number, next) = if text.as_bytes().get(start) == Some(&b'{') {
                    read_balanced(text, start)
                } else {
                    let mut next = start;
                    while text.as_bytes().get(next).is_some_and(u8::is_ascii_digit) {
                        next += 1;
                    }
                    (&text[start..next], next)
                };
                let symbol = ["", "∗", "†", "‡", "§", "¶", "‖", "∗∗", "††", "‡‡"]
                    .get(number.trim().parse::<usize>().ok()?)?;
                out.push_str(symbol);
                i = next;
            }
            "@gobble" if expand_gobble => {
                let start = skip_blanks(text, i);
                if start == text.len() {
                    out.push_str("\\@gobble");
                } else {
                    i = read_arg(text, start).1;
                }
            }
            "@gobble" => out.push_str("\\@gobble"),
            "rlap" | "llap" | "clap" => {
                // Word's ordinary inline model has no zero-width run. Keep
                // the visible punctuation instead of printing its TeX wrapper.
                if skip_blanks(text, i) == text.len() {
                    return None;
                }
                let (value, next) = read_arg(text, i);
                out.push_str(&static_expression(
                    value,
                    locals,
                    remaining,
                    depth + 1,
                    expand_gobble,
                )?);
                i = next;
            }
            "UrlFont" => {
                if text.as_bytes().get(skip_blanks(text, i)) != Some(&b'{') {
                    return None;
                }
                out.push_str("\\texttt");
            }
            _ => {
                if name.contains('@') || UNSAFE_BODY_RE.is_match(&text[end - name.len() - 1..end]) {
                    return None;
                }
                out.push_str(&text[end - name.len() - 1..end]);
            }
        }
        if out.len() > 1_048_576 {
            return None;
        }
    }
    (out.len() <= 1_048_576).then_some(out)
}

lazy_re!(
    STORED_COLOR_RE,
    concat!(
        r"^\s*\\[gex]?def\s*\\[A-Za-z]*@[A-Za-z@]+\s*\{\s*",
        r"(\\(?:normalcolor|color(?:\[[^\]]*\])?\s*\{[^{}]*\}))",
        r"\s*\}\s*$"
    )
);

fn safe_only(macros: Macros) -> Macros {
    macros
        .into_iter()
        .map(|(name, mut definition)| {
            // Some column-color helpers store a single color declaration in
            // an internal macro for the column's postamble. Word applies that
            // declaration directly to the remaining cell content. Match the
            // complete, bounded form; arbitrary assignments remain unsupported.
            if let Some(m) = STORED_COLOR_RE.match_start(&definition.body) {
                definition.body = m.group_str(1).to_string();
            }
            (name, definition)
        })
        .filter(|(_, m)| is_safe_macro(m))
        .collect()
}

/// Turn `\csname foo\endcsname` into `\foo` (dropping inner spaces).
fn resolve_csname(text: &str) -> String {
    CSNAME_RE.sub_fn(text, |m| {
        format!(
            "\\{}",
            pystr::strip(m.name("body").unwrap()).replace(' ', "")
        )
    })
}

/// Unroll `\@for\i:=\List\do{ body }` and return *only* the bodies.
///
/// Everything outside the loops is discarded: the surrounding stylesheet can
/// contain TeX we don't emulate, and we only want the synthesised generator
/// calls. Errors like Python's `re.error` (an element that is a bad template
/// escape, e.g. `\mathcal`).
fn unroll_for_loops(source: &str, macros: &Macros) -> Result<String, re::Error> {
    let mut parts = String::new();
    for m in FOR_RE.find_iter(source) {
        let j = skip_blanks(source, m.end());
        let list_macro = macros.get(m.name("list").unwrap());
        if let (Some(b'{'), Some(list_macro)) = (source.as_bytes().get(j), list_macro) {
            let (body, _) = read_balanced(source, j);
            let elems: Vec<&str> = list_macro
                .body
                .split(',')
                .map(pystr::strip)
                .filter(|e| !e.is_empty())
                .collect();
            let var_re = re::compile(
                &format!(r"\\{}(?![A-Za-z])", re::escape(m.name("var").unwrap())),
                Flags::NONE,
            );
            for elem in elems {
                // brace the element so \expandafter\genCal\i -> \genCal{A}
                // (the \expandafter, dropped next, is what separates the tokens)
                parts.push_str(&var_re.try_sub(&format!("{{{elem}}}"), body)?);
            }
        }
    }
    Ok(parts)
}

/// Harvest macro definitions from a style-file source (best effort).
fn collect_package_macros(sty_source: &str, context: &str, base_dir: &str) -> Macros {
    // \DeclareMathOperator in a package becomes a \newcommand wrapping
    // \operatorname, so the operator names defined there are harvested too.
    let sty_source = rewrite_mathoperators(&strip_comments(sty_source));
    let (mut macros, _) = collect_macros(&sty_source);
    for definition in macros.values_mut() {
        definition.body =
            crate::conditionals::resolve_in_context(&definition.body, context, base_dir);
    }
    // Unroll generator loops, run the (terminating) generator macros, and
    // resolve \csname so the synthesised \newcommand definitions are collectable.
    // (A stylesheet quirk never aborts the build.)
    if let Ok(generated) = unroll_for_loops(&strip_comments(&sty_source), &macros) {
        if !pystr::strip(&generated).is_empty() {
            let generated = generated.replace("\\expandafter", "");
            let generated = expand(&generated, &macros);
            let generated = generated.replace("\\expandafter", "");
            let generated = resolve_csname(&generated);
            let (mut merged, _) = collect_macros(&generated);
            // generated fills in; explicitly-written definitions still win
            merged.extend(macros);
            return safe_only(merged);
        }
    }
    safe_only(macros)
}

/// Read each local `<name>.sty` named by a `\usepackage` in `source` (once
/// per absolute path), calling `f` with its text.
fn for_each_local_sty(
    source: &str,
    base_dir: &str,
    seen: &mut HashSet<String>,
    mut f: impl FnMut(String, &str, &mut HashSet<String>),
) {
    for m in USEPKG_RE.find_iter(source) {
        for name in m.name("names").unwrap().split(',') {
            let name = pystr::strip(name);
            if name.is_empty() {
                continue;
            }
            let path = pyos::join(base_dir, &[&format!("{name}.sty")]);
            let real = pyos::abspath(&path);
            if seen.contains(&real) || !pyos::isfile(&path) {
                continue;
            }
            seen.insert(real);
            let Ok(sty) = pyos::read_text(&path, Errors::Replace) else {
                continue;
            };
            f(sty, m.name("options").unwrap_or(""), seen);
        }
    }
}

fn load_local_package_macros(
    source: &str,
    base_dir: &str,
    seen: &mut HashSet<String>,
    depth: usize,
    context: &mut String,
) -> Macros {
    if depth > 8 {
        return Macros::new();
    }
    let mut macros = Macros::new();
    for_each_local_sty(source, base_dir, seen, |sty, options, seen| {
        let sty = strip_comments(&sty);
        let prepared = crate::package_options::apply(&sty, options);
        let reliable = prepared.is_some();
        let sty = prepared.unwrap_or(sty);
        // a .sty may pull in further local style files
        if reliable {
            macros.extend(load_local_package_macros(
                &sty,
                base_dir,
                seen,
                depth + 1,
                context,
            ));
        } else {
            // Unsupported option programs cannot establish state for the
            // following packages, including through a nested dependency.
            macros.extend(load_local_package_macros(
                &sty,
                base_dir,
                seen,
                depth + 1,
                &mut String::new(),
            ));
        }
        if reliable && context.len() + sty.len() <= 1_048_576 {
            let (_, without_definitions) = collect_macros(&sty);
            let (_, without_environments) = collect_environments(&without_definitions);
            context.push_str(&without_environments);
            context.push('\n');
        }
        macros.extend(collect_package_macros(
            &sty,
            if reliable { context } else { "" },
            base_dir,
        ));
    });
    macros
}

/// Concatenated text of local `.sty` files referenced by `\usepackage`.
///
/// Used by preamble scanners (`\newtheorem`, `\definecolor`, …) that would
/// otherwise miss declarations split out into a local style file. Comments
/// are stripped; system packages are skipped.
pub fn local_package_sources(source: &str, base_dir: &str) -> String {
    local_package_sources_depth(source, base_dir, &mut HashSet::new(), 0)
}

fn local_package_sources_depth(
    source: &str,
    base_dir: &str,
    seen: &mut HashSet<String>,
    depth: usize,
) -> String {
    if depth > 8 {
        return String::new();
    }
    let mut parts: Vec<String> = Vec::new();
    for_each_local_sty(source, base_dir, seen, |sty, _, seen| {
        let sty = strip_comments(&sty);
        parts.push(local_package_sources_depth(&sty, base_dir, seen, depth + 1));
        parts.push(sty);
    });
    parts.retain(|p| !p.is_empty());
    parts.join("\n")
}

// ----------------------------------------------------------------------------
// User environments: \newenvironment / \NewDocumentEnvironment
// ----------------------------------------------------------------------------

lazy_re!(
    NEWENV_RE,
    concat!(
        r"\\(?P<kind>new|renew|provide)environment\s*\*?\s*\{(?P<name>[A-Za-z@*]+)\}",
        r"(?:\s*\[(?P<nargs>\d+)\])?(?:\s*\[(?P<default>[^\]]*)\])?\s*"
    )
);
lazy_re!(
    XENV_RE,
    r"\\(?P<kind>New|Renew|Provide|Declare)DocumentEnvironment\s*\{(?P<name>[A-Za-z@*]+)\}\s*"
);
/// environments the parser handles itself: a user (re)definition of one is
/// usually cosmetic (spacing, fonts) and expanding it would lose the structure
const NATIVE_ENVS: &[&str] = &[
    "document",
    "abstract",
    "figure",
    "figure*",
    "marginfigure",
    "teaserfigure",
    "table",
    "table*",
    "margintable",
    "widetext",
    "itemize",
    "enumerate",
    "description",
    "equation",
    "equation*",
    "align",
    "align*",
    "gather",
    "multline",
    "verbatim",
    "lstlisting",
    "minted",
    "tabular",
    "tabularx",
    "longtable",
    "center",
    "flushleft",
    "flushright",
    "quote",
    "quotation",
    "verse",
    "minipage",
    "thebibliography",
    "proof",
    "theorem",
    "lemma",
    "definition",
    "list",
    "trivlist",
    "titlepage",
    "array",
    "math",
    "displaymath",
];
// begin/end code the static expander cannot follow (list internals, kernel @-macros)
lazy_re!(
    ENV_UNSAFE_RE,
    r"\\(?:list|endlist|trivlist|endtrivlist|item\b)|@"
);

/// A user environment definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Env {
    pub name: String,
    pub nargs: i64,
    pub default: Option<String>,
    pub begin: String,
    pub end: String,
    pub argspec: Option<Vec<ArgSpec>>,
}

/// Find `\newenvironment`-style definitions; return them (in definition
/// order) and the source with the definitions removed.
pub fn collect_environments(source: &str) -> (Vec<Env>, String) {
    let mut envs: Vec<Env> = Vec::new();
    let mut out = String::with_capacity(source.len());
    let n = source.len();
    let b = source.as_bytes();
    let mut i = 0;
    loop {
        let m = NEWENV_RE.search_from(source, i);
        let x = XENV_RE.search_from(source, i);
        // the earlier hit (the \newenvironment one on a tie, as Python's min)
        let (hit, is_x) = match (&m, &x) {
            (None, None) => {
                out.push_str(&source[i..]);
                break;
            }
            (Some(m), None) => (m, false),
            (None, Some(x)) => (x, true),
            (Some(m), Some(x)) => {
                if x.start() < m.start() {
                    (x, true)
                } else {
                    (m, false)
                }
            }
        };
        out.push_str(&source[i..hit.start()]);
        let mut j = hit.end();
        let mut argspec = None;
        if is_x {
            if j >= n || b[j] != b'{' {
                out.push_str(&source[hit.start()..j]);
                i = j;
                continue;
            }
            let (spec, k) = read_balanced(source, j);
            j = k;
            argspec = Some(parse_argspec(spec));
        }
        let mut bodies: Vec<&str> = Vec::new();
        for _ in 0..2 {
            while j < n && matches!(b[j], b' ' | b'\n' | b'\t') {
                j += 1;
            }
            if j >= n || b[j] != b'{' {
                break;
            }
            let (body, k) = read_balanced(source, j);
            bodies.push(body);
            j = k;
        }
        if bodies.len() != 2 {
            out.push_str(&source[hit.start()..j]);
            i = j;
            continue;
        }
        let name = hit.name("name").unwrap().to_string();
        let kind = pystr::lower(hit.name("kind").unwrap());
        let safe = !(ENV_UNSAFE_RE.search(bodies[0]).is_some()
            || ENV_UNSAFE_RE.search(bodies[1]).is_some()
            || contains_expl_program(bodies[0])
            || contains_expl_program(bodies[1]));
        let replaces_native = NATIVE_ENVS.contains(&name.as_str());
        let existing = envs.iter().position(|e| e.name == name);
        if safe && !replaces_native && !(kind == "provide" && existing.is_some()) {
            let nargs = if is_x {
                argspec.as_ref().map_or(0, |a| a.len() as i64)
            } else {
                hit.name("nargs")
                    .map_or(0, |s| pystr::parse_int(s).unwrap_or(0))
            };
            let default = if is_x {
                None
            } else {
                hit.name("default").map(str::to_string)
            };
            let env = Env {
                name: name.clone(),
                nargs,
                default,
                begin: bodies[0].to_string(),
                end: bodies[1].to_string(),
                argspec,
            };
            match existing {
                Some(k) => envs[k] = env, // a dict update keeps the first position
                None => envs.push(env),
            }
        }
        i = j;
    }
    (envs, out)
}

/// Replace `\begin{name}args BODY\end{name}` by begin code + body + end code.
pub fn expand_environments(source: &str, envs: &[Env]) -> String {
    let mut source = source.to_string();
    if envs.is_empty() {
        return source;
    }
    let names: Vec<String> = envs.iter().map(|e| re::escape(&e.name)).collect();
    let pattern = Regex::new(&format!(r"\\begin\s*\{{({})\}}", names.join("|")));
    for _depth in 0..=16 {
        let mut out = String::with_capacity(source.len());
        let mut i = 0;
        let mut changed = false;
        loop {
            let Some(m) = pattern.search_from(&source, i) else {
                push_tex_fragment(&mut out, &source[i..]);
                break;
            };
            let env = envs.iter().find(|e| e.name == m.group_str(1)).unwrap();
            let Some((end_start, end_stop)) = matching_end(&source, m.end(), &env.name) else {
                push_tex_fragment(&mut out, &source[i..m.end()]);
                i = m.end();
                continue;
            };
            push_tex_fragment(&mut out, &source[i..m.start()]);
            let mut j = m.end();
            let args: Vec<String> = if let Some(argspec) = &env.argspec {
                let (args, k) = read_xparse_args(argspec, &source, j);
                j = k;
                args
            } else {
                let mut args = Vec::new();
                let mut remaining = env.nargs;
                if env.nargs != 0 {
                    if let Some(default) = &env.default {
                        let (opt, k) = read_optional(&source, j);
                        j = k;
                        args.push(opt.unwrap_or(default).to_string());
                        remaining -= 1;
                    }
                }
                for _ in 0..remaining.max(0) {
                    let (arg, k) = read_arg(&source, j);
                    j = k;
                    args.push(arg.to_string());
                }
                args
            };
            let inner_start = j;
            let (mut begin, mut end) = (env.begin.clone(), env.end.clone());
            for (idx, arg) in args.iter().enumerate() {
                begin = begin.replace(&format!("#{}", idx + 1), arg);
                end = end.replace(&format!("#{}", idx + 1), arg);
            }
            if env.argspec.is_some() {
                begin = resolve_conditionals(&begin);
                end = resolve_conditionals(&end);
            }
            push_tex_fragment(&mut out, &begin);
            push_tex_fragment(&mut out, &source[inner_start.min(end_start)..end_start]);
            push_tex_fragment(&mut out, &end);
            i = end_stop;
            changed = true;
        }
        source = out;
        if !changed {
            break;
        }
    }
    source
}

/// Preserve the control-word boundary between already-tokenized fragments.
/// A generated \par followed by Visible must not become \parVisible.
fn push_tex_fragment(out: &mut String, fragment: &str) {
    if fragment
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '@')
        && CONTROL_WORD_END_RE.is_match(out)
    {
        out.push(' ');
    }
    out.push_str(fragment);
}

/// `(start, stop)` of the `\end{name}` closing a `\begin{name}` (nesting-aware).
fn matching_end(source: &str, start: usize, name: &str) -> Option<(usize, usize)> {
    let tok = Regex::new(&format!(r"\\(begin|end)\s*\{{{}\}}", re::escape(name)));
    let mut depth = 1i64;
    for t in tok.find_iter_from(source, start) {
        depth += if t.group_str(1) == "begin" { 1 } else { -1 };
        if depth == 0 {
            return Some((t.start(), t.end()));
        }
    }
    None
}

lazy_re!(
    EXPANDAFTER_DEF_RE,
    r"\\expandafter\s*(?=\\(?:[gex]?def|let|newcommand|renewcommand|providecommand)\b)"
);
lazy_re!(NAMEDEF_RE, r"\\@namedef\s*\{([A-Za-z@]+)\}");
lazy_re!(NAMEUSE_RE, r"\\@nameuse\s*\{([A-Za-z@]+)\}");
lazy_re!(
    TABLE_MACRO_SCOPE_RE,
    r"\\begin\s*\{(table\*?|tabular\*?|tabularx|tabulary|longtable|widetabular)\}"
);

/// A table environment is a TeX group. Collecting all of its definitions into
/// the document's macro map makes later tables overwrite earlier image-row
/// helpers, and leaks local redefinitions into text after the table.
fn expand_table_scoped_macros(
    source: &str,
    inherited: &Macros,
    known: &HashSet<String>,
    context: &str,
    base_dir: &str,
    depth: usize,
    preserve_maketitle: bool,
) -> String {
    let mut outside = String::with_capacity(source.len());
    let mut scopes = Vec::new();
    let mut copied = 0;
    let mut i = 0;
    while depth < 32 && i < source.len() {
        if let Some(begin) = TABLE_MACRO_SCOPE_RE.match_at(source, i) {
            if let Some((end_start, end_stop)) =
                matching_end(source, begin.end(), begin.group_str(1))
            {
                let marker = format!("\x00TableMacroScope{}\x00", scopes.len());
                outside.push_str(&source[copied..i]);
                outside.push_str(&marker);
                scopes.push((marker, i, begin.end(), end_start, end_stop));
                copied = end_stop;
                i = end_stop;
                continue;
            }
        }
        match char_at(source, i).unwrap() {
            // Skip macro bodies and ordinary arguments. A table stored inside
            // a macro definition must retain its #arguments for expansion.
            '{' => i = read_balanced(source, i).1,
            '\\' if char_at(source, i + 1).is_some_and(|c| !c.is_alphabetic()) => {
                i = advance_chars(source, i, 2);
            }
            c => i += c.len_utf8(),
        }
    }
    outside.push_str(&source[copied..]);
    let (local, stripped) = collect_macros_in_context(&outside, known, inherited);
    let mut merged = inherited.clone();
    // Structural definitions using LaTeX internals only change presentation;
    // leave those commands for the parser, just as at document scope.
    merged.extend(local.into_iter().filter(|(name, mac)| {
        !(preserve_maketitle && name == "maketitle")
            && !contains_expl_program(&mac.body)
            && !(PROTECTED_NAMES.contains(&name.as_str()) && AT_COMMAND_RE.is_match(&mac.body))
    }));
    if preserve_maketitle {
        merged.remove("maketitle");
    }
    let stripped = if context.is_empty() {
        stripped
    } else {
        crate::conditionals::resolve_in_context(&stripped, context, base_dir)
    };
    let mut expanded = expand(&stripped, &merged);
    for (marker, start, inner_start, inner_stop, stop) in scopes {
        let inner = expand_table_scoped_macros(
            &source[inner_start..inner_stop],
            &merged,
            known,
            context,
            base_dir,
            depth + 1,
            preserve_maketitle,
        );
        let table = format!(
            "{}{inner}{}",
            &source[start..inner_start],
            &source[inner_stop..stop]
        );
        expanded = expanded.replace(&marker, &table);
    }
    expanded
}

/// Collect user macros (incl. local `.sty` packages) and expand them.
pub fn expand_macros(source: &str, base_dir: &str) -> String {
    expand_macros_known(source, base_dir, &HashSet::new())
}

/// [`expand_macros`] with the commands the converter handles itself
/// (`\providecommand` leaves those alone).
pub fn expand_macros_known(source: &str, base_dir: &str, known: &HashSet<String>) -> String {
    let (protected_source, saved) = protect_literal_regions(source);
    let source = protected_source.as_str();
    let mut context = String::new();
    let mut merged = load_local_class_macros(source, base_dir, known);
    merged.extend(load_local_package_macros(
        source,
        base_dir,
        &mut HashSet::new(),
        0,
        &mut context,
    ));
    let (mut envs, source) = collect_environments(source);
    let preserve_maketitle = selected_local_class(&source).as_deref() == Some("thuthesis");
    if preserve_maketitle {
        // Keep each thesis language's source-owned abstract boundary even
        // when its definition is overridden. The parser separately checks
        // unexpanded source before assigning any title or pagination intent.
        envs.retain(|environment| !matches!(environment.name.as_str(), "abstract*" | "committee"));
    }
    let mut source = expand_environments(&source, &envs);
    // \expandafter\def\csname name\endcsname{..}, \@namedef{name}{..}, \@nameuse{name}
    if source.contains("\\csname") || source.contains("\\@name") {
        source = EXPANDAFTER_DEF_RE.sub("", &source);
        source = resolve_csname(&source);
        source = NAMEDEF_RE.sub_fn(&source, |m| format!("\\def\\{}", m.group_str(1)));
        source = NAMEUSE_RE.sub_fn(&source, |m| format!("\\{}", m.group_str(1)));
    }
    restore_literal_regions(
        expand_table_scoped_macros(
            &source,
            &merged,
            known,
            &context,
            base_dir,
            0,
            preserve_maketitle,
        )
        .replace(NOEXPAND, "\\"),
        &saved,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_local_macros_keep_their_own_image_paths_and_do_not_leak() {
        let source = r"\newcommand{\row}[1]{global/#1.png}\newcommand{\render}[1]{\row{#1}}\begin{table}\newcommand{\row}[1]{human/#1.png}\render{9}\begin{tabular}{c}\renewcommand{\row}[1]{inner/#1.png}\render{2}\end{tabular}\render{10}\end{table}\render{3}\begin{table*}\newcommand{\row}[1]{auto/#1.png}\render{1}\end{table*}\render{4}";
        let output = expand_macros(source, ".");
        for expected in [
            "human/9.png",
            "inner/2.png",
            "human/10.png",
            "global/3.png",
            "auto/1.png",
            "global/4.png",
        ] {
            assert!(output.contains(expected), "missing {expected}: {output}");
        }
        assert!(!output.contains("auto/9.png"), "{output}");
    }

    #[test]
    fn table_local_let_and_providecommand_see_inherited_definitions() {
        let source = r"\newcommand{\base}{outer}\begin{table}\let\saved\base\renewcommand{\base}{inner}\providecommand{\base}{ignored}\saved,\base\end{table}\base";
        assert_eq!(
            expand_macros(source, "."),
            r"\begin{table}outer,inner\end{table}outer"
        );
    }

    #[test]
    fn a_table_stored_in_a_macro_keeps_its_argument_substitution() {
        let source = r"\newcommand{\layout}[1]{\begin{tabular}{c}#1\end{tabular}}\layout{value}";
        assert_eq!(
            expand_macros(source, "."),
            r"\begin{tabular}{c}value\end{tabular}"
        );
    }

    #[test]
    fn package_table_macros_can_carry_internal_column_layout() {
        let source = r"\newcommand{\bestscore}[2]{\multicolumn{1}{>{\boldmath\DC@{.}{.}{#1}}c<{\DC@end}}{#2}}";
        let macros = collect_package_macros(source, source, ".");
        assert!(macros.contains_key("bestscore"), "{macros:#?}");
        let out = expand(r"\bestscore{2.3}{33.775}", &macros);
        assert!(out.starts_with(r"\multicolumn{1}"), "{out}");
        assert!(out.ends_with("{33.775}"), "{out}");
    }

    #[test]
    fn package_column_color_helpers_render_without_their_storage_assignment() {
        let source = r"\newcommand{\scorecolor}[1]{\gdef\@storedcolor{\color{#1}}}";
        let macros = collect_package_macros(source, source, ".");
        assert_eq!(expand(r"\scorecolor{red}1.5", &macros), r"\color{red}1.5");
    }

    #[test]
    fn newcommand_with_optional_and_xparse() {
        let src = r"\newcommand{\pair}[2][x]{(#1,#2)}\NewDocumentCommand{\v}{s m}{\IfBooleanTF{#1}{*#2}{#2}}\pair{b} \pair[a]{b} \v*{q} \v{r}";
        assert_eq!(expand_macros(src, "."), "(x,b) (a,b) *q r");
    }

    #[test]
    fn def_and_unbraced_body() {
        assert_eq!(
            expand_macros(r"\def\sq#1{#1^2}\newcommand\BB\mathbb $\sq{x}\BB R$", "."),
            r" $x^2\mathbb R$"
        );
    }

    #[test]
    fn xspace_does_not_glue_following_word() {
        let src = r"\newcommand{\foo}{A\xspace} \foo word";
        assert_eq!(expand_macros(src, "."), " A\\xspace word");
    }

    #[test]
    fn expands_local_style_macros_with_nested_conditionals() {
        let src = r#"\usepackage{styles/detikzify}\title{\projectname: Sketches with \tikzname}\begin{document}\llama[7] \gpt\end{document}"#;
        let out = expand_macros(
            src,
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/detikzify"),
        );
        assert!(!out.contains(r#"\projectname"#));
        assert!(!out.contains(r#"\IfStrEq"#));
        assert!(!out.contains(r#"\IfInteger"#));
        assert!(out.contains("LLaMA 7"), "{out}");
        assert!(out.contains("GPT-4V"), "{out}");
    }

    #[test]
    fn resolves_xstring_equality_integer_and_case_conditionals() {
        let macros = collect_macros(
            r"\newcommand{\m}[1]{\IfStrEq{#1}{x}{X}{Y}\IfInteger{#1}{I}{N}\IfEqCase{#1}{{x}{one}{2}{two}}[other]}",
        )
        .0;
        assert_eq!(
            expand(r"\m{x} \m{2} \m{no}", &macros),
            "XNone YItwo YNother"
        );
    }

    #[test]
    fn expands_detikzify_math_macros() {
        let src = r#"\usepackage{styles/detikzify}$\dlvec{x}+\dlvec[i]{x}+\dlmat{W}+\dlmat[i]{W}+\dlmat[i:j]{W}$"#;
        let out = expand_macros(
            src,
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/detikzify"),
        );
        assert!(
            out.ends_with(r#"$\bm{x}+x_{i}+\bm{W}+W_{i}+\bm{W}_{i:j}$"#),
            "{out}"
        );
    }
}
