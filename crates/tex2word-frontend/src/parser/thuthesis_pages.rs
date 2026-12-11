//! Native prose for one audited local thuthesis class, with conservative proof.
//!
//! The complete 7.6.0 class is pinned, including its option machinery and
//! helper definitions. Text is extracted from that actual file, never supplied
//! merely because the selected class is named thuthesis. A changed class or
//! unmodelled state program keeps its source and a diagnostic instead.
use std::collections::HashSet;
use std::path::Path;

use super::helpers::{braced_group, kv_list, read_bracket, strip_braces};
use crate::macros::protect_literal_regions;
use crate::preprocess::strip_comments;
use tex2word_ir::re::Regex;
use tex2word_ir::{Block, ClassPage, Emphasis, FontSize, Inline, Paragraph};

#[derive(Clone)]
pub(crate) struct Pages {
    copyright: ClassPage,
    statement: ClassPage,
}

impl Pages {
    pub(crate) fn page(&self, command: &str, optional: Option<&str>) -> Result<ClassPage, String> {
        match command {
            "copyrightpage" if optional.is_none_or(str::is_empty) => Ok(self.copyright.clone()),
            "statement" if matches!(optional, None | Some("") | Some("page-style=empty")) => Ok(self.statement.clone()),
            _ => Err("scan/file, nonempty copyright options, or unproven statement page style; retaining the source call".into()),
        }
    }
}

fn protected(source: &str) -> String {
    let (source, _) = protect_literal_regions(source);
    strip_comments(&source)
}

pub(crate) fn source_has_pages(source: &str) -> bool {
    Regex::new(r"\\(?:copyrightpage|statement)(?:[^A-Za-z@]|$)").is_match(&protected(source))
}

pub(super) fn audited_class(source: &str) -> bool {
    // FNV-1a/128 plus the byte count identify the exact audited local input;
    // this is a compatibility fingerprint, not a security/authentication API.
    let fingerprint = source
        .bytes()
        .fold(0x6c62272e07bb014262b821756295c58du128, |hash, byte| {
            (hash ^ u128::from(byte)).wrapping_mul(0x0000000001000000000000000000013bu128)
        });
    source.len() == 116_146 && fingerprint == 0x2b7e47767628cb07dbb2b219aefd53f1
}

fn mutation(source: &str) -> bool {
    Regex::new(r"\\(?:if)?thu@(?:degree|secret|copyright|statement|signature|backdate|underline|chapter|set@graduate|set@chapter@names|reset@main@language|setup@hook|define@key|option@hook)").is_match(source)
        || Regex::new(r"\\(?:newcommand|renewcommand|providecommand|DeclareRobustCommand|newrobustcmd|renewrobustcmd|providerobustcmd|NewDocumentCommand|RenewDocumentCommand|DeclareDocumentCommand|ProvideDocumentCommand|def|gdef|edef|xdef|let|LetLtxMacro|apptocmd|pretocmd|patchcmd|appto|preto)\s*\*?\s*\{?\s*\\(?:copyrightpage|statement|resume|endresume|thusetup|chapter|clearpage|cleardoublepage)(?:[^A-Za-z@]|$)").is_match(source)
        || Regex::new(r"\\(?:newenvironment|renewenvironment|provideenvironment|NewEnviron|RenewEnviron|NewDocumentEnvironment|RenewDocumentEnvironment|DeclareDocumentEnvironment|ProvideDocumentEnvironment|BeforeBeginEnvironment|AtBeginEnvironment|AtEndEnvironment|AfterEndEnvironment)\s*\*?\s*\{\s*resume\s*\}").is_match(source)
        || [r"\csname", r"\@namedef", r"\csdef", r"\cslet", r"\cs_set", r"\cs_gset", r"\ExplSyntaxOn", r"\kvsetkeys", r"\setkeys", r"\PassOptionsToClass", "cmd/statement/", "cmd/copyrightpage/", "cmd/resume/", "cmd/endresume/", "env/resume/", "chapter/break"].iter().any(|item| source.contains(item))
}

fn indirect_input(source: &str) -> bool {
    Regex::new(r"\\(?:input|include|InputIfFileExists|RequirePackageWithOptions)(?:[^A-Za-z@]|$)")
        .is_match(source)
}

