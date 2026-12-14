//! A deliberately small, scoped siunitx range formatter.
//! No document-language heuristic: the audited local class supplies its
//! own language hook; unsupported programs and keys retain the invocation.
use std::path::Path;
use std::sync::Arc;

use tex2word_ir::re::Regex;
use tex2word_latexwalker::{ContextDb, LatexWalker, Node, NodeKind, ParsingState, Stop};

use super::helpers::{brace_groups, kv_list, optional_group};
use crate::{macros, preprocess, siunitx};

#[derive(Clone)]
pub(super) struct RangeState {
    loaded: bool,
    thesis: bool,
    language: String,
    main_language: String,
    degree: String,
    preamble_phase: bool,
    phrase: String,
    repeat: bool,
    decimal: char,
    unavailable: Option<String>,
}

impl Default for RangeState {
    fn default() -> Self {
        Self {
            loaded: false,
            thesis: false,
            language: "chinese".into(),
            main_language: "chinese".into(),
            degree: "doctor".into(),
            preamble_phase: true,
            phrase: " to ".into(),
            repeat: true,
            decimal: '.',
            unavailable: None,
        }
    }
}

fn raw(nodes: &[Node]) -> String {
    nodes.iter().map(Node::latex_verbatim).collect()
}

pub(super) fn bibliography_configuration(node: &Node) -> bool {
    node.environmentname() == Some("thebibliography")
        && Regex::new(r"\\(?:sisetup|thusetup)(?![A-Za-z@])").is_match(node.latex_verbatim())
}

// Validate balance before the existing tolerant key-list splitter. Remove
// one outer brace pair without trimming meaningful phrase whitespace.
fn value(source: &str) -> Result<&str, String> {
    let s = source.trim();
    let mut depth = 0usize;
    let mut slash = false;
    for (pos, ch) in s.char_indices() {
        if slash {
            slash = false;
            continue;
        }
        if ch == '\\' {
            slash = true;
            continue;
        }
        if ch == '{' {
            depth += 1;
        }
        if ch == '}' {
            depth = depth.checked_sub(1).ok_or("unbalanced range option")?;
            if depth == 0 && s.starts_with('{') && pos + 1 != s.len() {
                return Err("range option has trailing source".into());
            }
        }
    }
    if depth != 0 {
        return Err("unbalanced range option".into());
    }
    Ok(if s.starts_with('{') {
        &s[1..s.len() - 1]
    } else {
        s
    })
}

fn phrase(source: &str) -> Result<String, String> {
    let s = value(source)?;
    if s.starts_with(r"\text{") && s.ends_with('}') {
        return phrase(&s[5..]);
    }
    // The only command-bearing language phrases admitted here are the
    // exact audited class/package shapes; arbitrary macros never execute.
    let compact: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    if compact == r"\TextOrMath{\space}{\}\text{to}\TextOrMath{\space}{\}" {
        return Ok(" to ".into());
    }
    if s.chars()
        .any(|c| "\\{}#$%&_^".contains(c) || c.is_control())
    {
        return Err("dynamic or unsupported range phrase".into());
    }
    Ok(s.replace('~', "\u{00a0}"))
}

fn options(source: &str) -> Result<Vec<(String, String)>, String> {
    // Wrapping the complete list validates nested groups while allowing
    // several comma-separated braced values.
    value(&format!("{{{source}}}"))?;
    kv_list(source)
        .into_iter()
        .map(|(key, v)| {
            let v = v.ok_or_else(|| format!("bare siunitx key {key}"))?;
            Ok((key, v))
        })
        .collect()
}

fn hidden_free(source: &str) -> String {
    let (source, _) = macros::protect_literal_regions(source);
    let source = preprocess::strip_comments(&source);
    let mut output = String::new();
    let mut pos = 0;
    while pos < source.len() {
        if let Some(end) = preprocess::inline_literal_end(&source, pos) {
            pos = end;
            continue;
        }
        let ch = source[pos..].chars().next().unwrap();
        output.push(ch);
        pos += ch.len_utf8();
        if ch == '\\' {
            if let Some(next) = source[pos..].chars().next() {
                if !next.is_ascii_alphabetic() && next != '@' {
                    output.push(next);
                    pos += next.len_utf8();
                }
            }
        }
    }
    output
}

