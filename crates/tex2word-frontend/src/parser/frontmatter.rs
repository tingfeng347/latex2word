//! Front matter of journal classes and templates (port of
//! `frontend/frontmatter.py`).
//!
//! These `Builder` methods turn the title-page commands of the common classes
//! into document metadata (authors, affiliations, notes) or blocks:
//!
//! * authors with markers: `\author*[1]{...}` (sn-jnl, authblk), elsarticle
//!   `\author[a]{...\corref{c}}`, llncs `\inst`/`\orcidID`, NeurIPS
//!   `\And`/`\AND`, IEEE `\IEEEmembership`, ICML `\icmlauthor`;
//! * structured affiliations: acmart `\institution`/`\city`/`\country`,
//!   sn-jnl `\orgdiv`/`\orgname`/`\orgaddress`, elsarticle
//!   `organization={...},city={...}` and `\affil[1]{...}` labels;
//! * notes: amsart `\curraddr`/`\urladdr`/`\dedicatory`, elsarticle
//!   `\cortext`/`\fntext`, KOMA `\subtitle`/`\subject`/`\publishers`, ICML
//!   `\icmlcorrespondingauthor`;
//! * class-specific body commands: sn-jnl `\abstract{}`/`\bmhead`, KOMA
//!   `\addsec`/`\minisec`, IEEE `\appendices`, beamer frames, the `letter`
//!   class, moderncv entries.
//!
//! The preamble is scanned for every front-matter call ([`preamble_calls`]),
//! so templates that list several `\author`/`\affil` lines before
//! `\begin{document}` (authblk) keep all of them.

use std::collections::HashMap;
use tex2word_ir::pystr;
use tex2word_ir::re::{self, Flags};
use tex2word_ir::{Block, Emphasis, Footnote, Heading, Inline, LineBreak, Link, Paragraph};
use tex2word_latexwalker::{ContextDb, MacroSpec};
use tex2word_latexwalker::{Node, NodeKind};

use super::builder::Builder;
use super::helpers::*;

// Read these before the body. The first \maketitle consumes the column
// front matter, so the generic preamble fallback must not replay it.
pub(super) const ACM_TOPMATTER_COMMANDS: &[&str] = &[
    "author",
    "affiliation",
    "email",
    "orcid",
    "authornote",
    "authornotemark",
    "additionalaffiliation",
    "settopmatter",
    "ccsdesc",
    "keywords",
];

#[derive(Default)]
pub(super) struct AcmSigconf {
    anonymous: bool,
    authors_per_row: Option<usize>,
    groups: Vec<AcmAuthorGroup>,
    print_ccs: bool,
    ccs: Vec<Node>,
    pub(super) notes: Vec<Vec<Inline>>,
}

struct AcmCcsGroup {
    general: Vec<Inline>,
    specifics: Vec<Vec<Inline>>,
}

#[derive(Default)]
struct AcmAuthorGroup {
    authors: Vec<Vec<Inline>>,
    details: Vec<Vec<Inline>>,
    has_affiliation: bool,
}

impl AcmSigconf {
    pub(super) fn from_class_call(call: &str) -> Option<Self> {
        let (_, options) = call.split_once('[')?;
        let (options, _) = options.split_once(']')?;
        let mut format = "";
        let mut anonymous = false;
        for part in options.split(',').map(str::trim) {
            match part
                .split_once('=')
                .map(|(key, value)| (key.trim(), value.trim()))
            {
                Some(("format", value)) => format = value,
                Some(("anonymous", value)) => anonymous = value == "true",
                None if part == "anonymous" => anonymous = true,
                None if matches!(
                    part,
                    "sigconf"
                        | "manuscript"
                        | "acmsmall"
                        | "acmlarge"
                        | "acmtog"
                        | "siggraph"
                        | "sigplan"
                        | "sigchi"
                        | "sigchi-a"
                        | "acmengage"
                        | "acmcp"
                ) =>
                {
                    format = part
                }
                _ => {}
            }
        }
        (format == "sigconf").then(|| Self {
            anonymous,
            print_ccs: true,
            ..Self::default()
        })
    }
}

fn join_author_lines(lines: impl IntoIterator<Item = Vec<Inline>>) -> Vec<Inline> {
    let mut result = Vec::new();
    for line in lines {
        if !result.is_empty() {
            result.push(Inline::LineBreak(LineBreak::default()));
        }
        result.extend(line);
    }
    result
}

/// Block-level commands handled by [`Builder::front_matter`].
const FRONT_MATTER: &[&str] = &[
    "title",
    "column",
    "author",
    "authornote",
    "authornotemark",
    "additionalaffiliation",
    "affil",
    "affiliation",
    "institute",
    "address",
    "email",
    "ead",
    "orcid",
    "orcidID",
    "keywords",
    "curraddr",
    "urladdr",
    "dedicatory",
    "dedication",
    "subtitle",
    "subject",
    "titlehead",
    "publishers",
    "uppertitleback",
    "lowertitleback",
    "extratitle",
    "cortext",
    "fntext",
    "abstract",
    "icmltitle",
    "icmlauthor",
    "icmlaffiliation",
    "icmlcorrespondingauthor",
    "icmlkeywords",
    "icmlsetsymbol",
    "icmltitlerunning",
    "printAffiliationsAndNotice",
    "authorrunning",
    "titlerunning",
    "IEEEpeerreviewmaketitle",
    "appendices",
    "bmhead",
    "addsec",
    "addchap",
    "addpart",
    "minisec",
    "frametitle",
    "framesubtitle",
    "frame",
    "titlepage",
    "opening",
    "closing",
    "ps",
    "cc",
    "encl",
    "signature",
    "name",
    "makecvtitle",
    "moderncvstyle",
    "moderncvcolor",
    "phone",
    "mobile",
    "homepage",
    "social",
    "extrainfo",
    "photo",
    "cventry",
    "cvitem",
    "cvitemwithcomment",
    "cvlistitem",
    "cvdoubleitem",
    "cvlistdoubleitem",
    "cvline",
    "acmConference",
    "acmYear",
    "acmDOI",
    "acmISBN",
    "acmBooktitle",
    "acmPrice",
    "copyrightyear",
    "setcopyright",
    "ccsdesc",
    "settopmatter",
    "received",
    "keywordsname",
    "shortauthors",
    "tnotemark",
    "tnotetext",
    "cormark",
    "fnmark",
    "nonumnote",
    "credit",
    "printcredits",
];

/// CAS's trailing author options and detached marks are class semantics, not
/// the argument convention of an ordinary article's author command.
pub(crate) const CAS_COMMANDS: &[(&str, &str)] = &[
    ("author", "[{["),
    ("shortauthors", "{"),
    ("tnotemark", "["),
    ("tnotetext", "[{"),
    ("cormark", "["),
    ("fnmark", "["),
    ("nonumnote", "{"),
    ("credit", "{"),
    ("printcredits", ""),
];

fn is_revtex(class: &str) -> bool {
    matches!(class, "revtex4" | "revtex4-1" | "revtex4-2")
}

pub(crate) fn configure_context(ctx: &mut ContextDb, class: &str) {
    if is_revtex(class) {
        ctx.add_context_category(
            "tex2word-revtex",
            [
                MacroSpec::new("altaffiliation", "[{"),
                MacroSpec::new("email", "[{"),
                MacroSpec::new("homepage", "[{"),
                MacroSpec::new("collaboration", "{"),
                MacroSpec::new("preprint", "{"),
            ],
            [],
            [],
            true,
        );
    }
    if class == "thuthesis" {
        ctx.add_context_category(
            "tex2word-thuthesis",
            [
                MacroSpec::new("thusetup", "{"),
                MacroSpec::new("copyrightpage", "["),
                MacroSpec::new("statement", "["),
            ],
            [],
            [],
            true,
        );
    }
    if !is_cas_class(class) {
        return;
    }
    ctx.add_context_category(
        "tex2word-cas",
        CAS_COMMANDS
            .iter()
            .map(|&(name, spec)| MacroSpec::new(name, spec)),
        [],
        [],
        true,
    );
}

