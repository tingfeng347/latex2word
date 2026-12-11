//! Static file-backed tcolorbox listings, kept outside macro expansion so
//! program text is never interpreted as document markup.
use std::collections::HashMap;

use crate::macros::{collect_macros, local_package_sources, read_arg, read_optional, Macros};
use crate::preprocess::split_options;
use tex2word_ir::re::Regex;
use tex2word_ir::CodeBlock;

struct Definition {
    name: String,
    end: usize,
    nargs: usize,
    default: Option<String>,
    options: String,
}

fn skip_space(s: &str, i: usize) -> usize {
    i + s[i..].len() - s[i..].trim_start().len()
}

fn group(s: &str, i: usize) -> Option<(&str, usize)> {
    let i = skip_space(s, i);
    if s.as_bytes().get(i) != Some(&b'{') {
        return None;
    }
    let (value, end) = read_arg(s, i);
    (end - i == value.len() + 2).then_some((value, end))
}

fn substitute(template: &str, args: &[String]) -> Option<String> {
    let mut out = String::new();
    let mut chars = template.chars();
    while let Some(c) = chars.next() {
        if c != '#' {
            out.push(c);
            continue;
        }
        let digit = chars.next()?.to_digit(10)? as usize;
        out.push_str(args.get(digit.checked_sub(1)?)?);
    }
    Some(out)
}

/// Carry static listing typography alongside the preserved figure source.
/// Resolving named sizes here retains local style overrides before the normal
/// macro expander consumes the listing definition. The semantic CodeBlock and
/// its round-trip JSON stay unchanged.
fn listing_font(value: &str, macros: &Macros) -> Option<String> {
    let name = value.trim().strip_prefix('\\')?;
    let standard = match name {
        "tiny" => Some((5.0, 6.0)),
        "scriptsize" => Some((7.0, 8.0)),
        "footnotesize" => Some((8.0, 9.5)),
        "small" => Some((9.0, 11.0)),
        "normalsize" => Some((10.0, 12.0)),
        _ => None,
    };
    let metrics = if let Some(definition) = macros.get(name) {
        let dimensions = Regex::new(
            r"\\@setfontsize\s*\\[A-Za-z@]+\s*(?P<size>\{[^{}]+\}|\\@[A-Za-z@]+)\s*(?P<leading>\{[^{}]+\}|\\@[A-Za-z@]+)",
        );
        let found = dimensions.search(&definition.body)?;
        let number = |raw: &str| {
            let value = raw
                .trim()
                .trim_start_matches('{')
                .trim_end_matches('}')
                .trim();
            let value = match value {
                r"\@vpt" => "5",
                r"\@vipt" => "6",
                r"\@viipt" => "7",
                r"\@viiipt" => "8",
                r"\@ixpt" => "9",
                r"\@xpt" => "10",
                r"\@xipt" => "11",
                r"\@xiipt" => "12",
                other => other.trim_end_matches("pt"),
            };
            value
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0 && *v <= 200.0)
        };
        Some((
            number(found.name("size")?)?,
            number(found.name("leading")?)?,
        ))
    } else {
        standard
    };
    metrics.map(|(size, leading)| format!(r"\fontsize{{{size}}}{{{leading}}}"))
}

/// Preserve only a font package whose typewriter metrics are known to the
/// backend. Package-like names in comments or other command arguments do not
/// count as declarations.
fn listing_source_font_family(context: &str) -> Option<&'static str> {
    let packages = Regex::new(
        r"\\(?:usepackage|RequirePackage)(?![A-Za-z@])\s*(?:\[[^\]]*\])?\s*\{(?P<packages>[^{}]*)\}",
    );
    let context = crate::preprocess::strip_comments(context);
    packages
        .find_iter(&context)
        .iter()
        .any(|declaration| {
            declaration.name("packages").is_some_and(|packages| {
                packages
                    .split(',')
                    .any(|package| package.trim() == "newtxtt")
            })
        })
        .then_some("newtxtt")
}

