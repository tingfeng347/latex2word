//! Bounded proof of native chapter starts, independent of heading levels.
use crate::macros::{local_package_sources, protect_literal_regions};
use crate::preprocess::strip_comments;
use tex2word_ir::re::Regex;

// v2 records the revised native top spacing. v1 remains a distinct layout
// contract in the writer/reader so an archived document is not recalibrated.
pub(crate) const NATIVE_CHAPTER_PROFILE: &str = "latex-base-book-report-v2";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ChapterStyle {
    pub(crate) class_size: i64,
}

fn named_override(source: &str, targets: &str) -> bool {
    Regex::new(&format!(r"\\(?:newcommand|renewcommand|providecommand|DeclareRobustCommand|NewDocumentCommand|RenewDocumentCommand|DeclareDocumentCommand|ProvideDocumentCommand|def|gdef|edef|xdef|let|apptocmd|pretocmd|patchcmd|appto|preto)\s*\*?\s*\{{?\s*\\(?:{targets})(?:[^A-Za-z@]|$)")).is_match(source)
}

fn chapter_override(source: &str) -> bool {
    named_override(
        source,
        "chapter|@chapter|@schapter|clearpage|cleardoublepage",
    ) || source.contains(r"\csname")
        || source.contains(r"\@namedef")
        || source.contains(r"\csdef")
        || source.contains(r"\cslet")
        || source.contains(r"\titleclass")
        || source.contains("cmd/chapter/")
        || source.contains(r"\PassOptionsToClass")
        || source.contains(r"\@openright")
        || source.contains(r"\@twoside")
        || (source.contains(r"\ctexset") && source.contains("break"))
}

fn chapter_appearance_override(source: &str) -> bool {
    named_override(source, "@makechapterhead|@makeschapterhead|@chapapp|chaptername|appendixname|thechapter|c@secnumdepth|@seccntformat|huge|Huge|normalfont|bfseries")
        || Regex::new(r"\\(?:titleformat|titleclass|chapterstyle|allsectionsfont|chapnamefont|chapnumfont|chaptitlefont|setcounter|addtocounter|stepcounter|refstepcounter|numberwithin|counterwithin|counterwithout)\b[^\n]*(?:chapter|secnumdepth)").is_match(source)
        || [r"\frontmatter", r"\mainmatter", r"\backmatter", r"\makeatletter\let\chapter", r"cmd/chapter/", r"chapter/format", r"chapter/name"].iter().any(|item| source.contains(item))
}

/// Prove only the unmodified LaTeX base book/report chapter heading. The
/// class-size option selects the actual `\huge`/`\Huge` values from the
/// corresponding base size file. Custom classes and chapter programs remain
/// ordinary headings with a diagnostic.
pub(crate) fn inspect_heading_style(source: &str, base_dir: &str) -> Result<ChapterStyle, String> {
    let (source, _) = protect_literal_regions(source);
    let source = strip_comments(&source);
    let declaration = Regex::new(r"\\documentclass\s*(?:\[([^\]]*)\])?\s*\{([^{}]+)\}");
    let Some(declaration) = declaration.search(&source) else {
        return Err(
            "no literal base book/report class declaration proves chapter heading appearance"
                .into(),
        );
    };
    let class = declaration.group_str(2).trim();
    if !matches!(class, "book" | "report") {
        return Err(format!(
            "chapter heading appearance is unproven for class {class}"
        ));
    }
    if std::path::Path::new(base_dir)
        .join(format!("{class}.cls"))
        .exists()
    {
        return Err(format!(
            "a local {class}.cls shadows the built-in chapter heading"
        ));
    }
    let packages = local_package_sources(&source, base_dir);
    let (packages, _) = protect_literal_regions(&packages);
    if chapter_override(&source)
        || chapter_appearance_override(&source)
        || chapter_appearance_override(&strip_comments(&packages))
    {
        return Err("source or local-package chapter formatting, counter, language, or page-control overrides prevent proving the base heading".into());
    }
    let package_names =
        Regex::new(r"\\(?:usepackage|RequirePackage)\s*(?:\[[^\]]*\])?\s*\{([^}]+)\}");
    for packages in package_names.find_iter(&source) {
        if packages.group_str(1).split(',').map(str::trim).any(|name| {
            matches!(
                name,
                "titlesec"
                    | "sectsty"
                    | "fncychap"
                    | "memoir"
                    | "appendix"
                    | "babel"
                    | "polyglossia"
                    | "ctex"
                    | "zhnumber"
            )
        }) {
            return Err(
                "a chapter-formatting or chapter-name package changes the base heading profile"
                    .into(),
            );
        }
    }
    if [r"\frontmatter", r"\mainmatter", r"\backmatter"]
        .iter()
        .any(|item| source.contains(item))
    {
        return Err(
            "book matter transitions change chapter numbering state outside this profile".into(),
        );
    }
    let options: Vec<_> = declaration.group_str(1).split(',').map(str::trim).collect();
    let sizes: Vec<_> = options
        .iter()
        .filter_map(|option| match *option {
            "10pt" => Some(10),
            "11pt" => Some(11),
            "12pt" => Some(12),
            _ => None,
        })
        .collect();
    if sizes.len() > 1 {
        return Err("conflicting base class font-size options".into());
    }
    for option in options {
        if !matches!(
            option,
            "" | "10pt"
                | "11pt"
                | "12pt"
                | "openright"
                | "openany"
                | "twoside"
                | "oneside"
                | "a4paper"
                | "a5paper"
                | "b5paper"
                | "letterpaper"
                | "legalpaper"
                | "executivepaper"
                | "landscape"
                | "draft"
                | "final"
                | "titlepage"
                | "notitlepage"
                | "onecolumn"
                | "twocolumn"
                | "leqno"
                | "fleqn"
                | "openbib"
        ) {
            return Err(format!("unknown/dynamic class option {option:?} prevents proving chapter heading appearance"));
        }
    }
    Ok(ChapterStyle {
        class_size: sizes.first().copied().unwrap_or(10),
    })
}

