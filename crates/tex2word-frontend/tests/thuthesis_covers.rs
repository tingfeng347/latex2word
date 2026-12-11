use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use tex2word_frontend::parser::parse_document;
use tex2word_ir::{Block, ClassPage, Document, Inline};

static NEXT: AtomicUsize = AtomicUsize::new(0);
struct LocalClass(PathBuf);
impl LocalClass {
    fn new() -> Self {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/holdout-v5/projects/thuthesis-example/thuthesis.cls");
        let target = std::env::temp_dir().join(format!(
            "t2w-cover-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&target).unwrap();
        std::fs::copy(source, target.join("thuthesis.cls")).unwrap();
        Self(target)
    }
    fn parse(
        &self,
        options: &str,
        setup: &str,
        body: &str,
    ) -> (Document, tex2word_ir::ConversionReport) {
        parse_document(&format!(r"\documentclass[{options}]{{thuthesis}}{setup}\begin{{document}}{body}\end{{document}}"), self.0.to_str().unwrap(), None).unwrap()
    }
}
impl Drop for LocalClass {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn covers(document: &Document) -> Vec<&ClassPage> {
    document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::ClassPage(page) if page.source_command == "maketitle" => Some(page),
            _ => None,
        })
        .collect()
}
fn text(inlines: &[Inline]) -> String {
    inlines
        .iter()
        .map(|inline| match inline {
            Inline::Text(node) => node.value.clone(),
            Inline::LineBreak(_) => "\n".into(),
            Inline::Emphasis(node) => text(&node.inlines),
            Inline::FontSize(node) => text(&node.inlines),
            other => format!("{other:?}"),
        })
        .collect()
}
fn page_text(page: &ClassPage) -> String {
    let mut value = text(&page.title);
    for block in &page.blocks {
        if let Block::Paragraph(paragraph) = block {
            value.push_str(&text(&paragraph.inlines));
        }
    }
    value
}
fn setup(title: &str, author: &str) -> String {
    format!(
        r"\thusetup{{output=electronic, title={{{title}}}, title*={{English {title}}}, degree-category={{自选学位}}, degree-category*={{Custom Degree}}, department={{院系甲}}, discipline={{学科乙}}, discipline*={{Discipline B}}, author={{{author}}}, author*={{English {author}}}, supervisor={{导师甲,教授}}, supervisor*={{Professor A}}, date={{2041-02-03}}, include-spine=false}}"
    )
}

#[test]
fn two_covers_at_maketitle_use_current_authored_values_and_native_roles() {
    let class = LocalClass::new();
    for (title, author) in [("CoverAlpha", "AuthorAlpha"), ("CoverOmega", "AuthorOmega")] {
        let (document, report) = class.parse(
            "degree=master",
            &setup(title, author),
            r"Before.\maketitle After.",
        );
        let pages = covers(&document);
        assert_eq!(pages.len(), 2, "{document:?}; {:?}", report.entries);
        assert_eq!(pages[0].profile, "thuthesis-graduate-cover-zh-academic-v1");
        assert_eq!(pages[1].profile, "thuthesis-graduate-cover-en-academic-v1");
        let chinese = page_text(pages[0]);
        let english = page_text(pages[1]);
        for value in [
            title,
            author,
            "自选学位",
            "院系甲",
            "学科乙",
            "导师甲",
            "教授",
            "二〇四一年二月",
        ] {
            assert!(chinese.contains(value), "missing {value}: {chinese}");
        }
        for value in [
            format!("English {title}"),
            format!("English {author}"),
            "Custom Degree".into(),
            "Professor A".into(),
            "February, 2041".into(),
        ] {
            assert!(english.contains(&value), "missing {value}: {english}");
        }
        assert_eq!(
            pages[0].blocks.len(),
            8,
            "canonical roles include empty optional supervisors"
        );
        assert_eq!(pages[1].blocks.len(), 13);
        assert_eq!(document.blocks.len(), 4);
        assert!(matches!(&document.blocks[0], Block::Paragraph(_)));
        assert!(matches!(&document.blocks[3], Block::Paragraph(_)));
        assert!(
            document.meta.title.is_none(),
            "native cover must not also create a generic title before its source call"
        );
        assert!(!format!("{pages:?}").contains("RawInline"));
        assert!(
            report
                .warnings()
                .iter()
                .all(|warning| warning.construct != "thuthesis-cover"),
            "{:?}",
            report.entries
        );
    }
}

#[test]
fn source_order_replaces_preamble_values_and_later_values_do_not_rewrite_a_cover() {
    let class = LocalClass::new();
    let preamble = format!(
        "{}{}",
        setup("First", "OldAuthor"),
        r"\thusetup{title={FinalTitle}, author={FinalAuthor}}"
    );
    let (document, _) = class.parse("degree=master", &preamble, r"\maketitle After.");
    let value = page_text(covers(&document)[0]);
    assert!(value.contains("FinalTitle") && value.contains("FinalAuthor"));
    assert!(!value.contains("OldAuthor"));
    let (document, report) = class.parse(
        "degree=master",
        &setup("Earlier", "Author"),
        r"\maketitle\thusetup{title={FutureTitle}}After.",
    );
    assert!(covers(&document)
        .iter()
        .all(|page| !page_text(page).contains("FutureTitle")));
    if covers(&document).is_empty() {
        assert!(!report.warnings().is_empty());
    }
}

#[test]
fn unsupported_cover_programs_preserve_the_whole_call_and_warn() {
    let class = LocalClass::new();
    for suffix in [
        r"\thusetup{include-spine=true}",
        r"\thusetup{degree-type=professional}",
        r"\thusetup{title={\unresolvedtitle}}",
        r"\begingroup\thusetup{author={local}}\endgroup",
        r"\AtBeginDocument{\thusetup{title={hooked}}}",
        r"\renewcommand\maketitle{changed title program}",
        r"\makeatletter\renewcommand\thu@titlepage{changed title program}\makeatother",
        r"\makeatletter\renewcommand\thu@thesis@name@en{changed degree}\makeatother",
        r"\thusetup{date={2041-02-30}}",
        r"\thusetup{date={+041-02-03}}",
        r"\thusetup{supervisor={甲,乙,必须保留的第三项}}",
        r"\thusetup{title={\甲}}",
        r"\thusetup{title={\textbf}}",
        r"\thusetup{title={\textrm{unproven font}}}",
        r"\thusetup{title={\textsf{unproven font}}}",
        r"\thusetup{title={\texttt{unproven font}}}",
        r"\thusetup{title={\textnormal{unproven font reset}}}",
    ] {
        let (document, report) = class.parse(
            "degree=master",
            &format!("{}{suffix}", setup("Safe", "Author")),
            r"\maketitle After.",
        );
        assert!(covers(&document).is_empty(), "{suffix}: {document:?}");
        assert!(
            format!("{document:?}").contains("Raw"),
            "{suffix}: source call lost"
        );
        assert!(
            report
                .warnings()
                .iter()
                .any(|warning| warning.construct.contains("cover")
                    || warning.construct == "maketitle")
        );
    }
}

#[test]
fn class_identity_and_pure_title_breaks_are_checked_without_using_example_text() {
    let class = LocalClass::new();
    let configured = setup(r"User \LaTeX{}\\Second v\version", "Native Author");
    let (document, _) = class.parse("degree=doctor", &configured, r"\maketitle After.");
    let pages = covers(&document);
    assert_eq!(pages.len(), 2);
    assert_eq!(text(&pages[0].title), "User LATEX\nSecond v7.6.0");
    assert!(page_text(pages[1]).contains("Dissertation submitted to"));
    let path = class.0.join("thuthesis.cls");
    let original = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        original.replace("submitted to", "submitted privately to"),
    )
    .unwrap();
    let (document, report) = class.parse("degree=doctor", &configured, r"\maketitle After.");
    assert!(covers(&document).is_empty());
    assert!(report
        .warnings()
        .iter()
        .any(|warning| warning.construct == "thuthesis-cover"));
}

