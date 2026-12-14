//! One source-owned committee environment from the complete audited class.
//! Calls are bound before expansion: dynamic options must not become a false
//! static proof, and unsupported calls retain their original whole source.
use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::source::{comment_mask, environments, optional, protected, static_text, Environment};
use crate::macros::{protect_literal_regions, restore_literal_regions};
use crate::parser::helpers::{braced_group, kv_list, strip_braces};
use tex2word_ir::re::Regex;
use tex2word_ir::{Block, Inline};

pub(in crate::parser) const SOURCE_MACRO: &str = "texTwoWordCommitteeSource";
const SOURCE_KEY: &str = "texTwoWordCommitteeSource=";

#[derive(Clone)]
pub(in crate::parser) struct Call {
    pub original: String,
    pub body: String,
    pub title: Result<String, String>,
}

pub(in crate::parser) struct Prepared {
    pub source: String,
    pub calls: HashMap<String, Call>,
    pub native_context: bool,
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
    super::pages::inspect(source, base_dir)?;
    let source = protected(source);
    if mutation(&source) {
        return Err("source overrides committee definitions, hooks, or formatting".into());
    }
    let base = Path::new(base_dir);
    let class = std::fs::read_to_string(base.join("thuthesis.cls"))
        .map_err(|_| "the local committee class is unreadable".to_string())?;
    if !super::pages::audited_class(&class) {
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
    static_text("committee", braced_group(&class, start).0)
}

fn title(options: Option<&str>, default: &str) -> Result<String, String> {
    let Some(options) = options.filter(|s| !s.trim().is_empty()) else {
        return Ok(default.into());
    };
    // Validate balance before the existing top-level comma splitter, which is
    // deliberately tolerant for general conversion.
    static_text("committee", options)?;
    let keys = kv_list(options);
    if keys.len() != 1 || keys[0].0 != "name" {
        return Err("committee file/bare-path/unknown or repeated options are unsupported".into());
    }
    let value = keys[0]
        .1
        .as_deref()
        .ok_or_else(|| "a bare committee option denotes a file, not a title".to_string())?;
    static_text("committee", &strip_braces(value))
}

pub(in crate::parser) fn prepare(source: &str, base_dir: &str, is_thuthesis: bool) -> Prepared {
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
    let events = Regex::new(r"\\(begin|end)\s*\{\s*(committee)\s*\}");
    let mut calls = HashMap::new();
    let mut out = String::new();
    let mut copied = 0usize;
    for Environment {
        start,
        open_end,
        body_end,
        end,
        top_level,
        ..
    } in environments(&mask, &events)
    {
        let parsed_option = optional("committee", &mask, open_end);
        let body_start = parsed_option
            .as_ref()
            .map_or(open_end, |(_, end)| *end)
            .min(body_end);
        let original = restore_literal_regions(literal_source[start..end].to_string(), &literals);
        let body =
            restore_literal_regions(literal_source[body_start..body_end].to_string(), &literals);
        let native_title = proof.clone().and_then(|default| {
            if !top_level {
                return Err(
                    "nested, scoped, conditional, generated, or unclosed committee use is unproven"
                        .into(),
                );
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
    }
    out.push_str(&literal_source[copied..]);
    Prepared {
        source: restore_literal_regions(out, &literals),
        calls,
        native_context: proof.is_ok(),
    }
}

pub(in crate::parser) fn source_id(options: &str) -> Option<&str> {
    options.strip_prefix(SOURCE_KEY)
}

pub(in crate::parser) fn supported_blocks(blocks: &[Block]) -> bool {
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
