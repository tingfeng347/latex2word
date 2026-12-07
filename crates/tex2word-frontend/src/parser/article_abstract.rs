//! Narrow proof for the stock article class's two-column abstract heading.
//!
//! The standard two-column article class formats abstract as an unnumbered
//! section in the document flow. Other class/layout combinations keep the
//! legacy title-metadata handling unless their semantics are proven.

use std::path::Path;

use tex2word_ir::re::Regex;

use crate::macros::local_package_sources;

fn has_direct_two_column_article(source: &str) -> bool {
    let class = Regex::new(r"\\documentclass\s*(?:\[([^\]]*)\])?\s*\{([^}]*)\}");
    let Some(declaration) = class.search(source) else {
        return false;
    };
    if declaration.group_str(2).trim() != "article" {
        return false;
    }
    declaration
        .group_str(1)
        .split(',')
        .any(|option| option.trim() == "twocolumn")
}

fn has_abstract_override(source: &str) -> bool {
    let definition = Regex::new(
        r"\\(?:newenvironment|renewenvironment|provideenvironment)\s*\*?\s*\{\s*abstract\*?\s*\}|\\(?:newcommand|renewcommand|providecommand)\s*\*?\s*\{\s*\\abstract\*?\s*\}|\\(?:def|gdef|edef|xdef)\s*\\abstract\*?\b|\\let\s*\\abstract\*?\b|\\abstractname\b",
    );
    definition.is_match(source)
}

fn loads_language_package(source: &str) -> bool {
    let packages = Regex::new(r"\\(?:usepackage|RequirePackage)\s*(?:\[[^\]]*\])?\s*\{([^}]*)\}");
    packages.find_iter(source).iter().any(|package| {
        package
            .group_str(1)
            .split(',')
            .map(str::trim)
            .any(|name| matches!(name, "babel" | "polyglossia"))
    })
}

/// Prove only the direct, unmodified stock-class case. Anything that could
/// change the abstract label or environment leaves the existing parser path
/// intact instead of inventing section semantics.
pub(super) fn proves_stock_two_column_article(
    source: &str,
    audit_source: &str,
    expanded: &str,
    base_dir: &str,
) -> bool {
    let sources = [source, audit_source, expanded];
    if !sources
        .iter()
        .all(|candidate| has_direct_two_column_article(candidate))
    {
        return false;
    }
    if Path::new(base_dir).join("article.cls").is_file() {
        return false;
    }

    let local_packages = format!(
        "{}\n{}",
        local_package_sources(source, base_dir),
        local_package_sources(audit_source, base_dir),
    );
    let proof_text = format!("{source}\n{audit_source}\n{expanded}\n{local_packages}");
    if has_abstract_override(&proof_text) || loads_language_package(&proof_text) {
        return false;
    }

    // Only a switch before the abstract invalidates this proof. Later
    // one-column appendices are common in otherwise two-column articles.
    let column_switch = Regex::new(r"\\(?:onecolumn|twocolumn)\b");
    let switches_abstract = |candidate: &str| {
        let before_abstract = candidate
            .find(r"\begin{abstract}")
            .map_or(candidate, |index| &candidate[..index]);
        column_switch.is_match(before_abstract)
    };
    !sources.iter().any(|candidate| switches_abstract(candidate))
        && !switches_abstract(&local_packages)
}

#[cfg(test)]
mod tests {
    use super::proves_stock_two_column_article;

    #[test]
    fn proves_only_the_direct_stock_two_column_case() {
        let source = r"\documentclass[10pt,twocolumn]{article}\begin{document}Body.\end{document}";
        assert!(proves_stock_two_column_article(source, source, source, "."));
        let source = r"\documentclass{article}\begin{document}Body.\end{document}";
        assert!(!proves_stock_two_column_article(
            source, source, source, "."
        ));
    }

    #[test]
    fn declines_localized_or_redefined_abstract_semantics() {
        let source = r"\documentclass[twocolumn]{article}\renewenvironment{abstract}{Custom}{End}\begin{document}Body.\end{document}";
        assert!(!proves_stock_two_column_article(
            source, source, source, "."
        ));

        let source = r"\documentclass[twocolumn]{article}\usepackage[english]{babel}\begin{document}Body.\end{document}";
        assert!(!proves_stock_two_column_article(
            source, source, source, "."
        ));
    }

    #[test]
    fn later_one_column_appendix_does_not_change_the_abstract_layout_proof() {
        let source = r"\documentclass[twocolumn]{article}\begin{document}\begin{abstract}Summary.\end{abstract}\onecolumn\appendix Body.\end{document}";
        assert!(proves_stock_two_column_article(source, source, source, "."));
    }
}
