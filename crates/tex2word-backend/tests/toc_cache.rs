use tex2word_backend::{DocumentWriter, WriterOptions};
use tex2word_ir::{
    Block, ConversionReport, Document, DocumentMeta, Figure, Heading, Inline, Table,
    TableOfContents,
};
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::qn;

#[test]
fn toc_titles_follow_explicit_document_language_and_preserve_the_default() {
    for (language, expected) in [
        (Some("ja-JP"), ["目次", "図目次", "表目次"]),
        (Some("zh-CN"), ["目录", "插图目录", "表格目录"]),
        (Some("zh-Hant"), ["目录", "插图目录", "表格目录"]),
        (
            Some("fr-FR"),
            ["Contents", "List of Figures", "List of Tables"],
        ),
        (None, ["Contents", "List of Figures", "List of Tables"]),
    ] {
        let mut report = ConversionReport::default();
        let document = Document {
            meta: DocumentMeta {
                language: language.map(str::to_owned),
                ..DocumentMeta::default()
            },
            blocks: ["contents", "figures", "tables"]
                .into_iter()
                .map(|kind| {
                    Block::TableOfContents(TableOfContents {
                        kind: kind.into(),
                        ..Default::default()
                    })
                })
                .collect(),
            ..Document::default()
        };
        let bytes = DocumentWriter::new(&mut report, WriterOptions::default())
            .build(&document)
            .unwrap();
        let tree = fromstring(&bytes).unwrap();
        let titles = tree
            .iter(Some(&qn("w:t")))
            .iter()
            .filter_map(|e| e.text.as_deref())
            .filter(|t| !t.trim().is_empty())
            .collect::<Vec<_>>();
        assert_eq!(titles, expected, "language {language:?}");
    }
}

#[test]
fn native_toc_has_real_heading_cache_and_live_page_references() {
    let document = Document {
        blocks: vec![
            Block::TableOfContents(TableOfContents {
                kind: "contents".into(),
                ..Default::default()
            }),
            Block::Heading(Heading {
                level: 1,
                numbered: true,
                label: Some("first".into()),
                inlines: vec![Inline::text("First chapter")],
                ..Heading::default()
            }),
            Block::Heading(Heading {
                level: 2,
                numbered: true,
                inlines: vec![Inline::text("A subsection")],
                ..Heading::default()
            }),
            Block::Heading(Heading {
                level: 1,
                numbered: false,
                inlines: vec![Inline::text("Acknowledgements")],
                ..Heading::default()
            }),
            Block::Heading(Heading {
                level: 4,
                numbered: true,
                inlines: vec![Inline::text("Deep heading")],
                ..Heading::default()
            }),
        ],
        ..Document::default()
    };
    let mut report = ConversionReport::default();
    let xml = DocumentWriter::new(&mut report, WriterOptions::default())
        .build(&document)
        .unwrap();
    let text = String::from_utf8(xml.clone()).unwrap();
    assert!(!text.contains("Right-click and Update Field"));
    let tree = fromstring(&xml).unwrap();
    let links = tree.iter(Some(&qn("w:hyperlink")));
    assert_eq!(
        links.len(),
        2,
        "one cached link for each included actual heading"
    );
    let titles = links
        .iter()
        .map(|p| {
            p.iter(Some(&qn("w:t")))
                .iter()
                .filter_map(|t| t.text.clone())
                .collect::<String>()
        })
        .collect::<Vec<_>>();
    assert_eq!(titles, ["1 First chapter ", "1.1 A subsection "]);
    for link in links {
        let anchor = link.get(&qn("w:anchor")).unwrap();
        assert!(tree
            .iter(Some(&qn("w:bookmarkStart")))
            .iter()
            .any(|b| b.get(&qn("w:name")) == Some(anchor)));
    }
    let codes = tree
        .iter(Some(&qn("w:instrText")))
        .iter()
        .filter_map(|e| e.text.clone())
        .collect::<Vec<_>>();
    assert_eq!(codes.iter().filter(|s| s.starts_with("TOC ")).count(), 1);
    assert_eq!(
        codes.iter().filter(|s| s.starts_with("PAGEREF ")).count(),
        2
    );
    let toc_code = codes.iter().find(|s| s.starts_with("TOC ")).unwrap();
    assert!(toc_code.contains("\\t \"heading 1,1,heading 2,2,heading 3,3,"));
    assert!(toc_code.contains("标题 1,1,标题 2,2,标题 3,3\""));
    assert!(
        !toc_code.contains("\\o"),
        "starred headings must stay excluded on update"
    );
    assert!(
        !toc_code.contains("\\u"),
        "navigation headings must not re-enter the TOC"
    );
    let starred = tree
        .iter(Some(&qn("w:p")))
        .into_iter()
        .find(|p| {
            p.iter(Some(&qn("w:t")))
                .iter()
                .any(|t| t.text.as_deref() == Some("Acknowledgements"))
        })
        .unwrap();
    assert_eq!(
        starred
            .find_path(&[&qn("w:pPr"), &qn("w:pStyle")])
            .unwrap()
            .get(&qn("w:val")),
        Some("UnnumberedHeading1")
    );
    for paragraph in tree.iter(Some(&qn("w:p"))).into_iter().filter(|p| {
        p.find_path(&[&qn("w:pPr"), &qn("w:pStyle")])
            .and_then(|s| s.get(&qn("w:val")))
            .is_some_and(|s| s.starts_with("TOC"))
    }) {
        let tab = paragraph
            .find_path(&[&qn("w:pPr"), &qn("w:tabs"), &qn("w:tab")])
            .unwrap();
        assert_eq!(tab.get(&qn("w:val")), Some("right"));
        assert_eq!(tab.get(&qn("w:leader")), Some("dot"));
        assert_eq!(tab.get(&qn("w:pos")), Some("9360"));
    }
    assert!(!text.contains(">0</w:t>"), "never invent page zero");
}

