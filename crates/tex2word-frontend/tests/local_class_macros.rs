use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use tex2word_frontend::{macros, parser::parse_document};
use tex2word_ir::{crossref::inline_text, Block, Inline};

static NEXT_FIXTURE: AtomicUsize = AtomicUsize::new(0);

// The declarations are copied from the frozen project's thuthesis.cls:4204–4208.
const DOCUMENTATION_MACROS: &str = r"
\DeclareRobustCommand\cs[1]{\texttt{\char`\\#1}}
\DeclareRobustCommand\file{\nolinkurl}
\DeclareRobustCommand\env{\textsf}
\DeclareRobustCommand\pkg{\textsf}
\DeclareRobustCommand\cls{\textsf}
";

struct LocalClass(PathBuf);

impl LocalClass {
    fn new(definitions: &str) -> Self {
        let directory = std::env::temp_dir().join(format!(
            "tex2word-local-class-macros-{}-{}",
            std::process::id(),
            NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("localdocs.cls"), definitions).unwrap();
        Self(directory)
    }

    fn source(&self, body: &str) -> String {
        format!(r"\documentclass{{localdocs}}\begin{{document}}{body}\end{{document}}")
    }

    fn expand(&self, body: &str) -> String {
        macros::expand_macros(&self.source(body), self.0.to_str().unwrap())
    }
}

impl Drop for LocalClass {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn robust_documentation_declarations_already_expand_when_in_source() {
    let source = format!(
        r"{DOCUMENTATION_MACROS}\pkg{{longtable}} \env{{equation*}} \file{{chapter_01.tex}} \cls{{article}} \cs{{increment}}"
    );
    let expanded = macros::expand_macros(&source, ".");
    for expected in [
        r"\textsf{longtable}",
        r"\textsf{equation*}",
        r"\nolinkurl{chapter_01.tex}",
        r"\textsf{article}",
        r"\texttt{\char`\\increment}",
    ] {
        assert!(
            expanded.contains(expected),
            "missing {expected} in {expanded}"
        );
    }
}

#[test]
fn local_class_robust_documentation_aliases_are_loaded() {
    let class = LocalClass::new(DOCUMENTATION_MACROS);
    let expanded = class.expand(
        r"\pkg{longtable} \env{equation*} \file{chapter_01.tex} \cls{article} \cs{increment}",
    );
    for expected in [
        r"\textsf{longtable}",
        r"\textsf{equation*}",
        r"\nolinkurl{chapter_01.tex}",
        r"\textsf{article}",
        r"\texttt{\char`\\increment}",
    ] {
        assert!(
            expanded.contains(expected),
            "missing {expected} in {expanded}"
        );
    }
}

#[test]
fn local_class_alias_arguments_keep_complete_visible_text_and_file_style() {
    let class = LocalClass::new(DOCUMENTATION_MACROS);
    let source = class.source(
        r"Before \pkg{longtable} \env{equation*} \file{chapter_01.tex} \cls{article} after.",
    );
    let (document, report) = parse_document(&source, class.0.to_str().unwrap(), None).unwrap();
    let paragraphs: Vec<_> = document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Paragraph(paragraph) => Some(paragraph),
            _ => None,
        })
        .collect();
    assert_eq!(paragraphs.len(), 1);
    assert_eq!(
        inline_text(&paragraphs[0].inlines),
        "Before longtable equation* chapter_01.tex article after."
    );
    assert!(paragraphs[0].inlines.iter().any(|inline| matches!(inline, Inline::Emphasis(span) if span.kind == "typewriter" && inline_text(&span.inlines) == "chapter_01.tex")));
    assert!(
        report.warnings().iter().all(|entry| ![r"\pkg", r"\env", r"\file", r"\cls"].contains(&entry.construct.as_str())),
        "{report:?}"
    );
}

#[test]
#[ignore = "requires optional holdout-v5 thuthesis-example corpus"]
fn frozen_thuthesis_class_supplies_its_real_documentation_macros() {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    let source = r"\documentclass[degree=master]{thuthesis}\begin{document}\pkg{longtable} \env{equation*} \file{thuthesis.ins} \cs{increment}\end{document}";
    let expanded = macros::expand_macros(source, base.to_str().unwrap());
    for expected in [
        r"\textsf{longtable}",
        r"\textsf{equation*}",
        r"\nolinkurl{thuthesis.ins}",
        r"\texttt{\char`\\increment}",
    ] {
        assert!(
            expanded.contains(expected),
            "missing {expected} in {expanded}"
        );
    }
}

