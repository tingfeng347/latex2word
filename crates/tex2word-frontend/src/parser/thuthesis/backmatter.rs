//! Source-bound backmatter from the complete audited thuthesis class.
//! Calls are bound before expansion: dynamic options must not become a false
//! static proof, and unsupported calls retain their original whole source.
use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::source::{comment_mask, environments, optional, protected, static_text, Environment};
use crate::macros::{protect_literal_regions, restore_literal_regions};
use crate::parser::helpers::{braced_group, kv_list, strip_braces};
use tex2word_ir::re::Regex;
use tex2word_ir::{Block, Inline};
use tex2word_latexwalker::{Node, NodeKind};

pub(in crate::parser) const SOURCE_MACRO: &str = "texTwoWordBackmatterSource";
pub(in crate::parser) const NATIVE_ENV: &str = "texTwoWordBackmatter";
const SOURCE_KEY: &str = "texTwoWordBackmatterSource=";

#[derive(Clone)]
pub(in crate::parser) struct Call {
    pub original: String,
    pub command: String,
    pub title: Result<Option<String>, String>,
}

#[derive(Clone, Copy)]
pub(in crate::parser) struct NativeSpec {
    pub profile: &'static str,
    pub page_break_before: bool,
    pub page_break_after: bool,
}

impl Call {
    pub(in crate::parser) fn native_spec(&self) -> Option<NativeSpec> {
        let (profile, page_break_after) = match self.command.as_str() {
            "comments" => ("thuthesis-graduate-comments-zh-v1", true),
            "resolution" => ("thuthesis-graduate-resolution-zh-v1", true),
            super::acknowledgements::COMMAND => (super::acknowledgements::PROFILE, false),
            _ => return None,
        };
        Some(NativeSpec {
            profile,
            page_break_before: true,
            page_break_after,
        })
    }
}

pub(in crate::parser) struct Prepared {
    pub source: String,
    pub calls: HashMap<String, Call>,
    pub native_context: bool,
}

fn mutation(source: &str) -> bool {
    // These register/declaration uses can change every later prose paragraph,
    // including a BODY outside the current fixed indentation/spacing profile.
    // Do not infer their assignment value or execution scope from expansion.
    Regex::new(r"\\(?:parindent|parskip|baselineskip|normalbaselineskip|baselinestretch|linespread|setstretch)(?:[^A-Za-z@]|$)").is_match(source)
        || Regex::new(r"\\(?:if)?thu@(?:degree|main@language|comments|resolution|font|system|cjk@font|def@fontsize|set@font|set@graduate|set@chapter@names|reset@main@language|setup@hook|define@key|option@hook|end@appendix@ref@section)").is_match(source)
        || Regex::new(r"\\(?:newcommand|renewcommand|providecommand|DeclareRobustCommand|newrobustcmd|renewrobustcmd|providerobustcmd|NewDocumentCommand|RenewDocumentCommand|DeclareDocumentCommand|ProvideDocumentCommand|def|gdef|edef|xdef|let|LetLtxMacro|apptocmd|pretocmd|patchcmd|appto|preto)\s*\*?\s*\{?\s*\\(?:comments|endcomments|resolution|endresolution|thusetup|chapter|clearpage|cleardoublepage|@mainmattertrue|@mainmatterfalse|normalsize|sanhao|sffamily|centering)(?:[^A-Za-z@]|$)").is_match(source)
        || Regex::new(r"\\(?:newenvironment|renewenvironment|provideenvironment|NewEnviron|RenewEnviron|NewDocumentEnvironment|RenewDocumentEnvironment|DeclareDocumentEnvironment|ProvideDocumentEnvironment|BeforeBeginEnvironment|AtBeginEnvironment|AtEndEnvironment|AfterEndEnvironment)\s*\*?\s*\{\s*(?:comments|resolution)\s*\}").is_match(source)
        || [r"\csname", r"\@namedef", r"\csdef", r"\cslet", r"\cs_set", r"\cs_gset", r"\ExplSyntaxOn", r"\kvsetkeys", r"\setkeys", r"\PassOptionsToClass", r"\catcode", r"\ctexset", r"\ctexsetup", r"\titleformat", r"\titlespacing", r"\bibliographyunit", r"\setsansfont", r"\setCJKsansfont", r"\sfdefault", r"\familydefault", "env/comments/", "env/resolution/", "cmd/comments/", "cmd/endcomments/", "cmd/resolution/", "cmd/endresolution/", "cmd/thusetup/", "cmd/chapter/", "cmd/clearpage/", "cmd/cleardoublepage/", "chapter/break"].iter().any(|s| source.contains(s))
}

