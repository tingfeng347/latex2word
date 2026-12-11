//! siunitx units and numbers -> Unicode text (port of `frontend/siunitx.py`).
//!
//! Renders `\si`/`\unit`/`\SI`/`\qty`/`\num`/`\ang` to plain Unicode (e.g.
//! `\SI{5}{\kilo\gram}` -> `5 kg`) when the user hasn't redefined them (the
//! macro expander runs first).

use std::sync::LazyLock;

use tex2word_ir::pystr;
use tex2word_ir::re::Regex;
use tex2word_latexwalker::{Node, NodeKind};

/// Thin space between a value and its unit / between units.
pub const THIN: &str = "\u{2009}";

/// Builtin unit macros used by the range configuration audit.
pub(crate) fn known_unit_macro(name: &str) -> bool {
    prefix(name).is_some()
        || unit(name).is_some()
        || power(name).is_some()
        || prepower(name).is_some()
        || name == "per"
}

/// SI prefixes to symbols.
fn prefix(name: &str) -> Option<&'static str> {
    Some(match name {
        "yocto" => "y",
        "zepto" => "z",
        "atto" => "a",
        "femto" => "f",
        "pico" => "p",
        "nano" => "n",
        "micro" => "µ",
        "milli" => "m",
        "centi" => "c",
        "deci" => "d",
        "deca" => "da",
        "deka" => "da",
        "hecto" => "h",
        "kilo" => "k",
        "mega" => "M",
        "giga" => "G",
        "tera" => "T",
        "peta" => "P",
        "exa" => "E",
        "zetta" => "Z",
        "yotta" => "Y",
        _ => return None,
    })
}

/// SI units (`\metre`, `\joule`, …) -> symbols.
fn unit(name: &str) -> Option<&'static str> {
    Some(match name {
        "metre" => "m",
        "meter" => "m",
        "gram" => "g",
        "second" => "s",
        "kilogram" => "kg",
        "kelvin" => "K",
        "ampere" => "A",
        "mole" => "mol",
        "candela" => "cd",
        "newton" => "N",
        "pascal" => "Pa",
        "joule" => "J",
        "watt" => "W",
        "coulomb" => "C",
        "volt" => "V",
        "farad" => "F",
        "ohm" => "Ω",
        "siemens" => "S",
        "weber" => "Wb",
        "tesla" => "T",
        "henry" => "H",
        "hertz" => "Hz",
        "lumen" => "lm",
        "lux" => "lx",
        "becquerel" => "Bq",
        "gray" => "Gy",
        "sievert" => "Sv",
        "katal" => "kat",
        "litre" => "L",
        "liter" => "L",
        "electronvolt" => "eV",
        "celsius" => "°C",
        "degreeCelsius" => "°C",
        "percent" => "%",
        "degree" => "°",
        "arcminute" => "′",
        "arcsecond" => "″",
        "bar" => "bar",
        "angstrom" => "Å",
        "day" => "d",
        "hour" => "h",
        "minute" => "min",
        "tonne" => "t",
        "dalton" => "Da",
        "radian" => "rad",
        "steradian" => "sr",
        _ => return None,
    })
}

/// postfix powers: `\metre\squared`
fn power(name: &str) -> Option<&'static str> {
    match name {
        "squared" => Some("²"),
        "cubed" => Some("³"),
        _ => None,
    }
}

/// prefix powers: `\cubic\metre`
fn prepower(name: &str) -> Option<&'static str> {
    match name {
        "square" => Some("²"),
        "cubic" => Some("³"),
        _ => None,
    }
}

fn sup(c: char) -> char {
    match c {
        '0' => '⁰',
        '1' => '¹',
        '2' => '²',
        '3' => '³',
        '4' => '⁴',
        '5' => '⁵',
        '6' => '⁶',
        '7' => '⁷',
        '8' => '⁸',
        '9' => '⁹',
        '+' => '⁺',
        '-' => '⁻',
        other => other,
    }
}

static NUM_EXP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([+-]?[\d.,]+)\s*[eE]\s*([+-]?\d+)$"));

/// Render a sequence of unit macros/chars (a `\si` argument) to symbols.
pub fn units_to_text(nodes: &[Node]) -> String {
    let raw: String = nodes.iter().map(Node::latex_verbatim).collect();
    if raw.contains('.') || raw.contains('^') {
        if let Some(text) = literal_units_to_text(nodes) {
            return text;
        }
        // There is no reporting channel in this text-only helper. Preserve an
        // unsupported power in full rather than silently discarding its group
        // or macros. Free text without powers retains the legacy behavior.
        if raw.contains('^') {
            return pystr::strip(&raw).to_string();
        }
    }
    legacy_units_to_text(nodes)
}

/// Preserve the existing `units` package's free-text argument behavior. Its
/// `\unit` argument is not siunitx literal syntax, even when it looks like SI.
pub fn free_text_units_to_text(nodes: &[Node]) -> String {
    legacy_units_to_text(nodes)
}

