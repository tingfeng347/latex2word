use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use tex2word_frontend::parser::parse_document;
use tex2word_ir::{walk, Block, ClassPage, Document, Inline};

static NEXT: AtomicUsize = AtomicUsize::new(0);
fn project() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example")
}
struct LocalClass(PathBuf);
impl LocalClass {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "t2w-backmatter-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(project().join("thuthesis.cls"), dir.join("thuthesis.cls")).unwrap();
        Self(dir)
    }
    fn parse(&self, options: &str, preamble: &str, body: &str) -> Document {
        parse_document(&format!(r"\documentclass[{options}]{{thuthesis}}{preamble}\begin{{document}}{body}\end{{document}}"), self.0.to_str().unwrap(), None).unwrap().0
    }
}
impl Drop for LocalClass {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn pages(doc: &Document) -> Vec<&ClassPage> {
    doc.blocks
        .iter()
        .filter_map(|block| match block {
            Block::ClassPage(page) if page.is_backmatter() => Some(page),
            _ => None,
        })
        .collect()
}
fn text(doc: &Document) -> String {
    let mut out = String::new();
    walk::for_each_node(&doc.blocks, |node| {
        if let walk::NodeRef::Inline(Inline::Text(t)) = node {
            out.push_str(&t.value);
        }
    });
    out
}
fn assert_raw(class: &LocalClass, options: &str, preamble: &str, call: &str) {
    let doc = class.parse(options, preamble, &format!("Before.{call}After."));
    assert!(
        pages(&doc).is_empty(),
        "unproven source became native: {doc:?}"
    );
    assert!(
        doc.blocks
            .iter()
            .any(|block| matches!(block, Block::RawPassthrough(raw) if raw.latex == call)),
        "whole source must survive: {doc:?}"
    );
    assert!(text(&doc).contains("Before.") && text(&doc).contains("After."));
    assert!(!format!("{doc:?}").contains("texTwoWordBackmatterSource"));
}
#[test]
fn graduate_pages_have_audited_titles_and_independent_boundaries() {
    let class = LocalClass::new();
    for options in ["", "degree=master", "degree=doctor"] {
        let doc = class.parse(options, "", r"Before.\begin{comments}Teacher prose.\end{comments}\begin{resolution}Decision prose.\end{resolution}After.");
        let found = pages(&doc);
        assert_eq!(found.len(), 2, "{doc:?}");
        assert_eq!(found[0].source_command, "comments");
        assert_eq!(found[1].source_command, "resolution");
        assert!(found.iter().all(|page| page.page_break_before
            && page.page_break_after
            && page.signature_start() == page.blocks.len()));
        assert!(text(&doc).contains("指导教师评语Teacher prose.答辩委员会决议书Decision prose."));
    }
}
#[test]
fn static_name_legacy_and_explicit_empty_title_are_not_defaulted() {
    let class = LocalClass::new();
    for (option, expected) in [
        ("", "指导教师评语"),
        ("[]", "指导教师评语"),
        ("[指导小组评语]", "指导小组评语"),
        ("[name={指导{小组},评语}]", "指导小组,评语"),
        ("[name={}]", ""),
    ] {
        let doc = class.parse(
            "degree=master",
            "",
            &format!(r"\begin{{comments}}{option}Body.\end{{comments}}"),
        );
        let found = pages(&doc);
        assert_eq!(found.len(), 1, "{doc:?}");
        assert_eq!(
            found[0]
                .title
                .iter()
                .filter_map(|inline| match inline {
                    Inline::Text(t) => Some(t.value.as_str()),
                    _ => None,
                })
                .collect::<String>(),
            expected
        );
    }
}
#[test]
fn resolution_does_not_consume_a_nonexistent_optional_parameter() {
    let doc = LocalClass::new().parse(
        "degree=master",
        "",
        r"\begin{resolution}[Authored prose]Body.\end{resolution}",
    );
    assert_eq!(pages(&doc).len(), 1, "{doc:?}");
    assert!(text(&doc).contains("[Authored prose]Body."));
}
#[test]
fn non_graduate_branch_never_executes_or_leaks_body() {
    let class = LocalClass::new();
    for options in ["degree=bachelor", "degree=postdoc"] {
        let doc = class.parse(options, "", r"Before.\begin{comments}[name={\unknown}]Hidden.\undefined\end{comments}\begin{resolution}Hidden too.\end{resolution}After.");
        assert!(pages(&doc).is_empty());
        assert_eq!(text(&doc), "Before.After.", "{doc:?}");
        assert!(!format!("{doc:?}").contains("Hidden"));
    }
}
#[test]
fn state_is_proven_in_order_and_english_or_late_changes_keep_source() {
    let class = LocalClass::new();
    let call = r"\begin{comments}Body.\end{comments}";
    let doc = class.parse(
        "degree=master,language=english",
        r"\thusetup{language=chinese}",
        call,
    );
    assert_eq!(pages(&doc).len(), 1, "{doc:?}");
    let doc = class.parse("degree=bachelor", r"\thusetup{degree=doctor}", call);
    assert_eq!(
        pages(&doc).len(),
        1,
        "preamble degree order selects the graduate title: {doc:?}"
    );
    assert_raw(
        &class,
        "degree=master",
        r"\thusetup{main-language=english}",
        call,
    );
    assert_raw(
        &class,
        "degree=master",
        r"\thusetup{main-language=chinese,language=english}",
        call,
    );
    assert_raw(&class, "degree=master", r"{\thusetup{degree=doctor}}", call);
    let doc = class.parse(
        "degree=master",
        "",
        &format!(r"\thusetup{{language=chinese}}{call}"),
    );
    assert!(pages(&doc).is_empty());
    assert!(doc
        .blocks
        .iter()
        .any(|block| matches!(block, Block::RawPassthrough(raw) if raw.latex == call)));
}

#[test]
fn global_paragraph_setup_prevents_a_fixed_backmatter_profile() {
    let class = LocalClass::new();
    let call = r"\begin{comments}Body.\end{comments}";
    for setup in [
        r"\setlength{\parindent}{0pt}",
        r"\setlength{\parskip}{20pt}",
        r"\renewcommand{\baselinestretch}{2}",
        r"\linespread{2}",
        r"\parindent=0pt",
        r"\baselineskip=40pt",
    ] {
        assert_raw(&class, "degree=master", setup, call);
        std::fs::write(class.0.join("global-prose.sty"), setup).unwrap();
        assert_raw(&class, "degree=master", r"\usepackage{global-prose}", call);
    }
}
#[test]
fn unproven_options_structures_and_class_overrides_keep_whole_source() {
    let class = LocalClass::new();
    for option in [
        "[unknown=x]",
        "[name={A},name={B}]",
        r"[name={\Title}]",
        "[name={unbalanced]",
    ] {
        assert_raw(
            &class,
            "degree=master",
            r"\newcommand{\Title}{Expanded}",
            &format!(r"\begin{{comments}}{option}Body.\end{{comments}}"),
        );
    }
    for body in [
        r"\begin{itemize}\item Body.\end{itemize}",
        r"\section{Body}Text.",
        r"Body.$x$",
        r"\unknown Body.",
        r"\fontsize{15bp}{20bp}\selectfont Body.",
    ] {
        assert_raw(
            &class,
            "degree=master",
            "",
            &format!(r"\begin{{resolution}}{body}\end{{resolution}}"),
        );
    }
    for preamble in [
        r"\renewenvironment{comments}{Changed}{}",
        r"\renewcommand{\chapter}[1]{}",
        r"\renewcommand{\bibliographyunit}[1]{}",
        r"\AtBeginEnvironment{resolution}{Changed}",
        r"\ctexset{chapter/aftername=X}",
    ] {
        assert_raw(
            &class,
            "degree=master",
            preamble,
            r"\begin{comments}Body.\end{comments}",
        );
    }
    std::fs::write(
        class.0.join("override.sty"),
        r"\renewcommand{\endresolution}{Changed}",
    )
    .unwrap();
    assert_raw(
        &class,
        "degree=master",
        r"\usepackage{override}",
        r"\begin{resolution}Body.\end{resolution}",
    );
}
#[test]
fn malformed_nested_and_scoped_calls_are_preserved() {
    let class = LocalClass::new();
    for call in [
        r"\begin{comments}Body.\end{resolution}",
        r"\begin{comments}Outer.\begin{resolution}Inner.\end{resolution}\end{comments}",
    ] {
        assert_raw(&class, "degree=master", "", call);
    }
    let doc = class.parse(
        "degree=master",
        "",
        r"{\begin{comments}Scoped.\end{comments}}After.",
    );
    assert!(pages(&doc).is_empty());
    assert!(format!("{doc:?}").contains("Scoped."));
}
#[test]
fn actual_complete_project_hits_all_three_native_backmatter_branches() {
    let path = project();
    let source = std::fs::read_to_string(path.join("thuthesis-example.tex")).unwrap();
    let (doc, report) = parse_document(&source, path.to_str().unwrap(), None).unwrap();
    let found = pages(&doc);
    assert_eq!(
        found.len(),
        3,
        "actual fixture fell back to raw; {:?}",
        report.entries
    );
    assert_eq!(found[0].source_command, "acknowledgements");
    assert_eq!(found[1].source_command, "comments");
    assert_eq!(found[2].source_command, "resolution");
    assert_eq!(
        found[0].blocks.len(),
        4,
        "the actual authored acknowledgements has four prose paragraphs"
    );
    assert!(found[0].page_break_before && !found[0].page_break_after);
    assert!(found[1..]
        .iter()
        .all(|page| page.page_break_before && page.page_break_after));
    assert!(found.iter().all(|page| !page.blocks.is_empty()
        && page
            .blocks
            .iter()
            .all(|block| matches!(block, Block::Paragraph(_)))));
    assert!(text(&doc).contains("指导教师评语"));
    assert!(text(&doc).contains("答辩委员会决议书"));
    assert!(text(&doc).contains("本课题承蒙国家自然科学基金资助，特此致谢。"));
    assert!(report
        .warnings()
        .iter()
        .any(|warning| warning.construct == "thuthesis-acknowledgements-spacing"));
}

#[test]
fn backmatter_ends_the_appendix_reference_unit_before_graduate_filtering() {
    let class = LocalClass::new();
    std::fs::write(class.0.join("main.bbl"), r"\begin{thebibliography}{2}\bibitem{same}Main.\bibitem{main}Main only.\end{thebibliography}").unwrap();
    std::fs::write(class.0.join("main-appendix-a.bbl"), r"\begin{thebibliography}{2}\bibitem{local}Local.\bibitem{same}Local version.\end{thebibliography}").unwrap();
    for (degree, appendix_label, count) in [("master", "[A.2]", 1), ("bachelor", "[2]", 0)] {
        for command in ["comments", "resolution"] {
            let doc = class.parse(&format!("degree={degree}"), "", &format!(r"\chapter{{Body}}\cite{{same}}\bibliography{{refs}}\appendix\chapter{{Appendix}}\cite{{same}}\printbibliography\begin{{{command}}}Prose.\end{{{command}}}After \cite{{main}}."));
            let mut cites = Vec::new();
            walk::for_each_node(&doc.blocks, |node| {
                if let walk::NodeRef::Inline(Inline::Cite(cite)) = node {
                    cites.push(cite.rendered.clone().unwrap_or_default());
                }
            });
            assert_eq!(
                cites,
                ["[1]", appendix_label, "[2]"],
                "{degree}/{command}: {doc:?}"
            );
            assert_eq!(pages(&doc).len(), count, "{degree}/{command}: {doc:?}");
        }
    }
}

#[test]
fn generated_conditions_fonts_and_unverified_class_fail_closed() {
    let class = LocalClass::new();
    let call = r"\begin{comments}Body.\end{comments}";
    assert_raw(
        &class,
        "degree=master",
        r"\ifnum\value{page}>1\thusetup{main-language=english}\fi",
        call,
    );
    for preamble in [
        r"\setsansfont{Other Font}",
        r"\thusetup{font=libertinus}",
        r"\thusetup{fontset=fandol}",
    ] {
        assert_raw(&class, "degree=master", preamble, call);
    }
    assert_raw(&class, "degree=master,font=termes", "", call);
    std::fs::write(
        class.0.join("font-override.sty"),
        r"\setCJKsansfont{Other Font}",
    )
    .unwrap();
    assert_raw(&class, "degree=master", r"\usepackage{font-override}", call);
    let doc = class.parse(
        "degree=master",
        &format!(r"\newcommand{{\AuthoredPage}}{{{call}}}"),
        r"Before.\AuthoredPage After.",
    );
    assert!(pages(&doc).is_empty(), "{doc:?}");
    assert!(
        doc.blocks
            .iter()
            .any(|block| matches!(block, Block::RawPassthrough(raw) if raw.latex == call)),
        "{doc:?}"
    );
    assert!(text(&doc).contains("Before.") && text(&doc).contains("After."));
    std::fs::write(
        class.0.join("thuthesis.cls"),
        "Unverified class implementation.",
    )
    .unwrap();
    assert_raw(&class, "degree=master", "", call);
}

#[test]
fn unsupported_body_does_not_mutate_neighbouring_label_ownership() {
    let class = LocalClass::new();
    let call = r"\begin{comments}Body.\label{hidden}\end{comments}";
    let doc = class.parse(
        "degree=master",
        "",
        &format!(r"\section*{{Before}}\label{{before}}{call}\section*{{After}}\label{{after}}"),
    );
    assert!(
        pages(&doc).is_empty(),
        "a label is outside the supported prose contract: {doc:?}"
    );
    assert!(
        doc.blocks
            .iter()
            .any(|block| matches!(block, Block::RawPassthrough(raw) if raw.latex == call)),
        "{doc:?}"
    );
    assert!(
        doc.label_aliases.get("hidden").is_none(),
        "the retained raw body must not attach its label to the preceding heading: {doc:?}"
    );
    let headings = doc
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Heading(heading) => Some(heading.label.as_deref()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(headings, [Some("before"), Some("after")]);
}

#[test]
fn acknowledgements_have_audited_editable_title_and_only_an_entry_break() {
    let class = LocalClass::new();
    for options in ["", "degree=master", "degree=doctor"] {
        let doc = class.parse(
            options,
            "",
            r"Before.\begin{acknowledgements}Thanks.\end{acknowledgements}After.",
        );
        let found = pages(&doc);
        assert_eq!(found.len(), 1, "{options}: {doc:?}");
        let page = found[0];
        assert_eq!(page.source_command, "acknowledgements");
        assert_eq!(page.profile, "thuthesis-graduate-acknowledgements-zh-v1");
        assert!(page.has_supported_profile());
        assert!(page.page_break_before);
        assert!(
            !page.page_break_after,
            "the class has no acknowledgements exit break"
        );
        assert_eq!(page.signature_start(), page.blocks.len());
        assert_eq!(
            page.title
                .iter()
                .filter_map(|inline| match inline {
                    Inline::Text(t) => Some(t.value.as_str()),
                    _ => None,
                })
                .collect::<String>(),
            "致\u{2003}谢"
        );
        assert_eq!(text(&doc), "Before.致\u{2003}谢Thanks.After.");
        assert!(!doc
            .blocks
            .iter()
            .any(|block| matches!(block, Block::PageBreak(_))));
    }
    let page = ClassPage {
        source_command: "acknowledgements".into(),
        profile: "thuthesis-graduate-comments-zh-v1".into(),
        ..Default::default()
    };
    assert!(
        !page.has_supported_profile() && !page.is_backmatter(),
        "profile and command must be an exact pair"
    );
}

#[test]
fn acknowledgements_keep_bracket_text_and_statement_owns_its_own_entry() {
    let class = LocalClass::new();
    for (prefix, visible) in [
        ("[Authored text]", "[Authored text]"),
        ("[name=X]", "[name=X]"),
        ("[name={}]", "[name=]"),
    ] {
        let doc = class.parse("degree=master", "", &format!(r"\begin{{acknowledgements}}{prefix}Thanks.\end{{acknowledgements}}\statement[page-style=empty]After."));
        let ack = pages(&doc);
        assert_eq!(ack.len(), 1, "{doc:?}");
        assert!(
            text(&doc).contains(&format!("{visible}Thanks.")),
            "ack has no optional name argument; TeX grouping braces are not printed: {doc:?}"
        );
        assert!(!ack[0].page_break_after);
        let statement = doc
            .blocks
            .iter()
            .find_map(|block| match block {
                Block::ClassPage(page) if page.source_command == "statement" => Some(page),
                _ => None,
            })
            .unwrap();
        assert!(statement.page_break_before && !statement.page_break_after);
    }
}

#[test]
fn acknowledgements_require_chinese_graduate_proof_without_suppressing_other_bodies() {
    let class = LocalClass::new();
    let call = r"\begin{acknowledgements}Visible authored body.\end{acknowledgements}";
    for options in [
        "degree=bachelor",
        "degree=postdoc",
        "degree=master,language=english",
    ] {
        assert_raw(&class, options, "", call);
    }
    let doc = class.parse(
        "degree=master,language=english",
        r"\thusetup{language=chinese}",
        call,
    );
    assert_eq!(pages(&doc).len(), 1, "{doc:?}");
    for setup in [
        r"\thusetup{main-language=english}",
        r"\thusetup{main-language=chinese,language=english}",
        r"{\thusetup{degree=doctor}}",
        r"\ifnum\value{page}>1\thusetup{main-language=english}\fi",
    ] {
        assert_raw(&class, "degree=master", setup, call);
    }
    for variant in [
        "acknowledgement",
        "acknowledgements*",
        "acknowledgment",
        "acknowledgments",
        "acks",
    ] {
        assert_raw(
            &class,
            "degree=master",
            "",
            &format!(r"\begin{{{variant}}}Variant body.\end{{{variant}}}"),
        );
    }
    let (doc, _) = parse_document(r"\documentclass{article}\begin{document}\begin{acknowledgements}Thanks.\end{acknowledgements}\end{document}", class.0.to_str().unwrap(), None).unwrap();
    assert!(pages(&doc).is_empty());
    assert_eq!(text(&doc), "AcknowledgementsThanks.");
    std::fs::write(
        class.0.join("thuthesis.cls"),
        "Unverified class implementation.",
    )
    .unwrap();
    assert_raw(&class, "degree=master", "", call);
}

#[test]
fn acknowledgements_source_and_recursive_package_overrides_fail_closed() {
    let call = r"\begin{acknowledgements}Thanks.\end{acknowledgements}";
    for mutation in [
        r"\renewenvironment{acknowledgements}{Changed}{}",
        r"\def\endacknowledgements{Changed}",
        r"\makeatletter\def\thu@acknowledgements@name{Custom}\makeatother",
        r"\makeatletter\renewcommand\thu@chapter[1]{Custom}\makeatother",
        r"\makeatletter\g@addto@macro\thu@chapter{Changed}\makeatother",
        r"\makeatletter\def\@mkboth#1#2{}\makeatother",
        r"\renewcommand\markboth[2]{}",
        r"\renewcommand\addcontentsline[3]{}",
        r"\renewcommand\quad{}",
        r"\AddToHook{env/acknowledgements/before}{Changed}",
        r"\AddToHook{cmd/thu@chapter/before}{Changed}",
        r"\AtBeginEnvironment{acknowledgements}{Changed}",
    ] {
        let class = LocalClass::new();
        assert_raw(&class, "degree=master", mutation, call);
        std::fs::write(class.0.join("override.sty"), mutation).unwrap();
        std::fs::write(class.0.join("wrapper.sty"), r"\RequirePackage{override}").unwrap();
        assert_raw(&class, "degree=master", r"\usepackage{wrapper}", call);
    }
    let class = LocalClass::new();
    assert_raw(
        &class,
        "degree=master",
        r"\ifnum\value{page}>1\makeatletter\def\thu@acknowledgements@name{Conditional}\makeatother\fi",
        call,
    );
}

#[test]
fn acknowledgements_generated_scoped_or_unsupported_source_never_enters_builder() {
    let class = LocalClass::new();
    let call = r"\begin{acknowledgements}Thanks.\end{acknowledgements}";
    let doc = class.parse(
        "degree=master",
        &format!(r"\newcommand{{\AuthoredAck}}{{{call}}}"),
        r"Before.\AuthoredAck After.",
    );
    assert!(pages(&doc).is_empty(), "{doc:?}");
    assert!(doc
        .blocks
        .iter()
        .any(|block| matches!(block, Block::RawPassthrough(raw) if raw.latex == call)));
    for body in [
        r"\label{hidden}Thanks.",
        r"\cite{hidden}Thanks.",
        r"$x$",
        r"\begin{itemize}\item Thanks.\end{itemize}",
        r"\fontsize{15bp}{20bp}\selectfont Thanks.",
    ] {
        let call = format!(r"\begin{{acknowledgements}}{body}\end{{acknowledgements}}");
        let doc = class.parse(
            "degree=master",
            "",
            &format!(r"\section*{{Before}}\label{{before}}{call}\section*{{After}}\label{{after}}"),
        );
        assert!(pages(&doc).is_empty(), "{doc:?}");
        assert!(doc
            .blocks
            .iter()
            .any(|block| matches!(block, Block::RawPassthrough(raw) if raw.latex == call)));
        assert!(!doc.label_aliases.contains_key("hidden"));
        let labels = doc
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Heading(heading) => Some(heading.label.as_deref()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(labels, [Some("before"), Some("after")]);
    }
    for body in [
        r"{\begin{acknowledgements}Thanks.\end{acknowledgements}}After.",
        r"\begin{acknowledgements}Outer.\begin{comments}Inner.\end{comments}\end{acknowledgements}After.",
        r"\begin{acknowledgements}Unclosed.",
    ] {
        let doc = class.parse("degree=master", "", body);
        assert!(pages(&doc).is_empty(), "{doc:?}");
        assert!(format!("{doc:?}").contains("acknowledgements"));
    }
    let doc = class.parse(
        "degree=master",
        "",
        r"\chapter{Before}\begin{acknowledgements}Thanks.\end{acknowledgements}\chapter{After}",
    );
    let numbered = doc
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Heading(heading) => Some(heading.numbered),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        numbered,
        [true, true],
        "the environment's local mainmatterfalse cannot suppress the next explicit chapter"
    );
}

#[test]
fn acknowledgements_end_the_appendix_reference_unit_before_their_body() {
    let class = LocalClass::new();
    std::fs::write(class.0.join("main.bbl"), r"\begin{thebibliography}{2}\bibitem{same}Main.\bibitem{main}Main only.\end{thebibliography}").unwrap();
    std::fs::write(class.0.join("main-appendix-a.bbl"), r"\begin{thebibliography}{2}\bibitem{local}Local.\bibitem{same}Local version.\end{thebibliography}").unwrap();
    let doc = class.parse("degree=master", "", r"\chapter{Body}\cite{same}\bibliography{refs}\appendix\chapter{Appendix}\cite{same}\printbibliography\begin{acknowledgements}Thanks.\end{acknowledgements}After \cite{main}.");
    let mut cites = Vec::new();
    walk::for_each_node(&doc.blocks, |node| {
        if let walk::NodeRef::Inline(Inline::Cite(cite)) = node {
            cites.push(cite.rendered.clone().unwrap_or_default());
        }
    });
    assert_eq!(cites, ["[1]", "[A.2]", "[2]"], "{doc:?}");
    assert_eq!(pages(&doc).len(), 1);
}
