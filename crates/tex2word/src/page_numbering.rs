//! Conservative recognition of a document-wide standard plain page style.

use std::path::Path;

use tex2word_frontend::macros::{local_package_sources, read_balanced};
use tex2word_frontend::preprocess::strip_comments;
use tex2word_ir::re::Regex;

fn compact(source: &str) -> String {
    source.split_whitespace().collect()
}

// Only establish that a literal occurs outside groups and conditionals.
// This does not evaluate a macro, an unknown condition, or arbitrary TeX.
fn unconditional_at(source: &str, end: usize) -> bool {
    let mut braces = 0_i32;
    let mut groups = 0_i32;
    let mut conditions = 0_i32;
    let mut declaration = false;
    let bytes = source.as_bytes();
    let mut i = 0;
    while i < end {
        match bytes[i] {
            b'{' => {
                braces += 1;
                i += 1;
            }
            b'}' => {
                braces -= 1;
                i += 1;
            }
            b'\\' => {
                i += 1;
                let start = i;
                while i < end && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'@') {
                    i += 1;
                }
                if start == i {
                    i += 1;
                    continue;
                }
                let command = &source[start..i];
                if braces != 0 {
                    continue;
                }
                if matches!(command, "begingroup" | "bgroup") {
                    groups += 1;
                    continue;
                }
                if matches!(command, "endgroup" | "egroup") {
                    groups -= 1;
                    continue;
                }
                if groups != 0 {
                    continue;
                }
                if declaration {
                    declaration = false;
                    continue;
                }
                match command {
                    "newif" => declaration = true,
                    "fi" => conditions -= 1,
                    _ if command.starts_with("if") => conditions += 1,
                    _ => {}
                }
            }
            _ => i += 1,
        }
        if braces < 0 || groups < 0 || conditions < 0 {
            return false;
        }
    }
    braces == 0 && groups == 0 && conditions == 0 && !declaration
}

/// Evidence is deliberately narrower than TeX execution. The caller still
/// requires validated layout and an absent template/running header/footer.
pub(crate) fn plain_page_style_evidence(source: &str, base_dir: &str) -> Option<String> {
    let source = strip_comments(source);
    let preamble = source.split(r"\begin{document}").next()?;
    let class =
        Regex::new(r"\\documentclass\s*(?:\[([^\]]*)\])?\s*\{([^}]+)\}").search(preamble)?;
    let class_name = class.group_str(2).trim();
    let options: Vec<_> = class.group_str(1).split(',').map(str::trim).collect();
    if options.iter().any(|o| matches!(*o, "titlepage" | "slide")) {
        return None;
    }
    let packages = local_package_sources(&source, base_dir);
    let controls = format!("{source}\n{packages}");
    if Regex::new(concat!(
        r"\\(?:thispagestyle|pagenumbering)(?![A-Za-z@])",
        r"|\\begin\s*\{titlepage\}",
        r"|ps@plain|\\fancypagestyle\s*\{plain\}",
        r"|\\(?:setcounter|addtocounter)\s*\{page\}",
        r"|\\(?:renewcommand|def)\s*\{?\\thepage",
        r"|\\PassOptionsToClass(?![A-Za-z@])"
    ))
    .is_match(&controls)
    {
        return None;
    }
    let declarations = Regex::new(r"\\pagestyle\s*\{([^}]*)\}").find_iter(&controls);
    let style_commands = Regex::new(r"\\pagestyle(?![A-Za-z@])")
        .find_iter(&controls)
        .len();
    let explicit_plain = style_commands == 1
        && declarations.len() == 1
        && declarations[0].group_str(1).trim() == "plain"
        && unconditional_at(&controls, declarations[0].start());
    if style_commands != 0 && !explicit_plain {
        return None;
    }
    let local_class = Path::new(base_dir).join(format!("{class_name}.cls"));
    if local_class.exists() {
        let class_source = std::fs::read_to_string(&local_class).ok()?;
        if !local_class_plain_evidence(&class_source, &controls, &options, explicit_plain) {
            return None;
        }
        return Some(format!("local class {}: standard centered plain footer; resolved default branch; arabic numbering", local_class.display()));
    }
    if explicit_plain {
        return Some("single explicit document-wide pagestyle{plain}".into());
    }
    if class_name == "report" {
        // Standard report defaults to plain/arabic, but its title and abstract
        // enter titlepage implicitly. Infer only a uniform, unmodified default.
        if Regex::new(concat!(
            r"\\(?:usepackage|RequirePackage(?:WithOptions)?|maketitle|abstract|titlepage|frontmatter|mainmatter|backmatter|part|makeatletter|csname|input|include|@@input|InputIfFileExists|IfFileExists)(?![A-Za-z@])",
            r"|\\begin\s*\{\s*(?:abstract|titlepage)\s*\}",
            r"|\\(?:[egx]?def|let|(?:re)?newcommand\*?)\s*\{?\s*\\thepage(?![A-Za-z@])"
        ))
        .is_match(&controls)
        {
            return None;
        }
        return Some(
            "standard report default plain page style without title pages or packages".into(),
        );
    }
    // Installed article.cls ends in pagestyle{plain}; ltjsarticle.cls:1673
    // selects plain unless slide. jsarticle/bxjsarticle share this convention.
    matches!(
        class_name,
        "article" | "ltjsarticle" | "jsarticle" | "bxjsarticle"
    )
    .then(|| format!("standard {class_name} default plain page style"))
}