fn audit(source: &str, expanded: &str, base_dir: &str, class: &str) -> Result<(), String> {
    let local = macros::local_package_sources(source, base_dir);
    let source = hidden_free(source);
    let expanded = hidden_free(expanded);
    let local = hidden_free(&local);
    if Path::new(base_dir).join("siunitx.sty").exists() {
        return Err("a local siunitx implementation is outside the supported defaults".into());
    }
    if class == "thuthesis" {
        let path = Path::new(base_dir).join("thuthesis.cls");
        let class =
            std::fs::read_to_string(path).map_err(|_| "local thuthesis definitions unavailable")?;
        if !super::thuthesis::pages::audited_class(&class) {
            return Err("thuthesis language hook differs from the complete audited class".into());
        }
        if [
            "thuthesis-pdf-test-config.tex",
            "thuthesis-log-test-config.tex",
        ]
        .iter()
        .any(|name| Path::new(base_dir).join(name).exists())
        {
            return Err("automatic class configuration is unproven".into());
        }
    } else if !matches!(class, "article" | "report" | "book")
        || Path::new(base_dir).join(format!("{class}.cls")).exists()
    {
        return Err("range defaults of this custom class are unproven".into());
    }
    let sensitive = |name: &str| {
        matches!(
            name,
            "sisetup"
                | "SIrange"
                | "qtyrange"
                | "numrange"
                | "thusetup"
                | "TextOrMath"
                | "text"
                | "space"
                | "maketitle"
                | "copyrightpage"
                | "statement"
        ) || siunitx::known_unit_macro(name)
    };
    for text in [&source, &local] {
        let (definitions, _) = macros::collect_macros(text);
        if definitions.keys().any(|name| sensitive(name)) {
            return Err("source/package redefines range or builtin unit semantics".into());
        }
        let changes_configuration = |body: &str| {
            Regex::new(
            r"\\(?:sisetup|thusetup|maketitle|copyrightpage|statement|selectlanguage)(?![A-Za-z@])"
        ).is_match(body)
        };
        if definitions
            .values()
            .any(|definition| changes_configuration(&definition.body))
        {
            return Err("a delayed macro may execute range configuration".into());
        }
        // collect_environments deliberately filters native/redefined and
        // unsafe environments. Its returned list is not an audit inventory.
        let environment_definition = Regex::new(
            r"\\(?:newenvironment|renewenvironment|provideenvironment|NewEnviron|RenewEnviron|NewDocumentEnvironment|RenewDocumentEnvironment|DeclareDocumentEnvironment|ProvideDocumentEnvironment)(?![A-Za-z@])",
        );
        if environment_definition.is_match(text)
            && (class == "thuthesis" || changes_configuration(text))
        {
            return Err("an environment definition may execute range configuration or change class language scope".into());
        }
        let (environments, _) = macros::collect_environments(text);
        if environments.iter().any(|environment| {
            (class == "thuthesis"
                && matches!(
                    environment.name.as_str(),
                    "abstract" | "abstract*" | "committee" | "survey" | "translation"
                ))
                || changes_configuration(&environment.begin)
                || changes_configuration(&environment.end)
        }) {
            return Err("an environment definition may execute range configuration".into());
        }
        for found in Regex::new(r"\\let\s*\\([A-Za-z@]+)").find_iter(text) {
            if sensitive(found.group_str(1)) {
                return Err("a range or unit alias is unproven".into());
            }
        }
        if [
            r"\catcode",
            r"\csname",
            r"\@namedef",
            r"\csdef",
            r"\cslet",
            r"\ExplSyntaxOn",
            r"\global",
            r"\AtBeginDocument",
            r"\AtEndDocument",
            r"\AddToHook",
            r"\AtBeginEnvironment",
            r"\AtEndEnvironment",
            r"\DeclareSIUnit",
            r"\DeclareSIQuantity",
            r"\DeclareSIQualifier",
            r"\apptocmd",
            r"\pretocmd",
            r"\patchcmd",
            r"\appto",
            r"\preto",
            r"\BeforeBeginEnvironment",
            r"\AfterEndEnvironment",
            r"\PassOptionsToPackage",
            r"\PassOptionsToClass",
            r"\thu@option@hook",
            r"\thu@set@siunitx",
            r"\thu@language",
            r"\thu@main@language",
        ]
        .iter()
        .any(|needle| text.contains(needle))
        {
            return Err("dynamic range/unit/class configuration is unproven".into());
        }
    }
    if [
        r"\sisetup",
        r"\thusetup",
        r"\SIrange",
        r"\qtyrange",
        r"\numrange",
    ]
    .iter()
    .any(|needle| local.contains(needle))
    {
        return Err("range configuration executed by a local package is unproven".into());
    }
    // Macro bodies are not executed at definition time. Relevant delayed
    // settings were rejected above; do not treat an unrelated math macro's
    // own conditional as a top-level state mutation.
    let (_, executable) = macros::collect_macros(&source);
    let (_, executable) = macros::collect_environments(&executable);
    if Regex::new(r"\\(?:if[A-Za-z@]*|else|fi|begingroup|endgroup|bgroup|egroup)(?![A-Za-z@])")
        .is_match(&executable)
    {
        return Err(
            "unmodelled conditional or explicit group commands may alter range state".into(),
        );
    }
    if class != "thuthesis"
        && Regex::new(
            r"\\(?:selectlanguage|foreignlanguage|setmainlanguage|setdefaultlanguage)(?![A-Za-z@])",
        )
        .is_match(&expanded)
    {
        return Err(
            "language-dependent siunitx translations are outside the supported subset".into(),
        );
    }
    for found in Regex::new(r"\\usepackage\s*\[([^\]]*)\]\s*\{babel\}").find_iter(&expanded) {
        if !found
            .group_str(1)
            .split(',')
            .all(|s| matches!(s.trim(), "english" | "american" | "british"))
        {
            return Err("non-English babel range translations are unproven".into());
        }
    }
    Ok(())
}

