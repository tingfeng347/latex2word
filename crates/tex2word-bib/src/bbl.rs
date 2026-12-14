//! Parsing a BibTeX `.bbl` file -- the formatted `.bst` output (port of
//! `bib/bbl.py`). Its `\bibitem` entries become note-bearing CSL items
//! (`_order` keeps the order; `_label` carries an author-year marker).

use std::borrow::Cow;
use std::sync::LazyLock;

use tex2word_ir::pystr;
use tex2word_ir::re::{Flags, Regex};
use tex2word_ir::{CSLItem, Dict, Value};
use tex2word_latexwalker::latex2text;

macro_rules! lazy_re {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pat));
    };
    ($name:ident, $pat:expr, $flags:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::with_flags($pat, $flags));
    };
}

// \bibitem[label]{key} (label optional, for author-year styles). ACM's
// .bst emits a comment/newline between the label and key; TeX discards it.
lazy_re!(
    BIBITEM_RE,
    r"\\bibitem(?:\s|%[^\r\n]*(?:\r?\n|$))*(?:\[(?P<label>(?:[^\[\]]|\[[^\]]*\])*)\])?(?:\s|%[^\r\n]*(?:\r?\n|$))*\{(?P<key>[^}]*)\}"
);
// noise commands inside .bbl entries that should become a space
lazy_re!(NEWBLOCK_RE, r"\\(?:newblock|urlprefix|doibase)\b");
lazy_re!(
    VISIBLE_WRAPPER_RE,
    r"\\(href@noop|href|Eprint|bibfield|bibinfo|natexlab|bibnamefont|bibfnamefont|citenamefont|noopsort|translation|BibitemOpen|LaTeX|TeX)(?![A-Za-z@])"
);
// GB/T .bst files also emit a publication range or a Chinese-calendar note
// inside natbib's year component. Keep those dates as metadata so a numeric
// bibliography can discard the author-year label without losing either field.
lazy_re!(
    NATBIB_YEAR_RE,
    r"^(?:[0-9]{4}[a-z]?(?:/[0-9]{4}[a-z]?|（[^（）]+）)?|n\.d\.)$"
);
lazy_re!(CS_RE, r"\\[A-Za-z]+");
lazy_re!(WS_RE, r"\s+");
lazy_re!(THEBIB_RE, r"\\begin\{thebibliography\}.*?\}", Flags::S);

lazy_re!(SHUT_RE, r"\\BibitemShut\s*\{(NoStop|Stop)\}\s*$");
lazy_re!(
    COMMENT_RE,
    r"\\(href|Eprint|url|path|nolinkurl)(?![A-Za-z@])|\\verb(?![A-Za-z@])\*?|\\[\\%]|%"
);

fn escaped(text: &str, pos: usize) -> bool {
    text.as_bytes()[..pos]
        .iter()
        .rev()
        .take_while(|byte| **byte == b'\\')
        .count()
        % 2
        == 1
}

fn group(text: &str, start: usize, open: u8, close: u8) -> Option<(&str, usize)> {
    let start = start + text.get(start..)?.len() - text.get(start..)?.trim_start().len();
    if text.as_bytes().get(start) != Some(&open) {
        return None;
    }
    let mut depth = 1;
    let mut escaped = false;
    for (offset, byte) in text.as_bytes()[start + 1..].iter().enumerate() {
        if escaped {
            escaped = false;
        } else if *byte == b'\\' {
            escaped = true;
        } else if *byte == open {
            depth += 1;
        } else if *byte == close {
            depth -= 1;
            if depth == 0 {
                let end = start + 1 + offset;
                return Some((&text[start + 1..end], end + 1));
            }
        }
    }
    None
}