#[test]
fn empty_toc_retains_an_updateable_native_field_without_instructions_in_prose() {
    let mut report = ConversionReport::default();
    let document = Document {
        blocks: vec![Block::TableOfContents(TableOfContents {
            kind: "contents".into(),
            ..Default::default()
        })],
        ..Document::default()
    };
    let xml = String::from_utf8(
        DocumentWriter::new(&mut report, WriterOptions::default())
            .build(&document)
            .unwrap(),
    )
    .unwrap();
    assert!(xml.contains("TOC "));
    assert!(!xml.contains("Right-click"));
    assert!(!xml.contains("PAGEREF"));
}

#[test]
fn figure_and_table_lists_use_real_caption_cache_and_keep_field_balance() {
    let mut report = ConversionReport::default();
    let document = Document {
        blocks: vec![
            Block::TableOfContents(TableOfContents {
                kind: "figures".into(),
                ..Default::default()
            }),
            Block::TableOfContents(TableOfContents {
                kind: "tables".into(),
                ..Default::default()
            }),
            Block::Figure(Figure {
                caption: Some(vec![Inline::text("A figure")]),
                ..Figure::default()
            }),
            Block::Table(Table {
                caption: Some(vec![Inline::text("A table")]),
                ..Table::default()
            }),
        ],
        ..Document::default()
    };
    let bytes = DocumentWriter::new(&mut report, WriterOptions::default())
        .build(&document)
        .unwrap();
    let tree = fromstring(&bytes).unwrap();
    let links = tree.iter(Some(&qn("w:hyperlink")));
    assert_eq!(links.len(), 2);
    let text = links
        .iter()
        .map(|p| {
            p.iter(Some(&qn("w:t")))
                .iter()
                .filter_map(|t| t.text.clone())
                .collect::<String>()
        })
        .collect::<Vec<_>>();
    assert_eq!(text, ["Figure 1: A figure ", "Table 1: A table "]);
    let mut depth = 0;
    for field in tree.iter(Some(&qn("w:fldChar"))) {
        match field.get(&qn("w:fldCharType")) {
            Some("begin") => depth += 1,
            Some("end") => depth -= 1,
            _ => (),
        }
        assert!(depth >= 0);
    }
    assert_eq!(
        depth, 0,
        "outer TOC and nested PAGEREF fields must stay balanced"
    );
}

#[test]
fn generated_heading_bookmarks_avoid_existing_names_and_do_not_change_source_numbers() {
    let mut report = ConversionReport::default();
    let document = Document {
        blocks: vec![
            Block::TableOfContents(TableOfContents {
                kind: "contents".into(),
                ..Default::default()
            }),
            Block::Heading(Heading {
                level: 1,
                numbered: true,
                label: Some("_TocTex2Word1".into()),
                inlines: vec![Inline::text("One")],
                ..Heading::default()
            }),
            Block::Heading(Heading {
                level: 1,
                numbered: true,
                inlines: vec![Inline::text("Two")],
                ..Heading::default()
            }),
        ],
        ..Document::default()
    };
    let tree = fromstring(
        &DocumentWriter::new(&mut report, WriterOptions::default())
            .build(&document)
            .unwrap(),
    )
    .unwrap();
    let names = tree
        .iter(Some(&qn("w:bookmarkStart")))
        .iter()
        .map(|b| b.get(&qn("w:name")).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        names.len(),
        3,
        "source label plus two independent TOC targets"
    );
    assert_eq!(
        names.iter().collect::<std::collections::HashSet<_>>().len(),
        3
    );
    assert_eq!(
        tree.iter(Some(&qn("w:numPr"))).len(),
        2,
        "cached TOC entries must not advance heading counters"
    );
}

#[test]
fn toc_page_tab_uses_the_active_text_column_width() {
    let mut report = ConversionReport::default();
    let document = Document {
        blocks: vec![
            Block::TableOfContents(TableOfContents {
                kind: "contents".into(),
                ..Default::default()
            }),
            Block::Heading(Heading {
                level: 1,
                inlines: vec![Inline::text("Chapter")],
                ..Heading::default()
            }),
        ],
        ..Document::default()
    };
    let bytes = DocumentWriter::new(
        &mut report,
        WriterOptions {
            columns: 2,
            column_gap_twips: Some(600),
            page_pgsz: Some(vec![
                ("w:w".into(), "12000".into()),
                ("w:h".into(), "16000".into()),
            ]),
            page_pgmar: Some(vec![
                ("w:left".into(), "1000".into()),
                ("w:right".into(), "2000".into()),
            ]),
            ..WriterOptions::default()
        },
    )
    .build(&document)
    .unwrap();
    let tree = fromstring(&bytes).unwrap();
    let tabs = tree
        .iter(Some(&qn("w:tab")))
        .into_iter()
        .filter(|t| t.get(&qn("w:val")) == Some("right"))
        .collect::<Vec<_>>();
    assert_eq!(tabs.len(), 1);
    assert_eq!(
        tabs[0].get(&qn("w:pos")),
        Some("4200"),
        "(page - margins - gap) / columns"
    );
    assert_eq!(tabs[0].get(&qn("w:leader")), Some("dot"));
}
