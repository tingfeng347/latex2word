//! Native covers for the complete audited graduate academic thuthesis class.
//! Values belong to one literal maketitle call; uncertain programs retain it.
use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::builder::Builder;
use super::helpers::{braced_group, kv_list, read_bracket, strip_braces};
use crate::macros::protect_literal_regions;
use crate::preprocess::strip_comments;
use tex2word_ir::re::Regex;
use tex2word_ir::{Block, ClassPage, Inline, Paragraph};

const FIELDS: [&str; 16] = [
    "title",
    "title*",
    "degree-category",
    "degree-category*",
    "department",
    "discipline",
    "discipline*",
    "author",
    "author*",
    "supervisor",
    "supervisor*",
    "associate-supervisor",
    "associate-supervisor*",
    "co-supervisor",
    "co-supervisor*",
    "date",
];
const CONTROLS: [&str; 9] = [
    "degree",
    "degree-type",
    "thesis-type",
    "main-language",
    "language",
    "include-spine",
    "secret-level",
    "secret-year",
    "output",
];

#[derive(Clone)]
pub(super) struct CoverData {
    fields: HashMap<String, String>,
    text: ClassText,
    print: bool,
    date: String,
}

#[derive(Clone)]
struct ClassText {
    version: String,
    degree_before: String,
    degree_after: String,
    labels: [String; 6],
    english: [String; 4],
    in_word: String,
    by_word: String,
    supervisors: [String; 3],
    months: Vec<String>,
}

fn protected(source: &str) -> String {
    let (source, _) = protect_literal_regions(source);
    strip_comments(&source)
}

fn mutation(source: &str) -> bool {
    // The complete class identity is checked before using this audit. Its
    // three math-style switches are read-only queries unrelated to covers;
    // definitions/assignments to those same control sequences still veto.
    let private_write = Regex::new(r"\\(?:newif|newcommand|renewcommand|providecommand|DeclareRobustCommand|newrobustcmd|renewrobustcmd|providerobustcmd|NewDocumentCommand|RenewDocumentCommand|DeclareDocumentCommand|ProvideDocumentCommand|def|gdef|edef|xdef|let|futurelet|LetLtxMacro|chardef|mathchardef|countdef|dimendef|skipdef|muskipdef|toksdef|font|apptocmd|pretocmd|patchcmd|appto|preto)\s*\*?\s*\{?\s*\\(?:if)?thu@").is_match(source);
    let remaining = Regex::new(r"\\ifthu@math@style@(?:TeX|GB|ISO)(?![A-Za-z@])").sub("", source);
    private_write || Regex::new(r"\\(?:if)?thu@").is_match(&remaining)
        || Regex::new(r"\\(?:newcommand|renewcommand|providecommand|DeclareRobustCommand|newrobustcmd|renewrobustcmd|providerobustcmd|NewDocumentCommand|RenewDocumentCommand|DeclareDocumentCommand|ProvideDocumentCommand|def|gdef|edef|xdef|let|LetLtxMacro|apptocmd|pretocmd|patchcmd|appto|preto)\s*\*?\s*\{?\s*\\(?:maketitle|version|LaTeX|TeX|thusetup|newgeometry|restoregeometry|cleardoublepage|clearpage)(?![A-Za-z@])").is_match(source)
        || ["cmd/maketitle/", "cmd/thusetup/", "cmd/newgeometry/", "cmd/restoregeometry/", r"\catcode", r"\endlinechar", r"\scantokens"].iter().any(|word| source.contains(word))
}

fn packages(
    source: &str,
    base: &Path,
    seen: &mut HashSet<String>,
    depth: usize,
) -> Result<(), String> {
    if depth > 8 {
        return Err("cover local-package audit limit exceeded".into());
    }
    for call in Regex::new(r"\\(?:usepackage|RequirePackage)\s*(?:\[[^\]]*\])?\s*\{([^}]+)\}")
        .find_iter(source)
    {
        for name in call.group_str(1).split(',').map(str::trim) {
            if !seen.insert(name.into()) {
                continue;
            }
            let path = base.join(format!("{name}.sty"));
            if !path.is_file() {
                continue;
            }
            let source = std::fs::read_to_string(path)
                .map_err(|_| "local cover package is unreadable".to_string())?;
            let source = protected(&source);
            if mutation(&source)
                || Regex::new(r"\\(?:thusetup|maketitle)(?![A-Za-z@])").is_match(&source)
            {
                return Err(
                    "a local package may change the audited cover program or metadata".into(),
                );
            }
            packages(&source, base, seen, depth + 1)?;
        }
    }
    Ok(())
}

