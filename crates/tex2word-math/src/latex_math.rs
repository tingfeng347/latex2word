//! LaTeX math -> math AST (port of `mathml/latex_math.py`).
//!
//! A small recursive-descent parser over the (macro-expanded) math token
//! stream, modelling the common + AMS math core. Anything it can't model is
//! a [`MathError::Unsupported`], which drives the fallback cascade.

use std::fmt;

use tex2word_ir::pystr;

use crate::symbols as S;

/// A failure of the direct LaTeX -> OMML path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MathError {
    /// `MathUnsupported(construct, detail)`
    Unsupported { construct: String, detail: String },
    /// any other Python exception (`type(exc).__name__`, `str(exc)`)
    Other { type_name: String, message: String },
}

impl MathError {
    pub fn unsupported(construct: impl Into<String>, detail: impl Into<String>) -> Self {
        MathError::Unsupported {
            construct: construct.into(),
            detail: detail.into(),
        }
    }
}

impl fmt::Display for MathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MathError::Unsupported { construct, detail } => {
                write!(
                    f,
                    "{}",
                    format!("unsupported math construct: {construct} {detail}").trim()
                )
            }
            MathError::Other { message, .. } => f.write_str(message),
        }
    }
}

impl std::error::Error for MathError {}

type R<T> = Result<T, MathError>;

/// unicode-math's generic bold alphabet is option-dependent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoldSymbolStyle {
    #[default]
    TeX,
    Iso,
    Upright,
}

/// Sans-serif shape is independent from the generic bold alphabet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SansSymbolStyle {
    #[default]
    Upright,
    Italic,
}

/// Proven project settings for option-dependent unicode-math alphabets.
/// Default matches unicode-math's math-style=TeX; no class is inferred here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SymbolStyleContext {
    pub bold: BoldSymbolStyle,
    pub sans: SansSymbolStyle,
}

impl SymbolStyleContext {
    pub const ISO: Self = Self {
        bold: BoldSymbolStyle::Iso,
        sans: SansSymbolStyle::Italic,
    };
}

/// Explicit symbol style, distinct from normal text (`m:nor`) in math.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathStyle {
    Plain,
    Bold,
    Italic,
    BoldItalic,
}

impl MathStyle {
    pub(crate) fn omml_value(self) -> &'static str {
        match self {
            Self::Plain => "p",
            Self::Bold => "b",
            Self::Italic => "i",
            Self::BoldItalic => "bi",
        }
    }
}

/// A leaf run of math text with styling hints.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lit {
    pub text: String,
    pub upright: bool,
    pub bold: bool,
    /// OMML `m:scr`: script/double-struck/fraktur/...
    pub script: Option<String>,
    /// A unicode-math symbol alphabet; never rendered as normal text.
    pub math_style: Option<MathStyle>,
}

impl Lit {
    pub fn new(text: impl Into<String>) -> Self {
        Lit {
            text: text.into(),
            ..Lit::default()
        }
    }

    pub fn upright(text: impl Into<String>) -> Self {
        Lit {
            text: text.into(),
            upright: true,
            ..Lit::default()
        }
    }
}

/// A sequence of nodes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row(pub Vec<MNode>);

/// An n-ary operator with optional limits.
#[derive(Debug, Clone, PartialEq)]
pub struct Nary {
    pub op: String,
    pub body: Option<Box<MNode>>,
    pub sub: Option<Box<MNode>>,
    pub sup: Option<Box<MNode>>,
    /// `undOvr` or `subSup`
    pub limloc: String,
}

/// Ordinary math boxes whose width, ascent or descent differs from their
/// contents. Each kind has a native OMML phantom and a LaTeX equivalent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathBoxKind {
    Ordinary,
    HorizontalPhantom,
    VerticalPhantom,
    Smash,
    SmashTop,
    SmashBottom,
}

/// The math AST.
#[derive(Debug, Clone, PartialEq)]
pub enum MNode {
    Lit(Lit),
    Row(Row),
    Group(Row),
    Frac(Row, Row),
    /// A stacked numerator and denominator without a fraction rule (m:f/noBar).
    NoBarFrac(Row, Row),
    /// Native function application: (function name, argument).
    Function(Row, Row),
    Sup(Box<MNode>, Box<MNode>),
    Sub(Box<MNode>, Box<MNode>),
    SubSup(Box<MNode>, Box<MNode>, Box<MNode>),
    Sqrt(Row),
    /// (index, radicand)
    Root(Row, Row),
    Nary(Nary),
    /// (base, accent char)
    Accent(Row, String),
    /// An overbar (`true`) or underbar (`false`).
    Bar(Row, bool),
    /// (open, close, body)
    Fenced(String, String, Row),
    /// function/operator with a lower limit, e.g. lim_{x\to0}
    LimLow(Box<MNode>, Box<MNode>),
    /// operator with an upper limit, e.g. \overset{a}{=}
    LimUpp(Box<MNode>, Box<MNode>),
    /// pre-scripts (m:sPre): (base, sub, sup)
    SPre(Box<MNode>, Option<Box<MNode>>, Option<Box<MNode>>),
    /// a boxed expression (m:borderBox)
    BorderBox(Row),
    /// An operator emulator, grouped without a visible border (m:box).
    Operator(Row),
    /// Invisible content retaining its width and vertical extent (m:phant).
    Phantom(Row),
    /// Visible or dimension-restricted math boxes (m:phant).
    MathBox(Row, MathBoxKind),
    /// an over/under brace group: (body, char, pos "top"/"bot")
    GroupChr(Row, String, String),
    /// rows of cells; `aligned` renders column-justified
    Matrix(Vec<Vec<Row>>, bool),
    /// Native equation-array rows, split at their alignment points.
    EquationArray(Vec<Vec<Row>>),
}

/// Functions whose subscript is rendered as an underscript limit.
fn is_limit_func(s: &str) -> bool {
    matches!(
        s,
        "lim" | "limsup" | "liminf" | "max" | "min" | "sup" | "inf" | "gcd" | "det"
    )
}

/// \big \Big \bigg \Bigg (+ l/r/m variants): manual delimiter sizing.
///
/// Returns (size, suffix); the sizing itself is visual-only, but the `l`/`r`
/// suffixes mark opening/closing delimiters that pair into an `m:d`.
fn big_delim(name: &str) -> Option<(&str, &str)> {
    for size in ["bigg", "Bigg", "big", "Big"] {
        if let Some(rest) = name.strip_prefix(size) {
            if matches!(rest, "" | "l" | "r" | "m") {
                return Some((size, rest));
            }
        }
    }
    None
}

/// `\not <cmd>`: the precomposed negated glyph for common relations.
fn negation(name: &str) -> Option<&'static str> {
    Some(match name {
        "le" | "leq" | "leqslant" => "≰",
        "ge" | "geq" | "geqslant" => "≱",
        "sim" => "≁",
        "cong" => "≇",
        "equiv" => "≢",
        "approx" => "≉",
        "in" => "∉",
        "ni" | "owns" => "∌",
        "subset" => "⊄",
        "supset" => "⊅",
        "subseteq" => "⊈",
        "supseteq" => "⊉",
        "mid" | "shortmid" => "∤",
        "parallel" | "shortparallel" => "∦",
        "preceq" => "⋠",
        "succeq" => "⋡",
        "models" | "vDash" => "⊭",
        _ => return None,
    })
}

/// `\not <char>`: precomposed negations for the single-char relations.
fn negation_char(c: char) -> Option<&'static str> {
    Some(match c {
        '<' => "≮",
        '>' => "≯",
        '=' => "≠",
        _ => return None,
    })
}

/// Escaped literals inside math: \{ \} \% \# \& \$ \_ and \| (norm bar).
fn cmd_literal(name: &str) -> Option<&'static str> {
    Some(match name {
        "{" => "{",
        "}" => "}",
        "|" => "‖",
        "%" => "%",
        "#" => "#",
        "&" => "&",
        "$" => "$",
        "_" => "_",
        "textasciitilde" => "~",
        "nobreakspace" => "\u{a0}",
        _ => return None,
    })
}

