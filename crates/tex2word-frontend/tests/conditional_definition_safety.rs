use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use tex2word_frontend::parser::parse_document;
use tex2word_ir::{Block, ConversionReport, Document, ToJson, Value};

static NEXT: AtomicUsize = AtomicUsize::new(0);
const WARNING: &str = "conditional-definition-unknown";
const MARKER: &str = "texTwoWordConditionalSource";

struct LocalClass(PathBuf);

impl LocalClass {
    fn new() -> Self {
        let class = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/holdout-v5/projects/thuthesis-example/thuthesis.cls");
        let directory = std::env::temp_dir().join(format!(
            "t2w-conditional-definition-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::copy(class, directory.join("thuthesis.cls")).unwrap();
        Self(directory)
    }

    fn parse(&self, body: &str) -> (Document, ConversionReport) {
        parse_document(
            &format!(
                r"\documentclass[degree=master]{{thuthesis}}
\begin{{document}}Before.{body} After.\end{{document}}"
            ),
            self.0.to_str().unwrap(),
            None,
        )
        .unwrap()
    }
}

impl Drop for LocalClass {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default, Debug)]
struct Facts {
    native_text: String,
    raw_sources: Vec<String>,
    string_values: Vec<String>,
    class_pages: usize,
}

impl Facts {
    fn from_document(document: &Document) -> Self {
        let mut facts = Self::default();
        facts.visit(&document.to_json());
        facts
    }

    fn visit(&mut self, value: &Value) {
        match value.get("@type").and_then(Value::as_str) {
            Some("Text") => self
                .native_text
                .push_str(value.get("value").and_then(Value::as_str).unwrap_or("")),
            Some("RawInline" | "RawPassthrough") => self.raw_sources.push(
                value
                    .get("latex")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            ),
            Some("ClassPage") => self.class_pages += 1,
            _ => {}
        }
        match value {
            Value::Array(values) => values.iter().for_each(|value| self.visit(value)),
            Value::Object(fields) => fields.iter().for_each(|(_, value)| self.visit(value)),
            Value::Str(value) => self.string_values.push(value.clone()),
            _ => {}
        }
    }