impl RangeState {
    pub(super) fn from_source(
        source: &str,
        expanded: &str,
        preamble: &str,
        base_dir: &str,
        class: &str,
        context: Arc<ContextDb>,
    ) -> Self {
        let mut state = Self {
            thesis: class == "thuthesis",
            ..Self::default()
        };
        state.unavailable = audit(source, expanded, base_dir, class).err();
        let walker = LatexWalker::new(preamble, context);
        match walker.get_latex_nodes(0, &Stop::default(), &ParsingState::default()) {
            Ok((nodes, _, _)) => state.preamble(&nodes),
            Err(_) => state.fail("preamble range configuration could not be parsed"),
        }
        state.preamble_phase = false;
        state
    }

    fn fail(&mut self, reason: impl Into<String>) {
        if self.unavailable.is_none() {
            self.unavailable = Some(reason.into());
        }
    }

    fn language(&mut self, language: &str) -> Result<(), String> {
        if !matches!(language, "chinese" | "english") {
            return Err("dynamic/unknown thesis language".into());
        }
        self.language = language.into();
        if self.loaded {
            self.phrase = if language == "chinese" { "～" } else { " to " }.into();
        }
        Ok(())
    }

    fn apply(&mut self, source: &str) -> Result<(), String> {
        for (key, input) in options(source)? {
            match key.as_str() {
                "range-phrase" => self.phrase = phrase(&input)?,
                "range-units" => {
                    self.repeat = match value(&input)? {
                        "repeat" => true,
                        "single" => false,
                        _ => return Err("unsupported range-units mode".into()),
                    }
                }
                "locale" => {
                    self.decimal = match value(&input)? {
                        "UK" | "US" => '.',
                        "BR" | "DE" | "FR" | "IT" | "SI" => ',',
                        _ => return Err("unsupported locale/unit-product configuration".into()),
                    }
                }
                "output-decimal-marker" => {
                    self.decimal = match value(&input)? {
                        "." => '.',
                        "," => ',',
                        _ => return Err("unsupported output-decimal-marker".into()),
                    }
                }
                _ => return Err(format!("unsupported siunitx range setting {key}")),
            }
        }
        Ok(())
    }