fn group(source: &str, mut position: usize) -> Result<(&str, usize), String> {
    while source
        .as_bytes()
        .get(position)
        .is_some_and(u8::is_ascii_whitespace)
    {
        position += 1;
    }
    if source.as_bytes().get(position) != Some(&b'{') {
        return Err("missing literal cover argument group".into());
    }
    let (value, end) = braced_group(source, position);
    if source.as_bytes().get(end) != Some(&b'}') {
        return Err("unbalanced cover argument group".into());
    }
    Ok((value, end + 1))
}

fn definition<'a>(class: &'a str, declaration: &str) -> Result<&'a str, String> {
    let start = class
        .find(declaration)
        .ok_or_else(|| "audited cover declaration unavailable".to_string())?
        + declaration.len();
    group(class, start).map(|(value, _)| value)
}

fn between<'a>(source: &'a str, before: &str, after: &str) -> Result<&'a str, String> {
    let begin = source
        .find(before)
        .ok_or_else(|| "audited cover text boundary unavailable".to_string())?
        + before.len();
    let end = source[begin..]
        .find(after)
        .ok_or_else(|| "audited cover text boundary unavailable".to_string())?
        + begin;
    Ok(&source[begin..end])
}

fn literal(value: &str, chinese: bool) -> Result<String, String> {
    let value = value
        .replace(r"\par", "")
        .replace(r"\bfseries", "")
        .replace(r"\sffamily", "")
        .replace(['{', '}'], "");
    if value.contains('\\') || value.contains('#') {
        return Err("unmodelled command in audited cover prose".into());
    }
    Ok(if chinese {
        value.chars().filter(|c| !c.is_whitespace()).collect()
    } else {
        value.split_whitespace().collect::<Vec<_>>().join(" ")
    })
}

fn without_professional_branch(value: &str) -> Result<String, String> {
    let before = value
        .find(r"\ifthu@degree@type@professional")
        .ok_or_else(|| "audited academic cover branch unavailable".to_string())?;
    let after = value[before..]
        .find(r"\fi")
        .ok_or_else(|| "audited academic cover branch unavailable".to_string())?
        + before
        + 3;
    Ok(format!("{}{}", &value[..before], &value[after..]))
}

fn defaults(class: &str) -> Result<HashMap<String, String>, String> {
    let mut values = HashMap::new();
    let pattern = Regex::new(r"\\thu@define@key\s*\{");
    for call in pattern.find_iter(class) {
        let (keys, _) = group(class, call.end() - 1)?;
        for (key, spec) in kv_list(keys) {
            let mut default = String::new();
            if let Some(spec) = spec {
                let spec = strip_braces(&spec);
                let options = kv_list(&spec);
                if let Some(value) = options
                    .iter()
                    .find(|(name, _)| name == "default")
                    .and_then(|(_, value)| value.as_ref())
                {
                    default = strip_braces(value);
                } else if let Some(value) = options
                    .iter()
                    .find(|(name, _)| name == "choices")
                    .and_then(|(_, value)| value.as_ref())
                {
                    default = kv_list(&strip_braces(value))
                        .first()
                        .map(|(name, _)| name.clone())
                        .unwrap_or_default();
                }
            }
            values.insert(key, default);
        }
    }
    Ok(values)
}