    fn compact_native(&self) -> String {
        self.native_text
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect()
    }
}

fn parse(preamble: &str, body: &str) -> (Document, ConversionReport) {
    parse_document(
        &format!(
            r"\documentclass{{article}}
{preamble}\begin{{document}}{body}\end{{document}}"
        ),
        ".",
        None,
    )
    .unwrap()
}

fn assert_preserved(document: &Document, report: &ConversionReport, conditional: &str) {
    let facts = Facts::from_document(document);
    assert_eq!(
        facts
            .raw_sources
            .iter()
            .filter(|source| source.as_str() == conditional)
            .count(),
        1,
        "the complete conditional must survive in one Raw node: {conditional:?}; {facts:?}"
    );
    let native = facts.native_text.replace('_', "");
    for branch in ["TRUEBRANCH", "FALSEBRANCH"] {
        assert!(
            !native.contains(branch),
            "an unproven branch became native text: {branch}; {facts:?}"
        );
    }
    assert!(
        report
            .warnings()
            .iter()
            .any(|entry| entry.construct == WARNING),
        "an unproven definition query needs an explicit diagnostic: {:?}",
        report.entries
    );
    assert!(
        facts
            .string_values
            .iter()
            .all(|value| !value.contains(MARKER)),
        "the private source-binding marker escaped into IR: {facts:?}"
    );
}

#[test]
fn thuthesis_ifdefined_cannot_select_a_false_native_committee() {
    let class = LocalClass::new();
    let conditional = r"\ifdefined\committee
  \begin{committee}[name={TRUE_BRANCH}]TRUE_BRANCH body.\end{committee}
\else
  \begin{committee}[name={FALSE_BRANCH}]FALSE_BRANCH body.\end{committee}
\fi";
    let (document, report) = class.parse(conditional);
    assert_preserved(&document, &report, conditional);
    let facts = Facts::from_document(&document);
    assert_eq!(facts.class_pages, 0, "{facts:?}");
    assert_eq!(facts.compact_native(), "Before.After.", "{facts:?}");
}

#[test]
fn thuthesis_ifcsname_cannot_select_a_false_native_committee() {
    let class = LocalClass::new();
    let conditional = r"\ifcsname committee\endcsname
  \begin{committee}[name={TRUE_BRANCH}]TRUE_BRANCH body.\end{committee}
\else
  \begin{committee}[name={FALSE_BRANCH}]FALSE_BRANCH body.\end{committee}
\fi";
    let (document, report) = class.parse(conditional);
    assert_preserved(&document, &report, conditional);
    let facts = Facts::from_document(&document);
    assert_eq!(facts.class_pages, 0, "{facts:?}");
    assert_eq!(facts.compact_native(), "Before.After.", "{facts:?}");
}

#[test]
fn external_definition_queries_keep_primitive_and_brace_forms() {
    for conditional in [
        r"\ifdefined\newcommand TRUE_BRANCH\else FALSE_BRANCH\fi",
        r"\ifdefined\NeverDefinedHere TRUE_BRANCH\else FALSE_BRANCH\fi",
        r"\ifcsname section\endcsname TRUE_BRANCH\else FALSE_BRANCH\fi",
        r"\ifcsname NeverDefinedHere\endcsname TRUE_BRANCH\else FALSE_BRANCH\fi",
        r"\ifdef{\ExternalDefinition}{TRUE_BRANCH}{FALSE_BRANCH}",
        r"\ifundef{\ExternalDefinition}{TRUE_BRANCH}{FALSE_BRANCH}",
        r"\ifdefmacro{\ExternalDefinition}{TRUE_BRANCH}{FALSE_BRANCH}",
        r"\ifcsdef{ExternalDefinition}{TRUE_BRANCH}{FALSE_BRANCH}",
        r"\ifcsundef{ExternalDefinition}{TRUE_BRANCH}{FALSE_BRANCH}",
        r"\@ifundefined{ExternalDefinition}{TRUE_BRANCH}{FALSE_BRANCH}",
    ] {
        let (document, report) = parse(
            r"\usepackage{etoolbox}\makeatletter",
            &format!("Before.{conditional} After."),
        );
        assert_preserved(&document, &report, conditional);
        assert_eq!(
            Facts::from_document(&document).compact_native(),
            "Before.After."
        );
    }
}

#[test]
fn local_definitions_let_and_redefinitions_do_not_prove_external_queries() {
    let conditional = r"\ifdefined\ExternalDefinition TRUE_BRANCH\else FALSE_BRANCH\fi";
    for preamble in [
        r"\def\ExternalDefinition{local}",
        r"\newcommand{\ExternalDefinition}{local}",
        r"\newcommand{\ExternalDefinition}{local}\renewcommand{\ExternalDefinition}{changed}",
        r"\let\ExternalDefinition\relax",
        r"\let\ExternalDefinition\NeverDefinedHere",
        r"\def\OtherDefinition{local}\let\ExternalDefinition\OtherDefinition",
    ] {
        let (document, report) = parse(preamble, conditional);
        assert_preserved(&document, &report, conditional);
    }
}

#[test]
fn queries_generated_only_after_macro_expansion_are_preserved_whole() {
    let conditional = r"\ifdefined\ExternalDefinition TRUE_BRANCH\else FALSE_BRANCH\fi";
    let (document, report) = parse(
        r"\newcommand{\StartDefinitionQuery}{\ifdefined}",
        r"Before.\StartDefinitionQuery\ExternalDefinition TRUE_BRANCH\else FALSE_BRANCH\fi After.",
    );
    assert_preserved(&document, &report, conditional);
    assert_eq!(
        Facts::from_document(&document).compact_native(),
        "Before.After."
    );
}

#[test]
fn conditionals_in_headings_and_format_containers_remain_at_their_call_sites() {
    let heading_query =
        r"\ifdefined\ExternalDefinition TRUE_BRANCH heading\else FALSE_BRANCH heading\fi";
    let bold_query =
        r"\ifcsname ExternalDefinition\endcsname TRUE_BRANCH bold\else FALSE_BRANCH bold\fi";
    let (document, report) = parse(
        "",
        &format!(
            r"\section{{Before {heading_query} After}}\label{{sec:protected}}\label{{sec:alias}}
\textbf{{BoldBefore {bold_query} BoldAfter}}"
        ),
    );
    assert_preserved(&document, &report, heading_query);
    assert_preserved(&document, &report, bold_query);
    let facts = Facts::from_document(&document);
    assert_eq!(
        facts.compact_native(),
        "BeforeAfterBoldBeforeBoldAfter",
        "{facts:?}"
    );
    let heading = document
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Heading(heading) => Some(heading),
            _ => None,
        })
        .unwrap();
    assert_eq!(heading.label.as_deref(), Some("sec:protected"));
    assert_eq!(
        document.label_aliases.get("sec:alias").map(String::as_str),
        Some("sec:protected")
    );
}