fn local_class_plain_evidence(
    class_source: &str,
    source: &str,
    options: &[&str],
    _explicit_plain: bool,
) -> bool {
    let class = compact(&strip_comments(class_source));
    let standard_body = concat!(
        r"\let\@mkboth\@gobbletwo\let\@oddhead\@empty",
        r"\def\@oddfoot{\normalfont\hfil\thepage\hfil}",
        r"\let\@evenhead\@empty\let\@evenfoot\@oddfoot"
    );
    let direct = format!(r"\def\ps@plain{{{standard_body}}}");
    let alias = format!(r"\def\ps@plainfoot{{{standard_body}}}");
    let plain_definition = if class.contains(&direct) {
        &direct
    } else {
        &alias
    };
    let Some(definition_start) = class.find(plain_definition) else {
        return false;
    };
    if !unconditional_at(&class, definition_start) {
        return false;
    }
    let mut without_plain = if class.contains(&direct) {
        class.replacen(&direct, "", 1)
    } else if class.contains(&alias) && class.contains(r"\let\ps@plain\ps@plainfoot") {
        if !unconditional_at(&class, class.find(r"\let\ps@plain\ps@plainfoot").unwrap()) {
            return false;
        }
        class
            .replacen(&alias, "", 1)
            .replacen(r"\let\ps@plain\ps@plainfoot", "", 1)
    } else {
        return false;
    };
    if Regex::new(r"\\ps@plain(?:foot)?(?![A-Za-z@])|\\fancypagestyle\{plain\}")
        .is_match(&without_plain)
        || without_plain.contains(r"\csnameps@plain\endcsname")
        || without_plain.contains(r"\csnameps@plainfoot\endcsname")
        || Regex::new(r"\\(?:[egx]?def|let|(?:re)?newcommand\*?)\{?\\thepage(?![A-Za-z@])")
            .is_match(&without_plain)
    {
        return false;
    }
    let numbering = Regex::new(r"\\pagenumbering\{([^}]*)\}").find_iter(&class);
    if numbering.len() != 1
        || numbering[0].group_str(1) != "arabic"
        || !unconditional_at(&class, numbering[0].start())
    {
        return false;
    }
    without_plain = without_plain.replace(r"\pagenumbering{arabic}", "");
    // A local class needs an explicit, unconditional plain default, or this
    // exact simple boolean branch with a provable false initial value.
    if without_plain.matches(r"\pagestyle").count() == 1
        && without_plain.contains(r"\pagestyle{plain}")
        && unconditional_at(
            &without_plain,
            without_plain.find(r"\pagestyle{plain}").unwrap(),
        )
    {
        return true;
    }
    let Some(branch) =
        Regex::new(r"\\if([A-Za-z@]+)\\pagestyle\{empty\}\\else\\pagestyle\{plain\}\\fi")
            .search(&without_plain)
    else {
        return false;
    };
    let variable = branch.group_str(1);
    let initialization = format!(r"\newif\if{variable}\{variable}false");
    if !unconditional_at(&without_plain, branch.start())
        || !without_plain
            .find(&initialization)
            .is_some_and(|start| unconditional_at(&without_plain, start))
    {
        return false;
    }
    let mut remainder =
        without_plain
            .replacen(branch.as_str(), "", 1)
            .replacen(&initialization, "", 1);
    if remainder.contains(r"\pagestyle")
        || source.contains(&format!(r"\{variable}true"))
        || source.contains(&format!(r"\{variable}false"))
    {
        return false;
    }
    let mut selected: Vec<String> = options.iter().map(|o| (*o).into()).collect();
    for default in Regex::new(r"\\ExecuteOptions\{([^}]*)\}").find_iter(&class) {
        selected.extend(default.group_str(1).split(',').map(str::to_string));
    }
    // Remove option definitions only after proving no selected option can
    // set this boolean true. Any other assignment makes the branch unknown.
    let option_re = Regex::new(r"\\DeclareOption\{([^}]*)\}\{");
    let mut ranges = Vec::new();
    for option in option_re.find_iter(&remainder) {
        let (body, end) = read_balanced(&remainder, option.end() - 1);
        if body.contains(&format!(r"\{variable}true"))
            && selected.iter().any(|o| o == option.group_str(1))
        {
            return false;
        }
        ranges.push((option.start(), end));
    }
    for (start, end) in ranges.into_iter().rev() {
        remainder.replace_range(start..end, "");
    }
    !remainder.contains(&format!("{variable}true"))
        && !remainder.contains(&format!("{variable}false"))
}