fn settings(
    source: &str,
    mut degree: String,
    mut language: String,
    allow: bool,
) -> Result<(String, String), String> {
    let body = source.find(r"\begin{document}").unwrap_or(source.len());
    let bytes = source.as_bytes();
    let (mut pos, mut groups, mut conditionals) = (0, 0usize, 0usize);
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
                let name = pos;
                while bytes
                    .get(pos)
                    .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'@')
                {
                    pos += 1;
                }
                if pos == name {
                    pos = (pos + 1).min(bytes.len());
                    continue;
                }
                let name = &source[name..pos];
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
                if name == "documentclass" && (groups != 0 || conditionals != 0) {
                    return Err("scoped or conditional class selection is unproven".into());
                }
                if name != "thusetup" {
                    continue;
                }
                while bytes.get(pos).is_some_and(u8::is_ascii_whitespace) {
                    pos += 1;
                }
                if bytes.get(pos) != Some(&b'{') {
                    return Err("dynamic backmatter setup".into());
                }
                let (keys, end) = braced_group(source, pos);
                if bytes.get(end) != Some(&b'}') {
                    return Err("unbalanced backmatter setup".into());
                }
                for (key, value) in kv_list(keys) {
                    if key.contains(['\\', '#', '{']) {
                        return Err("dynamic setup key may change backmatter".into());
                    }
                    if !matches!(
                        key.as_str(),
                        "degree" | "language" | "main-language" | "font" | "fontset" | "system"
                    ) {
                        continue;
                    }
                    if !allow || start >= body || groups != 0 || conditionals != 0 {
                        return Err(
                            "body, scoped, hooked or package backmatter settings are unproven"
                                .into(),
                        );
                    }
                    let value = strip_braces(
                        value
                            .as_deref()
                            .ok_or_else(|| "missing backmatter setting".to_string())?,
                    );
                    match (key.as_str(), value.as_str()) {
                        ("degree", "master" | "doctor" | "bachelor" | "postdoc") => degree = value,
                        // Before begin-document language also resets main-language.
                        ("language" | "main-language", "chinese" | "english") => language = value,
                        ("font", "auto" | "times") => {}
                        ("fontset", "auto" | "windows" | "mac") => {}
                        ("system", "auto" | "windows" | "mac") => {}
                        _ => return Err("dynamic or unknown backmatter state".into()),
                    }
                }
                pos = end + 1;
            }
            _ => pos += 1,
        }
    }
    Ok((degree, language))
}

fn packages(
    source: &str,
    base: &Path,
    seen: &mut HashSet<String>,
    depth: usize,
) -> Result<(), String> {
    if depth > 8 {
        return Err("backmatter local-package audit limit exceeded".into());
    }
    if Regex::new(
        r"\\(?:input|include|InputIfFileExists|RequirePackageWithOptions)(?:[^A-Za-z@]|$)",
    )
    .is_match(source)
    {
        return Err("indirect package/input backmatter definitions are unproven".into());
    }
    for item in Regex::new(r"\\(?:usepackage|RequirePackage)\s*(?:\[[^\]]*\])?\s*\{([^}]+)\}")
        .find_iter(source)
    {
        for name in item.group_str(1).split(',').map(str::trim) {
            if name.contains(['\\', '#']) || matches!(name, "titlesec" | "sectsty" | "fncychap") {
                return Err("package changes backmatter chapter state".into());
            }
            if !seen.insert(name.to_string()) {
                continue;
            }
            let path = base.join(format!("{name}.sty"));
            if !path.is_file() {
                continue;
            }
            let text = std::fs::read_to_string(path)
                .map_err(|_| "backmatter local package is unreadable".to_string())?;
            let text = protected(&text);
            if mutation(&text) {
                return Err("a local package overrides backmatter semantics or formatting".into());
            }
            settings(&text, String::new(), String::new(), false)?;
            packages(&text, base, seen, depth + 1)?;
        }
    }
    Ok(())
}

