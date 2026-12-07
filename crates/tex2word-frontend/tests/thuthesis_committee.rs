use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use tex2word_frontend::parser::parse_document;
use tex2word_ir::{Block, ClassPage, ConversionReport, Document, Inline, ToJson, Value};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct LocalClass(PathBuf);

impl LocalClass {
    fn new() -> Self {
        let class = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/holdout-v5/projects/thuthesis-example/thuthesis.cls");
        let dir = std::env::temp_dir().join(format!(
            "t2w-thuthesis-committee-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(class, dir.join("thuthesis.cls")).unwrap();
        Self(dir)
    }

    fn parse(&self, options: &str, preamble: &str, body: &str) -> (Document, ConversionReport) {
        parse_document(
            &format!(
                r"\documentclass[{options}]{{thuthesis}}
{preamble}\begin{{document}}{body}\end{{document}}"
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

fn pages(document: &Document) -> Vec<&ClassPage> {
    document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::ClassPage(page) if page.source_command == "committee" => Some(page),
            _ => None,
        })
        .collect()
}

fn text(value: &Value) -> String {
    if value.get("@type").and_then(Value::as_str) == Some("Text") {
        return value
            .get("value")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
    }
    match value {
        Value::Array(values) => values.iter().map(text).collect(),
        Value::Object(fields) => fields.iter().map(|(_, value)| text(value)).collect(),
        _ => String::new(),
    }
}

fn compact(value: &impl ToJson) -> String {
    text(&value.to_json())
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

fn assert_raw(class: &LocalClass, degree: &str, preamble: &str, call: &str) {
    let (document, report) = class.parse(degree, preamble, &format!("before.{call} after."));
    assert!(
        pages(&document).is_empty(),
        "unproven call must stay raw: {document:?}"
    );
    assert!(
        document
            .blocks
            .iter()
            .any(|block| { matches!(block, Block::RawPassthrough(raw) if raw.latex == call) }),
        "the complete original environment and options must survive: {call:?}; {document:?}"
    );
    assert!(
        compact(&document).contains("before.") && compact(&document).contains("after."),
        "must retain neighbouring prose: {document:?}"
    );
    assert!(
        report
            .warnings()
            .iter()
            .any(|warning| warning.construct == "committee"),
        "must diagnose unsupported committee semantics: {:?}",
        report.entries
    );
    assert!(
        !format!("{document:?}").contains("texTwoWordCommitteeSource"),
        "the internal source-binding marker must never escape: {document:?}"
    );
}

#[test]
fn default_empty_and_explicit_names_use_the_audited_class_title() {
    let class = LocalClass::new();
    for option in [
        "",
        "[]",
        "[ ]",
        "[name={学位论文指导小组、公开评阅人和答辩委员会名单}]",
    ] {
        let body = format!(r"\begin{{committee}}{option}名单正文。\end{{committee}}");
        let (document, report) = class.parse("degree=master", "", &body);
        let pages = pages(&document);
        assert_eq!(pages.len(), 1, "{document:?}; {:?}", report.entries);
        let page = pages[0];
        assert_eq!(page.profile, "thuthesis-graduate-committee-v1");
        assert_eq!(
            text(&page.title.to_json()),
            "学位论文指导小组、公开评阅人和答辩委员会名单"
        );
        assert!(page.page_break_before && page.page_break_after);
        assert_eq!(
            compact(page),
            "学位论文指导小组、公开评阅人和答辩委员会名单名单正文。"
        );
        assert!(!compact(&document).contains("[name="));
        assert_eq!(
            report
                .warnings()
                .iter()
                .filter(|warning| warning.construct == "committee-pagination")
                .count(),
            1,
            "must retain the explicit parity/float-queue limitation: {:?}",
            report.entries
        );
    }
}

#[test]
fn static_nested_braces_commas_and_closing_brackets_are_preserved_in_title() {
    let class = LocalClass::new();
    let (document, _) = class.parse(
        "degree=doctor",
        "",
        r"\begin{committee}[name={指导{小组}、公开评阅人,答辩]名单}]正文。\end{committee}",
    );
    let pages = pages(&document);
    assert_eq!(pages.len(), 1, "{document:?}");
    assert_eq!(
        text(&pages[0].title.to_json()),
        "指导小组、公开评阅人,答辩]名单"
    );
}

#[test]
fn explicit_empty_name_does_not_restore_the_default_title() {
    let class = LocalClass::new();
    for option in ["[name=]", "[name={}]", "[name={{}}]"] {
        let (document, _) = class.parse(
            "degree=master",
            "",
            &format!(r"\begin{{committee}}{option}正文。\end{{committee}}"),
        );
        let pages = pages(&document);
        assert_eq!(pages.len(), 1, "{document:?}");
        assert_eq!(text(&pages[0].title.to_json()), "");
        assert!(!compact(&document).contains("学位论文指导小组"));
    }
}

#[test]
fn committee_sections_are_unnumbered_level_two_and_stay_at_the_call_site() {
    let class = LocalClass::new();
    let (document, _) = class.parse("degree=master", "",
        r"before.\begin{committee}[name={名单}]\section{指导小组}甲。\section*{答辩委员会}乙。\end{committee}after.");
    assert_eq!(document.blocks.len(), 3, "{document:?}");
    assert_eq!(compact(&document.blocks[0]), "before.");
    assert_eq!(compact(&document.blocks[2]), "after.");
    let page = pages(&document)[0];
    let headings: Vec<_> = page
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Heading(heading) => Some(heading),
            _ => None,
        })
        .collect();
    assert_eq!(headings.len(), 2, "{page:?}");
    assert!(headings
        .iter()
        .all(|heading| heading.level == 2 && !heading.numbered && !heading.part));
    assert_eq!(compact(page), "名单指导小组甲。答辩委员会乙。");
}

#[test]
fn class_page_slots_clear_unclaimed_and_preserve_explicit_source_labels() {
    let class = LocalClass::new();
    let (document, report) = class.parse(
        "degree=master",
        "",
        r"\section*{Before}\label{sec:before}
\begin{committee}[name={名单}]
\section*{Unlabelled}Unlabelled body.
\section{Explicit}\label{sec:committee}\label{sec:alias}Labelled body.
\end{committee}
\section*{After}\label{sec:after}After body.",
    );
    let pages = pages(&document);
    assert_eq!(pages.len(), 1, "{document:?}; {:?}", report.entries);
    let inner: Vec<_> = pages[0]
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Heading(heading) => Some(heading),
            _ => None,
        })
        .collect();
    assert_eq!(inner.len(), 2, "{document:?}");
    assert_eq!(
        inner[0].label, None,
        "an unclaimed internal slot must not become a bookmark"
    );
    assert_eq!(inner[1].label.as_deref(), Some("sec:committee"));
    assert_eq!(
        document.label_aliases.get("sec:alias").map(String::as_str),
        Some("sec:committee")
    );
    let outer: Vec<_> = document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Heading(heading) => Some(heading.label.as_deref()),
            _ => None,
        })
        .collect();
    assert_eq!(
        outer,
        [Some("sec:before"), Some("sec:after")],
        "neighbouring targets must remain independent"
    );
    assert!(
        !format!("{document:?}").contains("t2w-label:"),
        "no internal label slot may escape"
    );
}