#[test]
fn print_mode_restores_content_with_an_explicit_parity_diagnostic() {
    let class = LocalClass::new();
    let configured = format!(
        "{}{}",
        setup("PrintTitle", "PrintAuthor"),
        r"\thusetup{output=print}"
    );
    let (document, report) = class.parse("degree=master", &configured, r"\maketitle After.");
    assert_eq!(covers(&document).len(), 2);
    assert!(report
        .warnings()
        .iter()
        .any(|warning| warning.construct == "thuthesis-cover-parity"));
}

#[test]
fn empty_primary_english_supervisor_keeps_the_class_label() {
    let class = LocalClass::new();
    let configured = format!(
        "{}{}",
        setup("Title", "Author"),
        r"\thusetup{supervisor*={}}"
    );
    let (document, _) = class.parse("degree=master", &configured, r"\maketitle");
    let pages = covers(&document);
    assert_eq!(pages.len(), 2);
    assert!(page_text(pages[1]).contains("Thesis Supervisor:"));
}

#[test]
fn literal_cover_token_used_as_a_primitive_operand_is_not_executed() {
    let class = LocalClass::new();
    for body in [
        r"Before.\string\maketitle After.",
        r"Before.\meaning \maketitle After.",
        r"Before.\noexpand\maketitle After.",
        r"Before.\aftergroup\maketitle After.",
    ] {
        let (document, report) = class.parse("degree=master", &setup("Safe", "Author"), body);
        assert!(covers(&document).is_empty(), "{body}: {document:?}");
        assert!(
            format!("{document:?}").contains("Raw"),
            "source call must remain explicit"
        );
        assert!(report
            .warnings()
            .iter()
            .any(|warning| warning.construct == "thuthesis-cover"));
    }
}