fn audit(source: &str, base_dir: &str) -> Result<bool, String> {
    crate::parser::chapter_pagination::inspect(source, base_dir)?;
    let source = protected(source);
    if mutation(&source) {
        return Err("source overrides backmatter definitions, hooks, or formatting".into());
    }
    let base = Path::new(base_dir);
    if [
        "thuthesis-pdf-test-config.tex",
        "thuthesis-log-test-config.tex",
    ]
    .iter()
    .any(|name| base.join(name).exists())
    {
        return Err("unproven thuthesis test configuration".into());
    }
    let class = std::fs::read_to_string(base.join("thuthesis.cls"))
        .map_err(|_| "the local backmatter class is unreadable".to_string())?;
    if !super::pages::audited_class(&class) {
        return Err("the local backmatter class is not the complete audited thuthesis".into());
    }
    let declaration = Regex::new(r"\\documentclass\s*(?:\[([^\]]*)\])?\s*\{\s*thuthesis\s*\}");
    if declaration.find_iter(&source).len() != 1 {
        return Err("backmatter requires one literal class selection".into());
    }
    let selected = declaration.search(&source).unwrap();
    let (mut degree, mut language) = ("doctor".to_string(), "chinese".to_string());
    for (key, value) in kv_list(selected.group_str(1)) {
        if matches!(key.as_str(), "degree" | "language") {
            let value = strip_braces(
                value
                    .as_deref()
                    .ok_or_else(|| "missing class backmatter state".to_string())?,
            );
            if key == "degree" {
                degree = value;
            } else {
                language = value;
            }
        } else if matches!(key.as_str(), "font" | "fontset" | "system") {
            let value = strip_braces(
                value
                    .as_deref()
                    .ok_or_else(|| "missing backmatter font setting".to_string())?,
            );
            if !match key.as_str() {
                "font" => matches!(value.as_str(), "auto" | "times"),
                _ => matches!(value.as_str(), "auto" | "windows" | "mac"),
            } {
                return Err("backmatter sans-font selection is not supported".into());
            }
        }
    }
    let (degree, language) = settings(&source, degree, language, true)?;
    let mut seen = HashSet::new();
    packages(&source, base, &mut seen, 0)?;
    // The pinned class is trusted; recursively audit its local package loads.
    for item in
        Regex::new(r"\\RequirePackage\s*(?:\[[^\]]*\])?\s*\{[^}]+\}").find_iter(&protected(&class))
    {
        packages(item.as_str(), base, &mut seen, 0)?;
    }
    match degree.as_str() {
        "bachelor" | "postdoc" => Ok(false),
        "master" | "doctor" if language == "chinese" => Ok(true),
        _ => Err(
            "native backmatter currently requires a Chinese main-language graduate thesis".into(),
        ),
    }
}

fn default_title(base_dir: &str, command: &str) -> Result<String, String> {
    let class = std::fs::read_to_string(Path::new(base_dir).join("thuthesis.cls"))
        .map_err(|_| "backmatter title unavailable".to_string())?;
    let declaration = format!(r"\def\thu@{command}@name");
    let start = class
        .find(&declaration)
        .ok_or_else(|| "audited backmatter title unavailable".to_string())?
        + declaration.len();
    static_text("backmatter", braced_group(&class, start).0)
}

