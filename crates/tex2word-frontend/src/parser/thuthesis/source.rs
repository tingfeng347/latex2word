//! Shared source inspection before expanding the audited thesis environments.
use crate::macros::protect_literal_regions;
use crate::preprocess::strip_comments;
use tex2word_ir::re::Regex;

pub(super) fn protected(source: &str) -> String {
    let (source, _) = protect_literal_regions(source);
    strip_comments(&source)
}

pub(super) fn static_text(role: &str, value: &str) -> Result<String, String> {
    let mut depth = 0usize;
    let mut text = String::new();
    for ch in value.chars() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth = depth
                    .checked_sub(1)
                    .ok_or_else(|| format!("unbalanced {role} title"))?
            }
            '\\' | '#' | '$' | '&' | '^' | '_' | '~' | '%' => {
                return Err(format!("dynamic or nonliteral {role} title"))
            }
            c if c.is_control() && !c.is_whitespace() => {
                return Err(format!("control character in {role} title"))
            }
            c => text.push(c),
        }
    }
    if depth != 0 {
        return Err(format!("unbalanced {role} title"));
    }
    Ok(text)
}

// Keep byte offsets while ignoring comments. Literal regions were already
// replaced by the shared literal protector before this mask is constructed.
pub(super) fn comment_mask(source: &str) -> String {
    let mut bytes = source.as_bytes().to_vec();
    let mut pos = 0;
    while pos < bytes.len() {
        if bytes[pos] == b'\\' {
            pos = (pos + 2).min(bytes.len());
            continue;
        }
        if bytes[pos] == b'%' {
            while pos < bytes.len() && bytes[pos] != b'\n' {
                bytes[pos] = b' ';
                pos += 1;
            }
        } else {
            pos += 1;
        }
    }
    String::from_utf8(bytes).expect("comment masking preserves UTF-8")
}

pub(super) fn optional<'a>(
    role: &str,
    source: &'a str,
    start: usize,
) -> Result<(Option<&'a str>, usize), String> {
    let mut pos = start;
    let bytes = source.as_bytes();
    while bytes.get(pos).is_some_and(u8::is_ascii_whitespace) {
        pos += 1;
    }
    if bytes.get(pos) != Some(&b'[') {
        return Ok((None, start));
    }
    let open = pos;
    let mut braces = 0usize;
    pos += 1;
    while pos < bytes.len() {
        match bytes[pos] {
            b'\\' => {
                pos = (pos + 2).min(bytes.len());
                continue;
            }
            b'{' => braces += 1,
            b'}' => {
                braces = braces
                    .checked_sub(1)
                    .ok_or_else(|| format!("unbalanced {role} optional argument"))?
            }
            b']' if braces == 0 => return Ok((Some(&source[open + 1..pos]), pos + 1)),
            _ => {}
        }
        pos += 1;
    }
    Err(format!("unclosed {role} optional argument"))
}

/// Offsets refer to the literal-protected source, including any masked comments.
pub(super) struct Environment<'a> {
    pub name: &'a str,
    pub start: usize,
    pub open_end: usize,
    pub body_end: usize,
    pub end: usize,
    pub top_level: bool,
}

/// Match whole environments so callers can retain unsupported uses verbatim.
/// `events` captures the begin/end control word and the environment name.
pub(super) fn environments<'a>(mask: &'a str, events: &Regex) -> Vec<Environment<'a>> {
    let document_start = mask.find(r"\begin{document}").unwrap_or(mask.len());
    let mut found = Vec::new();
    let mut pos = 0usize;
    let mut groups = 0usize;
    let mut conditionals = 0usize;
    let bytes = mask.as_bytes();
    while pos < bytes.len() {
        match bytes[pos] {
            b'{' => {
                groups += 1;
                pos += 1;
            }
            b'}' => {
                groups = groups.saturating_sub(1);
                pos += 1;
            }
            b'\\' => {
                let start = pos;
                pos += 1;
                let name_start = pos;
                while bytes
                    .get(pos)
                    .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'@')
                {
                    pos += 1;
                }
                if pos == name_start {
                    pos = (pos + 1).min(bytes.len());
                    continue;
                }
                let name = &mask[name_start..pos];
                if matches!(name, "begingroup" | "bgroup") {
                    groups += 1;
                }
                if matches!(name, "endgroup" | "egroup") {
                    groups = groups.saturating_sub(1);
                }
                if name.starts_with("if") && !matches!(name, "ifthenelse" | "ifdef" | "ifundef") {
                    conditionals += 1;
                }
                if name == "fi" {
                    conditionals = conditionals.saturating_sub(1);
                }
                if name != "begin" {
                    continue;
                }
                let Some(begin) = events
                    .search_from(mask, start)
                    .filter(|m| m.start() == start && m.group_str(1) == "begin")
                else {
                    continue;
                };
                let mut nesting = 1usize;
                let mut nested = false;
                let mut close = None;
                for event in events.find_iter(&mask[begin.end()..]) {
                    let offset = begin.end();
                    // A regex match can start at the second slash of \\end.
                    // TeX reads that pair as a line break, not an environment
                    // boundary; only an unescaped control sequence can close.
                    if mask[..offset + event.start()]
                        .bytes()
                        .rev()
                        .take_while(|byte| *byte == b'\\')
                        .count()
                        % 2
                        != 0
                    {
                        continue;
                    }
                    if event.group_str(2) != begin.group_str(2) {
                        nested = true;
                    }
                    if event.group_str(1) == "begin" {
                        nesting += 1;
                        nested = true;
                    } else {
                        nesting -= 1;
                    }
                    if nesting == 0 {
                        close = Some((offset + event.start(), offset + event.end()));
                        break;
                    }
                }
                let (body_end, end) = close.unwrap_or_else(|| {
                    let end = mask[begin.end()..]
                        .find(r"\end{document}")
                        .map_or(mask.len(), |i| begin.end() + i);
                    (end, end)
                });
                found.push(Environment {
                    name: begin.group_str(2),
                    start,
                    open_end: begin.end(),
                    body_end,
                    end,
                    top_level: close.is_some()
                        && !nested
                        && groups == 0
                        && conditionals == 0
                        && start >= document_start,
                });
                pos = end;
            }
            _ => pos += 1,
        }
    }
    found
}