fn class_text(class: &str, master: bool) -> Result<ClassText, String> {
    let version = literal(definition(class, r"\def\version")?, false)?;
    let name = definition(class, r"\newcommand\thu@thesis@name@en")?;
    let thesis_name = literal(
        if master {
            between(name, r"\ifthu@degree@master", r"\else")?
        } else {
            between(name, r"\else", r"\fi")?
        },
        false,
    )?;
    let category = definition(class, r"\newcommand\thu@title@page@degree@category")?;
    let academic =
        without_professional_branch(between(category, r"\ifthu@thesis@type@thesis", r"\else")?)?;
    let (before, after) = academic
        .split_once(r"\thu@degree@category")
        .ok_or_else(|| "audited cover degree field unavailable".to_string())?;
    let degree_before = literal(before, true)?;
    let degree_after = literal(after, true)?;
    let info = definition(class, r"\newcommand\thu@titlepage@info")?;
    let mut labels = HashMap::new();
    for call in Regex::new(r"\\thu@info@item\s*\{").find_iter(info) {
        let (label, end) = group(info, call.end() - 1)?;
        let (_, end) = group(info, end)?;
        let (field, _) = group(info, end)?;
        labels
            .entry(field.to_string())
            .or_insert(literal(label, true)?);
    }
    let info_table = definition(class, r"\newcommand\thu@titlepage@info@tabular[5]")?;
    let colon = literal(between(info_table, r"\thu@pad{#4}{", "}")?, true)?;
    let mut label_values = Vec::new();
    for key in [
        r"\thu@department",
        r"\thu@discipline",
        r"\thu@author",
        r"\thu@supervisor",
        r"\thu@associate@supervisor",
        r"\thu@co@supervisor",
    ] {
        label_values.push(format!(
            "{}{}",
            labels
                .get(key)
                .ok_or_else(|| "audited cover label unavailable".to_string())?,
            colon
        ));
    }
    let english_degree =
        without_professional_branch(definition(class, r"\newcommand\thu@titlepage@en@degree")?)?
            .replace(r"\thu@thesis@name@en{}", &thesis_name);
    let parts: Vec<_> = english_degree.split(r"\par").collect();
    if parts.len() < 5 {
        return Err("audited English degree text unavailable".into());
    }
    let english = [
        literal(parts[0], false)?,
        literal(parts[1], false)?,
        literal(parts[2], false)?,
        literal(parts[3], false)?,
    ];
    let academic = definition(class, r"\newcommand\thu@titlepage@en@graduate@academic")?;
    let in_word = literal(between(academic, r"\vskip 3bp", r"\par")?, false)?;
    let by_word = literal(between(academic, r"{\sffamily", r"\par}")?, false)?;
    let supervisor = definition(class, r"\newcommand\thu@titlepage@en@supervisor")?;
    let separator = literal(between(supervisor, r"\hspace{2bp}", "}")?, false)?;
    // TeX comments consume their newline, so stripped source does not keep
    // tabular rows on distinct lines. Bind each label to its actual branch.
    let supervisor_labels = [
        format!(
            "{}{}",
            thesis_name,
            between(supervisor, r"\thu@thesis@name@en{}", "&")?
        ),
        between(
            supervisor,
            r"\ifx\thu@associate@supervisor@en\@empty\else",
            "&",
        )?
        .into(),
        between(supervisor, r"\ifx\thu@co@supervisor@en\@empty\else", "&")?.into(),
    ]
    .into_iter()
    .map(|label| literal(&label, false).map(|label| format!("{label}{separator} ")))
    .collect::<Result<Vec<_>, _>>()?;
    let months = definition(class, r"\newcommand\thu@date@month[1]")?
        .split(r"\or")
        .skip(1)
        .map(|word| literal(word.trim_end().strip_suffix(r"\fi").unwrap_or(word), false))
        .collect::<Result<Vec<_>, _>>()?;
    if months.len() != 12 {
        return Err("audited cover months unavailable".into());
    }
    Ok(ClassText {
        version,
        degree_before,
        degree_after,
        labels: label_values
            .try_into()
            .map_err(|_| "audited cover labels unavailable")?,
        english,
        in_word,
        by_word,
        supervisors: supervisor_labels
            .try_into()
            .map_err(|_| "audited cover supervisor labels unavailable")?,
        months,
    })
}