/// Old math font declarations (`{\rm Lik}`): (upright, bold, script).
fn math_style_decl(name: &str) -> Option<(bool, bool, Option<&'static str>)> {
    Some(match name {
        "rm" | "sf" | "tt" | "sc" => (true, false, None),
        "bf" => (false, true, None),
        "it" | "mit" => (false, false, None),
        "cal" => (false, false, Some("script")),
        _ => return None,
    })
}

/// mathtools/physics paired-delimiter macros: \abs{x} -> |x| etc.
fn paired_delim(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "abs" => ("|", "|"),
        "norm" => ("‖", "‖"),
        "ceil" => ("⌈", "⌉"),
        "floor" => ("⌊", "⌋"),
        "round" => ("⌊", "⌉"),
        "set" | "Set" => ("{", "}"),
        "ket" => ("|", "⟩"),
        "bra" => ("⟨", "|"),
        "braket" | "ip" | "inner" => ("⟨", "⟩"),
        _ => return None,
    })
}

/// Extensible (stretchy) arrows: \xrightarrow[under]{over} etc.
fn xarrow(name: &str) -> Option<&'static str> {
    Some(match name {
        "xrightarrow" => "→",
        "xleftarrow" => "←",
        "xRightarrow" => "⇒",
        "xLeftarrow" => "⇐",
        "xleftrightarrow" => "↔",
        "xLeftrightarrow" => "⇔",
        "xhookrightarrow" => "↪",
        "xhookleftarrow" => "↩",
        "xmapsto" => "↦",
        "xrightharpoonup" => "⇀",
        "xrightleftharpoons" => "⇌",
        _ => return None,
    })
}

fn matrix_delims(env: &str) -> Option<(&'static str, &'static str)> {
    Some(match env {
        "matrix" | "aligned" | "array" | "smallmatrix" | "align" | "alignat" | "flalign"
        | "gather" | "gathered" | "split" | "multlined" | "eqnarray" => ("", ""),
        "pmatrix" => ("(", ")"),
        "bmatrix" => ("[", "]"),
        "Bmatrix" => ("{", "}"),
        "vmatrix" => ("|", "|"),
        "Vmatrix" => ("‖", "‖"),
        "cases" => ("{", ""),
        _ => return None,
    })
}

/// Environments whose `&` is an alignment marker.
fn is_aligned_env(env: &str) -> bool {
    matches!(
        env,
        "aligned" | "align" | "alignat" | "flalign" | "split" | "eqnarray"
    )
}

// --------------------------------------------------------------------------- //
// Tokenizer
// --------------------------------------------------------------------------- //

/// A token: (type, value).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tok {
    Cmd(String),
    Newline,
    LBrace,
    RBrace,
    Caret,
    Underscore,
    Amp,
    Num(String),
    Char(char),
    Eof,
}

impl Tok {
    fn kind(&self) -> &'static str {
        match self {
            Tok::Cmd(_) => "cmd",
            Tok::Newline => "newline",
            Tok::LBrace => "{",
            Tok::RBrace => "}",
            Tok::Caret => "^",
            Tok::Underscore => "_",
            Tok::Amp => "&",
            Tok::Num(_) => "num",
            Tok::Char(_) => "char",
            Tok::Eof => "eof",
        }
    }
}

/// The minus sign TeX sets for `-` in math (a hyphen only inside `\text{}`).
pub const MINUS: &str = "\u{2212}";

/// Text-mode commands inside math.
fn is_text_mode(name: &str) -> bool {
    matches!(
        name,
        "text"
            | "mbox"
            | "textrm"
            | "textnormal"
            | "textsf"
            | "texttt"
            | "textsc"
            | "textbf"
            // Rust since 2.1.0 (the reference drops their blanks):
            // `\textit{ constant}` keeps its space, as in TeX
            | "textit"
            | "textsl"
            | "emph"
    )
}

/// Index past the `*` and `[<dimen>]` that may follow `\\` in `s`, from byte
/// `at`. (The markers are ASCII, so byte and code-point scans agree.)
pub fn skip_row_spacing(s: &str, at: usize) -> usize {
    let b = s.as_bytes();
    let mut i = at;
    if b.get(i) == Some(&b'*') {
        i += 1;
    }
    let mut k = i;
    while b.get(k) == Some(&b' ') {
        k += 1;
    }
    if b.get(k) == Some(&b'[') {
        if let Some(close) = s[k..].find(']') {
            if is_dimen(&s[k + 1..k + close]) {
                return k + close + 1;
            }
        }
    }
    i
}

/// [`skip_row_spacing`] over code points (the tokenizer's indices).
fn skip_row_spacing_chars(chars: &[char], at: usize) -> usize {
    let mut i = at;
    if chars.get(i) == Some(&'*') {
        i += 1;
    }
    let mut k = i;
    while chars.get(k) == Some(&' ') {
        k += 1;
    }
    if chars.get(k) == Some(&'[') {
        if let Some(close) = chars[k..].iter().position(|&c| c == ']') {
            let inner: String = chars[k + 1..k + close].iter().collect();
            if is_dimen(&inner) {
                return k + close + 1;
            }
        }
    }
    i
}

/// A TeX length such as `2pt`, `-.5ex`, `1.2em` or `\jot`.
pub fn is_dimen(s: &str) -> bool {
    let t = pystr::strip(s);
    if let Some(name) = t.strip_prefix('\\') {
        return pystr::is_all_alpha(name);
    }
    let num_end = t
        .find(|c: char| !(pystr::is_digit(c) || matches!(c, '.' | '-' | '+' | ' ')))
        .unwrap_or(t.len());
    let (num, unit) = t.split_at(num_end);
    num.chars().any(pystr::is_digit)
        && matches!(
            pystr::strip(unit),
            "pt" | "em" | "ex" | "mm" | "cm" | "in" | "bp" | "pc" | "sp" | "mu" | "dd" | "cc"
        )
}

pub fn tokenize(s: &str) -> Vec<Tok> {
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < n {
        let c = chars[i];
        if c == '\\' {
            let j = i + 1;
            if j < n && !pystr::is_alpha(chars[j]) {
                // control symbol: \{ \} \, \\ \; \! \| etc.
                if chars[j] == '\\' {
                    toks.push(Tok::Newline);
                    // `\\*` and the row-spacing argument `\\[2pt]` are layout
                    i = skip_row_spacing_chars(&chars, j + 1);
                } else {
                    toks.push(Tok::Cmd(chars[j].to_string()));
                    i = j + 1;
                }
            } else {
                let mut k = j;
                while k < n && pystr::is_alpha(chars[k]) {
                    k += 1;
                }
                let name: String = chars[j..k].iter().collect();
                i = k;
                while i < n && chars[i] == ' ' {
                    i += 1;
                }
                let text_mode = is_text_mode(&name);
                toks.push(Tok::Cmd(name));
                if text_mode && i < n && chars[i] == '{' {
                    // text-mode argument: its spaces are text (\text{ if })
                    if let Some(end) = group_end(&chars, i) {
                        toks.push(Tok::LBrace);
                        let inner: String = chars[i + 1..end].iter().collect();
                        toks.extend(tokenize_text(&inner));
                        toks.push(Tok::RBrace);
                        i = end + 1;
                    }
                }
            }
        } else if c == '{' {
            toks.push(Tok::LBrace);
            i += 1;
        } else if c == '}' {
            toks.push(Tok::RBrace);
            i += 1;
        } else if c == '^' {
            toks.push(Tok::Caret);
            i += 1;
        } else if c == '_' {
            toks.push(Tok::Underscore);
            i += 1;
        } else if c == '&' {
            toks.push(Tok::Amp);
            i += 1;
        } else if matches!(c, ' ' | '\n' | '\t') {
            i += 1;
        } else if pystr::is_digit(c) {
            let mut k = i;
            while k < n && (pystr::is_digit(chars[k]) || chars[k] == '.') {
                k += 1;
            }
            toks.push(Tok::Num(chars[i..k].iter().collect()));
            i = k;
        } else {
            toks.push(Tok::Char(c));
            i += 1;
        }
    }
    toks
}

