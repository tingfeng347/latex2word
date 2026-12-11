//! Extra proof obligations of the pinned class's acknowledgements helper.
//! Degree, main-language, class identity and shared formatting are proved by
//! thuthesis_backmatter; this module owns the additional chapter/name hooks.
use std::collections::HashSet;
use std::path::Path;

use crate::macros::protect_literal_regions;
use crate::preprocess::strip_comments;
use tex2word_ir::re::Regex;

pub(super) const COMMAND: &str = "acknowledgements";
pub(super) const PROFILE: &str = "thuthesis-graduate-acknowledgements-zh-v1";

pub(super) fn title() -> String {
    // The audited graduate Chinese branch spells this as 致\quad 谢.
    // Keep the gap in current editable text so deletion survives roundtrip.
    // EM SPACE's rendered equivalence to TeX 1em is not certified here; it
    // remains an explicit WPS/fidelity verification obligation.
    "致\u{2003}谢".into()
}

fn protected(source: &str) -> String {
    let (source, _) = protect_literal_regions(source);
    strip_comments(&source)
}

fn mutation(source: &str) -> bool {
    [r"\thu@acknowledgements", r"\thu@chapter", r"\thu@phantomsection",
        r"\@mkboth", r"\markboth", r"\addcontentsline"].iter().any(|name| source.contains(name))
        || Regex::new(r"\\(?:newcommand|renewcommand|providecommand|DeclareRobustCommand|newrobustcmd|renewrobustcmd|providerobustcmd|NewDocumentCommand|RenewDocumentCommand|DeclareDocumentCommand|ProvideDocumentCommand|def|gdef|edef|xdef|let|LetLtxMacro|apptocmd|pretocmd|patchcmd|appto|preto|g@addto@macro)\s*\*?\s*\{?\s*\\(?:acknowledgements?|endacknowledgements?|quad)(?:[^A-Za-z@]|$)").is_match(source)
        || Regex::new(r"\\(?:newenvironment|renewenvironment|provideenvironment|NewEnviron|RenewEnviron|NewDocumentEnvironment|RenewDocumentEnvironment|DeclareDocumentEnvironment|ProvideDocumentEnvironment|BeforeBeginEnvironment|AtBeginEnvironment|AtEndEnvironment|AfterEndEnvironment)\s*\*?\s*\{\s*acknowledgements?\s*\}").is_match(source)
        || ["env/acknowledgements/", "env/acknowledgement/", "cmd/acknowledgements/",
            "cmd/endacknowledgements/", "cmd/acknowledgement/", "cmd/endacknowledgement/",
            "cmd/thu@chapter/", "cmd/thu@phantomsection/", "cmd/@mkboth/",
            "cmd/markboth/", "cmd/addcontentsline/", "cmd/quad/"].iter().any(|hook| source.contains(hook))
}

fn packages(
    source: &str,
    base: &Path,
    seen: &mut HashSet<String>,
    depth: usize,
) -> Result<(), String> {
    if depth > 8 {
        return Err("acknowledgements local-package audit limit exceeded".into());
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
            let source = std::fs::read_to_string(path)
                .map_err(|_| "acknowledgements local package is unreadable".to_string())?;
            let source = protected(&source);
            if mutation(&source) {
                return Err(
                    "a local package overrides acknowledgements chapter, title, or hooks".into(),
                );
            }
            packages(&source, base, seen, depth + 1)?;
        }
    }
    Ok(())
}

/// Only adds negative checks to the shared exact-class/state proof.
pub(super) fn inspect(source: &str, base_dir: &str) -> Result<(), String> {
    let source = protected(source);
    if mutation(&source) {
        return Err("source overrides acknowledgements chapter, title, or hooks".into());
    }
    let base = Path::new(base_dir);
    let mut seen = HashSet::new();
    packages(&source, base, &mut seen, 0)?;
    // The class itself is already pinned. Audit only the local packages it
    // loads, so trusted class definitions do not count as user overrides.
    let class = std::fs::read_to_string(base.join("thuthesis.cls"))
        .map_err(|_| "acknowledgements class is unreadable".to_string())?;
    for item in
        Regex::new(r"\\RequirePackage\s*(?:\[[^\]]*\])?\s*\{[^}]+\}").find_iter(&protected(&class))
    {
        packages(item.as_str(), base, &mut seen, 0)?;
    }
    Ok(())
}
