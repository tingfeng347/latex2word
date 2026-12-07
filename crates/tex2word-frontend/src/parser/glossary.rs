//! Bounded static glossary fields and references. Location lists and package
//! formatting still require the TeX engine and remain explicitly unsupported.

use std::collections::HashSet;
use std::sync::LazyLock;

use tex2word_ir::re::Regex;
use tex2word_ir::{ConversionReport, Dict};

use crate::macros::{read_balanced, read_optional};

#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub name: String,
    pub text: String,
    pub plural: String,
    pub description: String,
    pub kind: String,
}

#[derive(Debug, Default)]
pub(crate) struct Glossary {
    pub entries: Dict<Entry>,
}

static DEFINITION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\(newglossaryentry|newterm)(?![A-Za-z@])\s*"));
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\\([Gg]ls(?:pl|entrytext|entryname|entryplural)?)(?![A-Za-z@])\*?\s*")
});

fn skip_space(source: &str, start: usize) -> usize {
    start + source[start..].len() - source[start..].trim_start().len()
}

/// Key/value fields split only at a top-level comma. Balanced field contents
/// such as name={{\'e}lite} and text={\mathcal{S}} remain intact.
pub(crate) fn fields(source: &str) -> Dict<String> {
    let mut result = Dict::new();
    let mut depth = 0i64;
    let mut escaped = false;
    let mut start = 0;
    let mut pieces = Vec::new();
    for (i, c) in source.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '{' | '[' => depth += 1,
            '}' | ']' => depth -= 1,
            ',' if depth == 0 => {
                pieces.push(&source[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    pieces.push(&source[start..]);
    for piece in pieces {
        let Some((key, value)) = piece.split_once('=') else {
            continue;
        };
        let value = value.trim();
        let value = if value.starts_with('{') {
            let (inner, stop) = read_balanced(value, 0);
            if stop == value.len() {
                inner
            } else {
                value
            }
        } else {
            value
        };
        result.insert(key.trim().to_string(), value.to_string());
    }
    result
}

impl Glossary {
    pub fn from_source(source: &str) -> Self {
        let mut glossary = Self::default();
        for found in DEFINITION.find_iter(source) {
            let mut pos = found.end();
            let mut options = "";
            if found.group_str(1) == "newterm" {
                let (opt, next) = read_optional(source, pos);
                options = opt.unwrap_or("");
                pos = skip_space(source, next);
            }
            if source.as_bytes().get(pos) != Some(&b'{') {
                continue;
            }
            let (label, next) = read_balanced(source, pos);
            pos = skip_space(source, next);
            let key = label.trim().to_string();
            let mut values = if found.group_str(1) == "newterm" {
                fields(options)
            } else {
                if source.as_bytes().get(pos) != Some(&b'{') {
                    continue;
                }
                fields(read_balanced(source, pos).0)
            };
            let name = values.remove("name").unwrap_or_else(|| key.clone());
            let text = values.remove("text").unwrap_or_else(|| name.clone());
            let plural = values
                .remove("plural")
                .unwrap_or_else(|| format!("{text}s"));
            let kind = values.remove("type").unwrap_or_else(|| {
                if found.group_str(1) == "newterm" {
                    "index"
                } else {
                    "main"
                }
                .to_string()
            });
            glossary.entries.insert(
                key,
                Entry {
                    name,
                    text,
                    plural,
                    kind,
                    description: values.remove("description").unwrap_or_default(),
                },
            );
        }
        glossary
    }

    pub fn contains(&self, label: &str) -> bool {
        self.entries.contains_key(label)
    }

    pub fn reference(&self, name: &str, label: &str) -> Result<String, String> {
        self.resolve(name, label, &mut HashSet::new(), 0)
    }

    fn resolve(
        &self,
        name: &str,
        label: &str,
        stack: &mut HashSet<String>,
        depth: usize,
    ) -> Result<String, String> {
        if depth >= 16 || !stack.insert(label.to_string()) {
            return Err(format!("cyclic or excessive glossary reference {label}"));
        }
        let Some(entry) = self.entries.get(label) else {
            return Err(format!("undefined glossary entry {label}"));
        };
        let lower = name.to_ascii_lowercase();
        let field = match lower.as_str() {
            "glsentryname" => &entry.name,
            "glspl" | "glsentryplural" => &entry.plural,
            _ => &entry.text,
        };
        let mut out = String::new();
        let mut copied = 0;
        for found in REFERENCE.find_iter(field) {
            if found.start() < copied {
                continue;
            }
            let (_, pos) = read_optional(field, found.end());
            let pos = skip_space(field, pos);
            if field.as_bytes().get(pos) != Some(&b'{') {
                continue;
            }
            let (label, end) = read_balanced(field, pos);
            out.push_str(&field[copied..found.start()]);
            out.push_str(&self.resolve(found.group_str(1), label.trim(), stack, depth + 1)?);
            copied = end;
        }
        out.push_str(&field[copied..]);
        stack.remove(label);
        if out.len() > 65_536 {
            return Err("excessive glossary expansion".into());
        }
        Ok(out)
    }

    pub fn math(&self, source: &str, report: &mut ConversionReport) -> String {
        let mut out = String::new();
        let mut copied = 0;
        for found in REFERENCE.find_iter(source) {
            if found.start() < copied {
                continue;
            }
            let (options, pos) = read_optional(source, found.end());
            let pos = skip_space(source, pos);
            if source.as_bytes().get(pos) != Some(&b'{') {
                continue;
            }
            let (label, end) = read_balanced(source, pos);
            out.push_str(&source[copied..found.start()]);
            match self.reference(found.group_str(1), label.trim()) {
                Ok(text) => {
                    if options.is_some_and(|s| !s.trim().is_empty()) {
                        report.warn(
                            found.as_str().trim(),
                            "glossary reference options are not preserved",
                        );
                    }
                    out.push_str(math_field(&text));
                }
                Err(reason) => {
                    report.warn(found.as_str().trim(), reason);
                    out.push_str(&source[found.start()..end]);
                }
            }
            copied = end;
        }
        out.push_str(&source[copied..]);
        out
    }
}

fn math_field(source: &str) -> &str {
    let source = source.trim();
    if source.starts_with('$')
        && source.ends_with('$')
        && !source.starts_with("$$")
        && source.len() >= 2
    {
        &source[1..source.len() - 1]
    } else if source.starts_with("\\(") && source.ends_with("\\)") {
        &source[2..source.len() - 2]
    } else if source.starts_with("\\ensuremath{") && source.ends_with('}') {
        &source[12..source.len() - 1]
    } else {
        source
    }
}
