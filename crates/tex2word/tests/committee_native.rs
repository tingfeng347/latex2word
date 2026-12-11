//! Audited committee pages remain editable native content through reconciliation.
use std::path::PathBuf;
use tex2word_backend::{DocumentWriter, DocxPackage, WriterOptions};
use tex2word_frontend::{docx_reader::read_docx, parser::parse_document};
use tex2word_ir::{walk, Block, ClassPage, ConversionReport, Document, Inline};
use tex2word_ooxml::{
    parse::fromstring,
    xml::{qn, serialize, Element},
};

const TITLE: &str = "学位论文指导小组、公开评阅人和答辩委员会名单";

fn directory() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example")
}

fn parse(body: &str) -> (Document, ConversionReport) {
    parse_document(
        &format!(
            r"\documentclass[degree=master]{{thuthesis}}
\begin{{document}}{body}\end{{document}}"
        ),
        directory().to_str().unwrap(),
        None,
    )
    .unwrap()
}

fn committee(document: &Document) -> &ClassPage {
    document
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::ClassPage(page) if page.source_command == "committee" => Some(page),
            _ => None,
        })
        .expect("audited committee must be a native class page")
}

fn prose(document: &Document) -> String {
    let mut text = String::new();
    walk::for_each_node(&document.blocks, |node| {
        if let walk::NodeRef::Inline(Inline::Text(value)) = node {
            text.push_str(&value.value);
        }
    });
    text
}

fn package(xml: Vec<u8>, original: Option<&Document>) -> Vec<u8> {
    DocxPackage {
        document_xml: xml,
        styles_xml: tex2word_backend::templates::load_styles_xml(),
        manifest: original.map(tex2word::roundtrip::build_manifest),
        ..Default::default()
    }
    .to_bytes()
}

fn native(document: &Document) -> (Vec<u8>, String) {
    let mut report = ConversionReport::default();
    let mut writer = DocumentWriter::new(&mut report, WriterOptions::default());
    let xml = writer.build(document).unwrap();
    (package(xml.clone(), None), String::from_utf8(xml).unwrap())
}

fn editable_source() -> (Document, ConversionReport) {
    parse(
        r"\chapter{Earlier chapter}Before committee.
\begin{committee}[name={Edited committee heading}]
\section*{Members}Committee prose.
\begin{tabular}{lll}Chair & Member Alpha & University Alpha \\
Member & Member Beta & University Beta\end{tabular}
\end{committee}After committee.\chapter{Later chapter}Following chapter prose.",
    )
}

fn native_class_content(root: &mut Element) -> &mut Element {
    fn find(node: &mut Element) -> Option<&mut Element> {
        if node.is(&qn("w:sdt"))
            && node
                .find(&qn("w:sdtPr"))
                .and_then(|pr| pr.find(&qn("w:tag")))
                .and_then(|tag| tag.get(&qn("w:val")))
                == Some("tex2word:class-page:1:committee:thuthesis-graduate-committee-v1")
        {
            return node.find_mut(&qn("w:sdtContent"));
        }
        node.children.iter_mut().find_map(find)
    }
    find(root).expect("native committee ownership must survive")
}

fn exact_paragraph<'a>(tree: &'a Element, expected: &str) -> &'a Element {
    let paragraphs: Vec<_> = tree
        .iter(Some(&qn("w:p")))
        .into_iter()
        .filter(|paragraph| {
            paragraph
                .iter(Some(&qn("w:t")))
                .into_iter()
                .map(|text| text.text.as_deref().unwrap_or(""))
                .collect::<String>()
                == expected
        })
        .collect();
    assert_eq!(
        paragraphs.len(),
        1,
        "expected exactly one paragraph with text {expected:?}"
    );
    paragraphs[0]
}

