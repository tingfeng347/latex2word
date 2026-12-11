//! One source-owned committee environment from the complete audited class.
//! Calls are bound before expansion: dynamic options must not become a false
//! static proof, and unsupported calls retain their original whole source.
use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::helpers::{braced_group, kv_list, strip_braces};
use crate::macros::{protect_literal_regions, restore_literal_regions};
use crate::preprocess::strip_comments;
use tex2word_ir::re::Regex;
use tex2word_ir::{Block, Inline};

pub(super) const SOURCE_MACRO: &str = "texTwoWordCommitteeSource";
const SOURCE_KEY: &str = "texTwoWordCommitteeSource=";

#[derive(Clone)]
pub(super) struct Call {
    pub original: String,
    pub body: String,
    pub title: Result<String, String>,
}

pub(super) struct Prepared {
    pub source: String,
    pub calls: HashMap<String, Call>,
    pub native_context: bool,
}

fn protected(source: &str) -> String {
    let (source, _) = protect_literal_regions(source);
    strip_comments(&source)
}

fn mutation(source: &str) -> bool {
    Regex::new(r"\\(?:if)?thu@committee(?:[^A-Za-z@]|@|$)").is_match(source)
        || Regex::new(r"\\(?:newcommand|renewcommand|providecommand|DeclareRobustCommand|newrobustcmd|renewrobustcmd|providerobustcmd|NewDocumentCommand|RenewDocumentCommand|DeclareDocumentCommand|ProvideDocumentCommand|def|gdef|edef|xdef|let|LetLtxMacro|apptocmd|pretocmd|patchcmd|appto|preto)\s*\*?\s*\{?\s*\\(?:committee|endcommittee|section|@startsection|centering|arraybackslash|tabular|endtabular|arraystretch|multirow|multirowsetup)(?:[^A-Za-z@]|$)").is_match(source)
        || Regex::new(r"\\(?:newenvironment|renewenvironment|provideenvironment|NewEnviron|RenewEnviron|NewDocumentEnvironment|RenewDocumentEnvironment|DeclareDocumentEnvironment|ProvideDocumentEnvironment|BeforeBeginEnvironment|AtBeginEnvironment|AtEndEnvironment|AfterEndEnvironment)\s*\*?\s*\{\s*(?:committee|tabular)\s*\}").is_match(source)
        || Regex::new(r"\\(?:setlength|addtolength|settowidth|settoheight|settodepth|advance|multiply|divide)\s*\{?\s*\\(?:tabcolsep|extrarowheight|arrayrulewidth|doublerulesep)(?:[^A-Za-z@]|$)").is_match(source)
        || Regex::new(r"\\(?:tabcolsep|extrarowheight|arrayrulewidth|doublerulesep)\s*(?:=|[+\-]?(?:[0-9.]|\\))").is_match(source)
        || ["env/committee/", "cmd/committee/", "cmd/endcommittee/", "env/tabular/", "cmd/tabular/", "cmd/endtabular/", "cmd/centering/", "cmd/arraybackslash/", r"\catcode", r"\ctexset", r"\ctexsetup", r"\titleformat", r"\titlespacing", "texTwoWordCommitteeSource"].iter().any(|s| source.contains(s))
}

fn packages(
    source: &str,
    base: &Path,
    seen: &mut HashSet<String>,
    depth: usize,
) -> Result<(), String> {
    if depth > 8 {
        return Err("committee local-package audit limit exceeded".into());
    }
    for item in Regex::new(r"\\(?:usepackage|RequirePackage)\s*(?:\[[^\]]*\])?\s*\{([^}]+)\}")
        .find_iter(source)
    {
        for name in item.group_str(1).split(',').map(str::trim) {
            if !seen.insert(name.to_string()) {
                continue;
            }
            let path = base.join(format!("{name}.sty"));
            if !path.is_file() {
                continue;
            }
            let text = std::fs::read_to_string(path)
                .map_err(|_| "committee local package is unreadable".to_string())?;
            let text = protected(&text);
            if mutation(&text) {
                return Err("a local package overrides committee semantics or formatting".into());
            }
            packages(&text, base, seen, depth + 1)?;
        }
    }
    Ok(())
}

fn audit(source: &str, base_dir: &str) -> Result<String, String> {
    // Reuse the complete class/graduate-state/package audit, not its command
    // name alone. The additional checks below protect committee-only state.
    super::thuthesis_pages::inspect(source, base_dir)?;
    let source = protected(source);
    if mutation(&source) {
        return Err("source overrides committee definitions, hooks, or formatting".into());
    }
    let base = Path::new(base_dir);
    let class = std::fs::read_to_string(base.join("thuthesis.cls"))
        .map_err(|_| "the local committee class is unreadable".to_string())?;
    if !super::thuthesis_pages::audited_class(&class) {
        return Err("the local committee class is not the complete audited thuthesis".into());
    }
    let mut seen = HashSet::new();
    packages(&source, base, &mut seen, 0)?;
    packages(&protected(&class), base, &mut seen, 0)?;
    let declaration = r"\def\thu@committee@name";
    let start = class
        .find(declaration)
        .ok_or_else(|| "audited committee title unavailable".to_string())?
        + declaration.len();
    static_text(braced_group(&class, start).0)
}