/// Index of the `}` closing the group that opens at `chars[i] == '{'`.
fn group_end(chars: &[char], i: usize) -> Option<usize> {
    let mut depth = 0i64;
    let mut k = i;
    while k < chars.len() {
        let c = chars[k];
        if c == '\\' {
            k += 2;
            continue;
        }
        if c == '{' {
            depth += 1;
        } else if c == '}' {
            depth -= 1;
            if depth == 0 {
                return Some(k);
            }
        }
        k += 1;
    }
    None
}

/// `re.split(r"(?<!\\)\$", s)`: split on each `$` not preceded by `\`.
fn split_unescaped_dollars(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut prev: Option<char> = None;
    for (i, c) in s.char_indices() {
        if c == '$' && prev != Some('\\') {
            out.push(&s[start..i]);
            start = i + 1;
        }
        prev = Some(c);
    }
    out.push(&s[start..]);
    out
}

/// `re.split(r"([ \t\n]+)", s)` without the empty pieces: alternating runs of
/// ASCII blanks and of everything else.
fn split_ascii_blanks(s: &str) -> Vec<&str> {
    let is_blank = |c: char| matches!(c, ' ' | '\t' | '\n');
    let mut out = Vec::new();
    let mut start = 0;
    let mut cur: Option<bool> = None;
    for (i, c) in s.char_indices() {
        let b = is_blank(c);
        if cur.is_some_and(|x| x != b) {
            out.push(&s[start..i]);
            start = i;
        }
        cur = Some(b);
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// `re.search(r"\\[A-Za-z]+$", s)`: `s` ends in a control word. (`$` also
/// matches before a final newline, but only blank pieces hold newlines.)
fn ends_with_control_word(s: &str) -> bool {
    let head = s.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    head.len() < s.len() && head.ends_with('\\')
}

/// Tokens of a text-mode argument: like [`tokenize`], but a run of spaces is
/// a space character (except right after a control word, where TeX eats it),
/// and `$...$` inside is math.
fn tokenize_text(s: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    for (k, segment) in split_unescaped_dollars(s).into_iter().enumerate() {
        if k % 2 == 1 {
            // inside $...$
            out.extend(tokenize(segment));
            continue;
        }
        let mut prev = "";
        // ASCII whitespace only: a thin space (U+2009, from \, or \pmod) is a glyph
        for piece in split_ascii_blanks(segment) {
            if pystr::strip_chars(piece, " \t\n").is_empty() {
                if !ends_with_control_word(prev) {
                    out.push(Tok::Char(' '));
                }
            } else {
                out.extend(tokenize(piece));
            }
            prev = piece;
        }
    }
    out
}

// --------------------------------------------------------------------------- //
// Parser
// --------------------------------------------------------------------------- //

/// Nesting beyond this raises like Python's `RecursionError`.
const MAX_DEPTH: usize = 300;

struct Parser {
    toks: Vec<Tok>,
    i: usize,
    depth: usize,
    symbol_styles: SymbolStyleContext,
}

const STOP_NONE: &[&str] = &[];

impl Parser {
    fn peek(&self) -> Tok {
        self.toks.get(self.i).cloned().unwrap_or(Tok::Eof)
    }

    fn next(&mut self) -> Tok {
        match self.toks.get(self.i) {
            Some(t) => {
                self.i += 1;
                t.clone()
            }
            None => Tok::Eof,
        }
    }

    fn expect(&mut self, kind: &str) -> R<()> {
        if self.peek().kind() != kind {
            return Err(MathError::unsupported("syntax", format!("expected {kind}")));
        }
        self.next();
        Ok(())
    }

    fn enter(&mut self) -> R<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(MathError::Other {
                type_name: "RecursionError".into(),
                message: "maximum recursion depth exceeded".into(),
            });
        }
        Ok(())
    }

    // -- rows ------------------------------------------------------------- //

    fn parse_row(&mut self, stop: &[&str]) -> R<Row> {
        self.enter()?;
        let mut items = Vec::new();
        loop {
            let k = self.peek().kind();
            if k == "}" || k == "eof" || stop.contains(&k) {
                break;
            }
            let Some(atom) = self.parse_atom()? else {
                continue;
            };
            items.push(self.maybe_scripts(atom)?);
        }
        self.depth -= 1;
        Ok(Row(items))
    }

    /// A braced group or a single atom (command arguments).
    fn parse_group(&mut self) -> R<Row> {
        if self.peek() == Tok::LBrace {
            self.next();
            let row = self.parse_row(STOP_NONE)?;
            self.expect("}")?;
            return Ok(row);
        }
        Ok(Row(self.parse_atom()?.into_iter().collect()))
    }

    /// A group holding only `_{x}^{y}` scripts on an implicit empty base
    /// (the two arguments of `\sideset`).
    fn parse_scripts_group(&mut self) -> R<(Option<MNode>, Option<MNode>)> {
        if self.peek() == Tok::LBrace {
            self.next();
        }
        let mut sub = None;
        let mut sup = None;
        loop {
            match self.peek() {
                Tok::Underscore => {
                    self.next();
                    sub = Some(flatten(self.parse_group()?));
                }
                Tok::Caret => {
                    self.next();
                    sup = Some(flatten(self.parse_group()?));
                }
                _ => break,
            }
        }
        if self.peek() == Tok::RBrace {
            self.next();
        }
        Ok((sub, sup))
    }

    fn maybe_scripts(&mut self, base: MNode) -> R<MNode> {
        let mut sub: Option<MNode> = None;
        let mut sup: Option<MNode> = None;
        let mut explicit_limits = None;
        loop {
            match self.peek() {
                Tok::Cmd(name)
                    if matches!(name.as_str(), "limits" | "nolimits" | "displaylimits") =>
                {
                    // These modify the existing operator; parsing them as an
                    // empty atom attaches the following script to an empty
                    // base and makes Word display a placeholder box.
                    self.next();
                    explicit_limits = Some(name != "nolimits");
                }
                Tok::Caret => {
                    self.next();
                    sup = Some(flatten(self.parse_group()?));
                }
                Tok::Underscore => {
                    self.next();
                    sub = Some(flatten(self.parse_group()?));
                }
                _ => break,
            }
        }
        if let MNode::Nary(mut n) = base {
            n.sub = sub.map(Box::new);
            n.sup = sup.map(Box::new);
            if let Some(limits) = explicit_limits {
                n.limloc = if limits { "undOvr" } else { "subSup" }.into();
            }
            return Ok(MNode::Nary(n));
        }
        if let MNode::Lit(l) = &base {
            if l.upright
                && is_limit_func(&l.text)
                && sup.is_none()
                && explicit_limits != Some(false)
            {
                if let Some(sub) = sub {
                    return Ok(MNode::LimLow(Box::new(base), Box::new(sub)));
                }
            }
        }
        Ok(match (sub, sup) {
            (Some(b), Some(p)) => MNode::SubSup(Box::new(base), Box::new(b), Box::new(p)),
            (Some(b), None) => MNode::Sub(Box::new(base), Box::new(b)),
            (None, Some(p)) => MNode::Sup(Box::new(base), Box::new(p)),
            (None, None) => base,
        })
    }

    // -- atoms ------------------------------------------------------------ //

    fn parse_atom(&mut self) -> R<Option<MNode>> {
        self.enter()?;
        let t = self.next();
        let out = match t {
            Tok::LBrace => {
                let row = self.parse_row(STOP_NONE)?;
                self.expect("}")?;
                Some(MNode::Group(row))
            }
            Tok::Num(v) => Some(MNode::Lit(Lit::upright(v))),
            Tok::Char(c) => Some(char_atom(c)),
            Tok::Cmd(name) => Some(self.parse_command(&name)?),
            Tok::Caret | Tok::Underscore => {
                // script with no preceding base
                self.i -= 1;
                Some(MNode::Lit(Lit::new("")))
            }
            Tok::Newline | Tok::Amp => {
                return Err(MathError::unsupported("alignment", "stray & or \\\\"))
            }
            _ => None,
        };
        self.depth -= 1;
        Ok(out)
    }

    fn parse_command(&mut self, name: &str) -> R<MNode> {
        if name == "underline" {
            return Ok(MNode::Bar(self.parse_group()?, false));
        }
        if name == "mathop" {
            return Ok(MNode::Operator(self.parse_group()?));
        }
        if let Some(acc) = S::get(S::ACCENTS, name) {
            return Ok(MNode::Accent(self.parse_group()?, acc.into()));
        }
        if matches!(name, "frac" | "dfrac" | "tfrac" | "cfrac") {
            let num = self.parse_group()?;
            let den = self.parse_group()?;
            return Ok(MNode::Frac(num, den));
        }
        if name == "overbrace" || name == "overbracket" {
            return Ok(MNode::GroupChr(
                self.parse_group()?,
                "⏞".into(),
                "top".into(),
            ));
        }
        if name == "underbrace" || name == "underbracket" {
            return Ok(MNode::GroupChr(
                self.parse_group()?,
                "⏟".into(),
                "bot".into(),
            ));
        }
        if matches!(name, "binom" | "dbinom" | "tbinom") {
            let a = self.parse_group()?;
            let b = self.parse_group()?;
            let inner = MNode::NoBarFrac(a, b);
            return Ok(MNode::Fenced("(".into(), ")".into(), Row(vec![inner])));
        }
        if name == "sqrt" {
            if self.peek() == Tok::Char('[') {
                let index = self.parse_optional()?;
                return Ok(MNode::Root(index, self.parse_group()?));
            }
            return Ok(MNode::Sqrt(self.parse_group()?));
        }
        if let Some(op) = S::get(S::NARY, name) {
            let limloc = if matches!(name, "int" | "iint" | "iiint" | "oint") {
                "subSup"
            } else {
                "undOvr"
            };
            return Ok(MNode::Nary(Nary {
                op: op.into(),
                body: None,
                sub: None,
                sup: None,
                limloc: limloc.into(),
            }));
        }
        if let Some(l) = cmd_literal(name) {
            return Ok(MNode::Lit(Lit::upright(l)));
        }
        if let Some((_, suffix)) = big_delim(name) {
            match suffix {
                // an opening `\bigl <delim>` pairs with a closing `\bigr`/`\right`
                "l" => return self.parse_fenced(),
                "r" => return Err(MathError::unsupported("delimiter", "stray \\bigr")),
                // \big / \bigm: sizing is visual-only, the delimiter renders itself
                _ => return Ok(MNode::Lit(Lit::upright(self.read_delim()?))),
            }
        }
        if let Some((open, close)) = paired_delim(name) {
            if self.peek() == Tok::Char('*') {
                self.next(); // \abs*{x} auto-size form
            }
            return Ok(MNode::Fenced(
                open.into(),
                close.into(),
                self.parse_group()?,
            ));
        }
        if matches!(name, "dv" | "odv" | "pdv" | "dd") {
            return self.parse_derivative(name);
        }
        if let Some(arrow) = xarrow(name) {
            return self.parse_xarrow(arrow);
        }
        if name == "overset" || name == "stackrel" {
            let top = self.parse_group()?;
            let base = self.parse_group()?;
            return Ok(MNode::LimUpp(
                Box::new(flatten(base)),
                Box::new(flatten(top)),
            ));
        }
        if name == "underset" {
            let bot = self.parse_group()?;
            let base = self.parse_group()?;
            return Ok(MNode::LimLow(
                Box::new(flatten(base)),
                Box::new(flatten(bot)),
            ));
        }
        if name == "overunderset" {
            let top = self.parse_group()?;
            let bot = self.parse_group()?;
            let base = self.parse_group()?;
            return Ok(MNode::LimUpp(
                Box::new(MNode::LimLow(
                    Box::new(flatten(base)),
                    Box::new(flatten(bot)),
                )),
                Box::new(flatten(top)),
            ));
        }
        if name == "boxed" {
            return Ok(MNode::BorderBox(self.parse_group()?));
        }
        if name == "phantom" {
            return Ok(MNode::Phantom(self.parse_group()?));
        }
        if matches!(name, "hphantom" | "vphantom" | "mathord") {
            let kind = match name {
                "hphantom" => MathBoxKind::HorizontalPhantom,
                "vphantom" => MathBoxKind::VerticalPhantom,
                _ => MathBoxKind::Ordinary,
            };
            return Ok(MNode::MathBox(self.parse_group()?, kind));
        }
        if name == "genfrac" {
            let open = row_text(&self.parse_group()?);
            let close = row_text(&self.parse_group()?);
            let rule = row_text(&self.parse_group()?);
            self.parse_group()?; // math style
            let numerator = self.parse_group()?;
            let denominator = self.parse_group()?;
            let rule = pystr::strip(&rule);
            let frac = if rule.is_empty() {
                MNode::Frac(numerator, denominator)
            } else if zero_dimension(rule) {
                MNode::NoBarFrac(numerator, denominator)
            } else {
                return Err(MathError::unsupported(
                    "\\genfrac",
                    "nonzero or unrecognized rule thickness",
                ));
            };
            if open.is_empty() && close.is_empty() {
                return Ok(frac);
            }
            return Ok(MNode::Fenced(open, close, Row(vec![frac])));
        }
        if name == "prescript" {
            let sup = flatten(self.parse_group()?);
            let sub = flatten(self.parse_group()?);
            let base = flatten(self.parse_group()?);
            return Ok(MNode::SPre(
                Box::new(base),
                Some(Box::new(sub)),
                Some(Box::new(sup)),
            ));
        }
        if name == "sideset" {
            let (lsub, lsup) = self.parse_scripts_group()?;
            let (rsub, rsup) = self.parse_scripts_group()?;
            let Some(op) = self.parse_atom()? else {
                return Err(MathError::unsupported("sideset", "missing operator"));
            };
            let base = match (op, rsub, rsup) {
                (MNode::Nary(mut n), s, p) => {
                    n.sub = s.map(Box::new);
                    n.sup = p.map(Box::new);
                    MNode::Nary(n)
                }
                (b, Some(s), Some(p)) => MNode::SubSup(Box::new(b), Box::new(s), Box::new(p)),
                (b, Some(s), None) => MNode::Sub(Box::new(b), Box::new(s)),
                (b, None, Some(p)) => MNode::Sup(Box::new(b), Box::new(p)),
                (b, None, None) => b,
            };
            return Ok(MNode::SPre(
                Box::new(base),
                lsub.map(Box::new),
                lsup.map(Box::new),
            ));
        }
        if name == "pod" {
            return Ok(MNode::Fenced("(".into(), ")".into(), self.parse_group()?));
        }
        if name == "smash" {
            let kind = if self.peek() == Tok::Char('[') {
                match row_text(&self.parse_optional()?).as_str() {
                    "t" => MathBoxKind::SmashTop,
                    "b" => MathBoxKind::SmashBottom,
                    "tb" => MathBoxKind::Smash,
                    option => return Err(MathError::unsupported("smash option", option)),
                }
            } else {
                MathBoxKind::Smash
            };
            return Ok(MNode::MathBox(self.parse_group()?, kind));
        }
        if name == "idotsint" {
            return Ok(MNode::Row(Row(vec![
                MNode::Lit(Lit::upright("∫")),
                MNode::Lit(Lit::upright("⋯")),
                MNode::Lit(Lit::upright("∫")),
            ])));
        }
        if name == "not" {
            let neg = match self.peek() {
                Tok::Cmd(v) => negation(&v).map(str::to_string),
                Tok::Char(c) => negation_char(c).map(str::to_string),
                _ => None,
            };
            if let Some(glyph) = neg {
                self.next();
                return Ok(MNode::Lit(Lit::upright(glyph)));
            }
            // no precomposed glyph: overlay a combining long solidus
            return Ok(MNode::Accent(self.parse_group()?, "\u{338}".into()));
        }
        if is_text_mode(name) {
            // text inside math: a `-` there is a hyphen, not a minus sign
            let mut row = self.parse_group()?;
            text_hyphens(&mut row.0);
            return Ok(styled(row, true, name == "textbf", None));
        }
        if matches!(name, "mathrm" | "operatorname" | "operatorname*") {
            return Ok(styled(self.parse_group()?, true, false, None));
        }
        if matches!(name, "textit" | "textsl" | "emph") {
            return Ok(MNode::Group(self.parse_group()?));
        }
        if matches!(name, "mathbf" | "boldsymbol" | "bm") {
            return Ok(styled(self.parse_group()?, false, true, None));
        }
        if matches!(name, "increment" | "uppi") {
            let glyph = if name == "increment" { "∆" } else { "π" };
            return Ok(MNode::Lit(Lit {
                text: glyph.into(),
                math_style: Some(MathStyle::Plain),
                ..Lit::default()
            }));
        }
        // Generic alphabets use explicit project context, or unicode-math's
        // TeX defaults. Explicit up/it variants are context-independent.
        let symbol_style = match name {
            // These alphabets select a native math script, not normal text.
            // Use the same structural traversal as explicit symbol styles
            // so subscripts/fractions inherit it and inner alphabets win.
            "mathsf" => Some((MathStyle::Plain, Some("sans-serif"), false)),
            "mathtt" => Some((MathStyle::Plain, Some("monospace"), false)),
            "symup" => Some((MathStyle::Plain, None, false)),
            "symit" => Some((MathStyle::Italic, None, false)),
            "symbf" => Some((
                if self.symbol_styles.bold == BoldSymbolStyle::Iso {
                    MathStyle::BoldItalic
                } else {
                    MathStyle::Bold
                },
                None,
                self.symbol_styles.bold == BoldSymbolStyle::TeX,
            )),
            "symbfit" => Some((MathStyle::BoldItalic, None, false)),
            "symbfup" => Some((MathStyle::Bold, None, false)),
            "symbfsf" => Some((
                if self.symbol_styles.sans == SansSymbolStyle::Italic {
                    MathStyle::BoldItalic
                } else {
                    MathStyle::Bold
                },
                Some("sans-serif"),
                false,
            )),
            "symbfsfit" => Some((MathStyle::BoldItalic, Some("sans-serif"), false)),
            "symbfsfup" => Some((MathStyle::Bold, Some("sans-serif"), false)),
            _ => None,
        };
        if let Some((style, script, tex_bold)) = symbol_style {
            let mut row = self.parse_group()?;
            for item in &mut row.0 {
                apply_symbol_style(item, style, script, tex_bold);
            }
            // Only join the letters this alphabet styled. Combining untouched
            // operators with function names would turn `+\sin` into prose.
            return Ok(MNode::Group(merge_lits(row, |lit| {
                lit.math_style.is_some()
            })));
        }
        if name == "mathbb" {
            return Ok(styled(
                self.parse_group()?,
                true,
                false,
                Some("double-struck"),
            ));
        }
        if name == "openone" {
            // REVTeX builds an open numeral 1 from overlapping glyphs. Use
            // OMML's native double-struck numeral instead of TeX box layout.
            return Ok(styled(
                Row(vec![MNode::Lit(Lit::new("1"))]),
                true,
                false,
                Some("double-struck"),
            ));
        }
        if name == "mathcal" || name == "mathscr" {
            return Ok(styled(self.parse_group()?, false, false, Some("script")));
        }
        if name == "mathfrak" {
            return Ok(styled(self.parse_group()?, false, false, Some("fraktur")));
        }
        if name == "mathit" {
            return Ok(MNode::Group(self.parse_group()?));
        }
        if matches!(
            name,
            "mathbin" | "mathrel" | "mathopen" | "mathclose" | "mathpunct" | "mathinner"
        ) {
            // math-class wrappers only affect spacing -> render their content
            return Ok(MNode::Group(self.parse_group()?));
        }
        if name == "left" {
            return self.parse_fenced();
        }
        if name == "right" {
            return Err(MathError::unsupported("delimiter", "stray \\right"));
        }
        if name == "substack" {
            return self.parse_substack();
        }
        if name == "bmod" {
            // infix modulo: a \bmod n -> "a mod n"
            return Ok(MNode::Lit(Lit::upright("\u{2009}mod\u{2009}")));
        }
        if name == "pmod" {
            // \pmod{n} -> " (mod n)"
            let mut items = vec![MNode::Lit(Lit::upright("mod\u{2009}"))];
            items.push(MNode::Row(self.parse_group()?));
            let mod_row = Row(items);
            return Ok(MNode::Row(Row(vec![
                MNode::Lit(Lit::upright("\u{2009}")),
                MNode::Fenced("(".into(), ")".into(), mod_row),
            ])));
        }
        if S::is_function(name) {
            return Ok(MNode::Lit(Lit::upright(name)));
        }
        if let Some(v) = S::get(S::MATHBB, name) {
            return Ok(MNode::Lit(Lit::upright(v)));
        }
        if let Some(v) = S::get(S::SPACING, name) {
            return Ok(MNode::Lit(Lit::upright(v)));
        }
        // REVTeX declares these as aliases in revsymb4-2.sty. Resolve them
        // through the existing relation symbols so they retain native OMML.
        let symbol_name = match name {
            "alt" => "lesssim",
            "agt" => "gtrsim",
            _ => name,
        };
        if let Some(v) = S::get(S::SYMBOLS, symbol_name) {
            return Ok(MNode::Lit(Lit::upright(v)));
        }
        // bare delimiter commands (\lvert, \lceil, …) render as their char
        if let Some(d) = S::get(S::DELIMITERS, name) {
            return Ok(MNode::Lit(Lit::upright(d)));
        }
        if name == "begin" {
            return self.parse_environment();
        }
        if name == "end" {
            return Err(MathError::unsupported("environment", "stray \\end"));
        }
        if matches!(
            name,
            "displaystyle" | "textstyle" | "scriptstyle" | "limits" | "nolimits"
        ) {
            return Ok(MNode::Lit(Lit::new(""))); // styling hints we ignore
        }
        if matches!(name, "nonumber" | "notag" | "qedhere" | "xspace") {
            // \xspace from text/acronym macros contributes no math atom.
            return Ok(MNode::Lit(Lit::new("")));
        }
        if matches!(
            name,
            "hline" | "toprule" | "midrule" | "bottomrule" | "hdashline"
        ) {
            return Ok(MNode::Lit(Lit::new(""))); // array rules: no OMML equivalent
        }
        if matches!(name, "cline" | "cmidrule" | "noalign") {
            // \cmidrule(lr){2-3}: consume an optional (l/r/lr) trim modifier
            if self.peek() == Tok::Char('(') {
                while self.peek() != Tok::Eof && self.next() != Tok::Char(')') {}
            }
            if self.peek() == Tok::LBrace {
                self.parse_group()?;
            }
            return Ok(MNode::Lit(Lit::new("")));
        }
        if let Some((upright, bold, script)) = math_style_decl(name) {
            // declaration form {\rm ...}: style the rest of the current group
            let row = self.parse_row(STOP_NONE)?;
            return Ok(styled(row, upright, bold, script));
        }
        Err(MathError::unsupported(format!("\\{name}"), ""))
    }

    /// physics `\dv`/`\pdv`/`\odv`/`\dd` derivatives.
    fn parse_derivative(&mut self, name: &str) -> R<MNode> {
        let d = if name == "pdv" { "∂" } else { "d" };
        if name == "dd" {
            let mut lead = vec![MNode::Lit(Lit::upright(d))];
            if self.peek() == Tok::LBrace {
                lead.extend(self.parse_group()?.0);
            }
            return Ok(MNode::Group(Row(lead)));
        }
        let first = self.parse_group()?;
        let second = if self.peek() == Tok::LBrace {
            Some(self.parse_group()?)
        } else {
            None
        };
        let (num, den) = match second {
            Some(second) => {
                let mut num = vec![MNode::Lit(Lit::upright(d))];
                num.extend(first.0);
                let mut den = vec![MNode::Lit(Lit::upright(d))];
                den.extend(second.0);
                (Row(num), Row(den))
            }
            None => {
                let mut den = vec![MNode::Lit(Lit::upright(d))];
                den.extend(first.0);
                (Row(vec![MNode::Lit(Lit::upright(d))]), Row(den))
            }
        };
        Ok(MNode::Frac(num, den))
    }

    /// `\xrightarrow[under]{over}` -> a labelled arrow.
    fn parse_xarrow(&mut self, arrow: &str) -> R<MNode> {
        let under = if self.peek() == Tok::Char('[') {
            Some(self.parse_optional()?)
        } else {
            None
        };
        let over = self.parse_group()?;
        let base = MNode::Lit(Lit::upright(arrow));
        if let Some(under) = under.filter(|u| !u.0.is_empty()) {
            return Ok(MNode::SubSup(
                Box::new(base),
                Box::new(flatten(under)),
                Box::new(flatten(over)),
            ));
        }
        Ok(MNode::Sup(Box::new(base), Box::new(flatten(over))))
    }

    /// A `[...]` optional argument.
    fn parse_optional(&mut self) -> R<Row> {
        self.next(); // the '['
        let mut items = Vec::new();
        loop {
            match self.peek() {
                Tok::Char(']') => {
                    self.next();
                    break;
                }
                Tok::Eof => break,
                _ => {}
            }
            if let Some(atom) = self.parse_atom()? {
                items.push(self.maybe_scripts(atom)?);
            }
        }
        Ok(Row(items))
    }

    fn read_delim(&mut self) -> R<String> {
        match self.next() {
            Tok::Char(c) => {
                let s = c.to_string();
                Ok(S::get(S::DELIMITERS, &s).map_or(s.clone(), str::to_string))
            }
            Tok::Cmd(v) => S::get(S::DELIMITERS, &v)
                .or_else(|| S::get(S::SYMBOLS, &v))
                .map(str::to_string)
                .ok_or_else(|| MathError::unsupported(format!("delimiter \\{v}"), "")),
            _ => Err(MathError::unsupported("delimiter", "")),
        }
    }

    fn parse_fenced(&mut self) -> R<MNode> {
        let open = self.read_delim()?;
        let mut items = Vec::new();
        loop {
            match self.peek() {
                Tok::Eof => return Err(MathError::unsupported("delimiter", "unclosed \\left")),
                Tok::Cmd(v)
                    if v == "right" || big_delim(&v).is_some_and(|(_, suffix)| suffix == "r") =>
                {
                    self.next();
                    let close = self.read_delim()?;
                    return Ok(MNode::Fenced(open, close, Row(items)));
                }
                _ => {}
            }
            if let Some(atom) = self.parse_atom()? {
                items.push(self.maybe_scripts(atom)?);
            }
        }
    }

    /// `\substack{a \\ b \\ c}` -> a single-column matrix.
    fn parse_substack(&mut self) -> R<MNode> {
        if self.peek() == Tok::LBrace {
            self.next();
        }
        let mut rows: Vec<Vec<Row>> = vec![Vec::new()];
        let mut current: Vec<MNode> = Vec::new();
        loop {
            match self.peek() {
                Tok::RBrace | Tok::Eof => break,
                Tok::Newline => {
                    self.next();
                    rows.last_mut()
                        .unwrap()
                        .push(Row(std::mem::take(&mut current)));
                    rows.push(Vec::new());
                    continue;
                }
                _ => {}
            }
            if let Some(atom) = self.parse_atom()? {
                current.push(self.maybe_scripts(atom)?);
            }
        }
        rows.last_mut().unwrap().push(Row(current));
        if self.peek() == Tok::RBrace {
            self.next();
        }
        if rows
            .last()
            .is_some_and(|r| r.iter().all(|c| c.0.is_empty()))
        {
            rows.pop();
        }
        Ok(MNode::Matrix(rows, false))
    }

    fn parse_environment(&mut self) -> R<MNode> {
        let name_row = self.parse_group()?;
        let env = row_text(&name_row);
        let env = env.trim_end_matches('*').to_string();
        let Some((open, close)) = matrix_delims(&env) else {
            return Err(MathError::unsupported(format!("environment {env}"), ""));
        };
        if (env == "array" || env == "alignat") && self.peek() == Tok::LBrace {
            self.parse_group()?; // the column spec / column count
        }
        let mut rows: Vec<Vec<Row>> = vec![Vec::new()];
        let mut current: Vec<MNode> = Vec::new();
        loop {
            match self.peek() {
                Tok::Eof => {
                    return Err(MathError::unsupported(
                        "environment",
                        format!("unclosed {env}"),
                    ))
                }
                Tok::Cmd(v) if v == "end" => {
                    self.next();
                    self.parse_group()?; // {env}
                    rows.last_mut()
                        .unwrap()
                        .push(Row(std::mem::take(&mut current)));
                    break;
                }
                Tok::Amp => {
                    self.next();
                    rows.last_mut()
                        .unwrap()
                        .push(Row(std::mem::take(&mut current)));
                    continue;
                }
                Tok::Newline => {
                    self.next();
                    rows.last_mut()
                        .unwrap()
                        .push(Row(std::mem::take(&mut current)));
                    rows.push(Vec::new());
                    continue;
                }
                Tok::Cmd(v) if v == "cr" => {
                    // plain-TeX \cr ends a row too
                    self.next();
                    rows.last_mut()
                        .unwrap()
                        .push(Row(std::mem::take(&mut current)));
                    rows.push(Vec::new());
                    continue;
                }
                _ => {}
            }
            if let Some(atom) = self.parse_atom()? {
                current.push(self.maybe_scripts(atom)?);
            }
        }
        // drop a trailing empty row (from a final \\)
        if rows
            .last()
            .is_some_and(|r| r.iter().all(|c| c.0.is_empty()))
        {
            rows.pop();
        }
        let matrix = MNode::Matrix(rows, is_aligned_env(&env));
        if !open.is_empty() || !close.is_empty() {
            return Ok(MNode::Fenced(open.into(), close.into(), Row(vec![matrix])));
        }
        Ok(matrix)
    }
}

