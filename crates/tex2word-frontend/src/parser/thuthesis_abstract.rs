//! Narrow evidence for the audited thuthesis abstract definitions.
//!
//! These relevant declarations were audited against thuthesis 7.6.0
//! (2025-03-28). They are checked directly instead of using class-name or
//! book-mode heuristics. Different definitions and source overrides fail closed.
use crate::macros::{local_package_sources, protect_literal_regions};
use crate::preprocess::strip_comments;
use tex2word_ir::re::Regex;

fn canonical(source: &str) -> String {
    strip_comments(source)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn translation_used(source: &str) -> bool {
    Regex::new(r"\\begin\s*\{\s*translation\s*\}").is_match(source)
}

fn named_mutation(source: &str) -> bool {
    Regex::new(r"\\(?:newenvironment|renewenvironment|provideenvironment|NewDocumentEnvironment|RenewDocumentEnvironment|DeclareDocumentEnvironment|ProvideDocumentEnvironment)\s*\*?\s*\{\s*abstract\*?\s*\}").is_match(source)
        || Regex::new(r"\\(?:newcommand|renewcommand|providecommand|DeclareRobustCommand|NewDocumentCommand|RenewDocumentCommand|DeclareDocumentCommand|ProvideDocumentCommand|def|gdef|edef|xdef|let|apptocmd|pretocmd|patchcmd|appto|preto)\s*\*?\s*\{?\s*\\(?:abstract|endabstract|thu@abstract@name|thu@abstract@name@en|thu@chapter|chapter)(?:\s|\{|\}|\[|\*|$)").is_match(source)
        || Regex::new(r"\\(?:AtBeginEnvironment|AtEndEnvironment|BeforeBeginEnvironment|AfterEndEnvironment)\s*\{\s*abstract\*?\s*\}").is_match(source)
        || source.contains(r"\@openrighttrue")
        || source.contains(r"\thu@openrighttrue")
        || source.chars().filter(|c| !c.is_whitespace()).collect::<String>().contains("chapter/break")
}

fn mutation(source: &str) -> bool {
    named_mutation(source)
        || source.contains(r"\csname")
        || source.contains(r"\PassOptionsToClass")
        || source.contains(r"\@namedef")
        || source.contains(r"\csdef")
        || source.contains(r"\cslet")
        || source.contains("env/abstract")
        || source.contains("cmd/chapter/")
        || (source.contains(r"\ctexset") && source.contains("break"))
}

/// Check before macro expansion: the expander intentionally removes native
/// environment declarations and cannot prove their scope afterwards.
pub(crate) fn inspect(source: &str, base_dir: &str) -> Result<(), String> {
    let (protected, _) = protect_literal_regions(source);
    let protected = strip_comments(&protected);
    let packages = local_package_sources(source, base_dir);
    let (packages, _) = protect_literal_regions(&packages);
    let packages = strip_comments(&packages);
    if translation_used(&protected) || translation_used(&packages) {
        return Err("translation locally changes abstract to a section; title and start-page semantics are unproven".into());
    }
    if mutation(&protected) || mutation(&packages) {
        return Err("source/package redefinition or dynamic override may change the abstract title or start-page semantics".into());
    }
    let class = Regex::new(r"\\documentclass\s*(?:\[([^\]]*)\])?\s*\{\s*thuthesis\s*\}");
    let Some(class) = class.search(&protected) else {
        return Err("no literal thuthesis class declaration is available".into());
    };
    // The audited openright default is false. Unknown, dynamic or openright
    // options may require a parity-aware blank page; do not invent that state.
    let options = class.group_str(1);
    if !options.split(',').all(|option| {
        matches!(
            option.trim(),
            "" | "openany"
                | "openright=false"
                | "degree=doctor"
                | "degree=master"
                | "degree=bachelor"
                | "degree=postdoc"
                | "degree-type=academic"
                | "degree-type=professional"
                | "language=chinese"
                | "language=english"
                | "fontset=windows"
                | "fontset=mac"
                | "fontset=fandol"
                | "fontset=ubuntu"
        )
    }) {
        return Err("unknown/dynamic class options or openright prevent proving the abstract start-page semantics".into());
    }
    let class = std::fs::read_to_string(std::path::Path::new(base_dir).join("thuthesis.cls"))
        .map_err(|_| {
            "the local thuthesis.cls definitions are unavailable for verification".to_string()
        })?;
    let mut remaining = canonical(&class);
    for expected in [
        ABSTRACT,
        ABSTRACT_STAR,
        CHAPTER,
        TRANSLATION,
        r"\newcommand{\thu@abstract@name}{摘\quad 要}",
        r"\newcommand{\thu@abstract@name@en}{Abstract}",
        OPTIONS,
        BASE_CLASS,
    ] {
        let expected = canonical(expected);
        if remaining.matches(&expected).count() != 1 {
            return Err(
                "the local class does not match the audited abstract/title/openany declarations"
                    .into(),
            );
        }
        remaining = remaining.replacen(&expected, "", 1);
    }
    // This audited appendix hook only starts a bibliography refsection; it
    // neither changes chapter titles nor adds/removes page controls.
    remaining = remaining.replacen(&canonical(BIBLATEX_CHAPTER_PREPEND), "", 1);
    if named_mutation(&remaining) {
        return Err("the local class contains an additional abstract or chapter override".into());
    }
    Ok(())
}

fn contents_mutation(source: &str) -> bool {
    Regex::new(r"\\(?:newcommand|renewcommand|providecommand|DeclareRobustCommand|NewDocumentCommand|RenewDocumentCommand|DeclareDocumentCommand|ProvideDocumentCommand|def|gdef|edef|xdef|let|apptocmd|pretocmd|patchcmd|appto|preto)\s*\*?\s*\{?\s*\\(?:tableofcontents|@starttoc)(?:[^A-Za-z@]|$)").is_match(source)
        || source.contains("cmd/tableofcontents/")
}

fn list_mutation(source: &str) -> bool {
    Regex::new(r"\\(?:newcommand|renewcommand|providecommand|DeclareRobustCommand|NewDocumentCommand|RenewDocumentCommand|DeclareDocumentCommand|ProvideDocumentCommand|def|gdef|edef|xdef|let|apptocmd|pretocmd|patchcmd|appto|preto)\s*\*?\s*\{?\s*\\(?:listoffigures|listoftables|thu@listof|@starttoc)(?:[^A-Za-z@]|$)").is_match(source)
        || ["cmd/listoffigures/", "cmd/listoftables/", "cmd/thu@listof/", "cmd/@starttoc/"].iter().any(|item| source.contains(item))
}

/// Both built-in graduate list commands use the audited `thu@listof` helper,
/// which starts a chapter before printing its native list field. Verify the
/// exact class and reject source/package replacement before assigning that
/// page boundary to the list node.
pub(crate) fn inspect_lists(source: &str, base_dir: &str) -> Result<(), String> {
    inspect(source, base_dir)?;
    super::chapter_pagination::inspect(source, base_dir)?;
    let (protected, _) = protect_literal_regions(source);
    let packages = local_package_sources(source, base_dir);
    let (packages, _) = protect_literal_regions(&packages);
    if list_mutation(&strip_comments(&protected)) || list_mutation(&strip_comments(&packages)) {
        return Err("source/package list-command replacement prevents proving figure/table list page starts".into());
    }
    let class = std::fs::read_to_string(std::path::Path::new(base_dir).join("thuthesis.cls"))
        .map_err(|_| {
            "the local thuthesis.cls definitions are unavailable for list verification".to_string()
        })?;
    if !super::thuthesis_pages::audited_class(&class) {
        return Err(
            "the local class differs from the complete audited thuthesis 7.6.0 definitions".into(),
        );
    }
    for expected in [LIST_OF, LIST_FIGURES, LIST_TABLES] {
        if canonical(&class).matches(&canonical(expected)).count() != 1 {
            return Err(
                "the audited figure/table list definitions are unavailable or duplicated".into(),
            );
        }
    }
    Ok(())
}

pub(crate) fn source_has_lists(source: &str) -> bool {
    let (source, _) = protect_literal_regions(source);
    Regex::new(r"\\(?:listoffigures|listoftables)(?:[^A-Za-z@]|$)")
        .is_match(&strip_comments(&source))
}

/// Only the audited contents definition calls the already-proven thu@chapter
/// in every degree branch. Other TOC kinds and local replacements stay unknown.
pub(crate) fn inspect_contents(source: &str, base_dir: &str) -> Result<(), String> {
    inspect(source, base_dir)?;
    super::chapter_pagination::inspect(source, base_dir)?;
    let (protected, _) = protect_literal_regions(source);
    let packages = local_package_sources(source, base_dir);
    let (packages, _) = protect_literal_regions(&packages);
    if expanded_contents_override(&protected) || expanded_contents_override(&packages) {
        return Err("survey/translation locally changes contents to a section; its start-page semantics are unproven".into());
    }
    if contents_mutation(&strip_comments(&protected))
        || contents_mutation(&strip_comments(&packages))
    {
        return Err(
            "source/package contents redefinition prevents proving its start-page semantics".into(),
        );
    }
    let class = std::fs::read_to_string(std::path::Path::new(base_dir).join("thuthesis.cls"))
        .map_err(|_| {
            "the local thuthesis.cls definitions are unavailable for contents verification"
                .to_string()
        })?;
    let mut remaining = canonical(&class);
    for expected in [CONTENTS, SURVEY, TRANSLATION] {
        let expected = canonical(expected);
        if remaining.matches(&expected).count() != 1 {
            return Err("the local class does not match the audited contents/survey/translation definitions".into());
        }
        remaining = remaining.replacen(&expected, "", 1);
    }
    if contents_mutation(&remaining) {
        return Err("the local class contains an additional contents override".into());
    }
    Ok(())
}

pub(crate) fn source_has_contents(source: &str) -> bool {
    let (source, _) = protect_literal_regions(source);
    Regex::new(r"\\tableofcontents(?:[^A-Za-z@]|$)").is_match(&strip_comments(&source))
}

pub(crate) fn expanded_contents_override(source: &str) -> bool {
    let (source, _) = protect_literal_regions(source);
    Regex::new(r"\\begin\s*\{\s*(?:survey|translation)\s*\}").is_match(&strip_comments(&source))
}

/// Macro-generated translation use must also veto an earlier source proof.
pub(crate) fn expanded_translation(source: &str) -> bool {
    let (source, _) = protect_literal_regions(source);
    translation_used(&strip_comments(&source))
}

// Audited thuthesis class declarations: the two abstract definitions call
// thu@chapter*, whose first operation selects clearpage for openany. The
// translation-local abstract override is recognized only to exclude it from
// the top-level declaration audit; using translation always vetoes proof.
const ABSTRACT: &str = r"\newenvironment{abstract}{%
  \thusetup{language = chinese}%
  \ifthu@degree@graduate
    \begingroup
      \ifthu@main@language@english
        \ctexset{%
          chapter/format = \centering\sffamily\fontsize{16bp}{20bp}\selectfont,
        }%
      \fi
      \thu@chapter*{\thu@abstract@name}%
    \endgroup
  \else
    \thu@chapter*[]{\thu@abstract@name}%
  \fi
}{%
  \par
  \null\par
  \ifthu@degree@postdoc
    \textbf{关键词：}%
  \else
    \noindent
    \textsf{关键词：}%
  \fi
  \thu@clist@use{\thu@keywords}{；}\par
  \gdef\thu@keywords{}%
  \thu@reset@main@language % switch back to main language
}";