/// Comments can hide delimiters, even entire bibitems. Skip them before
/// splitting the bibliography, respecting escaped percent and literal URLs.
fn without_comments(text: &str) -> Cow<'_, str> {
    if !text.contains('%') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    while let Some(m) = COMMENT_RE.search_from(text, cursor) {
        out.push_str(&text[cursor..m.start()]);
        cursor = m.end();
        if m.as_str() == "%" {
            let Some(newline) = text[cursor..].find(['\r', '\n']) else {
                return Cow::Owned(out);
            };
            let tail = &text[cursor + newline..];
            let rest = tail
                .strip_prefix("\r\n")
                .unwrap_or(&tail[1..])
                .trim_start_matches([' ', '\t']);
            cursor = text.len() - rest.len();
            // TeX has already read the control word before seeing the
            // comment. Joining `\BibitemOpen%` to `Doe` changes its name.
            let letter = |ch: char| ch.is_ascii_alphabetic() || ch == '@';
            let prefix = out.trim_end_matches(letter);
            if rest.starts_with(letter) && prefix.len() < out.len() && escaped(prefix, prefix.len())
            {
                out.push(' ');
            }
        } else if matches!(m.as_str(), r"\verb" | r"\verb*") {
            // A verbatim delimiter must close on this line. A percent sign
            // inside it is visible data, not the start of a TeX comment.
            let line = text[cursor..].split(['\r', '\n']).next().unwrap_or("");
            if let Some(delimiter) = line.chars().next().filter(|ch| !ch.is_whitespace()) {
                let len = delimiter.len_utf8();
                if let Some(end) = line[len..].find(delimiter) {
                    // The plain-text walker otherwise drops the whole verbatim
                    // group. Preserve printable text without exposing TeX syntax.
                    for ch in line[len..len + end].chars() {
                        match ch {
                            '\\' => out.push_str(r"\textbackslash{}"),
                            '~' => out.push_str(r"\textasciitilde{}"),
                            '^' => out.push_str(r"\textasciicircum{}"),
                            '%' | '#' | '&' | '$' | '_' | '{' | '}' => {
                                out.push('\\');
                                out.push(ch);
                            }
                            _ => out.push(ch),
                        }
                    }
                    cursor += len + end + len;
                    continue;
                }
            }
            out.push_str(&text[m.start()..cursor]);
        } else if let Some(command) = m.group(1) {
            let start = argument_start(text, cursor, command);
            if let Some((_, end)) = group(text, start, b'{', b'}') {
                cursor = end;
            }
            // The downstream text walker treats bare % as a comment even
            // inside a URL. Escape it once, preserving already escaped %.
            let url = &text[m.start()..cursor];
            let mut last = 0;
            for (idx, _) in url.match_indices('%') {
                if !escaped(url, idx) {
                    out.push_str(&url[last..idx]);
                    out.push('\\');
                    last = idx;
                }
            }
            out.push_str(&url[last..]);
        } else {
            out.push_str(m.as_str());
        }
    }
    out.push_str(&text[cursor..]);
    Cow::Owned(out)
}

fn argument_start(text: &str, pos: usize, command: &str) -> usize {
    if command == "href" {
        group(text, pos, b'[', b']').map_or(pos, |(_, end)| end)
    } else {
        pos
    }
}

/// Keep the printed argument of bibliography wrappers before latex2text.
/// Its default walker does not know every .bst macro's argument signature.
fn visible_markup(text: &str) -> String {
    let mut out = String::new();
    let mut cursor = 0;
    while let Some(m) = VISIBLE_WRAPPER_RE.search_from(text, cursor) {
        out.push_str(&text[cursor..m.start()]);
        // A match after an odd number of backslashes belongs to a control
        // symbol (\\), rather than the beginning of this control word.
        if escaped(text, m.start()) {
            out.push_str(m.as_str());
            cursor = m.end();
            continue;
        }
        let command = m.group_str(1);
        if command == "BibitemOpen" {
            cursor = m.end();
            continue;
        }
        if command == "LaTeX" || command == "TeX" {
            // The stock logos use uppercase glyphs (ltlogos.dtx), with E
            // lowered and A raised by the typesetter. Preserve the actual
            // letters here; title-casing the command name changes searchable
            // content. Positioning/kerning is not represented by CSL text.
            out.push_str(if command == "LaTeX" { "LATEX" } else { "TEX" });
            cursor = m.end();
            continue;
        }
        let start = argument_start(text, m.end(), command);
        let parsed = group(text, start, b'{', b'}').and_then(|(first, end)| match command {
            "href" | "href@noop" | "Eprint" | "bibfield" | "bibinfo" => {
                group(text, end, b'{', b'}')
            }
            "noopsort" => Some(("", end)),
            _ => Some((first, end)),
        });
        if let Some((visible, end)) = parsed {
            // Preserve TeX token boundaries when a wrapper follows a control
            // word directly, e.g. \newblock\natexlab{a}Knuth.
            out.push('{');
            // ACM nests \bibinfo inside \bibfield; removing only the outer
            // wrapper would leave its metadata names in the printed entry.
            if command == "translation" {
                out.push('[');
            }
            out.push_str(&visible_markup(visible));
            if command == "translation" {
                out.push(']');
            }
            out.push('}');
            cursor = end;
        } else {
            out.push_str(m.as_str());
            cursor = m.end();
        }
    }
    out.push_str(&text[cursor..]);
    out
}

/// Remove bibliography layout commands and metadata wrappers while retaining
/// source-authored inline formatting for the frontend's regular parser.
pub fn formatted_markup(text: &str) -> String {
    prepare(&without_comments(text)).0
}