/// Recognize only a bounded `\newtcbinputlisting` with a static listing file.
/// Unknown definitions and unreadable calls remain visible for normal fallback.
pub(crate) fn extract(source: &str, base_dir: &str) -> (String, HashMap<String, CodeBlock>) {
    let definition_re = Regex::new(r"\\newtcbinputlisting(?![A-Za-z@])");
    let name_re = Regex::new(r"^\\([A-Za-z@]+)$");
    let mut definitions = Vec::new();
    let mut edits = Vec::new();
    for found in definition_re.find_iter(source) {
        let Some((name, mut end)) = group(source, found.end()) else {
            continue;
        };
        let Some(name_match) = name_re.search(name.trim()) else {
            continue;
        };
        let (nargs, next) = read_optional(source, skip_space(source, end));
        end = next;
        let Some(nargs) = nargs
            .and_then(|n| n.trim().parse::<usize>().ok())
            .filter(|n| (1..=9).contains(n))
        else {
            continue;
        };
        let (default, next) = read_optional(source, skip_space(source, end));
        let Some((options, end)) = group(source, next) else {
            continue;
        };
        let kv = split_options(options);
        if !kv.iter().any(|(key, _)| key == "listing file")
            || !options.split(',').any(|v| v.trim() == "listing only")
        {
            continue;
        }
        definitions.push(Definition {
            name: name_match.group_str(1).to_string(),
            end,
            nargs,
            default: default.map(str::to_string),
            options: options.to_string(),
        });
        edits.push((found.start(), end, String::new()));
    }
    let mut listings = HashMap::new();
    let mut font_macros = None;
    let mut font_context = None;
    for def in &definitions {
        let scope_end = definitions
            .iter()
            .filter(|other| other.name == def.name && other.end > def.end)
            .map(|other| other.end)
            .min()
            .unwrap_or(source.len());
        let call_re = Regex::new(&format!(
            r"\\{}(?![A-Za-z@])",
            tex2word_ir::re::escape(&def.name)
        ));
        for call in call_re.find_iter(source) {
            if call.start() < def.end || call.start() >= scope_end {
                continue;
            }
            if edits
                .iter()
                .any(|(start, end, _)| (*start..*end).contains(&call.start()))
            {
                continue;
            }
            let mut end = call.end();
            let mut args = Vec::new();
            if let Some(default) = &def.default {
                let (arg, next) = read_optional(source, skip_space(source, end));
                args.push(arg.unwrap_or(default).to_string());
                end = next;
            }
            while args.len() < def.nargs {
                let Some((arg, next)) = group(source, end) else {
                    break;
                };
                args.push(arg.to_string());
                end = next;
            }
            if args.len() != def.nargs {
                continue;
            }
            let Some(options) = substitute(&def.options, &args) else {
                continue;
            };
            let kv = split_options(&options);
            let get = |key: &str| {
                kv.iter()
                    .rev()
                    .find(|(k, _)| k == key)
                    .map(|(_, v)| v.as_str())
            };
            let Some(path) = get("listing file").filter(|p| !p.contains('\\') && !p.contains('#'))
            else {
                continue;
            };
            let Ok(text) = std::fs::read_to_string(std::path::Path::new(base_dir).join(path))
            else {
                continue;
            };
            let minted = split_options(get("minted options").unwrap_or(""));
            let mut layout = Vec::new();
            for key in ["fontupper", "fonttitle"] {
                if let Some(value) = get(key) {
                    let context = font_context.get_or_insert_with(|| {
                        format!("{}\n{source}", local_package_sources(source, base_dir))
                    });
                    let macros = font_macros.get_or_insert_with(|| collect_macros(context).0);
                    if let Some(font) = listing_font(value, macros) {
                        layout.push(format!("{key}={{{font}}}"));
                    }
                }
            }
            if layout.iter().any(|option| option.starts_with("fontupper=")) {
                if let Some(family) = font_context.as_deref().and_then(listing_source_font_family) {
                    layout.push(format!("fontfamily={{{family}}}"));
                }
            }
            for key in ["linenos", "numbers", "highlightlines"] {
                if let Some((_, value)) = minted.iter().rev().find(|(k, _)| k == key) {
                    layout.push(format!("{key}={{{value}}}"));
                }
            }
            if kv
                .iter()
                .any(|(key, _)| key.starts_with("attach boxed title to bottom"))
            {
                layout.push("title position={bottom}".into());
            }
            let layout = if layout.is_empty() {
                String::new()
            } else {
                format!("[{}]", layout.join(","))
            };
            let line_number = |key: &str| {
                minted
                    .iter()
                    .rev()
                    .find(|(k, _)| k == key)
                    .and_then(|(_, v)| v.parse::<usize>().ok())
                    .filter(|n| *n > 0)
            };
            let first = line_number("firstline").unwrap_or(1);
            let last = line_number("lastline").unwrap_or(usize::MAX);
            let text = text
                .lines()
                .enumerate()
                .filter(|(i, _)| *i >= first - 1 && *i < last)
                .map(|(_, line)| line)
                .collect::<Vec<_>>()
                .join("\n");
            let id = listings.len().to_string();
            listings.insert(
                id.clone(),
                CodeBlock {
                    text,
                    lang: get("minted language").map(str::to_string),
                    caption_numbered: false,
                    ..Default::default()
                },
            );
            edits.push((
                call.start(),
                end,
                format!(
                    "\\twinputlisting{layout}{{{}}}{{{id}}}",
                    get("title").unwrap_or("")
                ),
            ));
        }
    }
    edits.sort_by_key(|(start, _, _)| *start);
    let mut out = String::new();
    let mut pos = 0;
    for (start, end, replacement) in edits {
        if start < pos {
            continue;
        }
        out.push_str(&source[pos..start]);
        out.push_str(&replacement);
        pos = end;
    }
    out.push_str(&source[pos..]);
    (out, listings)
}