const ABSTRACT_STAR: &str = r"\newenvironment{abstract*}{%
  \thusetup{language = english}%
  \ifthu@degree@bachelor
    \begingroup
      \ctexset{chapter/afterskip = 30bp}%
      \thu@chapter*[]{\thu@abstract@name@en}%
    \endgroup
  \else
    \ifthu@degree@graduate
      \thu@chapter*{\thu@abstract@name@en}%
    \else
      \thu@chapter*[]{\thu@abstract@name@en}%
    \fi
  \fi
}{%
  \par
  \null\par
  \ifthu@degree@postdoc\else
    \noindent
  \fi
  \textbf{Keywords:} \thu@clist@use{\thu@keywords@en}{; }\par
  \thu@reset@main@language % switch back to main language
}";

const CHAPTER: &str = r"\NewDocumentCommand\thu@chapter{s o m o}{%
  \IfBooleanF{#1}{%
    \thu@error{You have to use the star form: \string\thu@chapter*}%
  }%
  \if@openright\cleardoublepage\else\clearpage\fi%
  \IfValueTF{#2}{%
    \ifthenelse{\equal{#2}{}}{%
      \thu@pdfbookmark{0}{#3}%
    }{%
      \thu@phantomsection
      \addcontentsline{toc}{chapter}{#2}%
    }%
  }{%
    \thu@phantomsection
    \addcontentsline{toc}{chapter}{#3}%
  }%
  \chapter*{#3}%
  \IfValueTF{#4}{%
    \ifthenelse{\equal{#4}{}}{%
      \@mkboth{}{}%
    }{%
      \@mkboth{#4}{#4}%
    }%
  }{%
    \@mkboth{#3}{#3}%
  }%
}";

const CONTENTS: &str = r"\renewcommand\tableofcontents{%
  \ifthu@degree@graduate
    \thu@chapter*{\contentsname}%
  \else
    \ifthu@degree@bachelor
      \ctexset{chapter/titleformat = \thu@stretch{2.5em}}%
      \thu@chapter*[]{\contentsname}%
      \ctexset{chapter/titleformat = \thu@stretch{3em}}%
    \else
      \thu@chapter*[]{\contentsname}%
    \fi
  \fi
  \@starttoc{toc}%
}";

const LIST_OF: &str = r"\def\thu@listof#1{% #1: float type
  \setcounter{tocdepth}{2}%  restore tocdepth in case being modified
  \@ifstar{\thu@deprecate{starred form of \protect\listof... command}{}}{}%
  \ifthu@degree@bachelor
    \ifthu@main@language@chinese
      \thu@chapter*[]{\csname list#1name\endcsname}%
    \else
      \thu@chapter*{\csname list#1name\endcsname}%
    \fi
  \else
    \ifthu@degree@graduate
      \thu@chapter*{\csname list#1name\endcsname}%
    \else
      \thu@chapter*[]{\csname list#1name\endcsname}%
    \fi
  \fi
  \@starttoc{\csname ext@#1\endcsname}%
}";

const LIST_FIGURES: &str = r"\renewcommand\listoffigures{%
  \thu@listof{figure}%
}";

const LIST_TABLES: &str = r"\renewcommand\listoftables{%
  \thu@listof{table}%
}";

const TRANSLATION: &str = r"\newenvironment{translation}{%
  \chapter{外文资料的书面翻译}%
  \thusetup{language = chinese}%
  \let\title\thu@appendix@title
  \let\maketitle\thu@appendix@maketitle
  \renewenvironment{abstract}{%
    \ctexset{
      section = {
        format    += \centering,
        numbering  = false,
      },
    }%
    \section{摘要}%
  }{%
    \par
    \ifx\thu@keywords\@empty\else
      \textbf{关键词：}\thu@clist@use{\thu@keywords}{；}\par
    \fi
  }%
  \thu@set@partial@toc@format
  \renewcommand\tableofcontents{%
    \section*{目录}%
    \thu@pdfbookmark{1}{目录}%
    \thu@print@contents{translation}{l}{1}{2}{}%
    \vskip 20bp%
  }%
  \let\appendix\thu@appendix@appendix
  \thu@set@survey@bibheading
  \startcontents[translation]%
}{%
  \stopcontents[translation]%
  \thu@reset@main@language % restore language
}";

const SURVEY: &str = r"\newenvironment{survey}{%
  \chapter{外文资料的调研阅读报告}%
  \thusetup{language = english}%
  \let\title\thu@appendix@title
  \let\maketitle\thu@appendix@maketitle
  \thu@set@partial@toc@format
  \renewcommand\tableofcontents{%
    \section*{Contents}%
    \thu@pdfbookmark{1}{Contents}%
    \thu@print@contents{survey}{l}{1}{2}{}%
    \vskip 20bp%
  }%
  \let\appendix\thu@appendix@appendix
  \thu@set@survey@bibheading
  \renewcommand\bibname{参考文献}%
  \startcontents[survey]%
}{%
  \stopcontents[survey]%
  \thu@reset@main@language % restore language
}";

const OPTIONS: &str = r"\DeclareBoolOption[false]{openright}
\DeclareComplementaryOption{openany}{openright}
\DeclareBoolOption[true]{raggedbottom}
\DeclareDefaultOption{\PassOptionsToClass{\CurrentOption}{ctexbook}}
\ProcessKeyvalOptions*
\ifthu@openright
  \PassOptionsToClass{openright}{book}
\else
  \PassOptionsToClass{openany}{book}
\fi";

const BASE_CLASS: &str =
    r"\LoadClass[a4paper,UTF8,zihao=-4,scheme=plain,fontset=none]{ctexbook}[2017/04/01]";

const BIBLATEX_CHAPTER_PREPEND: &str = r"\pretocmd\chapter{%
      \newrefsection
      \ifthu@degree@bachelor\else
        \@tempcnta=\c@chapter
        \advance\@tempcnta\@ne
        \newrefcontext[labelprefix = {\@Alph\@tempcnta.}]{appendix}%
      \fi
    }{}{\thu@patch@error{\chapter}}";

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    fn audited_class() -> String {
        [
            ABSTRACT,
            ABSTRACT_STAR,
            CHAPTER,
            TRANSLATION,
            OPTIONS,
            BASE_CLASS,
            r"\newcommand{\thu@abstract@name}{摘\quad 要}",
            r"\newcommand{\thu@abstract@name@en}{Abstract}",
        ]
        .join("\n")
    }

    fn check(class: &str, source: &str) -> Result<(), String> {
        let directory = std::env::temp_dir().join(format!(
            "tex2word-abstract-audit-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("thuthesis.cls"), class).unwrap();
        let result = inspect(source, directory.to_str().unwrap());
        std::fs::remove_dir_all(&directory).unwrap();
        result
    }

    #[test]
    fn exact_audited_declarations_prove_both_titles_and_openany_page_start() {
        assert_eq!(
            check(
                &audited_class(),
                r"\documentclass[degree=master]{thuthesis}\begin{document}\begin{abstract}A.\end{abstract}\end{document}"
            ),
            Ok(())
        );
    }

    #[test]
    fn changed_class_definitions_are_not_inferred_from_its_name() {
        for class in [
            audited_class().replace(r"\chapter*{#3}", r"\section*{#3}"),
            audited_class().replace(
                r"\thu@chapter*{\thu@abstract@name}",
                r"\section*{\thu@abstract@name}",
            ),
            audited_class().replace("{Abstract}", "{Changed title}"),
            format!(
                "{}\n{}",
                audited_class(),
                r"\renewenvironment{abstract}{\section{Other}}{}"
            ),
        ] {
            assert!(check(&class, r"\documentclass{thuthesis}").is_err());
        }
    }

    #[test]
    fn translation_user_overrides_and_uncertain_options_veto_an_audited_class() {
        for source in [
            r"\documentclass{thuthesis}\begin{translation}\begin{abstract}A.\end{abstract}\end{translation}",
            r"\documentclass{thuthesis}\renewenvironment{abstract}{\section{Other}}{}",
            r"\documentclass{thuthesis}\RenewDocumentEnvironment{abstract*}{}{Local}{}",
            r"\documentclass{thuthesis}\def\abstract{Local}",
            r"\documentclass{thuthesis}\@namedef{abstract}{Local}",
            r"\documentclass{thuthesis}\AddToHook{env/abstract/begin}{\newpage}",
            r"\documentclass{thuthesis}\renewcommand{\thu@abstract@name}{Changed}",
            r"\documentclass{thuthesis}\ctexset{chapter/break={}}",
            r"\documentclass{thuthesis}\ctexset{chapter={break={}}}",
            r"\documentclass[openright]{thuthesis}",
            r"\documentclass[unknown=literal]{thuthesis}",
            r"\documentclass[degree=\dynamic]{thuthesis}",
        ] {
            assert!(check(&audited_class(), source).is_err(), "{source}");
        }
    }

    #[test]
    fn literal_examples_and_comments_do_not_veto_the_real_environments() {
        assert!(check(&audited_class(), r"\documentclass{thuthesis}
% \renewenvironment{abstract}{Bad}{}
\begin{verbatim}\renewenvironment{abstract}{Example}{}\begin{translation}\end{translation}\end{verbatim}").is_ok());
    }

    fn check_contents(class: &str, source: &str) -> Result<(), String> {
        let directory = std::env::temp_dir().join(format!(
            "tex2word-contents-audit-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("thuthesis.cls"), class).unwrap();
        let result = inspect_contents(source, directory.to_str().unwrap());
        std::fs::remove_dir_all(directory).unwrap();
        result
    }

    #[test]
    fn exact_contents_definition_requires_every_audited_degree_branch() {
        let class = format!("{}\n{CONTENTS}\n{SURVEY}", audited_class());
        assert!(check_contents(&class, r"\documentclass{thuthesis}\tableofcontents").is_ok());
        assert!(check_contents(
            &class.replace(
                r"\thu@chapter*[]{\contentsname}",
                r"\section*{\contentsname}"
            ),
            r"\documentclass{thuthesis}\tableofcontents"
        )
        .is_err());
        assert!(check_contents(
            &format!("{class}\n\\renewcommand{{\\tableofcontents}}{{Local}}"),
            r"\documentclass{thuthesis}\tableofcontents"
        )
        .is_err());
        for override_ in [
            r"\renewcommand{\tableofcontents}{Local}",
            r"\def\tableofcontents{Local}",
            r"\let\tableofcontents\relax",
            r"\renewcommand{\clearpage}{}",
        ] {
            assert!(
                check_contents(
                    &class,
                    &format!(r"\documentclass{{thuthesis}}{override_}\tableofcontents")
                )
                .is_err(),
                "{override_}"
            );
        }
        assert!(check_contents(
            &class,
            r"\documentclass{thuthesis}\begin{survey}\tableofcontents\end{survey}"
        )
        .is_err());
    }
}