/// Only literal keyword lists in the matching abstract have a proven target.
/// Reject the whole call when any key or value needs TeX execution.
fn thuthesis_keyword_setting(node: &Node, key: &str) -> Option<Vec<String>> {
    let groups = brace_groups(node);
    let [payload] = groups.as_slice() else {
        return None;
    };
    let settings = kv_list(&latex_of(payload));
    let mut keywords = None;
    for (name, value) in settings {
        if name != key {
            return None;
        }
        let value = value?;
        if value
            .chars()
            .any(|c| matches!(c, '\\' | '$' | '#' | '%' | '&' | '^' | '_' | '~'))
        {
            return None;
        }
        let mut terms = Vec::new();
        for (term, value) in kv_list(&strip_braces(&value)) {
            if value.is_some() {
                return None;
            }
            let term = strip_braces(&term);
            if !term.is_empty() {
                terms.push(term);
            }
        }
        keywords = Some(terms);
    }
    keywords
}

pub(crate) fn is_cas_class(class: &str) -> bool {
    matches!(class, "cas-sc" | "cas-dc")
}

#[derive(Default)]
pub(crate) struct CasFrontMatter {
    current_author: Option<usize>,
    author_name: Vec<Inline>,
    credits: Vec<Block>,
    cor_marks: HashMap<String, String>,
    fn_marks: HashMap<String, String>,
}

/// Seed named CAS marks from declaration order before authors are rendered.
/// CAS samples commonly put \\corref/\\fnref inside an author before the
/// corresponding \\cortext/\\fntext declarations.
pub(crate) fn seed_cas_named_marks(cas: &mut CasFrontMatter, source: &str) {
    // Ignore ordinary TeX line comments while looking for declarations.
    // This avoids a commented-out `\cortext[...]` consuming the next mark.
    let source = source
        .lines()
        .map(|line| {
            let bytes = line.as_bytes();
            let mut cut = None;
            for (i, &b) in bytes.iter().enumerate() {
                if b != b'%' {
                    continue;
                }
                let mut slashes = 0usize;
                let mut j = i;
                while j > 0 && bytes[j - 1] == b'\\' {
                    slashes += 1;
                    j -= 1;
                }
                if slashes % 2 == 0 {
                    cut = Some(i);
                    break;
                }
            }
            &line[..cut.unwrap_or(line.len())]
        })
        .collect::<Vec<_>>()
        .join("\n");
    fn seed(map: &mut HashMap<String, String>, source: &str, command: &str, prefix: &str) {
        let needle = format!("\\{command}");
        let mut rest = source;
        while let Some(pos) = rest.find(&needle) {
            let after = &rest[pos + needle.len()..];
            let after = after.trim_start();
            let Some(after) = after.strip_prefix('[') else {
                rest = after;
                continue;
            };
            let Some(end) = after.find(']') else {
                break;
            };
            let labels = &after[..end];
            for label in labels.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if label.chars().all(|c| c.is_ascii_digit()) || map.contains_key(label) {
                    continue;
                }
                let mark = if prefix == "cor" {
                    match map.len() {
                        0 => "∗",
                        1 => "∗∗",
                        2 => "∗∗∗",
                        _ => "∗",
                    }
                    .to_string()
                } else {
                    (map.len() + 1).to_string()
                };
                map.insert(label.to_string(), mark);
            }
            rest = &after[end + 1..];
        }
    }
    seed(&mut cas.cor_marks, &source, "cortext", "cor");
    seed(&mut cas.fn_marks, &source, "fntext", "fn");
}

/// Whether `\name` is a front-matter command (`name in FRONT_MATTER`).
pub(crate) fn is_front_matter(name: &str) -> bool {
    FRONT_MATTER.contains(&name)
}

// (the argument specs of these commands are part of the generated
// `CONTEXT_MACROS` table in `parser/mod.rs`)

/// Affiliation sub-fields: their contents are joined with ", ".
const AFFIL_PARTS: &[&str] = &[
    "institution",
    "department",
    "streetaddress",
    "city",
    "state",
    "postcode",
    "country",
    "orgdiv",
    "orgname",
    "orgaddress",
    "street",
    "position",
];

/// Name parts and similar wrappers that just contribute their content.
fn is_transparent(name: &str) -> bool {
    matches!(name, "fnm" | "sur" | "pfx" | "sfx" | "spfx" | "dgr") || AFFIL_PARTS.contains(&name)
}

/// Commands that carry no visible content in Word.
const SILENT: &[&str] = &[
    "icmlkeywords",
    "icmlsetsymbol",
    "icmltitlerunning",
    "printAffiliationsAndNotice",
    "authorrunning",
    "titlerunning",
    "IEEEpeerreviewmaketitle",
    "titlepage",
    "makecvtitle",
    "moderncvstyle",
    "moderncvcolor",
    "photo",
    "acmConference",
    "acmYear",
    "acmDOI",
    "acmISBN",
    "acmBooktitle",
    "acmPrice",
    "copyrightyear",
    "setcopyright",
    "ccsdesc",
    "settopmatter",
    "received",
    "keywordsname",
    "column",
];

/// Commands worth recovering from the preamble, with how many `{}` groups
/// they take.
const PREAMBLE_CALLS: &[(&str, usize)] = &[
    ("title", 1),
    ("subtitle", 1),
    ("author", 1),
    ("authornote", 1),
    ("authornotemark", 0),
    ("additionalaffiliation", 1),
    ("settopmatter", 1),
    ("ccsdesc", 1),
    ("date", 1),
    ("keywords", 1),
    ("institute", 1),
    ("affiliation", 1),
    ("affil", 1),
    ("address", 1),
    ("email", 1),
    ("orcid", 1),
    ("subject", 1),
    ("titlehead", 1),
    ("publishers", 1),
    ("dedication", 1),
    ("name", 2),
    ("phone", 1),
    ("mobile", 1),
    ("homepage", 1),
    ("social", 1),
    ("extrainfo", 1),
    ("signature", 1),
];

lazy_re!(KV_RE, r"^\s*[A-Za-z]+\s*=");

static PREAMBLE_CALL_RE: std::sync::LazyLock<re::Regex> = std::sync::LazyLock::new(|| {
    let mut names: Vec<&str> = PREAMBLE_CALLS.iter().map(|(n, _)| *n).collect();
    // sorted(..., key=len, reverse=True): a stable sort, longest first
    names.sort_by_key(|n| std::cmp::Reverse(n.chars().count()));
    re::compile(
        &format!(r"\\({})(?![A-Za-z@])", names.join("|")),
        Flags::NONE,
    )
});