fn char_atom(c: char) -> MNode {
    if pystr::is_alpha(c) {
        MNode::Lit(Lit::new(c.to_string())) // italic by default in Word math
    } else if c == '-' {
        // TeX typesets `-` in math as the minus sign, not a hyphen
        MNode::Lit(Lit::upright(MINUS))
    } else if c == '~' {
        // LaTeX's active ~ expands to \nobreakspace, including in \text.
        MNode::Lit(Lit::upright("\u{a0}"))
    } else {
        MNode::Lit(Lit::upright(c.to_string()))
    }
}

/// Apply styling to every Lit leaf of a parsed group.
fn styled(mut row: Row, upright: bool, bold: bool, script: Option<&str>) -> MNode {
    for item in row.0.iter_mut() {
        apply_style(item, upright, bold, script);
    }
    MNode::Group(merge_lits(row, |_| true))
}

/// Join neighbouring leaves of the same style into one run, so `\mathrm{Beta}`
/// or an `\operatorname{rel}` is one word, not four separately spaced letters.
fn merge_lits(row: Row, may_merge: impl Fn(&Lit) -> bool) -> Row {
    let mut out: Vec<MNode> = Vec::with_capacity(row.0.len());
    for node in row.0 {
        if let (Some(MNode::Lit(prev)), MNode::Lit(cur)) = (out.last_mut(), &node) {
            if may_merge(prev)
                && may_merge(cur)
                && prev.upright == cur.upright
                && prev.bold == cur.bold
                && prev.script == cur.script
                && prev.math_style == cur.math_style
                && !prev.text.is_empty()
            {
                prev.text.push_str(&cur.text);
                continue;
            }
        }
        out.push(node);
    }
    Row(out)
}