#[test]
fn frozen_committee_has_one_title_three_native_tables_and_its_own_boundaries() {
    let (document, report) = parse(r"Before committee.\input{data/committee}After committee.");
    let page = committee(&document);
    assert_eq!(page.profile, "thuthesis-graduate-committee-v1");
    assert!(page.page_break_before && page.page_break_after);
    assert_eq!(
        page.signature_start(),
        page.blocks.len(),
        "committee prose cannot become a signature"
    );
    assert_eq!(
        page.blocks
            .iter()
            .filter(|block| matches!(block, Block::Table(_)))
            .count(),
        3,
        "the frozen authored tables must remain native: {document:?}; {:?}",
        report.entries
    );
    let (bytes, xml) = native(&document);
    let tree = fromstring(xml.as_bytes()).unwrap();
    let text = tree
        .iter(Some(&qn("w:t")))
        .iter()
        .map(|text| text.text.as_deref().unwrap_or(""))
        .collect::<String>();
    assert_eq!(
        text.matches(TITLE).count(),
        1,
        "the name option must become exactly one title"
    );
    assert!(
        !text.contains("[name=") && !text.contains(r"\begin{committee}"),
        "{text}"
    );
    assert_eq!(tree.iter(Some(&qn("w:tbl"))).len(), 3);
    for expected in [
        "指导小组名单",
        "公开评阅人名单",
        "答辩委员会名单",
        "李XX",
        "刘XX",
        "吴XX",
        "After committee.",
    ] {
        assert!(text.contains(expected), "lost editable {expected}: {text}");
    }
    let title = exact_paragraph(&tree, TITLE);
    let properties = title.find(&qn("w:pPr")).unwrap();
    assert!(properties.find(&qn("w:pageBreakBefore")).is_some());
    assert_eq!(
        properties.find(&qn("w:jc")).unwrap().get(&qn("w:val")),
        Some("center")
    );
    let spacing = properties.find(&qn("w:spacing")).unwrap();
    assert_eq!(spacing.get(&qn("w:line")), Some("400"));
    assert_eq!(spacing.get(&qn("w:after")), Some("980"));
    assert!(
        properties.find(&qn("w:numPr")).is_none(),
        "committee title must not increment or enter the numbered TOC"
    );
    for heading in ["指导小组名单", "公开评阅人名单", "答辩委员会名单"] {
        let paragraph = exact_paragraph(&tree, heading);
        let properties = paragraph.find(&qn("w:pPr")).unwrap();
        assert!(properties.find(&qn("w:numPr")).is_none());
        assert_eq!(
            properties.find(&qn("w:jc")).unwrap().get(&qn("w:val")),
            Some("center")
        );
        let spacing = properties.find(&qn("w:spacing")).unwrap();
        assert_eq!(spacing.get(&qn("w:before")), Some("520"));
        assert_eq!(spacing.get(&qn("w:after")), Some("190"));
    }
    for table in tree.iter(Some(&qn("w:tbl"))) {
        let properties = table.find(&qn("w:tblPr")).unwrap();
        assert_eq!(
            properties
                .find(&qn("w:tblLayout"))
                .unwrap()
                .get(&qn("w:type")),
            Some("fixed")
        );
        assert_eq!(
            properties.find(&qn("w:jc")).unwrap().get(&qn("w:val")),
            Some("center")
        );
        assert!(
            properties
                .find(&qn("w:tblBorders"))
                .unwrap()
                .children
                .iter()
                .all(|border| border.get(&qn("w:val")) == Some("nil")),
            "the frozen authored tables have no drawn grid"
        );
    }
    let recovered = read_docx(&bytes, None).unwrap();
    assert_eq!(
        committee(&recovered)
            .blocks
            .iter()
            .filter(|block| matches!(block, Block::Table(_)))
            .count(),
        3
    );
    assert_eq!(prose(&recovered).matches(TITLE).count(), 1);
    assert!(committee(&recovered).page_break_before && committee(&recovered).page_break_after);
    let original_merges = page
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Table(table) => Some(table),
            _ => None,
        })
        .flat_map(|table| &table.rows)
        .flat_map(|row| &row.cells)
        .filter(|cell| cell.rowspan > 1)
        .count();
    let current_merges = committee(&recovered)
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Table(table) => Some(table),
            _ => None,
        })
        .flat_map(|table| &table.rows)
        .flat_map(|row| &row.cells)
        .filter(|cell| cell.rowspan > 1)
        .count();
    assert_eq!(
        original_merges, 2,
        "the frozen defence table has two multirow entries"
    );
    assert_eq!(
        current_merges, original_merges,
        "native recovery must preserve the current merged member cells"
    );
}

#[test]
fn committee_native_edits_survive_without_a_manifest_and_with_reconciliation() {
    let (original, _) = editable_source();
    let (_, xml) = native(&original);
    let edited = xml
        .replace("Edited committee heading", "Current committee heading")
        .replace("Committee prose.", "Current committee prose.")
        .replace("Member Alpha", "Current member Alpha");
    assert_ne!(edited, xml);
    let current = read_docx(&package(edited.as_bytes().to_vec(), None), None).unwrap();
    let current_text = prose(&current);
    for expected in [
        "Current committee heading",
        "Current committee prose.",
        "Current member Alpha",
        "Later chapter",
    ] {
        assert!(
            current_text.contains(expected),
            "native edit lost {expected}: {current_text}"
        );
    }
    let chapters: Vec<_> = current
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Heading(heading) => Some(heading),
            _ => None,
        })
        .collect();
    assert_eq!(chapters.len(), 2);
    assert!(chapters.iter().all(
        |heading| heading.source_command.as_deref() == Some("chapter") && heading.page_break_before
    ));
    for manifest in [None, Some(&original)] {
        let bytes = package(edited.as_bytes().to_vec(), manifest);
        let latex = tex2word::roundtrip::to_latex(&bytes, true)
            .unwrap()
            .unwrap();
        for expected in [
            "Current committee heading",
            "Current committee prose.",
            "Current member Alpha",
            "Later chapter",
        ] {
            assert!(
                latex.contains(expected),
                "current Word content lost {expected}: {latex}"
            );
        }
        assert!(
            !latex.contains("Edited committee heading")
                && !latex.contains(r"\begin{committee}")
                && !latex.contains("[name="),
            "{latex}"
        );
        assert!(
            !latex.contains(r"\addcontentsline"),
            "committee must not acquire a TOC entry: {latex}"
        );
    }
}