/// Cover-related values use a smaller token language than generic fragments.
/// This prevents fragment_inlines' tolerant parse fallback from hiding a macro.
fn pure_value(value: &str) -> Result<(), String> {
    let bytes = value.as_bytes();
    let mut position = 0;
    let mut depth = 0usize;
    while position < bytes.len() {
        match bytes[position] {
            b'{' => {
                depth += 1;
                position += 1;
            }
            b'}' => {
                depth = depth
                    .checked_sub(1)
                    .ok_or_else(|| "unbalanced cover field".to_string())?;
                position += 1;
            }
            b'$' | b'#' | b'&' | b'%' | b'^' | b'_' => {
                return Err("cover field contains unsupported TeX program or math".into())
            }
            b'\\' => {
                position += 1;
                let begin = position;
                if bytes.get(begin).is_none_or(|byte| !byte.is_ascii()) {
                    return Err("unsupported or incomplete cover control symbol".into());
                }
                while bytes
                    .get(position)
                    .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'@')
                {
                    position += 1;
                }
                let name = if position == begin {
                    position = (position + 1).min(bytes.len());
                    &value[begin..position]
                } else {
                    &value[begin..position]
                };
                if !matches!(
                    name,
                    "version"
                        | "LaTeX"
                        | "TeX"
                        | "textbf"
                        | "textit"
                        | "emph"
                        | "\\"
                        | "newline"
                        | "%"
                        | "&"
                        | "#"
                        | "_"
                        | "{"
                        | "}"
                ) {
                    return Err(format!("cover field contains unproven command \\{name}"));
                }
                if matches!(name, "textbf" | "textit" | "emph") {
                    let mut argument = position;
                    while bytes.get(argument).is_some_and(u8::is_ascii_whitespace) {
                        argument += 1;
                    }
                    if bytes.get(argument) != Some(&b'{') {
                        return Err(
                            "cover text formatting requires a literal argument group".into()
                        );
                    }
                }
            }
            _ => {
                position += 1;
            }
        }
    }
    if depth != 0 {
        return Err("unbalanced cover field".into());
    }
    Ok(())
}

pub(super) fn inspect(source: &str, base_dir: &str) -> Result<CoverData, String> {
    // Reuse complete class identity, legal-state, source and local-package audit.
    super::thuthesis_pages::inspect(source, base_dir)?;
    let source = protected(source);
    if mutation(&source) {
        return Err("source overrides cover definitions or metadata primitives".into());
    }
    let class = std::fs::read_to_string(Path::new(base_dir).join("thuthesis.cls"))
        .map_err(|_| "local cover class is unreadable".to_string())?;
    if !super::thuthesis_pages::audited_class(&class) {
        return Err("local cover class differs from the complete audited definitions".into());
    }
    let class = strip_comments(&class);
    let mut seen = HashSet::new();
    packages(&source, Path::new(base_dir), &mut seen, 0)?;
    packages(&class, Path::new(base_dir), &mut seen, 0)?;
    let mut fields = defaults(&class)?;
    let mut explicit_date = false;
    let body_start = source
        .find(r"\begin{document}")
        .ok_or_else(|| "cover proof requires a literal document start".to_string())?;
    let bytes = source.as_bytes();
    let (mut position, mut groups, mut conditionals, mut calls) = (0usize, 0usize, 0usize, 0usize);
    while position < bytes.len() {
        match bytes[position] {
            b'{' => {
                groups += 1;
                position += 1;
            }
            b'}' => {
                groups = groups.saturating_sub(1);
                position += 1;
            }
            b'\\' => {
                let start = position;
                position += 1;
                let begin = position;
                while bytes
                    .get(position)
                    .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'@')
                {
                    position += 1;
                }
                if position == begin {
                    position = (position + 1).min(bytes.len());
                    continue;
                }
                let name = &source[begin..position];
                if matches!(name, "begingroup" | "bgroup") {
                    groups += 1;
                }
                if matches!(name, "endgroup" | "egroup") {
                    groups = groups.saturating_sub(1);
                }
                if name.starts_with("if") {
                    conditionals += 1;
                }
                if name == "fi" {
                    conditionals = conditionals.saturating_sub(1);
                }
                if name == "maketitle" {
                    // A primitive operand does not execute a literal cover.
                    // Unrelated package programs do not veto this call.
                    if Regex::new(r"\\(?:string|meaning|noexpand|unexpanded|aftergroup|afterassignment|futurelet|expandafter)\s*$")
                        .is_match(&source[..start]) {
                        return Err("cover token is an operand of an unmodelled TeX primitive".into());
                    }
                    if start < body_start || groups != 0 || conditionals != 0 {
                        return Err("cover call is scoped, hooked, conditional, or generated by an unexecuted definition".into());
                    }
                    calls += 1;
                    continue;
                }
                if name == "documentclass" {
                    while bytes.get(position).is_some_and(u8::is_ascii_whitespace) {
                        position += 1;
                    }
                    if bytes.get(position) == Some(&b'[') {
                        let (options, end) = read_bracket(&source, position);
                        for (key, value) in kv_list(options) {
                            if CONTROLS.contains(&key.as_str()) {
                                fields.insert(
                                    key,
                                    strip_braces(
                                        value.as_deref().ok_or_else(|| {
                                            "missing cover class option".to_string()
                                        })?,
                                    ),
                                );
                            }
                        }
                        position = end;
                    }
                    continue;
                }
                if name != "thusetup" {
                    continue;
                }
                let (keys, end) = group(&source, position)?;
                for (key, value) in kv_list(keys) {
                    if key.contains('\\') || key.contains('#') || key.contains('{') {
                        return Err("dynamic setup key may change cover metadata".into());
                    }
                    let key = match key.as_str() {
                        "joint-supervisor" => "co-supervisor",
                        "joint-supervisor*" => "co-supervisor*",
                        _ => key.as_str(),
                    };
                    if !FIELDS.contains(&key) && !CONTROLS.contains(&key) {
                        continue;
                    }
                    if start >= body_start || groups != 0 || conditionals != 0 {
                        return Err(
                            "body, scoped, hooked, or conditional cover settings are not evaluated"
                                .into(),
                        );
                    }
                    let value = strip_braces(
                        value
                            .as_deref()
                            .ok_or_else(|| "missing cover setup value".to_string())?,
                    );
                    if key == "date" {
                        explicit_date = true;
                    }
                    fields.insert(key.to_string(), value);
                }
                position = end;
            }
            _ => position += 1,
        }
    }
    if calls != 1 {
        return Err("cover proof requires exactly one direct literal maketitle call".into());
    }
    let get = |key: &str| fields.get(key).map(String::as_str).unwrap_or("");
    if !matches!(get("degree"), "master" | "doctor")
        || get("degree-type") != "academic"
        || get("thesis-type") != "thesis"
        || get("main-language") != "chinese"
        || get("include-spine") != "false"
        || !get("secret-level").is_empty()
        || !get("secret-year").is_empty()
    {
        return Err(
            "cover profile supports nonsecret academic graduate theses in Chinese, without a spine"
                .into(),
        );
    }
    let print = match get("output") {
        "print" => true,
        "electronic" => false,
        _ => return Err("dynamic or unsupported cover output mode".into()),
    };
    let text = class_text(&class, get("degree") == "master")?;
    let date = if explicit_date {
        get("date").to_string()
    } else {
        let secs = std::env::var("SOURCE_DATE_EPOCH")
            .ok()
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or_else(tex2word_ir::pyos::now_secs);
        tex2word_ir::pyos::utc_isoformat(secs)[..10].to_string()
    };
    for key in FIELDS.into_iter().filter(|key| *key != "date") {
        pure_value(get(key))?;
    }
    let result = CoverData {
        fields,
        text,
        print,
        date,
    };
    result.dates()?;
    Ok(result)
}