#[test]
#[ignore = "requires optional holdout-v5 thuthesis-example corpus"]
fn frozen_thuthesis_setup_remains_a_semantic_command_for_the_parser() {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    let source = r"\documentclass[degree=master]{thuthesis}\begin{document}\thusetup{keywords={词一,词二}}\end{document}";
    let expanded = macros::expand_macros(source, base.to_str().unwrap());
    assert!(
        expanded.contains(r"\thusetup{keywords={词一,词二}}"),
        "{expanded}"
    );
    assert!(!expanded.contains(r"\kvsetkeys"), "{expanded}");
}

#[test]
fn missing_local_class_does_not_guess_macro_names_or_swallow_arguments() {
    let class = LocalClass::new(DOCUMENTATION_MACROS);
    let source =
        r"\documentclass{missingclass}\begin{document}Before \pkg{payload} after.\end{document}";
    let expanded = macros::expand_macros(source, class.0.to_str().unwrap());
    assert!(expanded.contains(r"\pkg{payload}"), "{expanded}");
    assert!(!expanded.contains(r"\textsf{payload}"), "{expanded}");
}

#[test]
fn unexecuted_class_hooks_and_unknown_conditionals_cannot_define_body_macros() {
    let class = LocalClass::new(
        r"\AtBeginDocument{\DeclareRobustCommand\hooked[1]{HOOK:#1}}
\ifundefinedswitch\DeclareRobustCommand\conditional[1]{FIRST:#1}\else\DeclareRobustCommand\conditional[1]{SECOND:#1}\fi",
    );
    let expanded = class.expand(r"\hooked{payload} \conditional{payload}");
    assert!(expanded.contains(r"\hooked{payload}"), "{expanded}");
    assert!(expanded.contains(r"\conditional{payload}"), "{expanded}");
    assert!(
        !expanded.contains("HOOK:")
            && !expanded.contains("FIRST:")
            && !expanded.contains("SECOND:"),
        "{expanded}"
    );
}

#[test]
fn definitions_inside_groups_and_definition_bodies_are_not_global_class_macros() {
    let class = LocalClass::new(
        r"{\DeclareRobustCommand\grouped[1]{GROUP:#1}}
\begingroup\DeclareRobustCommand\scoped[1]{SCOPE:#1}\endgroup
\newcommand{\install}{\DeclareRobustCommand\nested[1]{NESTED:##1}}
\DeclareRobustCommand\visible[1]{\texttt{#1}}",
    );
    let expanded =
        class.expand(r"\grouped{payload} \scoped{payload} \nested{payload} \visible{visible}");
    for command in [
        r"\grouped{payload}",
        r"\scoped{payload}",
        r"\nested{payload}",
    ] {
        assert!(expanded.contains(command), "{expanded}");
    }
    assert!(expanded.contains(r"\texttt{visible}"), "{expanded}");
}

#[test]
fn unknown_conditional_redefinitions_do_not_establish_a_known_class_definition() {
    let class = LocalClass::new(
        r"\DeclareRobustCommand\documentation[1]{FIRST:#1}
\ifunknownswitch\renewcommand\documentation[1]{SECOND:#1}\fi",
    );
    let expanded = class.expand(r"\documentation{payload}");
    assert!(expanded.contains(r"\documentation{payload}"), "{expanded}");
    assert!(
        !expanded.contains("FIRST:") && !expanded.contains("SECOND:"),
        "{expanded}"
    );
}

#[test]
fn ifx_comparison_tokens_cannot_close_an_unknown_conditional_early() {
    let class = LocalClass::new(
        r"\ifx\fi\unknown
\DeclareRobustCommand\hidden[1]{HIDDEN:#1}\fi
\DeclareRobustCommand\visible[1]{\texttt{#1}}",
    );
    let expanded = class.expand(r"\hidden{payload} \visible{visible}");
    assert!(expanded.contains(r"\hidden{payload}"), "{expanded}");
    assert!(expanded.contains(r"\texttt{visible}"), "{expanded}");
}

#[test]
fn documented_documentclass_in_a_macro_body_does_not_select_a_local_class() {
    let class = LocalClass::new(DOCUMENTATION_MACROS);
    let source = r"\newcommand{\example}{\documentclass{localdocs}}\documentclass{missingclass}\begin{document}\pkg{payload}\end{document}";
    let expanded = macros::expand_macros(source, class.0.to_str().unwrap());
    assert!(expanded.contains(r"\pkg{payload}"), "{expanded}");
}

#[test]
fn documented_documentclass_in_an_optional_argument_does_not_select_a_local_class() {
    let class = LocalClass::new(DOCUMENTATION_MACROS);
    let source = r"\documentation[\documentclass{localdocs}]\documentclass{missingclass}\begin{document}\pkg{payload}\end{document}";
    let expanded = macros::expand_macros(source, class.0.to_str().unwrap());
    assert!(expanded.contains(r"\pkg{payload}"), "{expanded}");
}

#[test]
fn declarations_inside_optional_arguments_cannot_define_or_override_class_macros() {
    let class = LocalClass::new(
        r"\DeclareRobustCommand\changed[1]{FIRST:#1}
\hook[\DeclareRobustCommand\hidden[1]{HIDDEN:#1}\renewcommand\changed[1]{SECOND:#1}]
\DeclareRobustCommand\visible[1]{\texttt{#1}}",
    );
    let expanded = class.expand(r"\hidden{payload} \changed{payload} \visible{visible}");
    assert!(expanded.contains(r"\hidden{payload}"), "{expanded}");
    assert!(expanded.contains(r"\changed{payload}"), "{expanded}");
    assert!(expanded.contains(r"\texttt{visible}"), "{expanded}");
}

#[test]
fn class_macros_do_not_override_later_package_or_document_definitions() {
    let class = LocalClass::new(r"\DeclareRobustCommand\documentation[1]{CLASS:#1}");
    std::fs::write(
        class.0.join("docs.sty"),
        r"\newcommand\documentation[1]{PACKAGE:#1}",
    )
    .unwrap();
    let source = r"\documentclass{localdocs}\usepackage{docs}\begin{document}\documentation{payload}\end{document}";
    let expanded = macros::expand_macros(source, class.0.to_str().unwrap());
    assert!(expanded.contains("PACKAGE:payload"), "{expanded}");
    let expanded = class.expand(r"\renewcommand\documentation[1]{BODY:#1}\documentation{payload}");
    assert!(expanded.contains("BODY:payload"), "{expanded}");
}

#[test]
fn supported_character_primitive_in_a_passive_class_macro_is_native_text() {
    let class = LocalClass::new(DOCUMENTATION_MACROS);
    let source = class.source(r"\cs{increment}");
    let (document, report) = parse_document(&source, class.0.to_str().unwrap(), None).unwrap();
    assert!(report.warnings().is_empty(), "{report:?}");
    let Block::Paragraph(paragraph) = &document.blocks[0] else {
        panic!("expected a native paragraph");
    };
    assert_eq!(inline_text(&paragraph.inlines), r"\increment");
}

#[test]
fn native_headings_and_unsafe_class_programs_are_not_imported() {
    let class = LocalClass::new(
        r"\DeclareRobustCommand\section[1]{REPLACED:#1}
\DeclareRobustCommand\unsafe[1]{\ifnum1=1 HIDDEN:#1\else OTHER:#1\fi}
\DeclareRobustCommand\visible[1]{\texttt{#1}}",
    );
    let expanded = class.expand(r"\section{Heading} \unsafe{payload} \visible{visible}");
    assert!(expanded.contains(r"\section{Heading}"), "{expanded}");
    assert!(expanded.contains(r"\unsafe{payload}"), "{expanded}");
    assert!(expanded.contains(r"\texttt{visible}"), "{expanded}");
    assert!(
        !expanded.contains("REPLACED:") && !expanded.contains("HIDDEN:"),
        "{expanded}"
    );
}

#[test]
fn malformed_class_scope_cannot_supply_a_partial_macro_table() {
    for suffix in [
        "{unclosed",
        "[unclosed",
        r"\ifunknownswitch",
        r"\begingroup",
    ] {
        let class = LocalClass::new(&format!(
            r"\DeclareRobustCommand\documentation[1]{{PARTIAL:#1}}{suffix}"
        ));
        let expanded = class.expand(r"\documentation{payload}");
        assert!(expanded.contains(r"\documentation{payload}"), "{expanded}");
        assert!(!expanded.contains("PARTIAL:"), "{expanded}");
    }
}

#[test]
fn executed_class_installer_cannot_leave_the_old_definition_looking_final() {
    let class = LocalClass::new(
        r"\DeclareRobustCommand\documentation[1]{FIRST:#1}
\newcommand\install{\renewcommand\documentation[1]{SECOND:##1}}
\install",
    );
    let expanded = class.expand(r"\documentation{payload}");
    assert!(expanded.contains(r"\documentation{payload}"), "{expanded}");
}

#[test]
fn named_definition_cannot_leave_the_old_definition_looking_final() {
    let class = LocalClass::new(
        r"\DeclareRobustCommand\documentation[1]{FIRST:#1}
\@namedef{documentation}#1{SECOND:#1}",
    );
    let expanded = class.expand(r"\documentation{payload}");
    assert!(expanded.contains(r"\documentation{payload}"), "{expanded}");
}

#[test]
fn catcode_changed_during_definition_cannot_be_treated_as_standard_tex_tokens() {
    let class = LocalClass::new(
        r"\catcode35=12
\DeclareRobustCommand\documentation[1]{#1}
\catcode35=6",
    );
    let expanded = class.expand(r"\documentation{payload}");
    assert!(expanded.contains(r"\documentation{payload}"), "{expanded}");
}
