use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use tex2word_frontend::parser::parse_document;
use tex2word_ir::{ConversionReport, Document, ToJson, Value};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct LocalClass(PathBuf);

impl LocalClass {
    fn new() -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let class = root.join("../../corpus/holdout-v5/projects/thuthesis-example/thuthesis.cls");
        let dir = std::env::temp_dir().join(format!(
            "t2w-thuthesis-pages-{}-{}",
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

    fn replace(&self, old: &str, new: &str) {
        let path = self.0.join("thuthesis.cls");
        let source = std::fs::read_to_string(&path).unwrap();
        assert!(source.contains(old), "class fixture target missing: {old}");
        std::fs::write(path, source.replacen(old, new, 1)).unwrap();
    }
}

impl Drop for LocalClass {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn pages(document: &Document) -> Vec<Value> {
    document
        .blocks
        .iter()
        .map(ToJson::to_json)
        .filter(|block| block.get("@type").and_then(Value::as_str) == Some("ClassPage"))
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

fn compact(value: &Value) -> String {
    text(value).chars().filter(|c| !c.is_whitespace()).collect()
}

fn assert_unproven(class: &LocalClass, options: &str, preamble: &str, call: &str) {
    let (document, report) = class.parse(options, preamble, &format!("before.{call} after."));
    assert!(
        pages(&document).is_empty(),
        "must not invent an unaudited class page for {call}: {document:?}"
    );
    let dump = format!("{document:?}");
    assert!(
        dump.contains("Raw") && dump.contains("after."),
        "must preserve source and following prose: {dump}"
    );
    assert!(
        report.warnings().iter().any(|warning| {
            warning.construct.contains("copyrightpage")
                || warning.construct.contains("statement")
                || warning.construct == "thuthesis-class-page"
        }),
        "missing explicit class-page diagnostic: {:?}",
        report.entries
    );
}

#[test]
fn audited_master_pages_contain_actual_class_text_and_empty_signatures() {
    let class = LocalClass::new();
    let (document, report) = class.parse(
        "degree=master",
        r"\thusetup{author={不应自动签署}, supervisor={不应自动签署导师}, date={2099-12-31}}",
        r"\copyrightpage\statement[page-style=empty]",
    );
    let pages = pages(&document);
    assert_eq!(
        pages.len(),
        2,
        "both authored pages must survive: {document:?}; {:?}",
        report.entries
    );
    assert_eq!(
        pages[0].get("source_command").and_then(Value::as_str),
        Some("copyrightpage")
    );
    assert_eq!(
        pages[0].get("profile").and_then(Value::as_str),
        Some("thuthesis-graduate-copyright-v1")
    );
    assert_eq!(
        pages[1].get("source_command").and_then(Value::as_str),
        Some("statement")
    );
    assert_eq!(
        pages[1].get("profile").and_then(Value::as_str),
        Some("thuthesis-graduate-statement-v1")
    );
    let copyright = compact(&pages[0]);
    for expected in [
        "关于学位论文使用授权的说明",
        "本人完全了解清华大学有关保留、使用学位论文的规定，即：",
        "（1）已获学位的研究生必须按学校规定提交学位论文",
        "（2）为教学和科研目的",
        "（3）按照上级教育主管部门督导、抽查等要求，报送相应的学位论文。",
        "本人保证遵守上述规定。",
        "作者签名：",
        "导师签名：",
        "日期：",
    ] {
        assert!(
            copyright.contains(expected),
            "missing {expected}: {copyright}"
        );
    }
    let statement = compact(&pages[1]);
    assert!(
        statement.starts_with("声明本人郑重声明：所呈交的学位论文"),
        "{statement}"
    );
    assert!(
        statement.contains("不包含涉及国家秘密的内容"),
        "{statement}"
    );
    assert!(
        statement.contains("其他个人和集体，均已在文中以明确方式标明。"),
        "{statement}"
    );
    assert!(
        statement.contains("签名：") && statement.contains("日期："),
        "{statement}"
    );
    for page in &pages {
        let body = compact(page);
        assert!(
            !body.contains("不应自动签署") && !body.contains("2099"),
            "must leave signature/date empty: {body}"
        );
        assert_eq!(
            page.get("page_break_before").and_then(Value::as_bool),
            Some(true)
        );
        assert!(!format!("{page:?}").contains("RawInline"));
    }
    assert_eq!(
        pages[0].get("page_break_after").and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        pages[1].get("page_break_after").and_then(Value::as_bool),
        Some(false)
    );
    let copyright_blocks = pages[0].get("blocks").and_then(Value::as_array).unwrap();
    assert_eq!(copyright_blocks.len(), 5);
    assert_eq!(
        text(&copyright_blocks[3]).matches('\t').count(),
        5,
        "retain exact signature boundaries"
    );
    assert_eq!(
        text(&copyright_blocks[4]).matches('\t').count(),
        7,
        "retain exact date boundaries"
    );
    let statement_blocks = pages[1].get("blocks").and_then(Value::as_array).unwrap();
    assert_eq!(statement_blocks.len(), 2);
    assert_eq!(text(&statement_blocks[1]).matches('\t').count(), 4);
}

#[test]
fn audited_doctor_copyright_uses_its_own_third_clause() {
    let class = LocalClass::new();
    let (document, _) = class.parse("degree=doctor", "", r"\copyrightpage[]");
    let pages = pages(&document);
    assert_eq!(pages.len(), 1, "{document:?}");
    let body = compact(&pages[0]);
    assert!(body.contains("（3）根据《中华人民共和国学位法》及上级教育主管部门具体要求，向国家图书馆报送相应的学位论文。"), "{body}");
    assert!(!body.contains("督导、抽查"), "{body}");
}

#[test]
fn class_pages_remain_at_the_call_site_and_preserve_following_prose() {
    let class = LocalClass::new();
    let (document, _) = class.parse(
        "degree=master",
        "",
        r"before.\copyrightpage between.\statement after.",
    );
    let blocks: Vec<_> = document.blocks.iter().map(ToJson::to_json).collect();
    assert_eq!(blocks.len(), 5, "{document:?}");
    assert_eq!(compact(&blocks[0]), "before.");
    assert_eq!(
        blocks[1].get("source_command").and_then(Value::as_str),
        Some("copyrightpage")
    );
    assert_eq!(compact(&blocks[2]), "between.");
    assert_eq!(
        blocks[3].get("source_command").and_then(Value::as_str),
        Some("statement")
    );
    assert_eq!(compact(&blocks[4]), "after.");
}

#[test]
fn scan_plain_unknown_and_dynamic_options_keep_raw_source() {
    let class = LocalClass::new();
    for call in [
        r"\copyrightpage[file=scan.pdf]",
        r"\copyrightpage[scan.pdf]",
        r"\copyrightpage[\empty]",
        r"\copyrightpage[ ]",
        r"\statement[page-style=plain]",
        r"\statement[file=scan.pdf]",
        r"\statement[scan.pdf]",
        r"\statement[page-style=\unknown]",
        r"\statement[unknown=empty]",
    ] {
        assert_unproven(&class, "degree=master", "", call);
    }
}

#[test]
fn unsupported_degree_or_secret_state_is_not_replaced_with_graduate_boilerplate() {
    let class = LocalClass::new();
    for degree in ["bachelor", "postdoc", r"\unknown"] {
        assert_unproven(&class, &format!("degree={degree}"), "", r"\statement");
    }
    for setup in [
        r"\thusetup{secret-level=秘密}",
        r"\thusetup{secret-level=\unknown}",
        r"\AtBeginDocument{\thusetup{secret-level=秘密}}",
    ] {
        assert_unproven(&class, "degree=master", setup, r"\statement");
    }
    for setup in [
        r"\begingroup\thusetup{degree=doctor}\endgroup",
        r"\bgroup\thusetup{degree=doctor}\egroup",
    ] {
        assert_unproven(&class, "degree=master", setup, r"\copyrightpage");
    }
}

#[test]
fn changed_local_legal_text_or_additional_class_override_fails_closed() {
    for (old, new) in [
        ("本人保证遵守上述规定。", "本地修改过的授权条款。"),
        (
            r"\newcommand{\thu@signature}",
            r"\renewcommand\thu@statement@text@graduate{替换正文}\newcommand{\thu@signature}",
        ),
    ] {
        let class = LocalClass::new();
        class.replace(old, new);
        assert_unproven(&class, "degree=master", "", r"\copyrightpage\statement");
    }
}

#[test]
fn source_and_local_package_mutations_are_never_treated_as_audited_text() {
    for mutation in [
        r"\renewcommand\copyrightpage{替换}",
        r"\makeatletter\def\thu@statement@text@graduate{替换}\makeatother",
        r"\makeatletter\thu@degree@doctortrue\thu@degree@masterfalse\makeatother",
        r"\makeatletter\def\thu@secret@level{秘密}\makeatother",
        r"\AddToHook{cmd/statement/before}{\thusetup{secret-level=秘密}}",
        r"\expandafter\def\csname thu@statement@text@graduate\endcsname{替换}",
    ] {
        let class = LocalClass::new();
        assert_unproven(
            &class,
            "degree=master",
            mutation,
            r"\copyrightpage\statement",
        );
        std::fs::write(class.0.join("override.sty"), mutation).unwrap();
        assert_unproven(
            &class,
            "degree=master",
            r"\usepackage{override}",
            r"\copyrightpage\statement",
        );
    }
}

#[test]
fn class_test_configuration_inputs_cannot_silently_change_legal_pages() {
    for file in [
        "thuthesis-pdf-test-config.tex",
        "thuthesis-log-test-config.tex",
    ] {
        let class = LocalClass::new();
        std::fs::write(
            class.0.join(file),
            r"\AtBeginDocument{\thusetup{secret-level=秘密}}",
        )
        .unwrap();
        assert_unproven(&class, "degree=master", "", r"\copyrightpage\statement");
    }
}

#[test]
fn indirect_source_inputs_and_inert_class_declarations_cannot_supply_legal_state() {
    let class = LocalClass::new();
    std::fs::write(
        class.0.join("override.tex"),
        r"\thusetup{secret-level=秘密}",
    )
    .unwrap();
    std::fs::write(
        class.0.join("override.sty"),
        r"\thusetup{secret-level=秘密}",
    )
    .unwrap();
    for loader in [
        r"\InputIfFileExists{override.tex}{}{}",
        r"\input\dynamicfile",
        r"\RequirePackageWithOptions{override}",
    ] {
        assert_unproven(&class, "degree=master", loader, r"\statement");
    }
    let (document, report) = parse_document(
        r"\newcommand{\unused}{\documentclass[degree=master]{thuthesis}}
\documentclass[degree=doctor]{thuthesis}\begin{document}\copyrightpage\end{document}",
        class.0.to_str().unwrap(),
        None,
    )
    .unwrap();
    assert!(
        pages(&document).is_empty(),
        "inert class text must not select the master legal branch: {document:?}"
    );
    assert!(report
        .warnings()
        .iter()
        .any(|warning| warning.construct == "thuthesis-class-page"));
}

#[test]
fn late_or_scoped_degree_changes_cannot_retroactively_supply_one_global_degree() {
    let class = LocalClass::new();
    for (body, expected) in [
        (
            r"\copyrightpage\thusetup{degree=doctor}\copyrightpage",
            [false, true],
        ),
        (
            r"{\thusetup{degree=doctor}\copyrightpage}\copyrightpage",
            [true, false],
        ),
    ] {
        let (document, report) = class.parse("degree=master", "", body);
        let pages = pages(&document);
        if pages.len() == 2 {
            let first_doctor = compact(&pages[0]).contains("向国家图书馆报送");
            let second_doctor = compact(&pages[1]).contains("向国家图书馆报送");
            assert_eq!(
                [first_doctor, second_doctor],
                expected,
                "do not collapse or reverse call-time/scoped degree: {document:?}"
            );
        } else {
            assert!(
                pages.is_empty(),
                "partially guessed degree state: {document:?}"
            );
            assert!(
                report
                    .warnings()
                    .iter()
                    .any(|w| w.construct.contains("copyrightpage")
                        || w.construct == "thuthesis-class-page"),
                "{:?}",
                report.entries
            );
        }
    }
}

#[test]
fn literal_redefinition_examples_do_not_disable_audited_pages() {
    let class = LocalClass::new();
    std::fs::write(class.0.join("override.sty"), r"\def\thu@secret@level{秘密}").unwrap();
    let (document, _) = class.parse(
        "degree=master",
        r"\usepackage{fancyvrb}",
        r"\begin{Verbatim}
\renewcommand\copyrightpage{example}
\def\thu@secret@level{秘密}
\usepackage{override}
\end{Verbatim}
\copyrightpage\statement[page-style=empty]",
    );
    assert_eq!(
        pages(&document).len(),
        2,
        "literal examples are not active overrides: {document:?}"
    );
}

#[test]
fn explicit_custom_page_macros_keep_their_own_editable_prose() {
    let class = LocalClass::new();
    let (document, report) = class.parse("degree=master",
        r"\renewcommand\copyrightpage{Custom authorization.}\renewcommand\statement[1][]{Custom declaration.}",
        r"\copyrightpage\statement[page-style=empty] after.");
    assert!(
        pages(&document).is_empty(),
        "custom definitions are not audited default pages: {document:?}"
    );
    let rendered = compact(&document.to_json());
    assert!(
        rendered.contains("Customauthorization.") && rendered.contains("Customdeclaration."),
        "{document:?}"
    );
    assert!(rendered.contains("after.") && !rendered.contains("本人郑重声明"));
    assert!(report
        .warnings()
        .iter()
        .any(|warning| warning.construct == "thuthesis-class-page"));
}

#[test]
fn another_class_does_not_acquire_thuthesis_legal_text() {
    let class = LocalClass::new();
    let (document, _) = parse_document(
        r"\documentclass{article}\begin{document}\copyrightpage\statement after.\end{document}",
        class.0.to_str().unwrap(),
        None,
    )
    .unwrap();
    assert!(pages(&document).is_empty(), "{document:?}");
    assert!(!compact(&document.to_json()).contains("本人郑重声明"));
}

#[test]
fn audited_resume_starts_at_its_source_site_without_changing_statement_after_semantics() {
    let class = LocalClass::new();
    let (document, report) = class.parse(
        "degree=master",
        "",
        r"\statement between.\begin{resume}Resume body.\end{resume}after.",
    );
    let blocks: Vec<_> = document.blocks.iter().map(ToJson::to_json).collect();
    assert_eq!(blocks.len(), 5, "{document:?}");
    assert_eq!(
        blocks[0].get("source_command").and_then(Value::as_str),
        Some("statement")
    );
    assert_eq!(
        blocks[0].get("page_break_after").and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(compact(&blocks[1]), "between.");
    assert_eq!(
        blocks[2].get("@type").and_then(Value::as_str),
        Some("PageBreak")
    );
    assert_eq!(
        blocks[2].get("kind").and_then(Value::as_str),
        Some("newpage")
    );
    assert_eq!(compact(&blocks[3]), "Resumebody.");
    assert_eq!(compact(&blocks[4]), "after.");
    assert!(
        !blocks
            .iter()
            .any(|block| block.get("@type").and_then(Value::as_str) == Some("Heading")),
        "this partial support must not invent a resume heading"
    );
    assert!(
        report
            .warnings()
            .iter()
            .any(|warning| warning.construct == "resume"
                && warning
                    .message
                    .contains("heading and formatting remain unsupported")),
        "{:?}",
        report.entries
    );
}

#[test]
fn redefined_or_hooked_resume_never_acquires_the_audited_entry_break() {
    for mutation in [
        r"\newenvironment{resume}{}{}",
        r"\renewenvironment*{resume}{}{}",
        r"\NewEnviron{resume}{\BODY}",
        r"\RenewEnviron{resume}{\BODY}",
        r"\NewDocumentEnvironment{resume}{}{}{}",
        r"\RenewDocumentEnvironment{resume}{}{}{}",
        r"\DeclareDocumentEnvironment{resume}{}{}{}",
        r"\ProvideDocumentEnvironment{resume}{}{}{}",
        r"\renewcommand\resume{Custom begin.}",
        r"\def\endresume{Custom end.}",
        r"\pretocmd{\resume}{Custom begin.}{}{}",
        r"\AddToHook{env/resume/before}{Custom begin.}",
        r"\AddToHook{cmd/resume/before}{Custom begin.}",
        r"\AtBeginEnvironment{resume}{Custom begin.}",
    ] {
        let class = LocalClass::new();
        let (document, _) = class.parse(
            "degree=master",
            mutation,
            r"before.\begin{resume}Resume body.\end{resume}after.",
        );
        let blocks: Vec<_> = document.blocks.iter().map(ToJson::to_json).collect();
        assert!(
            !blocks
                .iter()
                .any(|block| block.get("@type").and_then(Value::as_str) == Some("PageBreak")),
            "unproven resume must not gain a page break for {mutation}: {document:?}"
        );
        let body = compact(&document.to_json());
        assert!(
            body.contains("Resumebody.") && body.contains("after."),
            "environment body and following prose must survive for {mutation}: {document:?}"
        );
    }
    let class = LocalClass::new();
    std::fs::write(
        class.0.join("override.sty"),
        r"\renewenvironment{resume}{}{}",
    )
    .unwrap();
    let (document, _) = class.parse(
        "degree=master",
        r"\usepackage{override}",
        r"\begin{resume}Resume body.\end{resume}after.",
    );
    assert!(
        !document
            .blocks
            .iter()
            .map(ToJson::to_json)
            .any(|block| block.get("@type").and_then(Value::as_str) == Some("PageBreak")),
        "{document:?}"
    );
    assert!(compact(&document.to_json()).contains("after."));
}

#[test]
fn other_classes_starred_resume_and_other_backmatter_do_not_gain_resume_breaks() {
    let class = LocalClass::new();
    for (selection, body) in [
        (
            r"\documentclass{article}",
            r"\begin{resume}Resume body.\end{resume}after.",
        ),
        (
            r"\documentclass[degree=master]{thuthesis}",
            r"\begin{resume*}Starred body.\end{resume*}after.",
        ),
        (
            r"\documentclass[degree=master]{thuthesis}",
            r"\begin{custombackmatter}Other body.\end{custombackmatter}after.",
        ),
    ] {
        let (document, _) = parse_document(
            &format!(r"{selection}\begin{{document}}{body}\end{{document}}"),
            class.0.to_str().unwrap(),
            None,
        )
        .unwrap();
        assert!(
            !document
                .blocks
                .iter()
                .map(ToJson::to_json)
                .any(|block| block.get("@type").and_then(Value::as_str) == Some("PageBreak")),
            "{document:?}"
        );
        assert!(
            compact(&document.to_json()).contains("after."),
            "{document:?}"
        );
    }
}

#[test]
fn frozen_complete_project_proves_both_real_master_pages() {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    let source = std::fs::read_to_string(base.join("thuthesis-example.tex")).unwrap();
    let (document, report) = parse_document(&source, base.to_str().unwrap(), None).unwrap();
    let pages = pages(&document);
    let commands: Vec<_> = pages
        .iter()
        .map(|page| {
            page.get("source_command")
                .and_then(Value::as_str)
                .expect("every native class page identifies its source command")
        })
        .collect();
    assert_eq!(commands, ["maketitle", "maketitle", "committee", "copyrightpage", "acknowledgements", "statement", "comments", "resolution"],
        "the complete frozen project must retain the exact native class-page sequence, including both native cover pages; warnings: {:?}", report.entries);
    assert_eq!(
        pages[0].get("profile").and_then(Value::as_str),
        Some("thuthesis-graduate-cover-zh-academic-v1")
    );
    assert_eq!(
        pages[1].get("profile").and_then(Value::as_str),
        Some("thuthesis-graduate-cover-en-academic-v1")
    );
    assert_eq!(
        pages[4].get("profile").and_then(Value::as_str),
        Some("thuthesis-graduate-acknowledgements-zh-v1")
    );
    assert_eq!(
        pages[4].get("page_break_before").and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        pages[4].get("page_break_after").and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        pages[6].get("profile").and_then(Value::as_str),
        Some("thuthesis-graduate-comments-zh-v1")
    );
    assert_eq!(
        pages[7].get("profile").and_then(Value::as_str),
        Some("thuthesis-graduate-resolution-zh-v1")
    );
    let pages: Vec<_> = pages
        .into_iter()
        .filter(|page| {
            matches!(
                page.get("source_command").and_then(Value::as_str),
                Some("copyrightpage" | "statement")
            )
        })
        .collect();
    assert_eq!(
        pages.len(),
        2,
        "the complete frozen project must retain both pages; warnings: {:?}",
        report.entries
    );
    assert!(compact(&pages[0])
        .contains("（3）按照上级教育主管部门督导、抽查等要求，报送相应的学位论文。"));
    assert!(!compact(&pages[0]).contains("向国家图书馆报送"));
    assert!(compact(&pages[1]).contains("不包含涉及国家秘密的内容"));
    let blocks: Vec<_> = document.blocks.iter().map(ToJson::to_json).collect();
    let resume = blocks
        .iter()
        .position(|block| {
            block.get("@type").and_then(Value::as_str) == Some("Heading")
                && compact(block) == "个人简历"
        })
        .expect("frozen authored resume heading survives");
    assert!(resume > 0);
    assert_eq!(
        blocks[resume - 1].get("@type").and_then(Value::as_str),
        Some("PageBreak")
    );
    assert_eq!(
        blocks[resume - 1].get("kind").and_then(Value::as_str),
        Some("newpage")
    );
    assert!(report
        .warnings()
        .iter()
        .any(|warning| warning.construct == "resume"));
    assert!(
        !report.warnings().iter().any(|warning| matches!(
            warning.construct.as_str(),
            "copyrightpage" | "statement" | "thuthesis-class-page"
        )),
        "{:?}",
        report.entries
    );
}