fn paragraph(inlines: Vec<Inline>) -> Block {
    Block::Paragraph(Paragraph {
        inlines,
        align: Some("center".into()),
        ..Default::default()
    })
}

fn native_only(inlines: &[Inline]) -> bool {
    inlines.iter().all(|inline| match inline {
        Inline::Text(_) | Inline::LineBreak(_) => true,
        Inline::Emphasis(value) => native_only(&value.inlines),
        _ => false,
    })
}

impl CoverData {
    pub(super) fn print_parity_unimplemented(&self) -> bool {
        self.print
    }

    fn value(&self, builder: &mut Builder, key: &str) -> Result<Vec<Inline>, String> {
        let value = self.fields.get(key).map(String::as_str).unwrap_or("");
        let value = Regex::new(r"\\version(?![A-Za-z@])").sub(&self.text.version, value);
        let parsed = builder.fragment_inlines(&value);
        if !native_only(&parsed) {
            return Err(format!("cover field {key} cannot become native text"));
        }
        Ok(parsed)
    }

    fn labelled(
        &self,
        builder: &mut Builder,
        key: &str,
        label: &str,
        person: bool,
    ) -> Result<Vec<Inline>, String> {
        if self
            .fields
            .get(key)
            .is_none_or(|value| value.trim().is_empty())
        {
            return Ok(Vec::new());
        }
        let mut inlines = vec![Inline::text(label)];
        if person {
            // The audited name formatter uses only the first two comma items;
            // reject a third item instead of silently losing authored text.
            let raw = self.fields.get(key).unwrap();
            let parts = kv_list(raw);
            if parts.len() > 2 || parts.iter().any(|(_, value)| value.is_some()) {
                return Err(format!(
                    "unproven Chinese name/title list in cover field {key}"
                ));
            }
            for (index, (value, _)) in parts.iter().enumerate() {
                if index > 0 {
                    inlines.push(Inline::text("　"));
                }
                let value = Regex::new(r"\\version(?![A-Za-z@])").sub(&self.text.version, value);
                let parsed = builder.fragment_inlines(&value);
                if !native_only(&parsed) {
                    return Err(format!("unproven Chinese cover person field {key}"));
                }
                inlines.extend(parsed);
            }
        } else {
            inlines.extend(self.value(builder, key)?);
        }
        Ok(inlines)
    }