fn inspect_call_options(source: &str) -> Result<(), String> {
    for call in Regex::new(r"\\(copyrightpage|statement)\s*\[").find_iter(source) {
        let (option, after) = read_bracket(source, call.end() - 1);
        if !source[..after].ends_with(']') {
            return Err("unbalanced class-page optional argument".into());
        }
        let supported = match call.group_str(1) {
            "copyrightpage" => option.is_empty(),
            "statement" => matches!(option, "" | "page-style=empty"),
            _ => false,
        };
        if !supported {
            return Err("source class-page optional argument is nonempty, scanned, dynamic, or outside the audited page-style subset".into());
        }
    }
    Ok(())
}

/// Scan only literal direct preamble settings. A body/scoped/hooked degree or
/// secrecy update makes every page unproven, rather than applying the final
/// metadata value retroactively to earlier source calls.
fn setup_degree(source: &str, mut doctor: bool, allow_preamble: bool) -> Result<bool, String> {
    let bytes = source.as_bytes();
    let body_start = source.find(r"\begin{document}").unwrap_or(source.len());
    let mut pos = 0;
    let mut groups = 0usize;
    let mut conditionals = 0usize;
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
                let name = &source[name_start..pos];
                if matches!(name, "begingroup" | "bgroup") {
                    groups += 1;
                    continue;
                }
                if matches!(name, "endgroup" | "egroup") {
                    groups = groups.saturating_sub(1);
                    continue;
                }
                if name.starts_with("if") && !matches!(name, "ifthenelse" | "ifdef" | "ifundef") {
                    conditionals += 1;
                }
                if name == "fi" {
                    conditionals = conditionals.saturating_sub(1);
                }
                if name == "documentclass" && (groups != 0 || conditionals != 0) {
                    return Err(
                        "class selection inside an unexecuted or scoped program is unproven".into(),
                    );
                }
                if name != "thusetup" {
                    continue;
                }
                while bytes.get(pos).is_some_and(u8::is_ascii_whitespace) {
                    pos += 1;
                }
                if bytes.get(pos) != Some(&b'{') {
                    return Err("dynamic or malformed thusetup call".into());
                }
                let (keys, end) = braced_group(source, pos);
                if end >= bytes.len() || bytes.get(end) != Some(&b'}') {
                    return Err("unbalanced thusetup call".into());
                }
                for (key, value) in kv_list(keys) {
                    if key.contains('\\') || key.contains('#') || key.contains('{') {
                        return Err("dynamic thusetup keys may change class-page state".into());
                    }
                    if !matches!(
                        key.as_str(),
                        "degree"
                            | "secret-level"
                            | "secret-year"
                            | "statement-page-style"
                            | "language"
                            | "main-language"
                    ) {
                        continue;
                    }
                    if !allow_preamble || start >= body_start || groups != 0 || conditionals != 0 {
                        return Err("scoped, hooked, package, or body class-page settings are not evaluated".into());
                    }
                    let value =
                        value.ok_or_else(|| "missing class-page setting value".to_string())?;
                    let value = strip_braces(&value);
                    match (key.as_str(), value.as_str()) {
                        ("degree", "master") => doctor = false,
                        ("degree", "doctor") => doctor = true,
                        ("secret-level" | "secret-year", "") => {}
                        ("statement-page-style", "auto" | "empty") => {}
                        ("language" | "main-language", "chinese" | "english") => {}
                        _ => {
                            return Err(format!(
                                "unsupported or dynamic {key} setting for audited graduate pages"
                            ))
                        }
                    }
                }
                pos = end + 1;
            }
            _ => pos += 1,
        }
    }
    Ok(doctor)
}

fn inspect_packages(
    source: &str,
    base: &Path,
    seen: &mut HashSet<String>,
    depth: usize,
) -> Result<(), String> {
    if depth > 8 {
        return Err("local package nesting exceeds the class-page audit limit".into());
    }
    let declaration =
        Regex::new(r"\\(?:usepackage|RequirePackage)\s*(?:\[[^\]]*\])?\s*\{([^}]+)\}");
    for item in declaration.find_iter(source) {
        for name in item.group_str(1).split(',').map(str::trim) {
            if name.contains('\\') || name.contains('#') {
                return Err("dynamic package name in class-page audit".into());
            }
            if !seen.insert(name.to_string()) {
                continue;
            }
            let path = base.join(format!("{name}.sty"));
            if !path.is_file() {
                continue;
            }
            let package = std::fs::read_to_string(path)
                .map_err(|_| "local package is unreadable for class-page audit".to_string())?;
            let package = protected(&package);
            if mutation(&package) || indirect_input(&package) {
                return Err(
                    "a local package may redefine or indirectly load class-page state".into(),
                );
            }
            setup_degree(&package, false, false)?;
            inspect_packages(&package, base, seen, depth + 1)?;
        }
    }
    Ok(())
}