#[test]
fn top_level_preamble_queries_survive_before_and_after_class_loading() {
    let conditional =
        r"\ifdefined\ExternalDefinition\title{TRUE_BRANCH}\else\title{FALSE_BRANCH}\fi";
    for preamble in [
        format!(r"{conditional}\documentclass{{article}}"),
        format!(r"\documentclass{{article}}{conditional}"),
    ] {
        let (document, report) = parse_document(
            &format!(r"{preamble}\begin{{document}}Before.After.\end{{document}}"),
            ".",
            None,
        )
        .unwrap();
        assert_preserved(&document, &report, conditional);
        assert_eq!(
            Facts::from_document(&document).compact_native(),
            "Before.After."
        );
    }
}

#[test]
fn an_unknown_arm_cannot_assign_the_state_of_a_later_switch() {
    let definition_query =
        r"\ifdefined\ExternalDefinition\selectedtrue TRUE_BRANCH\else\selectedtrue FALSE_BRANCH\fi";
    let switch_query = r"\ifselected TRUE_BRANCH selected\else FALSE_BRANCH selected\fi";
    let (document, report) = parse(
        r"\newif\ifselected\selectedfalse",
        &format!("Before.{definition_query}{switch_query} After."),
    );
    assert_preserved(&document, &report, definition_query);
    assert_preserved(&document, &report, switch_query);
    assert_eq!(
        Facts::from_document(&document).compact_native(),
        "Before.After."
    );
}

#[test]
fn nested_conditions_and_balanced_groups_remain_one_complete_raw_source() {
    let conditional = r"\ifdefined\ExternalDefinition
\textbf{TRUE_BRANCH {nested group}}\iftrue nested selected\else nested dropped\fi
\else
\ifcsname AnotherDefinition\endcsname FALSE_BRANCH {one}\else FALSE_BRANCH {two}\fi
\fi";
    let (document, report) = parse("", &format!("Before.{conditional} After."));
    assert_preserved(&document, &report, conditional);
    let facts = Facts::from_document(&document);
    assert_eq!(
        facts.raw_sources.len(),
        1,
        "nested arms must not escape separately: {facts:?}"
    );
    assert_eq!(facts.compact_native(), "Before.After.");
}

#[test]
fn literal_queries_are_not_executed_or_diagnosed_as_unknown_definitions() {
    let literal = r"\ifdefined\ExternalDefinition TRUE_BRANCH\else FALSE_BRANCH\fi";
    for body in [
        format!(r"Before.\verb|{literal}|After."),
        format!("Before.\\begin{{verbatim}}\n{literal}\n\\end{{verbatim}}After."),
        format!("Before.\\begin{{lstlisting}}\n{literal}\n\\end{{lstlisting}}After."),
    ] {
        let (document, report) = parse("", &body);
        let facts = Facts::from_document(&document);
        assert!(
            !report
                .warnings()
                .iter()
                .any(|entry| entry.construct == WARNING),
            "literal source became an active conditional: {:?}",
            report.entries
        );
        assert!(
            facts
                .string_values
                .iter()
                .any(|value| value.trim() == literal),
            "literal content changed: {facts:?}"
        );
        assert!(
            facts.compact_native().contains("Before.") && facts.compact_native().contains("After."),
            "literal content swallowed adjacent prose: {facts:?}"
        );
        assert!(
            facts
                .string_values
                .iter()
                .all(|value| !value.contains(MARKER)),
            "{facts:?}"
        );
    }
}