    pub(super) fn pages(&self, builder: &mut Builder) -> Result<Vec<ClassPage>, String> {
        let (date_zh, date_en) = self.dates()?;
        let mut degree = vec![Inline::text(&self.text.degree_before)];
        degree.extend(self.value(builder, "degree-category")?);
        degree.push(Inline::text(&self.text.degree_after));
        let mut zh = vec![paragraph(degree)];
        for (index, key) in [
            "department",
            "discipline",
            "author",
            "supervisor",
            "associate-supervisor",
            "co-supervisor",
        ]
        .into_iter()
        .enumerate()
        {
            zh.push(paragraph(self.labelled(
                builder,
                key,
                &self.text.labels[index],
                index >= 2,
            )?));
        }
        zh.push(paragraph(vec![Inline::text(date_zh)]));
        let mut en: Vec<_> = self
            .text
            .english
            .iter()
            .map(|line| paragraph(vec![Inline::text(line)]))
            .collect();
        en.push(paragraph(self.value(builder, "degree-category*")?));
        en.push(paragraph(vec![Inline::text(&self.text.in_word)]));
        en.push(paragraph(self.value(builder, "discipline*")?));
        en.push(paragraph(vec![Inline::text(&self.text.by_word)]));
        en.push(paragraph(self.value(builder, "author*")?));
        for (index, key) in ["supervisor*", "associate-supervisor*", "co-supervisor*"]
            .into_iter()
            .enumerate()
        {
            let inlines = if index == 0
                && self
                    .fields
                    .get(key)
                    .is_none_or(|value| value.trim().is_empty())
            {
                vec![Inline::text(self.text.supervisors[index].trim_end())]
            } else {
                self.labelled(builder, key, &self.text.supervisors[index], false)?
            };
            en.push(paragraph(inlines));
        }
        en.push(paragraph(vec![Inline::text(date_en)]));
        Ok(vec![
            ClassPage {
                source_command: "maketitle".into(),
                profile: "thuthesis-graduate-cover-zh-academic-v1".into(),
                title: self.value(builder, "title")?,
                blocks: zh,
                page_break_before: true,
                page_break_after: true,
            },
            ClassPage {
                source_command: "maketitle".into(),
                profile: "thuthesis-graduate-cover-en-academic-v1".into(),
                title: self.value(builder, "title*")?,
                blocks: en,
                page_break_before: true,
                page_break_after: true,
            },
        ])
    }

    fn dates(&self) -> Result<(String, String), String> {
        let parts: Vec<_> = self.date.split('-').collect();
        if parts.len() != 3
            || parts[0].len() != 4
            || parts[1].len() != 2
            || parts[2].len() != 2
            || !parts
                .iter()
                .all(|part| part.bytes().all(|byte| byte.is_ascii_digit()))
        {
            return Err("cover date must resolve to ISO YYYY-MM-DD".into());
        }
        let year = parts[0].parse::<u32>().map_err(|_| "invalid cover year")?;
        let month = parts[1]
            .parse::<usize>()
            .map_err(|_| "invalid cover month")?;
        let day = parts[2].parse::<u32>().map_err(|_| "invalid cover day")?;
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let max_day = match month {
            2 => 28 + u32::from(leap),
            4 | 6 | 9 | 11 => 30,
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            _ => return Err("invalid cover month".into()),
        };
        if year == 0 || day == 0 || day > max_day {
            return Err("invalid Gregorian cover date".into());
        }
        let digits = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
        let year_zh: String = parts[0]
            .chars()
            .map(|value| digits[value.to_digit(10).unwrap() as usize])
            .collect();
        let month_zh = match month {
            10 => "十".into(),
            11 => "十一".into(),
            12 => "十二".into(),
            value => digits[value].to_string(),
        };
        Ok((
            format!("{year_zh}年{month_zh}月"),
            format!("{}, {year}", self.text.months[month - 1]),
        ))
    }
}