fn declaration<'a>(class: &'a str, command: &str) -> Result<&'a str, String> {
    let start = class
        .find(command)
        .ok_or_else(|| "audited class declaration unavailable".to_string())?
        + command.len();
    let open = start
        + class[start..]
            .find('{')
            .ok_or_else(|| "audited class declaration body unavailable".to_string())?;
    Ok(braced_group(class, open).0)
}

fn between<'a>(source: &'a str, start: &str, end: &str) -> Result<&'a str, String> {
    let start = source
        .find(start)
        .ok_or_else(|| "audited class text start unavailable".to_string())?
        + start.len();
    let finish = start
        + source[start..]
            .find(end)
            .ok_or_else(|| "audited class text end unavailable".to_string())?;
    Ok(&source[start..finish])
}

fn paragraph(text: String) -> Block {
    Block::Paragraph(Paragraph {
        inlines: vec![Inline::text(text)],
        ..Default::default()
    })
}

fn prose(source: &str) -> Result<String, String> {
    let text = source.replace(r"\nobreak", "").replace(r"\allowbreak", "");
    if text.contains('\\') || text.contains('{') || text.contains('}') {
        return Err("unmodelled command remains in audited class prose".into());
    }
    Ok(text.chars().filter(|c| !c.is_whitespace()).collect())
}

fn signatures(source: &str, half_points: i64) -> Result<Vec<Block>, String> {
    let mut text = Regex::new(r"\\thu@underline\[[^\]]+\]\{\}").sub("\u{e200}", source);
    // Signature-only tabs retain each audited horizontal boundary. The
    // native profile assigns the exact source coordinates/underline widths;
    // the negative statement adjustment is included in those coordinates.
    text = Regex::new(r"\\hspace\*?\{([^}]+)\}").sub_fn(&text, |m| {
        if m.group_str(1).trim_start().starts_with('-') {
            String::new()
        } else {
            "\u{e201}".into()
        }
    });
    text = Regex::new(r"\\vskip\s*[0-9.]+bp").sub("", &text);
    let mut blocks = Vec::new();
    for line in text.split(r"\par").filter(|line| !line.trim().is_empty()) {
        let text = prose(line)?;
        let mut inlines = Vec::new();
        let mut literal = String::new();
        for ch in text.chars() {
            if matches!(ch, '\u{e200}' | '\u{e201}') {
                if !literal.is_empty() {
                    inlines.push(Inline::text(std::mem::take(&mut literal)));
                }
                if ch == '\u{e200}' {
                    inlines.push(Inline::Emphasis(Emphasis {
                        inlines: vec![Inline::text("\t")],
                        kind: "underline".into(),
                    }));
                } else {
                    inlines.push(Inline::text("\t"));
                }
            } else {
                literal.push(ch);
            }
        }
        if !literal.is_empty() {
            inlines.push(Inline::text(literal));
        }
        blocks.push(Block::Paragraph(Paragraph {
            inlines: vec![Inline::FontSize(FontSize {
                inlines,
                half_points,
            })],
            ..Default::default()
        }));
    }
    Ok(blocks)
}