#[test]
fn deleting_native_committee_title_prose_and_table_cannot_revive_cached_source() {
    let (original, _) = editable_source();
    let (_, xml) = native(&original);
    let mut tree = fromstring(xml.as_bytes()).unwrap();
    let content = native_class_content(&mut tree);
    content.children.retain(|child| {
        !child.itertext().contains("Edited committee heading")
            && !child.itertext().contains("Committee prose.")
            && child.iter(Some(&qn("w:tbl"))).is_empty()
    });
    let edited = serialize(&tree).unwrap();
    let current = read_docx(&package(edited.clone(), None), None).unwrap();
    assert!(committee(&current).title.is_empty());
    assert!(!committee(&current)
        .blocks
        .iter()
        .any(|block| matches!(block, Block::Table(_))));
    let latex = tex2word::roundtrip::to_latex(&package(edited, Some(&original)), true)
        .unwrap()
        .unwrap();
    for deleted in [
        "Edited committee heading",
        "Committee prose.",
        "Member Alpha",
        "University Beta",
    ] {
        assert!(
            !latex.contains(deleted),
            "deleted native content revived {deleted}: {latex}"
        );
    }
    for retained in [
        "Members",
        "Before committee.",
        "After committee.",
        "Later chapter",
    ] {
        assert!(
            latex.contains(retained),
            "deletion lost neighbouring {retained}: {latex}"
        );
    }
}

#[test]
fn unproven_committee_options_keep_their_source_and_never_gain_a_native_page() {
    for option in [
        "file=scan.pdf",
        "scan.pdf",
        r"name=\unknown",
        "unknown=value",
        "name=First,name=Second",
    ] {
        let call =
            format!(r"\begin{{committee}}[{option}]Committee fallback body.\end{{committee}}");
        let (document, report) = parse(&format!("Before.{call}After."));
        assert!(!document.blocks.iter().any(|block| matches!(block, Block::ClassPage(page) if page.source_command == "committee")), "{document:?}");
        assert!(
            report
                .warnings()
                .iter()
                .any(|warning| warning.construct.contains("committee")),
            "missing explicit unsupported option diagnostic: {:?}",
            report.entries
        );
        let recovered_source = tex2word_latex::write_latex(&document).unwrap();
        assert!(
            recovered_source.contains(&call),
            "unknown/file/dynamic options were swallowed: {recovered_source}"
        );
        assert!(recovered_source.contains("After."));
    }
    let (document, _) = parse_document(
        r"\documentclass{article}\begin{document}
\begin{committee}[name={Foreign class name}]Foreign body.\end{committee}After.\end{document}",
        directory().to_str().unwrap(),
        None,
    )
    .unwrap();
    assert!(!document
        .blocks
        .iter()
        .any(|block| matches!(block, Block::ClassPage(_))));
    let source = tex2word_latex::write_latex(&document).unwrap();
    assert!(
        source.contains("Foreign class name")
            && source.contains("Foreign body.")
            && source.contains("After."),
        "{source}"
    );
}

#[test]
fn unrepresentable_native_committee_format_edits_fail_without_manifest_fallback() {
    let (original, _) = editable_source();
    let (_, xml) = native(&original);
    let mut tree = fromstring(xml.as_bytes()).unwrap();
    let content = native_class_content(&mut tree);
    let title = content
        .children
        .iter_mut()
        .find(|child| child.itertext().contains("Edited committee heading"))
        .unwrap();
    let paragraph = title
        .find_mut(&qn("w:sdtContent"))
        .unwrap()
        .find_mut(&qn("w:p"))
        .unwrap();
    paragraph
        .find_mut(&qn("w:pPr"))
        .unwrap()
        .find_mut(&qn("w:spacing"))
        .unwrap()
        .set(&qn("w:line"), "401");
    let edited = serialize(&tree).unwrap();
    assert!(
        read_docx(&package(edited.clone(), None), None).is_err(),
        "unsupported native spacing cannot be silently overwritten"
    );
    assert!(
        tex2word::roundtrip::to_latex(&package(edited, Some(&original)), true).is_err(),
        "the old manifest must not mask a current native committee format edit"
    );
}