/// Text inside `\text{...}` & co.: a `-` there is a hyphen.
fn text_hyphens(items: &mut [MNode]) {
    for item in items {
        match item {
            MNode::Lit(l) if l.text.contains(MINUS) => {
                l.text = l.text.replace(MINUS, "-");
            }
            MNode::Group(r) | MNode::Row(r) | MNode::Phantom(r) | MNode::MathBox(r, _) => {
                text_hyphens(&mut r.0)
            }
            _ => {}
        }
    }
}

fn apply_style(node: &mut MNode, upright: bool, bold: bool, script: Option<&str>) {
    match node {
        MNode::Lit(l) => {
            if upright {
                l.upright = true;
            }
            if bold {
                l.bold = true;
            }
            if let Some(s) = script.filter(|s| !s.is_empty()) {
                l.script = Some(s.to_string());
            }
        }
        MNode::Group(r)
        | MNode::Row(r)
        | MNode::Phantom(r)
        | MNode::MathBox(r, _)
        | MNode::Bar(r, _)
        | MNode::Operator(r) => {
            for item in r.0.iter_mut() {
                apply_style(item, upright, bold, script);
            }
        }
        _ => {}
    }
}

/// unicode-math alphabets affect letters/numerals/partial/nabla, not
/// arbitrary operators. Traverse scripts and fractions without flattening
/// their editable math structure.
fn apply_symbol_style(node: &mut MNode, style: MathStyle, script: Option<&str>, tex_bold: bool) {
    match node {
        MNode::Lit(l)
            if l.math_style.is_none()
                && l.script.is_none()
                // Preserve explicit inner alphabets and Latin text/operator
                // runs (ordinary Latin math letters are not upright).
                && (!l.upright || !l.text.chars().any(|c| c.is_ascii_alphabetic()))
                && l.text.chars().all(|c| {
                    c.is_ascii_alphanumeric()
                        || matches!(c as u32, 0x0391..=0x03A9 | 0x03B1..=0x03D6 | 0x03F0..=0x03F5)
                        || matches!(c, '∂' | '∇')
                }) =>
        {
            let style = if tex_bold
                && l.text.chars().all(|c| {
                    matches!(c as u32, 0x03B1..=0x03D6 | 0x03F0..=0x03F3 | 0x03F5) || c == '∂'
                }) {
                MathStyle::BoldItalic
            } else {
                style
            };
            l.upright = false;
            l.bold = matches!(style, MathStyle::Bold | MathStyle::BoldItalic);
            l.script = script.map(str::to_string);
            l.math_style = Some(if l.text.chars().all(|c| c.is_ascii_digit()) {
                // Unicode has no italic numeral alphabet.
                match style {
                    MathStyle::Bold | MathStyle::BoldItalic => MathStyle::Bold,
                    MathStyle::Plain | MathStyle::Italic => MathStyle::Plain,
                }
            } else {
                style
            });
        }
        MNode::Row(r)
        | MNode::Group(r)
        | MNode::Sqrt(r)
        | MNode::Accent(r, _)
        | MNode::Bar(r, _)
        | MNode::Fenced(_, _, r)
        | MNode::BorderBox(r)
        | MNode::Operator(r)
        | MNode::Phantom(r)
        | MNode::MathBox(r, _)
        | MNode::GroupChr(r, _, _) => {
            for item in &mut r.0 {
                apply_symbol_style(item, style, script, tex_bold);
            }
        }
        MNode::Frac(a, b) | MNode::NoBarFrac(a, b) | MNode::Root(a, b) | MNode::Function(a, b) => {
            for item in a.0.iter_mut().chain(b.0.iter_mut()) {
                apply_symbol_style(item, style, script, tex_bold);
            }
        }
        MNode::Sup(a, b) | MNode::Sub(a, b) | MNode::LimLow(a, b) | MNode::LimUpp(a, b) => {
            apply_symbol_style(a, style, script, tex_bold);
            apply_symbol_style(b, style, script, tex_bold);
        }
        MNode::SubSup(a, b, c) => {
            apply_symbol_style(a, style, script, tex_bold);
            apply_symbol_style(b, style, script, tex_bold);
            apply_symbol_style(c, style, script, tex_bold);
        }
        MNode::SPre(a, b, c) => {
            apply_symbol_style(a, style, script, tex_bold);
            for item in b.iter_mut().chain(c.iter_mut()) {
                apply_symbol_style(item, style, script, tex_bold);
            }
        }
        MNode::Nary(n) => {
            for item in n
                .body
                .iter_mut()
                .chain(n.sub.iter_mut())
                .chain(n.sup.iter_mut())
            {
                apply_symbol_style(item, style, script, tex_bold);
            }
        }
        MNode::Matrix(rows, _) | MNode::EquationArray(rows) => {
            for item in rows.iter_mut().flatten().flat_map(|r| &mut r.0) {
                apply_symbol_style(item, style, script, tex_bold);
            }
        }
        _ => {}
    }
}