#[cfg(test)]
fn has_plain_page_style(source: &str, base_dir: &str) -> bool {
    plain_page_style_evidence(source, base_dir).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simple_local_class() -> String {
        concat!(
            r"\newif\if@wide\@widefalse",
            r"\DeclareOption{wide}{\@widetrue}\ExecuteOptions{final}",
            r"\def\ps@plainfoot{\let\@mkboth\@gobbletwo\let\@oddhead\@empty",
            r"\def\@oddfoot{\normalfont\hfil\thepage\hfil}",
            r"\let\@evenhead\@empty\let\@evenfoot\@oddfoot}",
            r"\let\ps@plain\ps@plainfoot",
            r"\if@wide\pagestyle{empty}\else\pagestyle{plain}\fi",
            r"\pagenumbering{arabic}\endinput"
        )
        .into()
    }

    #[test]
    fn local_default_requires_standard_plain_definition_and_resolved_boolean() {
        let class = simple_local_class();
        assert!(local_class_plain_evidence(&class, "", &[], false));
        for bad in [
            class.replace(r"\@widefalse", ""),
            class.replace(r"\hfil\thepage\hfil", r"CUSTOM\thepage"),
            class.replace(r"\if@wide\pagestyle", r"\ifunknown\if@wide\pagestyle"),
            class.replace(
                r"\pagenumbering{arabic}",
                r"\ifunknown\pagenumbering{arabic}\fi",
            ),
            class.replace(r"\endinput", r"\def\ps@plainfoot{CUSTOM}\endinput"),
        ] {
            assert!(!local_class_plain_evidence(&bad, "", &[], false), "{bad}");
        }
        assert!(!local_class_plain_evidence(&class, "", &["wide"], false));
        assert!(!local_class_plain_evidence(
            &class,
            r"\@widetrue",
            &[],
            false
        ));
    }

    #[test]
    fn local_indirect_plain_override_is_not_inferred() {
        let class = simple_local_class().replace(
            r"\endinput",
            r"\expandafter\def\csname ps@plain\endcsname{CUSTOM}\endinput",
        );
        assert!(!local_class_plain_evidence(&class, "", &[], false));
    }

    #[test]
    fn local_indirect_boolean_override_is_not_inferred() {
        let class = simple_local_class().replace(
            r"\if@wide\pagestyle",
            r"\csname @widetrue\endcsname\if@wide\pagestyle",
        );
        assert!(!local_class_plain_evidence(&class, "", &[], false));
    }

    #[test]
    fn local_number_format_override_is_not_inferred() {
        let class = simple_local_class().replace(
            r"\endinput",
            r"\renewcommand{\thepage}{\Roman{page}}\endinput",
        );
        assert!(!local_class_plain_evidence(&class, "", &[], false));
    }

    #[test]
    fn standard_article_defaults_are_plain() {
        for class in ["article", "ltjsarticle", "jsarticle", "bxjsarticle"] {
            let source =
                format!(r"\documentclass{{{class}}}\begin{{document}}Body.\end{{document}}");
            assert!(has_plain_page_style(&source, ""), "{class}");
        }
    }

    #[test]
    fn standard_report_defaults_are_plain_without_page_style_controls() {
        for source in [
            r"\documentclass{report}\begin{document}Body.\end{document}",
            r"\documentclass[12pt,openany]{report}\begin{document}\chapter{Alpha}ALPHA BODY 1.\newpage\chapter{Beta}BETA BODY 2.\chapter*{Gamma}GAMMA BODY 3.\end{document}",
        ] {
            assert!(has_plain_page_style(source, ""), "{source}");
        }
        assert!(!has_plain_page_style(
            r"\documentclass{book}\begin{document}\chapter{Alpha}Body.\end{document}",
            ""
        ));
    }

    #[test]
    fn report_defaults_require_no_title_pages_packages_or_numbering_overrides() {
        for (preamble, body) in [
            (r"\usepackage{nopageno}", "Body."),
            (r"\RequirePackage{nopageno}", "Body."),
            (r"\RequirePackageWithOptions{nopageno}", "Body."),
            (r"\pagestyle{empty}", "Body."),
            (r"\pagestyle{headings}", "Body."),
            (r"\renewcommand*{\thepage}{\Roman{page}}", "Body."),
            (r"\gdef\thepage{custom}", "Body."),
            (r"\let\thepage\relax", "Body."),
            (r"\makeatletter\let\@oddfoot\@empty\makeatother", "Body."),
            (r"\csname pagestyle\endcsname{empty}", "Body."),
            (r"\InputIfFileExists{custom.tex}{}{}", "Body."),
            (r"\input\filename", "Body."),
            ("", r"\maketitle"),
            ("", r"\begin{abstract}Summary.\end{abstract}"),
            ("", r"\abstract Summary.\endabstract"),
            ("", r"\begin{ abstract }Summary.\end{ abstract }"),
            ("", r"\begin{titlepage}Title.\end{titlepage}"),
            ("", r"\titlepage Title.\endtitlepage"),
            ("", r"\frontmatter Body."),
            ("", r"\mainmatter Body."),
            ("", r"\backmatter Body."),
            ("", r"\part{First}Body."),
            ("", r"\thispagestyle{empty}Body."),
            ("", r"\pagenumbering{roman}Body."),
            ("", r"\setcounter{page}{9}Body."),
        ] {
            let source = format!(
                r"\documentclass{{report}}{preamble}\begin{{document}}{body}\end{{document}}"
            );
            assert!(!has_plain_page_style(&source, ""), "{source}");
        }
    }

    #[test]
    fn report_defaults_do_not_bypass_local_class_evidence() {
        let dir = std::env::temp_dir().join(format!(
            "t2w-report-shadow-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let class = dir.join("report.cls");
        let source = r"\documentclass{report}\begin{document}Body.\end{document}";
        std::fs::write(&class, r"\pagestyle{empty}").unwrap();
        assert!(!has_plain_page_style(source, dir.to_str().unwrap()));
        std::fs::write(&class, simple_local_class()).unwrap();
        assert!(has_plain_page_style(source, dir.to_str().unwrap()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn one_explicit_plain_declaration_is_supported() {
        assert!(has_plain_page_style(
            r"\documentclass{memoir}\pagestyle{plain}\begin{document}Body.\end{document}",
            ""
        ));
        assert!(has_plain_page_style(
            r"\documentclass{report}\usepackage{geometry}\pagestyle{plain}\begin{document}Body.\end{document}",
            ""
        ));
    }

    #[test]
    fn custom_or_nonuniform_page_styles_are_not_inferred() {
        for source in [
            r"\documentclass{article}\pagestyle{empty}",
            r"\documentclass{article}\pagestyle{headings}",
            r"\documentclass{article}\pagestyle{plain}\pagestyle{plain}",
            r"\documentclass{article}\pagestyle{plain}\thispagestyle{empty}",
            r"\documentclass{article}\pagenumbering{roman}",
            r"\documentclass{article}\pagestyle\someStyle",
            r"\documentclass[titlepage]{article}",
            r"\documentclass[slide]{ltjsarticle}",
            r"\documentclass{article}\begin{titlepage}Title.\end{titlepage}",
            r"\documentclass{article}\def\ps@plain{custom}",
            r"\documentclass{article}\fancypagestyle{plain}{custom}",
            r"\documentclass{memoir}",
        ] {
            assert!(!has_plain_page_style(source, ""), "{source}");
        }
    }

    #[test]
    fn comments_do_not_override_the_effective_default() {
        assert!(has_plain_page_style(
            "\\documentclass{article}\n% \\pagestyle{empty}\n\\begin{document}Body.\\end{document}",
            ""
        ));
    }

    #[test]
    #[ignore = "requires optional frozen local holdout corpus"]
    fn frozen_bxjs_local_class_has_auditable_plain_footer_evidence() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/holdout-v5/projects/bxjscls-manual");
        let source = std::fs::read_to_string(project.join("bxjscls-manual.tex")).unwrap();
        let source =
            tex2word_frontend::preprocess::preprocess(&source, project.to_str().unwrap()).unwrap();
        let class = std::fs::read_to_string(project.join("ltjsarticle.cls")).unwrap();
        assert!(
            local_class_plain_evidence(&class, &source, &["a4paper"], false),
            "local class branch evidence failed"
        );
        let evidence = plain_page_style_evidence(&source, project.to_str().unwrap());
        assert!(
            evidence.is_some(),
            "real local class did not satisfy conservative evidence"
        );
        eprintln!("{}", evidence.unwrap());
    }
}