/// True means parity may require extra blank pages, which native paragraph
/// pagination does not reproduce. It never cancels a proven required start.
pub(crate) fn inspect(source: &str, base_dir: &str) -> Result<bool, String> {
    let (source, _) = protect_literal_regions(source);
    let source = strip_comments(&source);
    let declaration = Regex::new(r"\\documentclass\s*(?:\[([^\]]*)\])?\s*\{([^{}]+)\}");
    let Some(declaration) = declaration.search(&source) else {
        return Err("no literal class declaration proves chapter start-page semantics".into());
    };
    let class = declaration.group_str(2).trim();
    let packages = local_package_sources(&source, base_dir);
    let (packages, _) = protect_literal_regions(&packages);
    if chapter_override(&source) || chapter_override(&strip_comments(&packages)) {
        return Err("source/package chapter or page-control overrides prevent proving the built-in start-page semantics".into());
    }
    if class == "thuthesis" {
        let local_class = std::fs::read_to_string(
            std::path::Path::new(base_dir).join("thuthesis.cls"),
        )
        .map_err(|_| {
            "the local thuthesis.cls definitions are unavailable for verification".to_string()
        })?;
        if named_override(&strip_comments(&local_class), "clearpage") {
            return Err(
                "a local class clearpage override prevents proving chapter start-page semantics"
                    .into(),
            );
        }
        return super::thuthesis::abstracts::inspect(&source, base_dir).map(|()| false);
    }
    if !matches!(class, "book" | "report") {
        return Err(format!(
            "chapter start-page semantics are unproven for class {class}"
        ));
    }
    if std::path::Path::new(base_dir)
        .join(format!("{class}.cls"))
        .exists()
    {
        return Err(format!("a local {class}.cls shadows the built-in class"));
    }
    let mut openright = class == "book";
    let mut twoside = class == "book";
    let options: Vec<_> = declaration.group_str(1).split(',').map(str::trim).collect();
    if options.contains(&"openright") && options.contains(&"openany") {
        return Err("conflicting chapter-opening options are not resolved".into());
    }
    if options.contains(&"oneside") && options.contains(&"twoside") {
        return Err("conflicting side options are not resolved".into());
    }
    for option in options {
        match option {
            "openright" => openright = true,
            "openany" => openright = false,
            "twoside" => twoside = true,
            "oneside" => twoside = false,
            "" | "10pt" | "11pt" | "12pt" | "a4paper" | "a5paper" | "b5paper" |
            "letterpaper" | "legalpaper" | "executivepaper" | "landscape" |
            "draft" | "final" | "titlepage" | "notitlepage" | "onecolumn" |
            "twocolumn" | "leqno" | "fleqn" | "openbib" => {},
            _ => return Err(format!("unknown/dynamic class option {option:?} prevents proving chapter start-page semantics")),
        }
    }
    Ok(openright && twoside)
}

pub(crate) fn source_has_chapter(source: &str) -> bool {
    let (source, _) = protect_literal_regions(source);
    Regex::new(r"\\chapter(?:[^A-Za-z@]|$)").is_match(&strip_comments(&source))
}