#[test]
fn file_bare_unknown_repeated_and_dynamic_options_retain_the_original_whole_call() {
    let class = LocalClass::new();
    for option in [
        "[file=committee.pdf]",
        "[committee.pdf]",
        "[unknown=value]",
        "[name={甲},name={乙}]",
        "[name={甲},file=committee.pdf]",
        r"[\options]",
        r"[name={\Title}]",
    ] {
        let call = format!(r"\begin{{committee}}{option}Original body.\end{{committee}}");
        assert_raw(
            &class,
            "degree=master",
            r"\newcommand{\options}{name={展开标题}}\newcommand{\Title}{展开标题}",
            &call,
        );
    }
}

#[test]
fn malformed_nested_scoped_and_conditional_environments_keep_source_and_following_text() {
    let class = LocalClass::new();
    for call in [
        r"\begin{committee}[name={未闭合]Original body.\end{committee}",
        r"\begin{committee}Outer.\begin{committee}Inner.\end{committee}End.\end{committee}",
    ] {
        assert_raw(&class, "degree=master", "", call);
    }
    for body in [
        r"{\begin{committee}Scoped.\end{committee}}after.",
        r"\begingroup\begin{committee}Scoped.\end{committee}\endgroup after.",
        r"\ifnum\value{page}>1\begin{committee}Conditional.\end{committee}\fi after.",
    ] {
        let (document, report) = class.parse("degree=master", "", body);
        assert!(pages(&document).is_empty(), "{document:?}");
        assert!(
            format!("{document:?}").contains("\\\\begin{committee}"),
            "{document:?}"
        );
        assert!(compact(&document).contains("after."), "{document:?}");
        assert!(report
            .warnings()
            .iter()
            .any(|warning| warning.construct == "committee"));
    }
}