/// `(name, call source)` for every front-matter command in the preamble, in
/// order (several `\author`/`\affil` lines included). Mentions inside
/// definitions (`\renewcommand{\title}`) have no argument and are skipped.
pub(crate) fn preamble_calls(preamble: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let b = preamble.as_bytes();
    for m in PREAMBLE_CALL_RE.find_iter(preamble) {
        let name = m.group_str(1).to_string();
        let want = PREAMBLE_CALLS
            .iter()
            .find(|(n, _)| *n == name)
            .map_or(0, |(_, k)| *k);
        let mut i = m.end();
        if i < b.len() && b[i] == b'*' {
            i += 1;
        }
        let mut groups = 0;
        while groups < want {
            let mut j = i;
            while j < b.len() && matches!(b[j], b' ' | b'\t' | b'\n') {
                j += 1;
            }
            if j < b.len() && b[j] == b'[' {
                let Some(close) = balanced_end(preamble, j, '[', ']') else {
                    break;
                };
                i = close + 1;
                continue;
            }
            if j < b.len() && b[j] == b'{' {
                let Some(close) = balanced_end(preamble, j, '{', '}') else {
                    break;
                };
                i = close + 1;
                groups += 1;
                continue;
            }
            break;
        }
        if groups == want {
            // CAS permits a second optional group after the author's name.
            // Keep it with the recovered call; class-specific context decides
            // whether it is an argument.
            if matches!(name.as_str(), "author" | "authornotemark") {
                let j = i + preamble[i..].len() - preamble[i..].trim_start().len();
                if b.get(j) == Some(&b'[') {
                    if let Some(close) = balanced_end(preamble, j, '[', ']') {
                        i = close + 1;
                    }
                }
            }
            out.push((name, preamble[m.start()..i].to_string()));
        }
    }
    out
}

/// Byte index of the delimiter closing the one at `i` (`_balanced_end`).
fn balanced_end(s: &str, i: usize, op: char, cl: char) -> Option<usize> {
    let mut depth = 0i64;
    let mut chars = s[i..].char_indices();
    while let Some((off, c)) = chars.next() {
        if c == '\\' {
            chars.next(); // skip the escaped character
            continue;
        }
        if c == op {
            depth += 1;
        } else if c == cl {
            depth -= 1;
            if depth == 0 {
                return Some(i + off);
            }
        }
    }
    None
}

fn sup(text: &str) -> Inline {
    Inline::Emphasis(Emphasis {
        inlines: vec![Inline::text(text)],
        kind: "superscript".into(),
    })
}

fn emph(inlines: Vec<Inline>, kind: &str) -> Inline {
    Inline::Emphasis(Emphasis {
        inlines,
        kind: kind.into(),
    })
}

fn para(inlines: Vec<Inline>) -> Block {
    Block::Paragraph(Paragraph {
        inlines,
        align: None,
        indent: None,
    })
}

fn unnumbered_heading(level: i64, inlines: Vec<Inline>, part: bool) -> Block {
    Block::Heading(Heading {
        level,
        inlines,
        numbered: false,
        part,
        ..Default::default()
    })
}

fn orcid_link(oid: &str, url: String) -> Vec<Inline> {
    vec![Inline::Link(Link {
        inlines: vec![Inline::text(format!("ORCID: {oid}"))],
        url,
        anchor: None,
    })]
}

/// Join the non-empty `parts` with `sep`.
fn join(parts: &[Vec<Inline>], sep: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for (i, p) in parts.iter().filter(|p| !p.is_empty()).enumerate() {
        if i > 0 {
            out.push(Inline::text(sep));
        }
        out.extend(p.iter().cloned());
    }
    out
}

fn blank(n: &Node) -> bool {
    match &n.kind {
        NodeKind::Chars { chars } => pystr::strip(chars).is_empty(),
        NodeKind::Comment { .. } => true,
        _ => false,
    }
}

fn top_level_split(s: &str, sep: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut buf = String::new();
    let mut depth = 0i64;
    for c in s.chars() {
        if c == '{' {
            depth += 1;
        } else if c == '}' {
            depth -= 1;
        }
        if c == sep && depth == 0 {
            parts.push(std::mem::take(&mut buf));
        } else {
            buf.push(c);
        }
    }
    parts.push(buf);
    parts
}

fn kv_value(part: &str) -> String {
    let value = part.split_once('=').map_or("", |(_, v)| v);
    let mut value = pystr::strip(value);
    if value.starts_with('{') && value.ends_with('}') && !value.is_empty() {
        // value[1:-1]: a lone "{" leaves ""
        value = if value.len() >= 2 {
            &value[1..value.len() - 1]
        } else {
            ""
        };
    }
    pystr::strip(value).to_string()
}

/// The first `[...]` argument as plain text (None if absent).
fn opt_arg(node: &Node) -> Option<String> {
    argnlist(node)
        .iter()
        .flatten()
        .find(|a| is_bracket_group(a))
        .map(|a| pystr::strip(&chars_of(a.nodelist().unwrap_or(&[]))).to_string())
}

fn indexed_opt_arg(node: &Node, index: usize) -> Option<String> {
    argnlist(node)
        .get(index)
        .and_then(Option::as_ref)
        .filter(|a| is_bracket_group(a))
        .map(|a| pystr::strip(&chars_of(a.nodelist().unwrap_or(&[]))).to_string())
}

fn append_mark(inlines: &mut Vec<Inline>, mark: &str) {
    if mark.is_empty() || inlines.is_empty() {
        return;
    }
    let separator = if matches!(inlines.last(), Some(Inline::Emphasis(e)) if e.kind == "superscript")
    {
        ","
    } else {
        ""
    };
    inlines.push(sup(&format!("{separator}{mark}")));
}

fn starred(node: &Node) -> bool {
    argnlist(node)
        .iter()
        .flatten()
        .any(|a| a.chars() == Some("*"))
}

/// Split at `\and`, `\And` and `\AND` (several authors).
fn segments(nodes: &[Node]) -> Vec<Vec<Node>> {
    let mut out: Vec<Vec<Node>> = vec![Vec::new()];
    for n in nodes {
        if matches!(n.macroname(), Some("and" | "And" | "AND")) {
            out.push(Vec::new());
        } else if let Some(last) = out.last_mut() {
            last.push(n.clone());
        }
    }
    out.retain(|s| s.iter().any(|x| !blank(x)));
    out
}

impl Builder {
    /// thuthesis.cls emits each language's keyword list at its abstract end.
    /// Work only on direct calls: nested groups have their own TeX scope.
    pub(crate) fn thuthesis_abstract_blocks(
        &mut self,
        nodes: &[Node],
        starred: bool,
    ) -> Vec<Block> {
        let key = if starred { "keywords*" } else { "keywords" };
        if !nodes
            .iter()
            .any(|node| node.macroname() == Some("thusetup"))
        {
            return self.blocks(nodes);
        }
        // Only native pure text/font commands have known scope here. Unknown
        // direct macros may be aliases for group or control-flow operations.
        if let Some(name) = nodes.iter().filter_map(Node::macroname).find(|name| {
            *name != "thusetup"
                && emphasis_kind(name).is_none()
                && emphasis_decl(name).is_none()
                && !is_font_reset(name)
                && font_size_hp(name).is_none()
                && !matches!(*name, "par" | "noindent" | "indent" | "TeX" | "LaTeX")
        }) {
            self.report.warn("thusetup", format!(
                "cannot prove keyword scope across direct macro \\{name}; preserving all setup calls in the abstract"
            ));
            return self.blocks(nodes);
        }
        let mut keywords = None;
        let mut body = Vec::with_capacity(nodes.len());
        for node in nodes {
            if node.macroname() == Some("thusetup") {
                let Some(terms) = thuthesis_keyword_setting(node, key) else {
                    self.report.warn("thusetup", format!(
                        "cannot prove a literal {key} setting in this abstract; preserving all setup calls in the abstract"
                    ));
                    return self.blocks(nodes);
                };
                keywords = Some(terms);
            } else {
                body.push(node.clone());
            }
        }
        let mut blocks = self.blocks(&body);
        if let Some(terms) = keywords {
            let mut inlines = if starred {
                vec![
                    emph(vec![Inline::text("Keywords:")], "bold"),
                    Inline::text(" "),
                ]
            } else {
                vec![Inline::text("关键词：")]
            };
            for (index, term) in terms.iter().enumerate() {
                if index > 0 {
                    inlines.push(Inline::text(if starred { "; " } else { "；" }));
                }
                inlines.extend(self.fragment_inlines(term));
            }
            blocks.push(para(inlines));
        }
        blocks
    }

