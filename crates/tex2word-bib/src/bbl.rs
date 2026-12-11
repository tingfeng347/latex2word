//! Parsing a BibTeX `.bbl` file -- the formatted `.bst` output (port of
//! `bib/bbl.py`). Its `\bibitem` entries become note-bearing CSL items
//! (`_order` keeps the order; `_label` carries an author-year marker).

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
    r"\\(href|bibfield|bibinfo|natexlab|LaTeX|TeX)(?![A-Za-z@])"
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

/// Keep the printed argument of bibliography wrappers before latex2text.
/// Its default walker does not know every .bst macro's argument signature.
fn visible_markup(text: &str) -> String {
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
    let mut out = String::new();
    let mut cursor = 0;
    while let Some(m) = VISIBLE_WRAPPER_RE.search_from(text, cursor) {
        out.push_str(&text[cursor..m.start()]);
        // A match after an odd number of backslashes belongs to a control
        // symbol (\\), rather than the beginning of this control word.
        let preceding_slashes = text.as_bytes()[..m.start()]
            .iter()
            .rev()
            .take_while(|byte| **byte == b'\\')
            .count();
        if preceding_slashes % 2 == 1 {
            out.push_str(m.as_str());
            cursor = m.end();
            continue;
        }
        let command = m.group_str(1);
        if command == "LaTeX" || command == "TeX" {
            // The stock logos use uppercase glyphs (ltlogos.dtx), with E
            // lowered and A raised by the typesetter. Preserve the actual
            // letters here; title-casing the command name changes searchable
            // content. Positioning/kerning is not represented by CSL text.
            out.push_str(if command == "LaTeX" { "LATEX" } else { "TEX" });
            cursor = m.end();
            continue;
        }
        let start = if command == "href" {
            group(text, m.end(), b'[', b']').map_or(m.end(), |(_, end)| end)
        } else {
            m.end()
        };
        let parsed = group(text, start, b'{', b'}').and_then(|(first, end)| {
            if command == "natexlab" {
                Some((first, end))
            } else {
                group(text, end, b'{', b'}')
            }
        });
        if let Some((visible, end)) = parsed {
            // Preserve TeX token boundaries when a wrapper follows a control
            // word directly, e.g. \newblock\natexlab{a}Knuth.
            out.push('{');
            // ACM nests \bibinfo inside \bibfield; removing only the outer
            // wrapper would leave its metadata names in the printed entry.
            out.push_str(&visible_markup(visible));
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
    NEWBLOCK_RE.sub(" ", &visible_markup(text))
}

fn clean(text: &str) -> String {
    let text = formatted_markup(text);
    let out = match latex2text::latex_to_text(&text) {
        Ok(t) => t,
        Err(_) => CS_RE.sub("", &text).replace(['{', '}'], ""),
    };
    let collapsed = WS_RE.sub(" ", &out);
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
    let body = thebib_body(text);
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
        fields.insert("note", Value::Str(clean(raw)));
        if keep_formatting {
            // Consumed by frontend bibliography resolution before citation
            // data leaves the parser. The plain note remains authoritative.
            fields.insert("_formatted_latex", Value::Str(formatted_markup(raw)));
        }
        fields.insert("_order", Value::Int(order as i64));
        if let Some(label) = m.name("label").filter(|l| !l.is_empty()) {
            let label = clean(label).trim_end_matches('.').to_string();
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