#[test]
fn evaluated_true_and_false_branches_keep_only_the_selected_committee() {
    let class = LocalClass::new();
    let (document, report) = class.parse("degree=master", "",
        r"\iftrue\begin{committee}[name={保留标题}]Chosen body.\end{committee}\else\begin{committee}[name={删除标题}]Dropped body.\end{committee}\fi after.");
    assert_eq!(
        pages(&document).len(),
        1,
        "{document:?}; {:?}",
        report.entries
    );
    assert_eq!(compact(pages(&document)[0]), "保留标题Chosenbody.");
    assert!(!format!("{document:?}").contains("Dropped body."));
    let (document, _) = class.parse(
        "degree=master",
        "",
        r"\iffalse\begin{committee}[name={删除标题}]Dropped body.\end{committee}\fi after.",
    );
    assert!(pages(&document).is_empty(), "{document:?}");
    assert_eq!(compact(&document), "after.");
}

#[test]
fn unclosed_environment_is_retained_without_swallowing_the_document_end() {
    let class = LocalClass::new();
    let call = r"\begin{committee}[name={名单}]Original body.";
    let (document, report) = class.parse("degree=master", "", call);
    assert!(pages(&document).is_empty(), "{document:?}");
    assert!(
        document.blocks.iter().any(|block| matches!(block,
        Block::RawPassthrough(raw) if raw.latex == call)),
        "{document:?}"
    );
    assert!(report
        .warnings()
        .iter()
        .any(|warning| warning.construct == "committee"));
}

#[test]
fn escaped_begin_and_end_text_are_not_environment_boundaries() {
    let class = LocalClass::new();
    assert_raw(
        &class,
        "degree=master",
        "",
        r"\begin{committee}[file=scan.pdf]First.\\end{committee}Still body.\end{committee}",
    );
    let (document, report) = class.parse("degree=master", "",
        r"\begin{committee}First.\\begin{committee}Middle.\\end{committee}Last.\end{committee}after.");
    assert_eq!(
        pages(&document).len(),
        1,
        "{document:?}; {:?}",
        report.entries
    );
    assert!(compact(pages(&document)[0]).contains("Last."));
    assert!(compact(&document).contains("after."));
}

#[test]
fn missing_changed_or_non_graduate_class_never_gets_a_native_committee() {
    let call = r"\begin{committee}[name={名单}]Original body.\end{committee}";
    let class = LocalClass::new();
    for degree in ["degree=bachelor", "degree=postdoc", r"degree=\unknown", ""] {
        assert_raw(&class, degree, "", call);
    }
    let path = class.0.join("thuthesis.cls");
    let source = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        source.replace("公开评阅人和答辩委员会名单", "本地修改的名单"),
    )
    .unwrap();
    assert_raw(&class, "degree=master", "", call);
    std::fs::remove_file(path).unwrap();
    assert_raw(&class, "degree=master", "", call);
}