/// A single-item row collapses to its item; otherwise it stays a Group.
fn flatten(mut row: Row) -> MNode {
    if row.0.len() == 1 {
        return row.0.pop().unwrap();
    }
    MNode::Group(row)
}

fn zero_dimension(value: &str) -> bool {
    // A literal zero needs no unit in TeX. Recognize physical and font-relative
    // dimensions, without treating a very small nonzero value as zero.
    let value = value.trim().replace('−', "-");
    let number = [
        "pt", "pc", "in", "bp", "cm", "mm", "dd", "cc", "sp", "em", "ex",
    ]
    .into_iter()
    .find_map(|unit| value.strip_suffix(unit))
    .unwrap_or(&value)
    .trim();
    !number.is_empty()
        && !number.contains(['e', 'E'])
        && number.contains('0')
        && number.chars().all(|c| matches!(c, '0' | '.' | '+' | '-'))
        && number.parse::<f64>().is_ok_and(|value| value == 0.0)
}

fn row_text(row: &Row) -> String {
    let mut out = String::new();
    for item in &row.0 {
        match item {
            MNode::Lit(l) => out.push_str(&l.text),
            MNode::Group(r) => out.push_str(&row_text(r)),
            _ => {}
        }
    }
    out
}

/// Parse a LaTeX math string into a math AST row.
pub fn parse(latex: &str) -> Result<Row, MathError> {
    parse_with_symbol_styles(latex, SymbolStyleContext::default())
}