pub(crate) fn inspect(source: &str, base_dir: &str) -> Result<Pages, String> {
    let source = protected(source);
    if mutation(&source) {
        return Err(
            "source redefinition or dynamic override prevents proving class-generated legal prose"
                .into(),
        );
    }
    if indirect_input(&source) {
        return Err(
            "unexpanded source input may change the class-page definitions or state".into(),
        );
    }
    inspect_call_options(&source)?;
    let base = Path::new(base_dir);
    if [
        "thuthesis-pdf-test-config.tex",
        "thuthesis-log-test-config.tex",
    ]
    .iter()
    .any(|name| base.join(name).exists())
    {
        return Err("automatically loaded thuthesis test configuration is outside the audited class-page definitions".into());
    }
    let class = std::fs::read_to_string(base.join("thuthesis.cls")).map_err(|_| {
        "the local thuthesis.cls is unavailable for class-page verification".to_string()
    })?;
    if !audited_class(&class) {
        return Err(
            "the local class differs from the complete audited thuthesis 7.6.0 definitions".into(),
        );
    }
    let class_selection = Regex::new(r"\\documentclass\s*(?:\[([^\]]*)\])?\s*\{\s*thuthesis\s*\}");
    if class_selection.find_iter(&source).len() != 1 {
        return Err("class-page proof requires one unambiguous literal class selection".into());
    }
    let selected = class_selection
        .search(&source)
        .ok_or_else(|| "no literal thuthesis selection".to_string())?;
    let mut doctor = None;
    for option in selected.group_str(1).split(',').map(str::trim) {
        match option {
            "degree=master" => doctor = Some(false),
            "degree=doctor" => doctor = Some(true),
            ""
            | "openany"
            | "openright=false"
            | "degree-type=academic"
            | "degree-type=professional"
            | "language=chinese"
            | "language=english"
            | "fontset=windows"
            | "fontset=mac"
            | "fontset=fandol"
            | "fontset=ubuntu" => {}
            _ => {
                return Err("unsupported or dynamic class option for audited graduate pages".into())
            }
        }
    }
    let doctor = setup_degree(
        &source,
        doctor.ok_or_else(|| {
            "an explicit graduate degree is required for audited class pages".to_string()
        })?,
        true,
    )?;
    let class = strip_comments(&class);
    let mut seen = HashSet::new();
    inspect_packages(&source, base, &mut seen, 0)?;
    inspect_packages(&class, base, &mut seen, 0)?;
    let copyright = declaration(&class, r"\newcommand\thu@copyright@page@graduate")?;
    let title = between(copyright, r"\thu@chapter*[]{", "}")?;
    let body = between(copyright, r"\fontsize{14bp}{26bp}\selectfont", r"\endgroup")?;
    let before = body
        .split(r"\ifthu@degree@doctor")
        .next()
        .ok_or_else(|| "graduate copyright branch unavailable".to_string())?;
    let choice = if doctor {
        between(body, r"\ifthu@degree@doctor", r"\else")?
    } else {
        between(body, r"\else", r"\fi")?
    };
    let after = body
        .split_once(r"\fi")
        .ok_or_else(|| "graduate copyright branch unavailable".to_string())?
        .1;
    let selected_body = format!("{before}{choice}{after}");
    let mut blocks = selected_body
        .split(r"\par")
        .filter(|part| !part.trim().is_empty())
        .map(|part| prose(part).map(paragraph))
        .collect::<Result<Vec<_>, _>>()?;
    let signature = between(copyright, "作者签名：", r"\endgroup")?;
    blocks.extend(signatures(&format!("作者签名：{signature}"), 24)?);
    let copyright = ClassPage {
        source_command: "copyrightpage".into(),
        profile: "thuthesis-graduate-copyright-v1".into(),
        title: vec![Inline::text(title)],
        blocks,
        page_break_before: true,
        page_break_after: true,
    };

    let graduate_text = declaration(&class, r"\newcommand{\thu@statement@text@graduate}")?;
    let graduate_text = graduate_text
        .replace(r"\ifx\thu@secret@level\@empty", "")
        .replace(r"\fi", "");
    let body = paragraph(prose(&graduate_text)?);
    let statement = between(
        &class,
        r"\newcommand\statement[1][]{",
        r"\let\acknowledgement",
    )?;
    let signature = between(statement, r"\thu@signature", r"\par")?;
    let signature_label = declaration(&class, r"\newcommand{\thu@signature}")?;
    let date_label = declaration(&class, r"\newcommand{\thu@backdate}")?;
    let signature = format!("{signature_label}{signature}").replace(r"\thu@backdate", date_label);
    let mut blocks = vec![body];
    blocks.extend(signatures(&signature, 26)?);
    let names = declaration(&class, r"\newcommand\thu@set@chapter@names")?;
    let graduate_names = between(names, r"\else", r"\fi")?;
    // The audited title contains one hspace group, so read its complete group
    // instead of stopping at the inner hspace's closing brace.
    let title_start = graduate_names
        .find(r"\def\thu@statement@name")
        .ok_or_else(|| "statement title unavailable".to_string())?
        + r"\def\thu@statement@name".len();
    let title = braced_group(graduate_names, title_start)
        .0
        .replace(r"\hspace{1em}", "　");
    Ok(Pages {
        copyright,
        statement: ClassPage {
            source_command: "statement".into(),
            profile: "thuthesis-graduate-statement-v1".into(),
            title: vec![Inline::text(title)],
            blocks,
            page_break_before: true,
            page_break_after: false,
        },
    })
}