fn static_text(value: &str) -> Result<String, String> {
    let mut depth = 0usize;
    let mut text = String::new();
    for ch in value.chars() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth = depth
                    .checked_sub(1)
                    .ok_or_else(|| "unbalanced committee title".to_string())?
            }
            '\\' | '#' | '$' | '&' | '^' | '_' | '~' | '%' => {
                return Err("dynamic or nonliteral committee title".into())
            }
            c if c.is_control() && !c.is_whitespace() => {
                return Err("control character in committee title".into())
            }
            c => text.push(c),
        }
    }
    if depth != 0 {
        return Err("unbalanced committee title".into());
    }
    Ok(text)
}

fn title(options: Option<&str>, default: &str) -> Result<String, String> {
    let Some(options) = options.filter(|s| !s.trim().is_empty()) else {
        return Ok(default.into());
    };
    // Validate balance before the existing top-level comma splitter, which is
    // deliberately tolerant for general conversion.
    static_text(options)?;
    let keys = kv_list(options);
    if keys.len() != 1 || keys[0].0 != "name" {
        return Err("committee file/bare-path/unknown or repeated options are unsupported".into());
    }
    let value = keys[0]
        .1
        .as_deref()
        .ok_or_else(|| "a bare committee option denotes a file, not a title".to_string())?;
    static_text(&strip_braces(value))
}

// Keep byte offsets while ignoring comments. Literal regions were already
// replaced by the shared literal protector before this mask is constructed.
fn comment_mask(source: &str) -> String {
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

fn optional(source: &str, start: usize) -> Result<(Option<&str>, usize), String> {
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
                    .ok_or_else(|| "unbalanced committee optional argument".to_string())?
            }
            b']' if braces == 0 => return Ok((Some(&source[open + 1..pos]), pos + 1)),
            _ => {}
        }
        pos += 1;
    }
    Err("unclosed committee optional argument".into())
}

pub(super) fn prepare(source: &str, base_dir: &str, is_thuthesis: bool) -> Prepared {
    if !is_thuthesis {
        return Prepared {
            source: source.into(),
            calls: HashMap::new(),
            native_context: false,
        };
    }
    let proof = audit(source, base_dir);
    let (literal_source, literals) = protect_literal_regions(source);
    let mask = comment_mask(&literal_source);
    let events = Regex::new(r"\\(begin|end)\s*\{\s*committee\s*\}");
    let document_start = mask.find(r"\begin{document}").unwrap_or(mask.len());
    let mut calls = HashMap::new();
    let mut out = String::new();
    let mut copied = 0usize;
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
                    .search_from(&mask, start)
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
                let parsed_option = optional(&mask, begin.end());
                let body_start = parsed_option
                    .as_ref()
                    .map_or(begin.end(), |(_, end)| *end)
                    .min(body_end);
                let original =
                    restore_literal_regions(literal_source[start..end].to_string(), &literals);
                let body = restore_literal_regions(
                    literal_source[body_start..body_end].to_string(),
                    &literals,
                );
                let native_title = proof.clone().and_then(|default| {
                    if close.is_none() || nested || groups != 0 || conditionals != 0 || start < document_start {
                        return Err("nested, scoped, conditional, generated, or unclosed committee use is unproven".into());
                    }
                    let (option, _) = parsed_option.as_ref().map_err(Clone::clone)?;
                    let option = option.map(|value| restore_literal_regions(value.to_string(), &literals));
                    title(option.as_deref(), &default)
                });
                let id = calls.len().to_string();
                out.push_str(&literal_source[copied..start]);
                if native_title.is_ok() {
                    out.push_str(&format!("\\begin{{committee}}[{SOURCE_KEY}{id}]"));
                    out.push_str(&literal_source[body_start..body_end]);
                    out.push_str(r"\end{committee}");
                } else {
                    out.push_str(&format!("\\{SOURCE_MACRO}{{{id}}}"));
                }
                calls.insert(
                    id,
                    Call {
                        original,
                        body,
                        title: native_title,
                    },
                );
                copied = end;
                pos = end;
            }
            _ => pos += 1,
        }
    }
    out.push_str(&literal_source[copied..]);
    Prepared {
        source: restore_literal_regions(out, &literals),
        calls,
        native_context: proof.is_ok(),
    }
}

pub(super) fn source_id(options: &str) -> Option<&str> {
    options.strip_prefix(SOURCE_KEY)
}

pub(super) fn supported_blocks(blocks: &[Block]) -> bool {
    fn inlines(values: &[Inline]) -> bool {
        values.iter().all(|value| match value {
            Inline::RawInline(_) => false,
            Inline::Emphasis(value) => inlines(&value.inlines),
            Inline::FontSize(value) => inlines(&value.inlines),
            Inline::Colored(value) => inlines(&value.inlines),
            _ => true,
        })
    }
    blocks.iter().all(|block| match block {
        Block::Paragraph(value) => inlines(&value.inlines),
        Block::Heading(value) => {
            value.level == 2 && !value.numbered && !value.part && inlines(&value.inlines)
        }
        Block::Table(value) => value
            .rows
            .iter()
            .all(|row| row.cells.iter().all(|cell| supported_blocks(&cell.blocks))),
        Block::PageBreak(_) => true,
        _ => false,
    })
}