/// Only normalize literal syntax after proving every atom is a known unit.
/// Decimal/version/abbreviation dots must never be interpreted as multiplication
/// by a global replacement. This proof does not establish package semantics;
/// callers must keep `units` free text on its separate entry point.
pub(crate) fn known_literal_unit(value: &str) -> bool {
    const SYMBOLS: &[&str] = &[
        "m", "g", "s", "kg", "K", "A", "mol", "cd", "N", "Pa", "J", "W", "C", "V", "F", "Ω", "S",
        "Wb", "T", "H", "Hz", "lm", "lx", "Bq", "Gy", "Sv", "kat", "L", "eV", "°C", "%", "°", "′",
        "″", "bar", "Å", "d", "h", "min", "t", "Da", "rad", "sr",
    ];
    const PREFIXES: &[&str] = &[
        "y", "z", "a", "f", "p", "n", "µ", "u", "m", "c", "d", "da", "h", "k", "M", "G", "T", "P",
        "E", "Z", "Y",
    ];
    SYMBOLS.contains(&value)
        || PREFIXES.iter().any(|prefix| {
            value
                .strip_prefix(prefix)
                .is_some_and(|rest| SYMBOLS.contains(&rest))
        })
}

enum LiteralUnit<'a> {
    Unit(&'a str),
    Macro(&'a str),
    Separator(char),
    Power(String),
}

fn integer_power(value: &str) -> Option<String> {
    let value = value.trim();
    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
    (!digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit()))
        .then(|| value.chars().map(sup).collect())
}

fn literal_unit_tokens<'a>(nodes: &'a [Node], tokens: &mut Vec<LiteralUnit<'a>>) -> Option<()> {
    let mut index = 0;
    while let Some(node) = nodes.get(index) {
        match &node.kind {
            NodeKind::Chars { chars } => {
                // siunitx can ignore internal whitespace (e.g. `m s` can be
                // the single literal unit `ms`). Do not turn those pieces
                // into a different product without implementing that grammar.
                if chars.trim().chars().any(char::is_whitespace) {
                    return None;
                }
                let mut cursor = 0;
                while cursor < chars.len() {
                    let c = chars[cursor..].chars().next()?;
                    cursor += c.len_utf8();
                    if c.is_whitespace() {
                        continue;
                    }
                    if c == '.' || c == '/' {
                        tokens.push(LiteralUnit::Separator(c));
                        continue;
                    }
                    if c == '^' {
                        let rest = &chars[cursor..];
                        if rest.trim().is_empty() {
                            let NodeKind::Group { nodelist, .. } = &nodes.get(index + 1)?.kind
                            else {
                                return None;
                            };
                            let mut value = String::new();
                            for part in nodelist {
                                value.push_str(part.chars()?);
                            }
                            tokens.push(LiteralUnit::Power(integer_power(&value)?));
                            index += 1;
                            cursor = chars.len();
                        } else {
                            let end = rest
                                .find(|c: char| c.is_whitespace() || c == '.' || c == '/')
                                .unwrap_or(rest.len());
                            // An unbraced TeX superscript is one token, not a
                            // signed integer run. Only accept a single digit
                            // with a proven boundary; preserve every other
                            // spelling instead of guessing its grouping.
                            if end != 1 || !rest.as_bytes()[0].is_ascii_digit() {
                                return None;
                            }
                            tokens.push(LiteralUnit::Power(integer_power(&rest[..end])?));
                            cursor += end;
                        }
                        continue;
                    }
                    let start = cursor - c.len_utf8();
                    while cursor < chars.len() {
                        let next = chars[cursor..].chars().next()?;
                        if next.is_whitespace() || matches!(next, '.' | '/' | '^') {
                            break;
                        }
                        cursor += next.len_utf8();
                    }
                    let value = &chars[start..cursor];
                    if !known_literal_unit(value) {
                        return None;
                    }
                    tokens.push(LiteralUnit::Unit(value));
                }
            }
            NodeKind::Macro { macroname, .. }
                if prefix(macroname).is_some()
                    || unit(macroname).is_some()
                    || power(macroname).is_some()
                    || prepower(macroname).is_some()
                    || macroname == "per" =>
            {
                tokens.push(LiteralUnit::Macro(macroname));
            }
            NodeKind::Group { nodelist, .. } => {
                // A non-exponent group can protect literal content from unit
                // parsing. Only the single-atom case is proven here; never
                // recursively reinterpret its dots, powers or nested groups.
                let [part] = nodelist.as_slice() else {
                    return None;
                };
                match &part.kind {
                    NodeKind::Chars { chars } if known_literal_unit(chars.trim()) => {
                        tokens.push(LiteralUnit::Unit(chars.trim()));
                    }
                    NodeKind::Macro { macroname, .. } if unit(macroname).is_some() => {
                        tokens.push(LiteralUnit::Unit(unit(macroname)?));
                    }
                    _ => return None,
                }
            }
            NodeKind::Comment { .. } => {}
            _ => return None,
        }
        index += 1;
    }
    Some(())
}