pub(crate) fn has_generic_symbol_alphabet(latex: &str) -> bool {
    tokenize(latex).iter().any(
        |token| matches!(token, Tok::Cmd(name) if matches!(name.as_str(), "symbf" | "symbfsf")),
    )
}

/// Parse with caller-proven unicode-math bold/sans settings.
pub fn parse_with_symbol_styles(
    latex: &str,
    symbol_styles: SymbolStyleContext,
) -> Result<Row, MathError> {
    let mut p = Parser {
        toks: tokenize(latex),
        i: 0,
        depth: 0,
        symbol_styles,
    };
    let mut row = p.parse_row(STOP_NONE)?;
    if p.peek() != Tok::Eof {
        return Err(MathError::unsupported("syntax", "trailing tokens"));
    }
    attach_nary_bodies(&mut row);
    Ok(row)
}

/// +1 for a bare opening bracket leaf, -1 for a closing one, else 0.
fn bracket_delta(node: &MNode) -> i32 {
    match node {
        MNode::Lit(l) => match l.text.as_str() {
            "(" | "[" | "{" | "⟨" | "⌊" | "⌈" => 1,
            ")" | "]" | "}" | "⟩" | "⌋" | "⌉" => -1,
            _ => 0,
        },
        _ => 0,
    }
}