#[test]
fn proven_true_false_and_switch_conditions_keep_native_selected_output() {
    let (document, report) = parse(
        r"\newif\ifselected\selectedtrue",
        r"Before.\iftrue ChosenTrue.\else DroppedTrue.\fi
\iffalse DroppedFalse.\else ChosenFalse.\fi
\ifselected ChosenSwitch.\else DroppedSwitch.\fi After.",
    );
    let facts = Facts::from_document(&document);
    assert_eq!(
        facts.compact_native(),
        "Before.ChosenTrue.ChosenFalse.ChosenSwitch.After."
    );
    assert!(
        facts.raw_sources.is_empty(),
        "proven conditions lost native conversion: {facts:?}"
    );
    assert!(
        !report
            .warnings()
            .iter()
            .any(|entry| entry.construct == WARNING),
        "{:?}",
        report.entries
    );
}

#[test]
fn an_unselected_proven_branch_does_not_emit_unknown_definition_sources() {
    let (document, report) = parse(
        "",
        r"Before.\iffalse\ifdefined\ExternalDefinition TRUE_BRANCH\else FALSE_BRANCH\fi\else Chosen.\fi After.",
    );
    let facts = Facts::from_document(&document);
    assert_eq!(facts.compact_native(), "Before.Chosen.After.");
    assert!(
        facts.raw_sources.is_empty(),
        "a discarded arm is not document output: {facts:?}"
    );
    assert!(
        !report
            .warnings()
            .iter()
            .any(|entry| entry.construct == WARNING),
        "{:?}",
        report.entries
    );
}

#[test]
fn a_user_definition_of_the_private_macro_cannot_expand_away_protected_conditions() {
    let conditional = r"\ifdefined\ExternalDefinition TRUE_BRANCH\else FALSE_BRANCH\fi";
    let (document, report) = parse(
        r"\newcommand{\texTwoWordConditionalSource}[1]{SPOOFED_OUTPUT}",
        &format!("Before.{conditional} After."),
    );
    assert_preserved(&document, &report, conditional);
    assert_eq!(
        Facts::from_document(&document).compact_native(),
        "Before.After."
    );
}

#[test]
fn a_forged_private_macro_call_cannot_claim_an_unrelated_source_binding() {
    let forged = r"\texTwoWordConditionalSource{not-a-real-source}";
    let conditional = r"\ifdefined\ExternalDefinition TRUE_BRANCH\else FALSE_BRANCH\fi";
    let (document, report) = parse("", &format!("Before.{forged}{conditional} After."));
    let facts = Facts::from_document(&document);
    assert_eq!(
        facts
            .raw_sources
            .iter()
            .filter(|source| source.as_str() == forged)
            .count(),
        1,
        "an unbound author command must keep its source: {facts:?}"
    );
    assert_eq!(
        facts
            .raw_sources
            .iter()
            .filter(|source| source.as_str() == conditional)
            .count(),
        1,
        "a forged call must not claim a real binding: {facts:?}"
    );
    assert_eq!(facts.compact_native(), "Before.After.");
    assert!(
        report
            .warnings()
            .iter()
            .any(|entry| entry.construct == WARNING),
        "{:?}",
        report.entries
    );
}

#[test]
fn opaque_preamble_settings_cannot_silently_choose_the_default_differential_style() {
    // Same definition as thuthesis_differential.rs: the switch is read at use time.
    const DIF: &str = r"\newcommand\dif{%
  \mathop{}\!%
  \ifthu@math@style@TeX
    d%
  \else
    \mathrm{d}%
  \fi
}";
    let conditional =
        r"\ifdefined\ExternalDefinition\thusetup{math-style=TeX}\else\thusetup{math-style=GB}\fi";
    let (document, report) = parse_document(
        &format!(
            r"\documentclass{{thuthesis}}\makeatletter{DIF}\makeatother
{conditional}\begin{{document}}$\dif y / \dif x$\end{{document}}"
        ),
        ".",
        None,
    )
    .unwrap();
    assert!(
        report.warnings().iter().any(|entry| {
            entry.construct == "thuthesis-math-style" && entry.message.contains("cannot prove")
        }),
        "the unknown preamble branch may change use-time math state: {:?}",
        report.entries
    );
    let mut expressions = Vec::new();
    tex2word_ir::walk::for_each_node(&document.blocks, |node| {
        if let tex2word_ir::walk::NodeRef::Inline(tex2word_ir::Inline::Math(math)) = node {
            expressions.push(math.latex.clone());
        }
    });
    assert_eq!(expressions.len(), 1, "{document:?}");
    assert!(
        expressions[0].contains(r"\ifthu@math@style@TeX"),
        "unproven state must remain in math rather than becoming default GB: {expressions:?}"
    );
    assert_preserved(&document, &report, conditional);
}