#[test]
fn source_and_nested_package_mutations_fail_closed() {
    let class = LocalClass::new();
    let call = r"\begin{committee}[name={名单}]Original body.\end{committee}";
    for mutation in [
        r"\RenewEnviron{committee}{Replacement.}",
        r"\RenewDocumentEnvironment{committee}{O{}}{Replacement.}{}",
        r"\makeatletter\def\endcommittee{Replacement.}\makeatother",
        r"\makeatletter\def\thu@committee@name{Replacement.}\makeatother",
        r"\AddToHook{env/committee/begin}{Replacement.}",
        r"\AddToHook{cmd/committee/before}{Replacement.}",
        r"\AtBeginEnvironment{committee}{Replacement.}",
        r"\renewcommand{\section}[1]{Replacement.}",
        r"\ctexset{section={format=\bfseries}}",
    ] {
        assert_raw(&class, "degree=master", mutation, call);
        std::fs::write(class.0.join("committee-override.sty"), mutation).unwrap();
        std::fs::write(
            class.0.join("committee-loader.sty"),
            r"\RequirePackage{committee-override}",
        )
        .unwrap();
        assert_raw(
            &class,
            "degree=master",
            r"\usepackage{committee-loader}",
            call,
        );
    }
}

#[test]
fn source_and_package_table_command_overrides_are_not_audited_centering() {
    let class = LocalClass::new();
    let call = r"\begin{committee}\newcolumntype{C}[1]{@{}>{\centering\arraybackslash}p{#1}}\begin{tabular}{C{3cm}}Original body.\\\end{tabular}\end{committee}";
    for mutation in [
        r"\renewcommand{\centering}{\raggedright}",
        r"\let\arraybackslash\relax",
        r"\def\tabular{Replacement.}",
        r"\def\endtabular{Replacement.}",
        r"\AtBeginEnvironment{tabular}{Replacement.}",
        r"\AddToHook{cmd/centering/before}{Replacement.}",
    ] {
        assert_raw(&class, "degree=master", mutation, call);
        std::fs::write(class.0.join("committee-table-override.sty"), mutation).unwrap();
        assert_raw(
            &class,
            "degree=master",
            r"\usepackage{committee-table-override}",
            call,
        );
    }
}

#[test]
fn source_and_package_direct_table_geometry_settings_fail_closed() {
    let class = LocalClass::new();
    let call = r"\begin{committee}\newcolumntype{C}[1]{@{}>{\centering\arraybackslash}p{#1}}\begin{tabular}{C{3cm}}Original body.\\\end{tabular}\end{committee}";
    for mutation in [
        r"\renewcommand{\arraystretch}{2}",
        r"\setlength{\tabcolsep}{3pt}",
        r"\tabcolsep=3pt",
        r"\tabcolsep3pt",
        r"\advance\tabcolsep by 1pt",
        r"\setlength{\extrarowheight}{2pt}",
    ] {
        assert_raw(&class, "degree=master", mutation, call);
        std::fs::write(class.0.join("committee-geometry-override.sty"), mutation).unwrap();
        assert_raw(
            &class,
            "degree=master",
            r"\usepackage{committee-geometry-override}",
            call,
        );
    }
}

#[test]
fn late_or_scoped_degree_changes_cannot_be_guessed() {
    let class = LocalClass::new();
    let call = r"\begin{committee}Original body.\end{committee}";
    for preamble in [
        r"\begingroup\thusetup{degree=doctor}\endgroup",
        r"\AtBeginDocument{\thusetup{degree=doctor}}",
    ] {
        assert_raw(&class, "degree=master", preamble, call);
    }
    let (document, _) = class.parse(
        "degree=master",
        "",
        &format!(r"{call}\thusetup{{degree=doctor}}after."),
    );
    assert!(pages(&document).is_empty(), "{document:?}");
    assert!(compact(&document).contains("after."));
}