fn project_field(source: &str, key: &str) -> String {
    let pattern = tex2word_ir::re::Regex::new(&format!(
        r"(?m)^\s*{}\s*=\s*\{{",
        tex2word_ir::re::escape(key)
    ));
    let found = pattern
        .search(source)
        .unwrap_or_else(|| panic!("missing project metadata {key}"));
    let start = found.end();
    let bytes = source.as_bytes();
    let (mut position, mut depth) = (start, 1usize);
    while depth > 0 {
        assert!(position < bytes.len(), "unbalanced project metadata {key}");
        match bytes[position] {
            b'\\'
                if bytes
                    .get(position + 1)
                    .is_some_and(|byte| !byte.is_ascii_alphabetic()) =>
            {
                position += 2
            }
            b'{' => {
                depth += 1;
                position += 1;
            }
            b'}' => {
                depth -= 1;
                position += 1;
            }
            _ => position += 1,
        }
    }
    source[start..position - 1].to_string()
}

fn no_whitespace(source: &str) -> String {
    source
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect()
}

#[test]
fn real_local_project_preserves_cover_metadata_and_body_headings() {
    let project = std::env::var_os("TEX2WORD_COVER_PROJECT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../corpus/holdout-v5/projects/thuthesis-example")
        });
    let source = std::fs::read_to_string(project.join("thuthesis-example.tex")).unwrap();
    let settings = tex2word_frontend::preprocess::strip_comments(
        &std::fs::read_to_string(project.join("thusetup.tex")).unwrap(),
    );
    let (document, report) = parse_document(&source, project.to_str().unwrap(), None).unwrap();
    let pages = covers(&document);
    assert_eq!(
        pages.len(),
        2,
        "actual project {:?}: {:?}",
        project,
        report.entries
    );
    let class = std::fs::read_to_string(project.join("thuthesis.cls")).unwrap();
    let version = tex2word_ir::re::Regex::new(r"\\def\\version\{([^}]+)\}")
        .search(&class)
        .unwrap()
        .group_str(1)
        .to_string();
    for (index, key) in [(0, "title"), (1, "title*")] {
        let expected = project_field(&settings, key)
            .replace(r"\LaTeX{}", "LATEX")
            .replace(r"\version", &version)
            .replace(r"\\", "\n");
        assert_eq!(
            no_whitespace(&text(&pages[index].title)),
            no_whitespace(&expected),
            "source-derived {key}"
        );
    }
    for (index, fields) in [
        (
            0,
            &[
                "department",
                "discipline",
                "author",
                "supervisor",
                "associate-supervisor",
            ][..],
        ),
        (
            1,
            &[
                "degree-category*",
                "discipline*",
                "author*",
                "supervisor*",
                "associate-supervisor*",
            ][..],
        ),
    ] {
        let actual = no_whitespace(&page_text(pages[index]));
        for key in fields {
            for item in project_field(&settings, key).split(',') {
                assert!(
                    actual.contains(&no_whitespace(item)),
                    "source-derived {key} item {item}"
                );
            }
        }
    }
    let body_headings: Vec<String> = document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Heading(heading) => Some(no_whitespace(&text(&heading.inlines))),
            _ => None,
        })
        .collect();
    for input in tex2word_ir::re::Regex::new(r"\\input\{(data/chap[^}]+)\}").find_iter(&source) {
        let chapter =
            std::fs::read_to_string(project.join(format!("{}.tex", input.group_str(1)))).unwrap();
        let title = tex2word_ir::re::Regex::new(r"\\chapter\{([^}]+)\}")
            .search(&chapter)
            .unwrap()
            .group_str(1)
            .to_string();
        assert!(
            body_headings.contains(&no_whitespace(&title)),
            "source body chapter missing: {title}"
        );
    }
    assert!(
        report
            .warnings()
            .iter()
            .all(|warning| warning.construct != "thuthesis-cover"),
        "{:?}",
        report.entries
    );
}

#[test]
fn read_only_math_style_query_does_not_mutate_the_cover() {
    let class = LocalClass::new();
    let configured = format!(
        "{}{}",
        setup("ReadOnlyTitle", "ReadOnlyAuthor"),
        r"\makeatletter\newcommand\differentialOperator{\mathop{}\!\ifthu@math@style@TeX d\else\mathrm{d}\fi}\makeatother"
    );
    let (document, report) = class.parse("degree=master", &configured, r"\maketitle After.");
    assert_eq!(covers(&document).len(), 2, "{:?}", report.entries);
    for write in [
        r"\newif\ifthu@math@style@TeX",
        r"\let\ifthu@math@style@TeX\iftrue",
        r"\def\ifthu@math@style@TeX{\iftrue}",
        r"\renewcommand{\ifthu@math@style@TeX}{\iftrue}",
    ] {
        let (document, report) = class.parse(
            "degree=master",
            &format!("{}{write}", setup("Safe", "Author")),
            r"\maketitle After.",
        );
        assert!(
            covers(&document).is_empty(),
            "private write accepted: {write}"
        );
        assert!(
            report
                .warnings()
                .iter()
                .any(|warning| warning.construct == "thuthesis-cover"),
            "{write}"
        );
    }
}