    fn setup_language(&mut self, source: &str) -> Result<bool, String> {
        let mut pure_language = true;
        for (key, input) in options(source)? {
            match key.as_str() {
                "language" => {
                    self.language(value(&input)?)?;
                    // The audited class syncs main-language only while its
                    // begin-document hook is still present.
                    if self.preamble_phase {
                        self.main_language = self.language.clone();
                    }
                }
                "main-language" => {
                    let language = value(&input)?;
                    if !matches!(language, "chinese" | "english") {
                        return Err("dynamic thesis main-language".into());
                    }
                    self.main_language = language.into();
                }
                "degree" => {
                    let degree = value(&input)?;
                    if !matches!(degree, "bachelor" | "master" | "doctor" | "postdoc") {
                        return Err("dynamic thesis degree may alter language callbacks".into());
                    }
                    self.degree = degree.into();
                    pure_language = false;
                }
                _ => {
                    // Unrelated setup calls retain their existing parser path.
                    if key.chars().any(|c| "\\{}#".contains(c)) {
                        return Err("dynamic thesis setting key".into());
                    }
                    pure_language = false;
                }
            }
        }
        Ok(pure_language)
    }

    pub(super) fn class_command(&mut self, node: &Node) {
        if !self.thesis {
            return;
        }
        let name = node.macroname().unwrap_or("");
        let reset = match name {
            "maketitle" => true,
            "copyrightpage" if self.degree != "postdoc" => {
                optional_group(node).is_none_or(|group| raw(group).trim().is_empty())
            }
            "statement" => match optional_group(node) {
                None => true,
                Some(group) => {
                    let option = raw(group);
                    if matches!(
                        option.trim(),
                        "" | "page-style=empty" | "page-style=plain" | "page-style=auto"
                    ) {
                        true
                    } else {
                        self.fail("statement file/options may alter the range language callback");
                        false
                    }
                }
            },
            _ => false,
        };
        if reset {
            let language = self.main_language.clone();
            if let Err(reason) = self.language(&language) {
                self.fail(reason);
            }
        }
    }

    fn preamble(&mut self, nodes: &[Node]) {
        for node in nodes {
            if let NodeKind::Group { nodelist, .. } = &node.kind {
                let previous = self.clone();
                self.preamble(nodelist);
                *self = previous;
                continue;
            }
            let name = node.macroname().unwrap_or("");
            if !matches!(
                name,
                "sisetup" | "thusetup" | "documentclass" | "usepackage" | "RequirePackage"
            ) && Regex::new(r"\\(?:SIrange|qtyrange|numrange)(?![A-Za-z@])")
                .is_match(node.latex_verbatim())
            {
                self.fail("range execution time in stored preamble content is unproven");
            }
            if name == "documentclass" && self.thesis {
                if let Some(opts) = optional_group(node) {
                    if let Err(reason) = self.setup_language(&raw(opts)) {
                        self.fail(reason);
                    }
                }
                self.main_language = self.language.clone();
            } else if matches!(name, "usepackage" | "RequirePackage") {
                let groups = brace_groups(node);
                if groups
                    .last()
                    .is_some_and(|g| raw(g).split(',').any(|n| n.trim() == "siunitx"))
                {
                    if self.loaded {
                        if optional_group(node).is_some() {
                            self.fail("repeated siunitx load with options is unproven");
                        }
                        continue;
                    }
                    self.loaded = true;
                    if let Some(opts) = optional_group(node) {
                        if let Err(reason) = self.apply(&raw(opts)) {
                            self.fail(reason);
                        }
                    }
                    if self.thesis {
                        let language = self.language.clone();
                        if let Err(reason) = self.language(&language) {
                            self.fail(reason);
                        }
                    }
                }
            } else {
                self.observe(node);
            }
        }
    }