pub(crate) fn is_relation(text: &str) -> bool {
    matches!(
        text,
        "=" | "≠"
            | "<"
            | ">"
            | "≤"
            | "≥"
            | "≦"
            | "≧"
            | "≪"
            | "≫"
            | "≈"
            | "≃"
            | "≅"
            | "≡"
            | "∼"
            | "∝"
            | "→"
            | "←"
            | "↦"
            | "⇒"
            | "⟹"
            | "⇐"
            | "⇔"
            | "⟺"
            | "↔"
            | "∈"
            | "∉"
            | "⊂"
            | "⊆"
            | "⊃"
            | "⊇"
            | "≔"
            | "≜"
            | "≺"
            | "≻"
            | "⪯"
            | "⪰"
    )
}

/// True for a leaf that ends an n-ary operand at its level: a binary `+`/`−`,
/// a relation, punctuation, or a wide space (`\quad`).
fn ends_operand(node: &MNode) -> bool {
    let MNode::Lit(l) = node else {
        return false;
    };
    let t = pystr::strip(&l.text);
    if t.is_empty() {
        // `\quad`/`\qquad` (em spaces) separate formulas; thin spaces do not
        return l.text.contains('\u{2003}');
    }
    is_relation(t)
        || matches!(
            t,
            "+" | "\u{2212}" | "-" | "±" | "∓" | "," | ";" | ":" | "∣" | "|" | "." | "&"
        )
}

/// TeX reads `\sum_i e_i \sigma` as the sum of `e_i \sigma`: move each
/// n-ary operator's operand (up to the next binary operator or relation at
/// the same level) into its body. An empty `m:e` shows as a dotted
/// placeholder box in Word.
fn attach_nary_bodies(row: &mut Row) {
    let items = std::mem::take(&mut row.0);
    let mut out: Vec<MNode> = Vec::with_capacity(items.len());
    let mut iter = items.into_iter().peekable();
    while let Some(mut node) = iter.next() {
        if let MNode::Nary(n) = &mut node {
            if n.body.is_none() {
                let mut body: Vec<MNode> = Vec::new();
                // bare brackets are separate leaves: only break outside them,
                // and never swallow a closer that belongs to an outer group
                let mut depth = 0i32;
                while let Some(next) = iter.peek() {
                    match bracket_delta(next) {
                        1 => depth += 1,
                        -1 if depth == 0 => break,
                        -1 => depth -= 1,
                        _ if depth == 0 && ends_operand(next) => break,
                        _ => {}
                    }
                    body.push(iter.next().unwrap());
                }
                // leading thin spaces belong to the layout, not the operand
                while matches!(body.first(), Some(MNode::Lit(l)) if pystr::strip(&l.text).is_empty())
                {
                    out.push(body.remove(0));
                }
                if !body.is_empty() {
                    let mut inner = Row(body);
                    attach_nary_bodies(&mut inner); // nested sums
                    n.body = Some(Box::new(MNode::Row(inner)));
                }
            }
        }
        attach_in_children(&mut node);
        out.push(node);
    }
    row.0 = out;
}

fn attach_in_children(node: &mut MNode) {
    let one = |b: &mut Box<MNode>| attach_in_children(b);
    match node {
        MNode::Row(r)
        | MNode::Group(r)
        | MNode::Sqrt(r)
        | MNode::BorderBox(r)
        | MNode::Operator(r)
        | MNode::Phantom(r)
        | MNode::MathBox(r, _) => attach_nary_bodies(r),
        MNode::Accent(r, _)
        | MNode::Bar(r, _)
        | MNode::Fenced(_, _, r)
        | MNode::GroupChr(r, _, _) => attach_nary_bodies(r),
        MNode::Frac(a, b) | MNode::NoBarFrac(a, b) | MNode::Root(a, b) | MNode::Function(a, b) => {
            attach_nary_bodies(a);
            attach_nary_bodies(b);
        }
        MNode::Sup(a, b) | MNode::Sub(a, b) | MNode::LimLow(a, b) | MNode::LimUpp(a, b) => {
            one(a);
            one(b);
        }
        MNode::SubSup(a, b, c) => {
            one(a);
            one(b);
            one(c);
        }
        MNode::SPre(a, b, c) => {
            one(a);
            if let Some(b) = b {
                one(b);
            }
            if let Some(c) = c {
                one(c);
            }
        }
        MNode::Nary(n) => {
            for b in [&mut n.sub, &mut n.sup].into_iter().flatten() {
                one(b);
            }
        }
        MNode::Matrix(rows, _) | MNode::EquationArray(rows) => {
            for cell in rows.iter_mut().flatten() {
                attach_nary_bodies(cell);
            }
        }
        MNode::Lit(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected values below were produced by the Python reference (1.1.0).

    #[test]
    fn is_dimen_matches_the_reference() {
        for ok in [
            "2pt",
            "-.5ex",
            "1.2em",
            "\\jot",
            " 3 mm",
            "²pt",
            "\\jöt",
            "2 pt\u{a0}",
        ] {
            assert!(is_dimen(ok), "{ok:?}");
        }
        for bad in ["b", "2", "x pt", "", "\\"] {
            assert!(!is_dimen(bad), "{bad:?}");
        }
    }

    #[test]
    fn skip_row_spacing_matches_the_reference() {
        assert_eq!(skip_row_spacing("*[2pt]x", 0), 6);
        assert_eq!(skip_row_spacing("* [2pt]x", 0), 7);
        assert_eq!(skip_row_spacing("[b]x", 0), 0);
        assert_eq!(skip_row_spacing("  [1ex]", 0), 7);
        assert_eq!(skip_row_spacing("*x", 0), 1);
        assert_eq!(skip_row_spacing("[2pt", 0), 0);
        // byte offsets (Python: code point 3 -> 8)
        assert_eq!(skip_row_spacing("é\\\\[2pt]x", 4), 9);
        assert_eq!(
            skip_row_spacing_chars(&"é\\\\[2pt]x".chars().collect::<Vec<_>>(), 3),
            8
        );
    }

    #[test]
    fn text_mode_arguments_tokenize_their_spaces() {
        use Tok::*;
        let text = || Cmd("text".into());
        assert_eq!(
            tokenize(r"\text{ a  b }"),
            vec![
                text(),
                LBrace,
                Char(' '),
                Char('a'),
                Char(' '),
                Char('b'),
                Char(' '),
                RBrace
            ]
        );
        assert_eq!(
            tokenize(r"\text{\alpha b}"),
            vec![text(), LBrace, Cmd("alpha".into()), Char('b'), RBrace]
        );
        assert_eq!(
            tokenize(r"\text{a $x y$ b}"),
            vec![
                text(),
                LBrace,
                Char('a'),
                Char(' '),
                Char('x'),
                Char('y'),
                Char(' '),
                Char('b'),
                RBrace
            ]
        );
        assert_eq!(
            tokenize(r"\mbox {a b}"),
            vec![
                Cmd("mbox".into()),
                LBrace,
                Char('a'),
                Char(' '),
                Char('b'),
                RBrace
            ]
        );
        // an unclosed group tokenizes as math
        assert_eq!(
            tokenize(r"\text{a{b"),
            vec![text(), LBrace, Char('a'), LBrace, Char('b')]
        );
        // math mode drops blanks
        assert_eq!(
            tokenize(r"\mathrm{a b}"),
            vec![Cmd("mathrm".into()), LBrace, Char('a'), Char('b'), RBrace]
        );
    }

    #[test]
    fn em_space_ends_the_nary_operand_thin_space_does_not() {
        let body_len = |latex: &str| match &parse(latex).unwrap().0[0] {
            MNode::Nary(n) => match n.body.as_deref() {
                Some(MNode::Row(r)) => r.0.len(),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        assert_eq!(body_len(r"\sum_i e_i \quad x"), 1);
        assert_eq!(body_len(r"\sum_i e_i \qquad x"), 1);
        assert_eq!(body_len(r"\sum_i e_i \, x"), 3);
        assert_eq!(body_len(r"\sum_i e_i \; x"), 3);
    }
}