fn title(options: Option<&str>, default: &str) -> Result<String, String> {
    let Some(options) = options.filter(|s| !s.trim().is_empty()) else {
        return Ok(default.into());
    };
    // Validate balance before the existing top-level comma splitter, which is
    // deliberately tolerant for general conversion.
    static_text("backmatter", options)?;
    let keys = kv_list(options);
    if keys.len() != 1 {
        return Err("multiple backmatter options are unproven".into());
    }
    match (keys[0].0.as_str(), keys[0].1.as_deref()) {
        ("name", Some(value)) => static_text("backmatter", &strip_braces(value)),
        (_, None) => static_text("backmatter", &strip_braces(&keys[0].0)),
        _ => Err("unknown backmatter option".into()),
    }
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
    let acknowledgements = super::acknowledgements::inspect(source, base_dir);
    let reserved = source.contains(SOURCE_MACRO) || source.contains(NATIVE_ENV);
    let (literal_source, literals) = protect_literal_regions(source);
    let mask = comment_mask(&literal_source);
    let events = Regex::new(
        r"\\(begin|end)\s*\{\s*(comments|resolution|(?:acknowledgements?|acknowledgments?|acks)\*?)\s*\}",
    );
    let mut calls = HashMap::new();
    let mut out = String::new();
    let mut copied = 0usize;
    for Environment {
        start,
        open_end,
        body_end,
        end,
        top_level,
        name,
    } in environments(&mask, &events)
    {
        let command = name.to_owned();
        let parsed_option = if command == "comments" {
            optional("backmatter", &mask, open_end)
        } else {
            Ok((None, open_end))
        };
        let body_start = parsed_option
            .as_ref()
            .map_or(open_end, |(_, end)| *end)
            .min(body_end);
        let original = restore_literal_regions(literal_source[start..end].to_string(), &literals);
        let native_title = proof.clone().and_then(|graduate| {
            if reserved || !top_level
                || Regex::new(r"\\(?:string|meaning|noexpand|unexpanded|aftergroup|afterassignment|futurelet|expandafter)\s*$").is_match(&mask[..start]) {
                return Err("nested, scoped, conditional, generated, or unclosed backmatter use is unproven".into());
            }
            let (option, _) = parsed_option.as_ref().map_err(Clone::clone)?;
            let option = option.map(|value| restore_literal_regions(value.to_string(), &literals));
            if command.starts_with("ack") && command != super::acknowledgements::COMMAND {
                return Err("this acknowledgements variant has no audited native profile; retaining the complete environment".into());
            }
            if command == super::acknowledgements::COMMAND {
                if !graduate {
                    return Err("native acknowledgements requires a Chinese graduate thesis; other degree branches retain their complete source".into());
                }
                acknowledgements.clone()?;
                return Ok(Some(super::acknowledgements::title()));
            }
            if !graduate { return Ok(None); }
            title(option.as_deref(), &default_title(base_dir, &command)?).map(Some)
        });
        let id = calls.len().to_string();
        out.push_str(&literal_source[copied..start]);
        if matches!(&native_title, Ok(Some(_))) {
            out.push_str(&format!("\\begin{{{NATIVE_ENV}}}[{SOURCE_KEY}{id}]"));
            out.push_str(&literal_source[body_start..body_end]);
            out.push_str(&format!(r"\end{{{NATIVE_ENV}}}"));
        } else {
            out.push_str(&format!("\\{SOURCE_MACRO}{{{id}}}"));
        }
        calls.insert(
            id,
            Call {
                original,
                command,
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

// Reject unsupported nodes before Builder consumes them. A post-parse block
// check alone cannot undo invisible effects such as a label being attached to
// the preceding chapter or a rejected chapter opening a citation unit.
pub(in crate::parser) fn supported_nodes(nodes: &[Node]) -> bool {
    nodes.iter().all(|node| {
        let arguments_safe = || {
            node.nodeargd().is_none_or(|args| {
                args.argnlist
                    .iter()
                    .flatten()
                    .all(|argument| supported_nodes(std::slice::from_ref(argument)))
            })
        };
        match &node.kind {
            NodeKind::Chars { .. } | NodeKind::Comment { .. } => true,
            NodeKind::Group { nodelist, .. } => supported_nodes(nodelist),
            NodeKind::Specials { specials_chars, .. } => {
                matches!(specials_chars.as_str(), "~" | "``" | "''" | "--" | "---")
                    && arguments_safe()
            }
            NodeKind::Macro { macroname, .. } => {
                matches!(
                    macroname.as_str(),
                    "textbf"
                        | "textit"
                        | "emph"
                        | "textsl"
                        | "underline"
                        | "texttt"
                        | "textsc"
                        | "textsuperscript"
                        | "textsubscript"
                        | "textrm"
                        | "textnormal"
                        | "textmd"
                        | "textup"
                        | "bfseries"
                        | "itshape"
                        | "slshape"
                        | "scshape"
                        | "ttfamily"
                        | "rmfamily"
                        | "normalfont"
                        | "mdseries"
                        | "upshape"
                        | "textcolor"
                        | "color"
                        | "normalcolor"
                        | "par"
                        | "noindent"
                        | "indent"
                        | "centering"
                        | "raggedright"
                        | "raggedleft"
                        | "\\"
                        | "newline"
                        | "linebreak"
                        | "nolinebreak"
                        | "%"
                        | "&"
                        | "_"
                        | "#"
                        | "$"
                        | "{"
                        | "}"
                        | "textbackslash"
                        | "textasciitilde"
                        | "textasciicircum"
                ) && arguments_safe()
            }
            _ => false,
        }
    })
}

pub(in crate::parser) fn supported_blocks(blocks: &[Block]) -> bool {
    fn inlines(values: &[Inline]) -> bool {
        values.iter().all(|value| match value {
            Inline::Text(_) | Inline::LineBreak(_) => true,
            Inline::Emphasis(value) => inlines(&value.inlines),
            Inline::FontSize(value) => inlines(&value.inlines),
            Inline::Colored(value) => inlines(&value.inlines),
            _ => false,
        })
    }
    blocks
        .iter()
        .all(|block| matches!(block, Block::Paragraph(value) if inlines(&value.inlines)))
}

pub(in crate::parser) fn recheck(prepared: &mut Prepared, source: &str, base_dir: &str) {
    if !prepared.native_context {
        return;
    }
    let proof = audit(source, base_dir);
    if proof.is_err() {
        prepared.native_context = false;
        for call in prepared.calls.values_mut() {
            call.title = Err("expanded or conditional source may override backmatter semantics; retaining the complete original environment".into());
        }
        return;
    }
    if !matches!(proof, Ok(true)) || super::acknowledgements::inspect(source, base_dir).is_err() {
        for call in prepared
            .calls
            .values_mut()
            .filter(|call| call.command == super::acknowledgements::COMMAND)
        {
            if matches!(call.title, Ok(Some(_))) {
                call.title = Err("expanded or conditional source may override acknowledgements state, title, or hooks; retaining the complete original environment".into());
            }
        }
    }
}