#[test]
fn inline_and_display_math_restore_complete_conditions_before_the_math_cascade() {
    let conditional = r"\ifdefined\ExternalDefinition x\else y\fi";
    let (document, report) = parse("", &format!(r"$a+{conditional}+b$\[{conditional}+c\]"));
    let mut inline = Vec::new();
    let mut display = Vec::new();
    tex2word_ir::walk::for_each_node(&document.blocks, |node| match node {
        tex2word_ir::walk::NodeRef::Inline(tex2word_ir::Inline::Math(math)) => {
            inline.push(math.latex.clone());
        }
        tex2word_ir::walk::NodeRef::Block(Block::MathBlock(math)) => {
            display.push(math.latex.clone());
        }
        _ => {}
    });
    assert_eq!(inline.len(), 1, "{document:?}");
    assert_eq!(display.len(), 1, "{document:?}");
    for latex in inline.iter().chain(display.iter()) {
        assert!(
            latex.contains(conditional),
            "math lost the complete original query: {latex:?}"
        );
        assert!(
            !latex.contains(MARKER),
            "private parser macro escaped into math: {latex:?}"
        );
        assert!(
            !latex.contains('\u{e002}') && !latex.contains('\u{e003}'),
            "private source token escaped into math: {latex:?}"
        );
    }
    let mut cascade = tex2word_math::cascade::MathCascade::default();
    let mut math_report = ConversionReport::default();
    for latex in &inline {
        assert!(
            matches!(cascade.inline(latex, &mut math_report),
            tex2word_math::cascade::MathResult::Raw(source) if source == *latex),
            "an unproven mathematical branch must not become native OMML"
        );
    }
    for latex in &display {
        assert!(
            matches!(cascade.block(latex, true, &mut math_report),
            tex2word_math::cascade::MathResult::Raw(source) if source == *latex),
            "an unproven mathematical branch must not become native OMML"
        );
    }
    assert!(
        report
            .warnings()
            .iter()
            .any(|entry| entry.construct == WARNING),
        "unproven math conditions need a diagnostic: {:?}",
        report.entries
    );
}

#[test]
fn inline_listing_and_url_literals_do_not_create_conditional_source_islands() {
    let literal = r"\ifdefined\ExternalDefinition x\else y\fi";
    for call in [
        format!(r"\lstinline|{literal}|"),
        format!(r"\lstinline{{{literal}}}"),
        format!(r"\mintinline{{tex}}|{literal}|"),
        format!(r"\mintinline{{tex}}{{{literal}}}"),
        format!(r"\url{{{literal}}}"),
        format!(r"\path{{{literal}}}"),
    ] {
        let (document, report) = parse("", &format!("Before.{call}After."));
        let facts = Facts::from_document(&document);
        assert!(
            !report
                .warnings()
                .iter()
                .any(|entry| entry.construct == WARNING),
            "a literal query was interpreted as a conditional: {call:?}; {:?}",
            report.entries
        );
        assert!(
            facts.raw_sources.iter().all(|source| source != literal),
            "literal content became a conditional Raw node: {call:?}; {facts:?}"
        );
        assert!(
            facts
                .string_values
                .iter()
                .any(|value| value.contains(literal)),
            "literal content did not preserve its original query: {call:?}; {facts:?}"
        );
        assert!(
            facts.string_values.iter().all(|value| {
                !value.contains(MARKER)
                    && !value.contains('\u{e002}')
                    && !value.contains('\u{e003}')
            }),
            "an internal conditional marker escaped into literal content: {call:?}; {facts:?}"
        );
        assert!(
            facts.compact_native().contains("Before.") && facts.compact_native().contains("After."),
            "literal content swallowed its neighbouring prose: {call:?}; {facts:?}"
        );
    }
}