// apsrev defines Stop as empty and NoStop as a final period. The regular
// BBL normalizer already supplies that period. Only Stop suppresses it.
fn prepare(text: &str) -> (String, bool) {
    let (text, stop) = SHUT_RE
        .search(text)
        .filter(|m| !escaped(text, m.start()))
        .map_or((text, false), |m| {
            (&text[..m.start()], m.group_str(1) == "Stop")
        });
    (NEWBLOCK_RE.sub(" ", &visible_markup(text)), stop)
}

fn clean(text: &str, stop: bool) -> String {
    let out = match latex2text::latex_to_text(text) {
        Ok(t) => t,
        Err(_) => CS_RE.sub("", text).replace(['{', '}'], ""),
    };
    let collapsed = WS_RE.sub(" ", &out);
    if stop {
        return pystr::strip(&collapsed).to_string();
    }
    let dot = if pystr::strip(&out).is_empty() {
        ""
    } else {
        "."
    };
    format!("{}{dot}", pystr::strip_chars(&collapsed, " .,"))
}

fn thebib_body(text: &str) -> &str {
    let start = THEBIB_RE.search(text).map_or(0, |m| m.end());
    let end = text.find(r"\end{thebibliography}").unwrap_or(text.len());
    text.get(start..end).unwrap_or("")
}

/// Parse a `.bbl` (or inline `thebibliography`) into `{key: CSLItem}`.
pub fn parse_bbl(text: &str) -> Dict<CSLItem> {
    parse_bbl_impl(text, false)
}

/// Parse bibliography items together with the temporary source markup needed
/// by the frontend's inline-formatting parser. Consumers must remove
/// `_formatted_latex` before exposing the items as citation data. The ordinary
/// [`parse_bbl`] API keeps its note-bearing CSL representation unchanged.
pub fn parse_bbl_with_formatting(text: &str) -> Dict<CSLItem> {
    parse_bbl_impl(text, true)
}

fn parse_bbl_impl(text: &str, keep_formatting: bool) -> Dict<CSLItem> {
    // The public CSL reader accepts arbitrary BBL fragments and historically
    // recognizes entry boundaries before interpreting comments in each note.
    // The native converter receives TeX output and must ignore commented-out
    // entries and end markers before it looks for those boundaries.
    let text = if keep_formatting {
        without_comments(text)
    } else {
        Cow::Borrowed(text)
    };
    let body = thebib_body(&text);
    let mut items = Dict::new();
    let matches = BIBITEM_RE.find_iter(body);
    for (idx, m) in matches.iter().enumerate() {
        let order = idx + 1;
        let key = pystr::strip(m.name("key").unwrap_or(""));
        if key.is_empty() {
            continue;
        }
        let chunk_end = matches.get(order).map_or(body.len(), |n| n.start());
        let raw = body.get(m.end()..chunk_end).unwrap_or("");
        let mut fields = Dict::new();
        let raw = if keep_formatting {
            Cow::Borrowed(raw)
        } else {
            without_comments(raw)
        };
        let (markup, stop) = prepare(&raw);
        fields.insert("note", Value::Str(clean(&markup, stop)));
        if keep_formatting {
            // Consumed by frontend bibliography resolution before citation
            // data leaves the parser. The plain note remains authoritative.
            fields.insert("_formatted_latex", Value::Str(markup));
        }
        fields.insert("_order", Value::Int(order as i64));
        if let Some(label) = m.name("label").filter(|l| !l.is_empty()) {
            let label = clean(&prepare(label).0, false)
                .trim_end_matches('.')
                .to_string();
            // natbib's short-author(year)long-author syntax is metadata,
            // rather than literal text to print in every citation.
            let natbib = label.split_once('(').and_then(|(author, rest)| {
                let (year, _) = rest.split_once(')')?;
                (!author.trim().is_empty() && NATBIB_YEAR_RE.is_match(year))
                    .then_some((author.trim(), year))
            });
            if let Some((author, year)) = natbib {
                fields.insert("_author_label", Value::Str(author.into()));
                fields.insert("_year_label", Value::Str(year.into()));
                fields.insert("_label", Value::Str(format!("{author}, {year}")));
            } else {
                fields.insert("_label", Value::Str(label));
            }
        }
        items.insert(
            key,
            CSLItem {
                id: key.to_string(),
                item_type: "document".into(),
                csl_fields: fields,
                ..CSLItem::default()
            },
        );
    }
    items
}

/// Infer numeric vs author-year from whether entries carry `_label`.
pub fn bbl_style(items: &Dict<CSLItem>) -> String {
    if items
        .values()
        .any(|it| it.csl_fields.contains_key("_label"))
    {
        "author-year".into()
    } else {
        "numeric".into()
    }
}
