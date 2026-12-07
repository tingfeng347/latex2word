//! Conservative proof boundary for the one supported texttt font slot.
//! No current font encoding is supplied to the pure frontend. Only standard
//! classes and auditable declaration-only local sources retain this proof.

use std::path::Path;

use tex2word_ir::re::Regex;

use crate::macros::{collect_macros, protect_literal_regions};
use crate::preprocess::strip_comments;

fn literal_free(source: &str) -> String {
    let (source, _) = protect_literal_regions(source);
    strip_comments(&source)
}

fn changes_font(source: &str) -> bool {
    let switch = Regex::new(
        r"\\(?:font|fontencoding|fontfamily|fontspec|selectfont|usefont|setmonofont|newfontfamily|renewfontfamily|ttdefault|encodingdefault|familydefault|catcode|csname|expandafter|def|gdef|edef|xdef|let)(?![A-Za-z@])",
    );
    if switch.search(source).is_some() {
        return true;
    }
    let (definitions, _) = collect_macros(source);
    definitions.keys().any(|name| {
        matches!(
            name.as_str(),
            "texttt" | "ttfamily" | "normalfont" | "selectfont"
        )
    })
}

/// Pure content declarations cannot execute a font program. Anything else,
/// including hooks, package loaders and dynamic assignments, is unproven.
fn passive_local_source(source: &str, base: &Path) -> bool {
    let source = literal_free(source);
    if changes_font(&source) {
        return false;
    }
    let (_, source) = collect_macros(&source);
    let standard_class = Regex::new(r"\\LoadClass\s*\{(article|report|book)\}");
    for loader in standard_class.find_iter(&source) {
        if base.join(format!("{}.cls", loader.group_str(1))).exists() {
            return false;
        }
    }
    let source = standard_class.sub("", &source);
    let metadata = Regex::new(
        r"\\(?:ProvidesClass|ProvidesPackage|NeedsTeXFormat)\s*\{[A-Za-z0-9._/-]+\}\s*(?:\[[^\\\[\]{}]*\])?",
    );
    let source = metadata.sub("", &source);
    let source = Regex::new(r"\\endinput(?![A-Za-z@])").sub("", &source);
    source.trim().is_empty()
}

pub(super) fn default_typewriter(
    source: &str,
    expanded: &str,
    base_dir: &str,
    document_class: &str,
) -> bool {
    let source = literal_free(source);
    let expanded = literal_free(expanded);
    if changes_font(&source) || changes_font(&expanded) {
        return false;
    }
    let base = Path::new(base_dir);
    let class_path = base.join(format!("{document_class}.cls"));
    if class_path.exists() {
        let Ok(class) = std::fs::read_to_string(class_path) else {
            return false;
        };
        if !passive_local_source(&class, base) {
            return false;
        }
    } else if !matches!(document_class, "article" | "report" | "book") {
        return false;
    }
    // The frontend does not inspect installed system package programs. A
    // package is safe here only when its actual local source is passive.
    let command = Regex::new(r"\\(?:usepackage|RequirePackage)(?![A-Za-z@])");
    let package =
        Regex::new(r"\\(?:usepackage|RequirePackage)\s*(?:\[[^\]\\{}]*\])?\s*\{([^}]+)\}");
    if command.find_iter(&source).len() != package.find_iter(&source).len() {
        return false;
    }
    for requested in package.find_iter(&source) {
        for name in requested.group_str(1).split(',').map(str::trim) {
            if name.is_empty()
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-._/".contains(c))
            {
                return false;
            }
            let Ok(style) = std::fs::read_to_string(base.join(format!("{name}.sty"))) else {
                return false;
            };
            if !passive_local_source(&style, base) {
                return false;
            }
        }
    }
    true
}