    fn cas_mark(&mut self, kind: &str, labels: &str) -> String {
        labels
            .split(',')
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .map(|label| {
                if kind == "fnmark" {
                    return label.to_string();
                }
                match label.parse::<usize>() {
                    Ok(count @ 1..=3) => if kind == "tnotemark" { "⋆" } else { "∗" }.repeat(count),
                    _ => {
                        self.report.warn(kind, format!("CAS mark {label:?} is not a supported numeric mark (1–3); the label is preserved as text"));
                        label.to_string()
                    }
                }
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    fn cas_named_marks(&mut self, kind: &str, labels: &str) -> String {
        let map = if kind == "cormark" {
            &mut self.cas_frontmatter.cor_marks
        } else {
            &mut self.cas_frontmatter.fn_marks
        };
        labels
            .split(',')
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .map(|label| {
                if let Some(mark) = map.get(label) {
                    return mark.clone();
                }
                let mark = if kind == "cormark" {
                    match map.len() {
                        0 => "∗",
                        1 => "∗∗",
                        2 => "∗∗∗",
                        _ => "∗",
                    }
                    .to_string()
                } else {
                    (map.len() + 1).to_string()
                };
                map.insert(label.to_string(), mark.clone());
                mark
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    fn cas_author_options(&mut self, node: &Node, author: &mut Vec<Inline>) {
        let Some(options) = indexed_opt_arg(node, 2) else {
            return;
        };
        for option in top_level_split(&options, ',') {
            let Some((key, _)) = option.split_once('=') else {
                if !option.trim().is_empty() {
                    self.report.warn(
                        "author",
                        format!("unrecognized CAS author option {option:?}"),
                    );
                }
                continue;
            };
            let value = kv_value(&option);
            if value.is_empty() {
                continue;
            }
            match key.trim() {
                "prefix" => {
                    let mut prefix = self.fragment_inlines(&value);
                    prefix.push(Inline::text(" "));
                    prefix.append(author);
                    *author = prefix;
                }
                "suffix" | "degree" => {
                    author.push(Inline::text(", "));
                    author.extend(self.fragment_inlines(&value));
                }
                "orcid" => self.meta.affiliations.push(orcid_link(&value, format!("https://orcid.org/{value}"))),
                "role" => {
                    author.push(Inline::text(" ("));
                    author.extend(self.fragment_inlines(&value));
                    author.push(Inline::text(")"));
                }
                "type" if value == "author" => {}
                "type" if value == "editor" => {
                    let mut note = vec![Inline::text("Editor: ")];
                    note.extend(author.iter().cloned());
                    self.front_note(note);
                }
                "auid" | "bioid" => {} // internal class identifiers
                "style" if value == "normal" => {}
                "anon" | "deceased" | "collab" if value == "false" => {}
                _ => self.report.warn("author", format!("CAS author option {}={value:?} is not represented; author text is retained", key.trim())),
            }
        }
    }

    fn cas_matter(&mut self, node: &Node, last: &[Node]) -> Option<Vec<Block>> {
        if !is_cas_class(&self.doc_class) {
            return None;
        }
        let name = node.macroname().unwrap_or("");
        match name {
            "title" => {
                // [mode=title] configures CAS's title, unlike article's short title.
                self.meta.title = Some(self.fm_inl(last));
            }
            "shortauthors" => {
                let authors = self.fm_inl(last);
                if !authors.is_empty() {
                    self.report.warn(name, "CAS running-author header is not represented separately; full author metadata is retained");
                }
            }
            "tnotemark" | "cormark" | "fnmark" => {
                let raw = opt_arg(node).unwrap_or_default();
                let mark = self.cas_mark(name, &raw);
                if name == "tnotemark" {
                    if let Some(title) = &mut self.meta.title {
                        append_mark(title, &mark);
                    }
                } else if let Some(author) = self
                    .cas_frontmatter
                    .current_author
                    .and_then(|i| self.meta.authors.get_mut(i))
                {
                    append_mark(author, &mark);
                }
            }
            "tnotetext" | "nonumnote" => {
                let inlines = self.fm_inl(last);
                if !inlines.is_empty() {
                    let mut note = Vec::new();
                    if name == "tnotetext" {
                        let mark = self.cas_mark("tnotemark", &opt_arg(node).unwrap_or_default());
                        if !mark.is_empty() {
                            note.extend([sup(&mark), Inline::text(" ")]);
                        }
                    }
                    note.extend(inlines);
                    self.front_note(note);
                }
            }
            "credit" => {
                let credit = self.fm_inl(last);
                if !credit.is_empty() {
                    let mut inlines = Vec::new();
                    if !self.cas_frontmatter.author_name.is_empty() {
                        inlines.push(emph(self.cas_frontmatter.author_name.clone(), "bold"));
                        inlines.push(Inline::text(": "));
                    }
                    inlines.extend(credit);
                    self.cas_frontmatter.credits.push(para(inlines));
                }
            }
            "printcredits" => {
                let credits = std::mem::take(&mut self.cas_frontmatter.credits);
                if credits.is_empty() {
                    return Some(Vec::new());
                }
                let mut blocks = vec![unnumbered_heading(
                    1,
                    vec![Inline::text("CRediT authorship contribution statement")],
                    false,
                )];
                blocks.extend(credits);
                return Some(blocks);
            }
            _ => return None,
        }
        Some(Vec::new())
    }

    fn fm_inl(&mut self, nodes: &[Node]) -> Vec<Inline> {
        let inl = self.inlines(nodes);
        clean_inlines(inl, true)
    }

    /// An affiliation: sub-fields (`\institution{..}\city{..}`) are joined
    /// with ", " unless the source already separates them.
    fn affil_inlines(&mut self, nodes: &[Node]) -> Vec<Inline> {
        let raw: String = nodes.iter().map(Node::latex_verbatim).collect();
        let raw = pystr::strip(&raw);
        if KV_RE.match_at(raw, 0).is_some() {
            // elsarticle organization={..},city={..}
            let parts: Vec<String> = top_level_split(raw, ',')
                .iter()
                .map(|p| kv_value(p))
                .filter(|p| !p.is_empty())
                .collect();
            return self.fragment_inlines(&parts.join(", "));
        }
        let mut out = Vec::new();
        let mut last_part = false;
        for n in nodes {
            if let Some(name) = n.macroname().filter(|m| AFFIL_PARTS.contains(m)) {
                let _ = name;
                let groups = brace_groups(n);
                let inner = match groups.last() {
                    Some(g) => self.affil_inlines(g),
                    None => Vec::new(),
                };
                if !inner.is_empty() {
                    if last_part {
                        out.push(Inline::text(", "));
                    }
                    out.extend(inner);
                    last_part = true;
                }
                continue;
            }
            if blank(n) {
                if !last_part {
                    let inl = self.inlines(std::slice::from_ref(n));
                    out.extend(inl);
                }
                continue;
            }
            let inl = self.inlines(std::slice::from_ref(n));
            out.extend(inl);
            last_part = false;
        }
        clean_inlines(out, true)
    }

    fn front_note(&mut self, inl: Vec<Inline>) {
        if !inl.is_empty() {
            self.meta.front_notes.push(inl);
        }
    }

    fn fn_mark(&mut self, label: &str) -> String {
        if let Some(m) = self.fn_marks.get(label) {
            return m.clone();
        }
        let mark = (self.fn_marks.len() + 1).to_string();
        self.fn_marks.insert(label, mark.clone());
        mark
    }

    fn icml_index(&mut self, key: &str) -> usize {
        match self.icml_keys.iter().position(|k| k == key) {
            Some(i) => i + 1,
            None => {
                self.icml_keys.push(key.to_string());
                self.icml_keys.len()
            }
        }
    }

    pub(super) fn finish_acm_authors(&mut self) {
        let Some(acm) = self.acm_sigconf.as_mut() else {
            return;
        };
        if acm.anonymous {
            self.meta.authors = vec![vec![Inline::text("Anonymous Author(s)")]];
            self.meta.author_grid_columns = Some(1);
            return;
        }
        let groups = std::mem::take(&mut acm.groups);
        if groups.is_empty() {
            return;
        }
        let columns = acm.authors_per_row.unwrap_or(match groups.len() {
            1..=3 => groups.len(),
            4 => 2,
            _ => 3,
        });
        self.meta.author_grid_columns = Some(columns.min(groups.len()) as i64);
        for group in groups {
            self.meta.authors.push(join_author_lines(
                group.authors.into_iter().chain(group.details),
            ));
        }
    }

    pub(super) fn finish_acm_ccs(&mut self, out: &mut Vec<Block>) {
        let Some(acm) = self.acm_sigconf.as_mut().filter(|acm| acm.print_ccs) else {
            return;
        };
        // acmart groups by the general term in first-seen order. Only the
        // top-level ~ separates fields, and repeated specifics still count.
        let mut groups: Vec<AcmCcsGroup> = Vec::new();
        for node in std::mem::take(&mut acm.ccs) {
            let Some(&value) = brace_groups(&node).last() else {
                continue;
            };
            let mut parts = value.split(|n| n.latex_verbatim() == "~");
            let general = self.fm_inl(parts.next().unwrap_or_default());
            if general.is_empty() {
                continue;
            }
            let specific = self.fm_inl(parts.next().unwrap_or_default());
            let group = match groups.iter_mut().find(|g| g.general == general) {
                Some(group) => group,
                None => {
                    groups.push(AcmCcsGroup {
                        general,
                        specifics: Vec::new(),
                    });
                    groups.last_mut().unwrap()
                }
            };
            if !specific.is_empty() {
                let weight = opt_arg(&node)
                    .and_then(|v| v.parse::<i32>().ok())
                    .unwrap_or(100);
                group.specifics.push(match weight {
                    500.. => vec![emph(specific, "bold")],
                    300.. => vec![emph(specific, "italic")],
                    _ => specific,
                });
            }
        }
        if groups.is_empty() {
            return;
        }
        let mut terms = Vec::new();
        for group in groups {
            if !terms.is_empty() {
                terms.push(Inline::text("; "));
            }
            terms.push(Inline::text("• "));
            terms.push(emph(group.general, "bold"));
            if !group.specifics.is_empty() {
                terms.push(Inline::text(" → "));
                terms.extend(join(&group.specifics, "; "));
            }
        }
        terms.push(Inline::text("."));
        out.push(unnumbered_heading(
            1,
            vec![Inline::text("CCS Concepts")],
            false,
        ));
        out.push(para(terms));
    }

    fn acm_topmatter_command(&mut self, node: &Node, name: &str, value: &[Node]) {
        let mut acm = self.acm_sigconf.take().unwrap();
        if name == "settopmatter" {
            for item in top_level_split(&latex_of(value), ',') {
                match item.split_once('=').map(|(k, _)| k.trim()) {
                    Some("authorsperrow") => {
                        acm.authors_per_row = kv_value(&item).parse().ok().filter(|n| *n > 0);
                    }
                    Some("printccs") => match kv_value(&item).as_str() {
                        "false" => acm.print_ccs = false,
                        "true" => acm.print_ccs = true,
                        _ => {}
                    },
                    None if item.trim() == "printccs" => acm.print_ccs = true,
                    _ => {}
                }
            }
        } else if name == "ccsdesc" {
            // Defer inline conversion until the final printccs setting is known.
            acm.ccs.push(node.clone());
        } else if !acm.anonymous {
            if name == "author" {
                let author = self.author_inlines(value);
                if !author.is_empty() {
                    if acm.groups.last().is_none_or(|group| group.has_affiliation) {
                        acm.groups.push(AcmAuthorGroup::default());
                    }
                    acm.groups.last_mut().unwrap().authors.push(author);
                }
            } else if let Some(group) = acm.groups.last_mut() {
                match name {
                    "affiliation" => {
                        group.has_affiliation = true;
                        let obey_punctuation = opt_arg(node).is_some_and(|options| {
                            options.split(',').any(|item| {
                                item.split_once('=').is_some_and(|(key, value)| {
                                    key.trim() == "obeypunctuation" && value.trim() == "true"
                                }) || item.trim() == "obeypunctuation"
                            })
                        });
                        if obey_punctuation {
                            let line = self.fm_inl(value);
                            if !line.is_empty() {
                                group.details.push(line);
                            }
                        } else {
                            let mut address = Vec::new();
                            for part in value.iter().filter(|part| !blank(part)) {
                                let field =
                                    part.macroname().filter(|field| AFFIL_PARTS.contains(field));
                                let inlines = if field.is_some() {
                                    brace_groups(part)
                                        .last()
                                        .map_or_else(Vec::new, |value| self.fm_inl(value))
                                } else {
                                    self.fm_inl(std::slice::from_ref(part))
                                };
                                if inlines.is_empty() {
                                    continue;
                                }
                                match field {
                                    Some("city" | "state" | "postcode" | "country") => {
                                        if !address.is_empty() {
                                            address.push(Inline::text(", "));
                                        }
                                        address.extend(inlines);
                                    }
                                    _ => {
                                        if !address.is_empty() {
                                            group.details.push(std::mem::take(&mut address));
                                        }
                                        group.details.push(inlines);
                                    }
                                }
                            }
                            if !address.is_empty() {
                                group.details.push(address);
                            }
                        }
                    }
                    "email" => {
                        let email = url_text(value);
                        if !email.is_empty() {
                            group.details.push(vec![Inline::Link(Link {
                                url: format!("mailto:{email}"),
                                inlines: vec![Inline::text(email)],
                                anchor: None,
                            })]);
                        }
                    }
                    "orcid" => {
                        let id = url_text(value);
                        if let Some(author) = group.authors.last_mut().filter(|_| !id.is_empty()) {
                            let url = if id.starts_with("https://") || id.starts_with("http://") {
                                id
                            } else {
                                format!("https://orcid.org/{id}")
                            };
                            let names_end = author.iter().position(|inline| {
                                matches!(inline, Inline::Emphasis(emphasis) if emphasis.kind == "superscript")
                            }).unwrap_or(author.len());
                            let inlines = author.drain(..names_end).collect();
                            author.insert(
                                0,
                                Inline::Link(Link {
                                    url,
                                    inlines,
                                    anchor: None,
                                }),
                            );
                        }
                    }
                    "authornote" | "additionalaffiliation" => {
                        let note = if name == "authornote" {
                            self.fm_inl(value)
                        } else {
                            let mut note = vec![Inline::text("Also with ")];
                            note.extend(self.affil_inlines(value));
                            note
                        };
                        if let Some(author) = group.authors.last_mut().filter(|_| !note.is_empty())
                        {
                            let mark = (acm.notes.len() + 1).to_string();
                            author.push(sup(&mark));
                            let mut line = vec![sup(&mark), Inline::text(" ")];
                            line.extend(note);
                            acm.notes.push(line);
                        }
                    }
                    "authornotemark" => {
                        let mark = opt_arg(node).unwrap_or_else(|| acm.notes.len().to_string());
                        if let Some(author) = group.authors.last_mut().filter(|_| mark != "0") {
                            author.push(sup(&mark));
                        }
                    }
                    _ => {}
                }
            }
        }
        self.acm_sigconf = Some(acm);
    }

    /// REVTeX makes contact information part of an author's front-matter
    /// footnote. Keep URL characters literal, including a home directory `~`.
    pub(super) fn revtex_note(&mut self, node: &Node, name: &str) -> bool {
        if !matches!(
            name,
            "email" | "homepage" | "altaffiliation" | "collaboration" | "preprint"
        ) || !is_revtex(&self.doc_class)
        {
            return false;
        }
        let groups = brace_groups(node);
        let [payload] = groups.as_slice() else {
            return false;
        };
        if matches!(name, "preprint" | "collaboration") {
            let mut text = self.fm_inl(payload);
            if name == "preprint" {
                // The class can suppress the number. Keep the identifier when
                // its visibility has not been established by evaluated layout.
                self.report.warn("preprint", "REVTeX preprint number retained in front matter; class visibility was not evaluated");
                self.front_note(text);
            } else if !text.is_empty() {
                text.insert(0, Inline::text("("));
                text.push(Inline::text(")"));
                self.meta.affiliations.push(text);
            }
            return true;
        }
        if self.meta.authors.is_empty() {
            return false;
        }
        let mut inlines = Vec::new();
        if let Some(prefix) = argnlist(node)
            .iter()
            .flatten()
            .find(|a| is_bracket_group(a))
        {
            inlines.extend(self.inlines(prefix.nodelist().unwrap_or(&[])));
        }
        if name == "altaffiliation" {
            inlines.extend(self.fm_inl(payload));
        } else {
            let address = url_text(payload);
            if address.is_empty() {
                return false;
            }
            inlines.push(Inline::Link(Link {
                url: if name == "email" {
                    format!("mailto:{address}")
                } else {
                    address.clone()
                },
                inlines: vec![Inline::text(address)],
                anchor: None,
            }));
        }
        if !inlines.is_empty() {
            self.meta
                .authors
                .last_mut()
                .unwrap()
                .push(Inline::Footnote(Footnote {
                    inlines,
                    ..Default::default()
                }));
        }
        true
    }

    // -- block-level commands ------------------------------------------- //

    /// Handle a front-matter command: update the metadata and return the
    /// blocks to emit (often none), or `None` if the command is not ours.
    pub(crate) fn front_matter(&mut self, node: &Node) -> Option<Vec<Block>> {
        let name = node.macroname().unwrap_or("");
        if !is_front_matter(name) {
            return None;
        }
        if self.acm_sigconf.is_some()
            && name != "keywords"
            && ACM_TOPMATTER_COMMANDS.contains(&name)
        {
            self.acm_topmatter_command(node, name, &group_nodes(node));
            return Some(Vec::new());
        }
        if matches!(
            name,
            "authornote" | "authornotemark" | "additionalaffiliation"
        ) {
            return None;
        }
        if SILENT.contains(&name) {
            return Some(Vec::new());
        }
        let groups: Vec<Vec<Node>> = brace_groups(node).iter().map(|g| g.to_vec()).collect();
        let last: &[Node] = groups.last().map_or(&[], |g| g.as_slice());
        if let Some(blocks) = self.cas_matter(node, last) {
            return Some(blocks);
        }
        let moderncv = self.doc_class == "moderncv";
        let letter = self.doc_class == "letter";

        if name == "author" {
            let cas = is_cas_class(&self.doc_class);
            let (opt, star) = if cas {
                (indexed_opt_arg(node, 0), false)
            } else {
                (opt_arg(node), starred(node))
            };
            if cas {
                // An empty author declaration must not reuse the previous author.
                self.cas_frontmatter.current_author = None;
                self.cas_frontmatter.author_name.clear();
            }
            if !self.title_style.author_breaks.is_empty() {
                let mut row = Vec::new();
                let mut cell = Vec::new();
                let flush = |builder: &mut Self, row: &mut Vec<Inline>, cell: &mut Vec<Node>| {
                    let mut inlines = builder.author_inlines(cell);
                    // A forced author row and an explicit \\ can occur
                    // together; the new paragraph already supplies the break.
                    while matches!(inlines.first(), Some(Inline::LineBreak(_)))
                        || matches!(inlines.first(), Some(Inline::Text(t)) if t.value.trim().is_empty())
                    {
                        inlines.remove(0);
                    }
                    if !row.is_empty() && !inlines.is_empty() {
                        row.push(Inline::text("\u{2003}\u{2003}"));
                    }
                    row.extend(inlines);
                    cell.clear();
                };
                for part in last {
                    if let Some(forced) = part
                        .macroname()
                        .and_then(|name| self.title_style.author_breaks.get(name))
                        .copied()
                    {
                        flush(self, &mut row, &mut cell);
                        if forced && !row.is_empty() {
                            self.meta.authors.push(std::mem::take(&mut row));
                        }
                    } else {
                        cell.push(part.clone());
                    }
                }
                flush(self, &mut row, &mut cell);
                if !row.is_empty() {
                    self.meta.authors.push(row);
                }
                return Some(Vec::new());
            }
            let segs = segments(last);
            for seg in &segs {
                let mut inl = self.author_inlines(seg);
                if inl.is_empty() {
                    continue;
                }
                if cas {
                    self.cas_author_options(node, &mut inl);
                    self.cas_frontmatter.author_name = inl.clone();
                    self.cas_frontmatter.current_author = Some(self.meta.authors.len());
                }
                let marks = format!(
                    "{}{}",
                    opt.as_deref().unwrap_or(""),
                    if star { "*" } else { "" }
                );
                if !marks.is_empty() && segs.len() == 1 {
                    inl.push(sup(&marks));
                }
                self.meta.authors.push(inl);
            }
            return Some(Vec::new());
        }
        if matches!(name, "affil" | "affiliation" | "institute")
            || (name == "address" && !(letter || moderncv))
        {
            let opt = opt_arg(node);
            let segs = segments(last);
            for (i, seg) in segs.iter().enumerate() {
                let inl = self.affil_inlines(seg);
                if inl.is_empty() {
                    continue;
                }
                let mark = match &opt {
                    Some(o) if !o.is_empty() => o.clone(),
                    _ if segs.len() > 1 => (i + 1).to_string(),
                    _ => String::new(),
                };
                if mark.is_empty() {
                    self.meta.affiliations.push(inl);
                } else {
                    let mut v = vec![sup(&mark)];
                    v.extend(inl);
                    self.meta.affiliations.push(v);
                }
            }
            return Some(Vec::new());
        }
        if name == "address" && letter {
            self.letter_from = Some(self.fm_inl(last));
            return Some(Vec::new());
        }
        if matches!(name, "email" | "ead") {
            let inl = self.fm_inl(last);
            if !inl.is_empty() {
                let label = if pystr::lower(&opt_arg(node).unwrap_or_default()) == "url" {
                    "URL: "
                } else {
                    "Email: "
                };
                let mut v = vec![Inline::text(label)];
                v.extend(inl);
                if moderncv {
                    self.meta.front_notes.push(v);
                } else {
                    self.meta.affiliations.push(v);
                }
            }
            return Some(Vec::new());
        }
        if matches!(name, "orcid" | "orcidID") {
            let oid = pystr::strip(&chars_of(last)).to_string();
            if !oid.is_empty() {
                let url = if oid.starts_with("http") {
                    oid.clone()
                } else {
                    format!("https://orcid.org/{oid}")
                };
                self.meta.affiliations.push(orcid_link(&oid, url));
            }
            return Some(Vec::new());
        }
        if name == "keywords" {
            let parts: Vec<Vec<Inline>> = segments(last).iter().map(|s| self.fm_inl(s)).collect();
            self.meta.keywords = Some(join(&parts, " · "));
            return Some(Vec::new());
        }
        if name == "curraddr" {
            let mut v = vec![Inline::text("Current address: ")];
            v.extend(self.fm_inl(last));
            self.meta.affiliations.push(v);
            return Some(Vec::new());
        }
        if name == "urladdr" {
            let url = url_text(last);
            self.meta.affiliations.push(vec![
                Inline::text("URL: "),
                Inline::Link(Link {
                    inlines: vec![Inline::text(url.clone())],
                    url,
                    anchor: None,
                }),
            ]);
            return Some(Vec::new());
        }
        if matches!(name, "dedicatory" | "dedication") {
            let inl = self.fm_inl(last);
            self.front_note(vec![emph(inl, "italic")]);
            return Some(Vec::new());
        }
        if name == "subtitle" || (name == "title" && moderncv) {
            self.meta.subtitle = Some(self.fm_inl(last));
            return Some(Vec::new());
        }
        if matches!(
            name,
            "subject"
                | "titlehead"
                | "publishers"
                | "uppertitleback"
                | "lowertitleback"
                | "extratitle"
        ) {
            let inl = self.fm_inl(last);
            self.front_note(inl);
            return Some(Vec::new());
        }
        if matches!(name, "cortext" | "fntext") {
            let content = self.fm_inl(last);
            if content.is_empty() {
                return Some(Vec::new());
            }
            let mark = if name == "cortext" {
                if is_cas_class(&self.doc_class) {
                    let raw = opt_arg(node).unwrap_or_default();
                    if raw.chars().all(|c| c.is_ascii_digit() || c == ',') {
                        self.cas_mark("cormark", &raw)
                    } else {
                        self.cas_named_marks("cormark", &raw)
                    }
                } else {
                    "\u{2217}".to_string()
                }
            } else if is_cas_class(&self.doc_class) {
                let raw = opt_arg(node).unwrap_or_default();
                if raw.chars().all(|c| c.is_ascii_digit() || c == ',') {
                    raw
                } else {
                    self.cas_named_marks("fnmark", &raw)
                }
            } else {
                self.fn_mark(&opt_arg(node).unwrap_or_default())
            };
            let mut v = Vec::new();
            if !mark.is_empty() {
                v.extend([sup(&mark), Inline::text(" ")]);
            }
            v.extend(content);
            self.front_note(v);
            return Some(Vec::new());
        }
        if name == "abstract" {
            // sn-jnl \abstract{...}
            let blocks = self.range_scoped_blocks(last);
            self.meta
                .abstract_
                .get_or_insert_with(Vec::new)
                .extend(blocks);
            return Some(Vec::new());
        }
        if name == "icmltitle" {
            self.meta.title = Some(self.fm_inl(last));
            return Some(Vec::new());
        }
        if name == "icmlauthor" && groups.len() >= 2 {
            let mut inl = self.fm_inl(&groups[0]);
            let keys: Vec<String> = chars_of(&groups[1])
                .split(',')
                .map(|k| pystr::strip(k).to_string())
                .filter(|k| !k.is_empty())
                .collect();
            let nums: Vec<String> = keys
                .iter()
                .map(|k| self.icml_index(k).to_string())
                .collect();
            if !nums.is_empty() {
                inl.push(sup(&nums.join(",")));
            }
            self.meta.authors.push(inl);
            return Some(Vec::new());
        }
        if name == "icmlaffiliation" && groups.len() >= 2 {
            let key = pystr::strip(&chars_of(&groups[0])).to_string();
            let mark = self.icml_index(&key).to_string();
            let mut v = vec![sup(&mark)];
            v.extend(self.affil_inlines(&groups[1]));
            self.meta.affiliations.push(v);
            return Some(Vec::new());
        }
        if name == "icmlcorrespondingauthor" && groups.len() >= 2 {
            let mut v = vec![Inline::text("Correspondence to: ")];
            v.extend(self.fm_inl(&groups[0]));
            v.push(Inline::text(" <"));
            v.extend(self.fm_inl(&groups[1]));
            v.push(Inline::text(">"));
            self.front_note(v);
            return Some(Vec::new());
        }
        if name == "appendices" {
            // IEEEtran
            self.in_appendix = true;
            return Some(Vec::new());
        }
        if name == "bmhead" {
            // sn-jnl back-matter heading
            return Some(vec![unnumbered_heading(2, self.fm_inl(last), false)]);
        }
        if matches!(name, "addsec" | "addchap" | "addpart") {
            // KOMA unnumbered divisions
            return Some(vec![unnumbered_heading(
                1,
                self.fm_inl(last),
                name == "addpart",
            )]);
        }
        if name == "minisec" {
            return Some(vec![para(vec![emph(self.fm_inl(last), "bold")])]);
        }
        if name == "frametitle" {
            return Some(vec![unnumbered_heading(2, self.fm_inl(last), false)]);
        }
        if name == "framesubtitle" {
            return Some(vec![para(vec![emph(self.fm_inl(last), "italic")])]);
        }
        if name == "frame" {
            // beamer \frame{...}
            return Some(self.range_scoped_blocks(last));
        }
        if name == "opening" {
            return Some(vec![para(self.fm_inl(last))]);
        }
        if name == "closing" {
            let mut out = vec![para(self.fm_inl(last))];
            if let Some(sig) = self.letter_signature.clone().filter(|s| !s.is_empty()) {
                out.push(para(sig));
            }
            return Some(out);
        }
        if matches!(name, "ps" | "cc" | "encl") {
            let mut v = match name {
                "cc" => vec![Inline::text("cc: ")],
                "encl" => vec![Inline::text("encl: ")],
                _ => Vec::new(),
            };
            v.extend(self.fm_inl(last));
            return Some(vec![para(v)]);
        }
        if name == "signature" {
            self.letter_signature = Some(self.fm_inl(last));
            return Some(Vec::new());
        }
        if name == "name" && moderncv && groups.len() >= 2 {
            let mut v = self.fm_inl(&groups[0]);
            v.push(Inline::text(" "));
            v.extend(self.fm_inl(&groups[1]));
            self.meta.title = Some(v);
            return Some(Vec::new());
        }
        if matches!(
            name,
            "phone" | "mobile" | "homepage" | "social" | "extrainfo"
        ) || (name == "address" && moderncv)
        {
            let field = match name {
                "phone" => Some("Phone".to_string()),
                "mobile" => Some("Mobile".to_string()),
                "homepage" => Some("Homepage".to_string()),
                "social" => Some(pystr::capitalize(
                    &opt_arg(node)
                        .filter(|o| !o.is_empty())
                        .unwrap_or_else(|| "Social".into()),
                )),
                "address" => Some("Address".to_string()),
                _ => None,
            };
            let parts: Vec<Vec<Inline>> = groups.iter().map(|g| self.fm_inl(g)).collect();
            let mut line = match field {
                Some(f) => vec![Inline::text(format!("{f}: "))],
                None => Vec::new(),
            };
            line.extend(join(&parts, ", "));
            self.front_note(line);
            return Some(Vec::new());
        }
        if matches!(
            name,
            "cventry"
                | "cvitem"
                | "cvitemwithcomment"
                | "cvlistitem"
                | "cvdoubleitem"
                | "cvlistdoubleitem"
                | "cvline"
        ) {
            return Some(self.cv(name, &groups));
        }
        None
    }

    /// moderncv entries as plain paragraphs.
    fn cv(&mut self, name: &str, groups: &[Vec<Node>]) -> Vec<Block> {
        let g: Vec<Vec<Inline>> = groups.iter().map(|x| self.fm_inl(x)).collect();
        let item = |label: &[Inline], text: &[Inline]| -> Block {
            let mut v = Vec::new();
            if !label.is_empty() {
                v.push(emph(label.to_vec(), "bold"));
                v.push(Inline::text(": "));
            }
            v.extend(text.iter().cloned());
            para(v)
        };
        let bullet = |text: &[Inline]| -> Block {
            let mut v = vec![Inline::text("• ")];
            v.extend(text.iter().cloned());
            para(v)
        };
        if name == "cventry" && g.len() >= 6 {
            let mut line = Vec::new();
            if !g[0].is_empty() {
                line.extend(g[0].iter().cloned());
                line.push(Inline::text("  "));
            }
            if !g[1].is_empty() {
                line.push(emph(g[1].clone(), "bold"));
            }
            let rest = join(&g[2..5], ", ");
            if !rest.is_empty() {
                line.push(Inline::text(if g[1].is_empty() { "" } else { ", " }));
                line.extend(rest);
            }
            if !g[5].is_empty() {
                line.push(Inline::LineBreak(LineBreak {}));
                line.extend(g[5].iter().cloned());
            }
            return vec![para(line)];
        }
        if matches!(name, "cvitem" | "cvline") && g.len() >= 2 {
            return vec![item(&g[0], &g[1])];
        }
        if name == "cvitemwithcomment" && g.len() >= 3 {
            return vec![item(&g[0], &join(&[g[1].clone(), g[2].clone()], " — "))];
        }
        if name == "cvlistitem" && !g.is_empty() {
            return vec![bullet(&g[0])];
        }
        if name == "cvdoubleitem" && g.len() >= 4 {
            return vec![item(&g[0], &g[1]), item(&g[2], &g[3])];
        }
        if name == "cvlistdoubleitem" && g.len() >= 2 {
            return vec![bullet(&g[0]), bullet(&g[1])];
        }
        Vec::new()
    }

    // -- inline commands ------------------------------------------------ //

    pub(crate) fn front_inline(&mut self, node: &Node, out: &mut Vec<Inline>) -> bool {
        let name = node.macroname().unwrap_or("");
        match name {
            "corref" => {
                let label = pystr::strip(&chars_of(&group_nodes(node))).to_string();
                let mark = if is_cas_class(&self.doc_class) {
                    self.cas_named_marks("cormark", &label)
                } else {
                    "\u{2217}".to_string()
                };
                out.push(sup(&mark));
                true
            }
            "fnref" => {
                let label = pystr::strip(&chars_of(&group_nodes(node))).to_string();
                let mark = if is_cas_class(&self.doc_class) {
                    self.cas_named_marks("fnmark", &label)
                } else {
                    label
                        .split(',')
                        .map(|x| self.fn_mark(pystr::strip(x)))
                        .collect::<Vec<_>>()
                        .join(",")
                };
                out.push(sup(&mark));
                true
            }
            "IEEEmembership" => {
                let inl = self.fm_inl(&group_nodes(node));
                out.push(emph(inl, "italic"));
                true
            }
            "orcidID" => {
                let oid = pystr::strip(&chars_of(&group_nodes(node))).to_string();
                if !oid.is_empty() {
                    let url = format!("https://orcid.org/{oid}");
                    self.meta.affiliations.push(orcid_link(&oid, url));
                }
                true
            }
            "email" | "ead" => {
                // inside \institute / an author block
                let inl = self.fm_inl(&group_nodes(node));
                out.push(emph(inl, "typewriter"));
                true
            }
            "and" | "And" | "AND" => {
                out.push(Inline::text(" · "));
                true
            }
            "alert" => {
                let inl = self.fm_inl(&group_nodes(node));
                out.push(emph(inl, "bold"));
                true
            }
            "newthought" => {
                let inl = self.fm_inl(&group_nodes(node));
                out.push(emph(inl, "smallcaps"));
                true
            }
            "pause" | "titlepage" | "IEEEpeerreviewmaketitle" | "makecvtitle" | "column" => true,
            _ if is_transparent(name) => {
                let groups = brace_groups(node);
                if let Some(g) = groups.last() {
                    let inl = self.inlines(g);
                    out.extend(inl);
                }
                true
            }
            _ => false,
        }
    }

    // -- environments --------------------------------------------------- //

    pub(crate) fn front_env(&mut self, node: &Node, out: &mut Vec<Block>) -> bool {
        let base = node.environmentname().unwrap_or("").trim_end_matches('*');
        let nodelist = node.nodelist().unwrap_or(&[]);
        if base == "highlights" && is_cas_class(&self.doc_class) {
            let Block::ItemList(mut highlights) = self.list(node, false, false) else {
                unreachable!("the native list builder returns ItemList");
            };
            highlights.items.retain(|item| !item.blocks.is_empty());
            if !highlights.items.is_empty() {
                out.push(unnumbered_heading(
                    1,
                    vec![Inline::text("Highlights")],
                    false,
                ));
                out.push(Block::ItemList(highlights));
                self.report.warn(base, "CAS highlights are retained as an editable list in document flow; a separate preliminary page is not reproduced");
            }
            return true;
        }
        if base == "letter" {
            let first: Option<Vec<Node>> = argnlist(node)
                .iter()
                .flatten()
                .find(|a| matches!(group_parts(a), Some((_, d)) if d.0 == "{"))
                .map(|a| a.nodelist().unwrap_or(&[]).to_vec());
            if let Some(from) = self.letter_from.clone().filter(|f| !f.is_empty()) {
                out.push(Block::Paragraph(Paragraph {
                    inlines: from,
                    align: Some("right".into()),
                    indent: None,
                }));
            }
            if let Some(g) = first {
                out.push(para(self.fm_inl(&g)));
            }
            let inner = self.blocks(nodelist);
            out.extend(inner);
            return true;
        }
        if base == "frame" {
            // beamer: \begin{frame}[opts]{Title}{Subtitle}
            let mut nodes: Vec<Node> = nodelist.to_vec();
            while nodes.first().is_some_and(blank) {
                nodes.remove(0);
            }
            if let Some(chars) = nodes
                .first()
                .and_then(|n| n.chars())
                .filter(|c| c.starts_with('['))
                .map(str::to_string)
            {
                let rest = chars.find(']').map_or("", |close| &chars[close + 1..]);
                nodes.remove(0);
                if !pystr::strip(rest).is_empty() {
                    // _chars_like: a chars node placed at the environment
                    let mut n = node.clone();
                    n.len = rest.len();
                    n.kind = NodeKind::Chars {
                        chars: rest.to_string(),
                    };
                    nodes.insert(0, n);
                }
            }
            while nodes.first().is_some_and(blank) {
                nodes.remove(0);
            }
            if nodes.first().is_some_and(Node::is_group) {
                let g = nodes.remove(0);
                let title = self.fm_inl(g.nodelist().unwrap_or(&[]));
                if !title.is_empty() {
                    out.push(unnumbered_heading(2, title, false));
                }
            }
            let inner = self.blocks(&nodes);
            out.extend(inner);
            return true;
        }
        if base == "icmlauthorlist" {
            let inner = self.blocks(nodelist);
            out.extend(inner);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preamble_calls_finds_every_call() {
        let calls = preamble_calls(
            "\\renewcommand{\\title}{x}\\author[1]{A}\n\\author*{B}\\affil[1]{U}\\name{F}{L}\\title{T}",
        );
        let names: Vec<&str> = calls.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["author", "author", "affil", "name", "title"]);
        assert_eq!(calls[0].1, "\\author[1]{A}");
        assert_eq!(calls[3].1, "\\name{F}{L}");
    }

    #[test]
    fn kv_values() {
        assert_eq!(
            top_level_split("organization={A, B},city={C}", ',')
                .iter()
                .map(|p| kv_value(p))
                .collect::<Vec<_>>(),
            ["A, B", "C"]
        );
    }
}