pub(crate) fn literal_units_to_text(nodes: &[Node]) -> Option<String> {
    let mut tokens = Vec::new();
    literal_unit_tokens(nodes, &mut tokens)?;
    let mut out = String::new();
    let mut attach = true;
    let mut literal_atom = false;
    let mut pending_power = "";
    for token in tokens {
        match token {
            LiteralUnit::Unit(value) => {
                if !attach {
                    // Adjacent literal/group atoms may form one unit (ms),
                    // not a product. Require an explicit separator here.
                    return None;
                }
                out.push_str(value);
                out.push_str(pending_power);
                pending_power = "";
                attach = false;
                literal_atom = true;
            }
            LiteralUnit::Separator(c) => {
                if attach || out.is_empty() {
                    return None;
                }
                out.push_str(if c == '.' { THIN } else { "/" });
                attach = true;
                literal_atom = false;
            }
            LiteralUnit::Power(value) => {
                if attach || out.is_empty() {
                    return None;
                }
                out.push_str(&value);
            }
            LiteralUnit::Macro(name) => {
                if let Some(p) = prepower(name) {
                    if literal_atom && !attach {
                        return None;
                    }
                    pending_power = p;
                } else if let Some(p) = prefix(name) {
                    if literal_atom && !attach {
                        return None;
                    }
                    if !attach {
                        out.push_str(THIN);
                    }
                    out.push_str(p);
                    attach = true;
                } else if let Some(u) = unit(name) {
                    if literal_atom && !attach {
                        return None;
                    }
                    if !attach {
                        out.push_str(THIN);
                    }
                    out.push_str(u);
                    out.push_str(pending_power);
                    pending_power = "";
                    attach = false;
                    literal_atom = false;
                } else if let Some(p) = power(name) {
                    if attach || out.is_empty() {
                        return None;
                    }
                    out.push_str(p);
                } else if name == "per" {
                    out.push('/');
                    attach = true;
                    literal_atom = false;
                }
            }
        }
    }
    (!attach && pending_power.is_empty()).then_some(out)
}

fn legacy_units_to_text(nodes: &[Node]) -> String {
    let mut out = String::new();
    // next unit attaches without a separator (start, or after a prefix/per)
    let mut attach = true;
    // a \cubic/\square waiting to apply to the next unit
    let mut pending_power = "";
    for n in nodes {
        match &n.kind {
            NodeKind::Macro { macroname, .. } => {
                let name = macroname.as_str();
                if let Some(p) = prepower(name) {
                    pending_power = p;
                } else if let Some(p) = prefix(name) {
                    if !out.is_empty() && !attach {
                        out.push_str(THIN);
                    }
                    out.push_str(p);
                    attach = true;
                } else if let Some(u) = unit(name) {
                    if !out.is_empty() && !attach {
                        out.push_str(THIN);
                    }
                    out.push_str(u);
                    out.push_str(pending_power);
                    pending_power = "";
                    attach = false;
                } else if let Some(p) = power(name) {
                    out.push_str(p);
                    attach = false;
                } else if name == "per" {
                    out.push('/');
                    attach = true;
                }
            }
            NodeKind::Chars { chars } => {
                out.push_str(chars);
                attach = false;
            }
            NodeKind::Group { nodelist, .. } => {
                out.push_str(&legacy_units_to_text(nodelist));
                attach = false;
            }
            _ => {}
        }
    }
    pystr::strip(&out).to_string()
}

/// Render a number: `1.5e3` -> `1.5×10³`; otherwise pass through.
pub fn num_to_text(s: &str) -> String {
    let s = pystr::strip(s);
    if let Some(m) = NUM_EXP.match_start(s) {
        let mant = m.group_str(1);
        let exp = pystr::lstrip_chars(m.group_str(2), "+");
        let exp: String = exp.chars().map(sup).collect();
        return format!("{mant}×10{exp}");
    }
    s.to_string()
}

/// Render an angle: `30` -> `30°`; `30;15;0` -> `30°15′`.
pub fn ang_to_text(s: &str) -> String {
    let parts: Vec<&str> = s.split(';').map(pystr::strip).collect();
    if parts.len() == 3 {
        let mut out = String::new();
        if !parts[0].is_empty() {
            out.push_str(&format!("{}°", parts[0]));
        }
        if !parts[1].is_empty() && parts[1] != "0" {
            out.push_str(&format!("{}′", parts[1]));
        }
        if !parts[2].is_empty() && parts[2] != "0" {
            out.push_str(&format!("{}″", parts[2]));
        }
        return if out.is_empty() {
            "0°".to_string()
        } else {
            out
        };
    }
    format!("{}°", pystr::strip(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_angles() {
        assert_eq!(num_to_text(" 1.5e+3 "), "1.5×10³");
        assert_eq!(num_to_text("-2E-12"), "-2×10⁻¹²");
        assert_eq!(num_to_text("42"), "42");
        assert_eq!(ang_to_text("30;15;0"), "30°15′");
        assert_eq!(ang_to_text(";;"), "0°");
        assert_eq!(ang_to_text(" 30 "), "30°");
    }
}