    pub(super) fn observe(&mut self, node: &Node) -> bool {
        let name = node.macroname().unwrap_or("");
        if name != "sisetup" && !(self.thesis && name == "thusetup") {
            return false;
        }
        let may_consume = self.unavailable.is_none();
        let groups = brace_groups(node);
        let result = if let Some(group) = groups.last() {
            if name == "sisetup" {
                if self.loaded {
                    self.apply(&raw(group)).map(|()| true)
                } else {
                    Err("sisetup before proven package loading".into())
                }
            } else {
                self.setup_language(&raw(group))
            }
        } else {
            Err("malformed range configuration".into())
        };
        match result {
            Ok(consumed) => consumed && may_consume,
            Err(reason) => {
                self.fail(reason);
                false
            }
        }
    }

    pub(super) fn enter_environment(&mut self, node: &Node) {
        let name = node.environmentname().unwrap_or("");
        if super::helpers::argnlist(node)
            .iter()
            .flatten()
            .any(|argument| {
                Regex::new(r"\\(?:sisetup|thusetup)(?![A-Za-z@])")
                    .is_match(argument.latex_verbatim())
            })
        {
            self.fail("range configuration in environment arguments/preambles is unproven");
        }
        if self.thesis && matches!(name, "abstract" | "abstract*") {
            let _ = self.language(if name == "abstract" {
                "chinese"
            } else {
                "english"
            });
        } else if self.thesis && matches!(name, "translation" | "survey") {
            self.fail("range language in translation/survey is unproven");
        }
    }

    fn number(&self, source: &str) -> Result<String, String> {
        let source = source.trim().strip_prefix('+').unwrap_or(source.trim());
        let digits = source;
        let parts: Vec<_> = digits.split('.').collect();
        if parts.is_empty()
            || parts.len() > 2
            || parts.iter().any(|part| {
                part.is_empty() || part.len() > 4 || !part.bytes().all(|c| c.is_ascii_digit())
            })
        {
            return Err("range number is outside the simple literal decimal subset".into());
        }
        if parts[0].len() > 1 && parts[0].starts_with('0') {
            return Err("range number normalization with leading zeros is unproven".into());
        }
        Ok(source.replace('.', &self.decimal.to_string()))
    }

    pub(super) fn render(&self, node: &Node) -> Result<String, String> {
        if let Some(reason) = &self.unavailable {
            return Err(reason.clone());
        }
        if !self.loaded {
            return Err("siunitx package loading is unproven".into());
        }
        let mut local = self.clone();
        if let Some(opts) = optional_group(node) {
            local.apply(&raw(opts))?;
        }
        let groups = brace_groups(node);
        let quantity = node.macroname() != Some("numrange");
        if groups.len() != if quantity { 3 } else { 2 } {
            return Err("malformed range invocation".into());
        }
        let first = local.number(&raw(groups[0]))?;
        let last = local.number(&raw(groups[1]))?;
        if !quantity {
            return Ok(format!("{first}{}{last}", local.phrase));
        }
        let unit = siunitx::literal_units_to_text(groups[2])
            .filter(|text| siunitx::known_literal_unit(text))
            .ok_or("range unit is outside the checked single-unit subset")?;
        let separator = if matches!(unit.as_str(), "°" | "′" | "″") {
            ""
        } else {
            siunitx::THIN
        };
        let tail = format!("{separator}{unit}");
        Ok(if local.repeat {
            format!("{first}{tail}{}{last}{tail}", local.phrase)
        } else {
            format!("{first}{}{last}{tail}", local.phrase)
        })
    }
}