#[test]
fn literal_examples_and_ordinary_name_text_do_not_become_committee_parameters() {
    let class = LocalClass::new();
    let (document, report) = class.parse(
        "degree=master",
        r"\usepackage{fancyvrb}",
        r"\begin{Verbatim}
\begin{committee}[file=example.pdf]Example.\end{committee}
\renewcommand{\section}[1]{Example.}
\end{Verbatim}
Ordinary [name=正文保留].\begin{committee}Real body.\end{committee}after.",
    );
    assert_eq!(
        pages(&document).len(),
        1,
        "{document:?}; {:?}",
        report.entries
    );
    assert!(compact(&document).contains("Ordinary[name=正文保留]."));
    assert!(compact(&document).contains("after."));
}

#[test]
fn another_class_keeps_its_existing_environment_path() {
    let class = LocalClass::new();
    let (document, _) = parse_document(
        r"\documentclass{article}\begin{document}\begin{committee}[name={Custom}]Body.\end{committee}after.\end{document}",
        class.0.to_str().unwrap(), None,
    ).unwrap();
    assert!(pages(&document).is_empty(), "{document:?}");
    assert!(compact(&document).contains("Body.") && compact(&document).contains("after."));
}

#[test]
fn frozen_real_committee_retains_three_native_tables_widths_spans_and_text_order() {
    let class = LocalClass::new();
    let body = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/holdout-v5/projects/thuthesis-example/data/committee.tex"),
    )
    .unwrap();
    let (document, report) = class.parse("degree=master", "", &format!("before.{body}after."));
    let pages = pages(&document);
    assert_eq!(pages.len(), 1, "{document:?}; {:?}", report.entries);
    let page = pages[0];
    let tables: Vec<_> = page
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Table(table) => Some(table),
            _ => None,
        })
        .collect();
    assert_eq!(tables.len(), 3, "{page:?}");
    for (table, expected) in tables.iter().zip([
        vec![1_080_000.0, 1_080_000.0, 3_240_000.0],
        vec![1_080_000.0, 1_080_000.0, 3_240_000.0],
        vec![990_000.0, 1_072_800.0, 1_666_800.0, 1_666_800.0],
    ]) {
        assert_eq!(table.colwidths.len(), expected.len());
        for (actual, expected) in table.colwidths.iter().zip(expected) {
            assert!((actual.unwrap() - expected).abs() < 0.001, "{table:?}");
        }
        assert!(table.booktabs && table.colspec.iter().all(|alignment| alignment == "center"));
        assert!(table
            .rows
            .iter()
            .all(|row| row.cells.iter().all(|cell| cell.align == "center")));
    }
    assert_eq!(tables[2].rows[2].cells[1].rowspan, 2);
    assert_eq!(tables[2].rows[2].cells[2].rowspan, 2);
    let rendered = compact(page);
    let mut position = 0;
    for expected in [
        "指导小组名单",
        "李XX",
        "王XX",
        "张XX",
        "公开评阅人名单",
        "刘XX",
        "陈XX",
        "杨XX",
        "答辩委员会名单",
        "主席",
        "赵XX",
        "委员",
        "刘XX",
        "杨XX",
        "黄XX",
        "周XX",
        "秘书",
        "吴XX",
    ] {
        position += rendered[position..]
            .find(expected)
            .unwrap_or_else(|| panic!("missing or reordered {expected}: {rendered}"))
            + expected.len();
    }
    assert!(!rendered.contains("[name=") && !format!("{page:?}").contains("RawInline"));
    assert!(page
        .title
        .iter()
        .all(|inline| matches!(inline, Inline::Text(_))));
    assert_eq!(
        report
            .warnings()
            .iter()
            .filter(|warning| warning.construct == "committee")
            .count(),
        0,
        "the audited real body should not fall back: {:?}",
        report.entries
    );
}
