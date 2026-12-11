//! Persistent body column declarations must not act like scoped wide floats.
use tex2word::{convert_source, roundtrip, ConvertOptions};
use tex2word_frontend::{docx_reader::read_docx, parser::parse_document};
use tex2word_ir::{Block, Document, FromJson, ToJson};
use tex2word_ooxml::{parse::fromstring, xml::qn, zip::Archive};

fn convert(source: &str) -> tex2word::ConversionResult {
    convert_source(source, ".", &ConvertOptions::default()).unwrap()
}

fn changes(doc: &Document) -> Vec<i64> {
    doc.blocks
        .iter()
        .filter_map(|block| {
            let value = block.to_json();
            (value.get("@type").and_then(|v| v.as_str()) == Some("ColumnChange"))
                .then(|| value.get("columns").and_then(|v| v.as_i64()).unwrap())
        })
        .collect()
}

#[test]
fn body_column_commands_are_ordered_and_do_not_change_initial_columns() {
    let source = r"\documentclass{article}\begin{document}Before.\twocolumn Middle.\onecolumn After.\end{document}";
    let (doc, _) = parse_document(source, ".", None).unwrap();
    assert_eq!(doc.meta.columns, 1);
    assert_eq!(changes(&doc), [2, 1]);
    let decoded = Document::from_json(&doc.to_json()).unwrap();
    assert_eq!(decoded, doc);
    let converted = convert(source);
    assert_eq!(
        changes(&roundtrip::recover_ir(&converted.docx).unwrap().unwrap()),
        [2, 1]
    );
    assert!(tex2word_validate::validate_docx(&converted.docx)
        .unwrap()
        .is_empty());
}

#[test]
fn clearpage_then_onecolumn_uses_one_next_page_section_boundary() {
    let result = convert(
        r"\documentclass[twocolumn]{article}\begin{document}Before.\clearpage\onecolumn\section{Appendix}After.\end{document}",
    );
    let archive = Archive::new(&result.docx).unwrap();
    let tree = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let sections = tree.iter(Some(&qn("w:sectPr")));
    assert_eq!(sections.len(), 2);
    assert_eq!(
        sections[0]
            .find(&qn("w:cols"))
            .and_then(|v| v.get(&qn("w:num"))),
        Some("2")
    );
    assert!(sections[1].find(&qn("w:cols")).is_none());
    assert_eq!(
        sections[1]
            .find(&qn("w:type"))
            .and_then(|v| v.get(&qn("w:val"))),
        Some("nextPage")
    );
    assert!(tree.iter(Some(&qn("w:pageBreakBefore"))).is_empty());
    let recovered = read_docx(&result.docx, None).unwrap();
    assert_eq!(changes(&recovered), [1]);
    let kinds: Vec<_> = recovered
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::PageBreak(page) => Some(page.kind.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(kinds, ["clearpage"]);
}

#[test]
fn heading_at_column_change_page_start_overrides_style_before_spacing() {
    let result = convert(
        r"\documentclass[twocolumn]{article}\begin{document}Before.\clearpage\onecolumn\section{Protocol}Body.\end{document}",
    );
    let archive = Archive::new(&result.docx).unwrap();
    let tree = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let heading = tree
        .iter(Some(&qn("w:p")))
        .into_iter()
        .find(|paragraph| {
            paragraph
                .iter(Some(&qn("w:t")))
                .iter()
                .any(|text| text.text.as_deref() == Some("Protocol"))
        })
        .expect("heading after the next-page section boundary");
    let properties = heading
        .find(&qn("w:pPr"))
        .expect("heading paragraph properties");
    let spacing = properties
        .find(&qn("w:spacing"))
        .expect("direct spacing override");
    assert_eq!(spacing.get(&qn("w:before")), Some("0"));
}

#[test]
fn reverse_output_keeps_column_changes_in_reading_order() {
    let result = convert(
        r"\documentclass{article}\begin{document}Before.\twocolumn Middle.\onecolumn After.\end{document}",
    );
    let recovered = read_docx(&result.docx, None).unwrap();
    assert_eq!(changes(&recovered), [2, 1]);
    let latex = tex2word_latex::write_latex(&recovered).unwrap();
    let positions = ["Before.", r"\twocolumn", "Middle.", r"\onecolumn", "After."]
        .map(|s| latex.find(s).unwrap());
    assert!(positions.windows(2).all(|v| v[0] < v[1]), "{latex}");
}

#[test]
fn optional_twocolumn_title_keeps_continuous_same_page_regions() {
    let result = convert(
        r"\documentclass{article}\title{Wide title}\begin{document}\twocolumn[\maketitle]Body below title.\end{document}",
    );
    assert_eq!(result.document.meta.columns, 2);
    assert!(changes(&result.document).is_empty());
    let archive = Archive::new(&result.docx).unwrap();
    let tree = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let sections = tree.iter(Some(&qn("w:sectPr")));
    assert_eq!(sections.len(), 2);
    assert!(sections
        .iter()
        .all(|s| s.find(&qn("w:type")).and_then(|v| v.get(&qn("w:val"))) == Some("continuous")));
}

#[test]
fn leading_optional_title_records_body_columns_when_a_later_declaration_exists() {
    let source = r"\documentclass{article}\title{Wide title}\begin{document}\twocolumn[\maketitle]Body below title.\onecolumn Appendix.\end{document}";
    assert_leading_optional_dynamic_columns(source);
}

#[test]
fn leading_optional_title_finds_a_later_declaration_in_a_transparent_group() {
    assert_leading_optional_dynamic_columns(
        r"\documentclass{article}\title{Wide title}\begin{document}\twocolumn[\maketitle]Body below title.{\onecolumn Appendix.}\end{document}",
    );
}

#[test]
fn grouped_leading_optional_title_inherits_the_outer_flow_declaration() {
    assert_leading_optional_dynamic_columns(
        r"\documentclass{article}\title{Wide title}\begin{document}{\twocolumn[\maketitle]Body below title.}\onecolumn Appendix.\end{document}",
    );
}

fn assert_leading_optional_dynamic_columns(source: &str) {
    let (document, report) = parse_document(source, ".", None).unwrap();
    assert_eq!(changes(&document), [2, 1]);
    assert!(!report
        .warnings()
        .iter()
        .any(|entry| entry.construct == "twocolumn" && entry.message.contains("optional header")));
    let result = convert(source);
    let archive = Archive::new(&result.docx).unwrap();
    let tree = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let sections = tree.iter(Some(&qn("w:sectPr")));
    let columns = sections
        .iter()
        .map(|section| {
            section
                .find(&qn("w:cols"))
                .and_then(|columns| columns.get(&qn("w:num")))
                .unwrap_or("1")
        })
        .collect::<Vec<_>>();
    let starts = sections
        .iter()
        .map(|section| {
            section
                .find(&qn("w:type"))
                .and_then(|kind| kind.get(&qn("w:val")))
        })
        .collect::<Vec<_>>();
    assert_eq!(columns, ["1", "2", "1"]);
    assert_eq!(
        starts,
        [Some("continuous"), Some("continuous"), Some("nextPage")]
    );
    assert_eq!(changes(&read_docx(&result.docx, None).unwrap()), [2, 1]);
}

#[test]
fn leading_argument_free_twocolumn_keeps_title_and_body_on_one_page() {
    let result = convert(
        r"\documentclass{article}\title{Wide title}\begin{document}\twocolumn\maketitle Body below title.\end{document}",
    );
    let archive = Archive::new(&result.docx).unwrap();
    let tree = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let sections = tree.iter(Some(&qn("w:sectPr")));
    assert_eq!(sections.len(), 2);
    assert!(sections.iter().all(|section| section
        .find(&qn("w:type"))
        .and_then(|kind| kind.get(&qn("w:val")))
        == Some("continuous")));
    assert_eq!(
        sections[1]
            .find(&qn("w:cols"))
            .and_then(|cols| cols.get(&qn("w:num"))),
        Some("2")
    );
}

#[test]
fn optional_twocolumn_after_body_or_onecolumn_reports_the_unsupported_boundary() {
    for body in [
        r"Before.\twocolumn[Header]After.",
        r"\onecolumn\twocolumn[Header]After.",
        r"Before.\twocolumn[Header]After.\onecolumn Appendix.",
        r"Before.{\twocolumn[Header]After.}\onecolumn Appendix.",
    ] {
        let source = format!(r"\documentclass{{article}}\begin{{document}}{body}\end{{document}}");
        let (_, report) = parse_document(&source, ".", None).unwrap();
        assert!(
            report
                .warnings()
                .iter()
                .any(|e| e.construct == "twocolumn" && e.message.contains("optional header")),
            "{report:?}"
        );
    }
}

#[test]
fn temporary_spanning_regions_restore_the_active_persistent_columns() {
    let result = convert(
        r"\documentclass{article}\begin{document}\begin{equation}a=1\end{equation}\twocolumn\begin{equation}b=2\end{equation}\begin{figure*}\begin{equation}c=3\end{equation}\end{figure*}\begin{equation}d=4\end{equation}\onecolumn\begin{equation}e=5\end{equation}\end{document}",
    );
    let archive = Archive::new(&result.docx).unwrap();
    let tree = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let widths: Vec<Vec<i64>> = tree
        .iter(Some(&qn("w:tabs")))
        .iter()
        .map(|tabs| {
            tabs.findall(&qn("w:tab"))
                .iter()
                .map(|tab| tab.get(&qn("w:pos")).unwrap().parse().unwrap())
                .collect()
        })
        .collect();
    assert_eq!(
        widths,
        [
            vec![4680, 9360],
            vec![2160, 4320],
            vec![4680, 9360],
            vec![2160, 4320],
            vec![4680, 9360]
        ]
    );
    let starts: Vec<_> = tree
        .iter(Some(&qn("w:sectPr")))
        .iter()
        .map(|section| {
            section
                .find(&qn("w:type"))
                .and_then(|kind| kind.get(&qn("w:val")))
                .map(str::to_string)
        })
        .collect();
    assert_eq!(
        starts,
        [
            None,
            Some("nextPage".into()),
            Some("continuous".into()),
            Some("continuous".into()),
            Some("nextPage".into())
        ]
    );
}

#[test]
fn leading_repeated_and_trailing_declarations_do_not_create_empty_sections() {
    let result = convert(
        r"\documentclass{article}\begin{document}\onecolumn\twocolumn Alpha.\onecolumn\onecolumn Beta.\twocolumn\end{document}",
    );
    let archive = Archive::new(&result.docx).unwrap();
    let tree = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let sections = tree.iter(Some(&qn("w:sectPr")));
    assert_eq!(sections.len(), 2);
    assert_eq!(
        sections
            .iter()
            .filter(|s| s.find(&qn("w:type")).and_then(|v| v.get(&qn("w:val"))) == Some("nextPage"))
            .count(),
        1
    );
    assert!(sections[1].find(&qn("w:cols")).is_none());
    assert!(tree.iter(Some(&qn("w:pageBreakBefore"))).is_empty());
    let recovered = read_docx(&result.docx, None).unwrap();
    assert_eq!(changes(&recovered), [1, 2, 1, 1, 2]);
}

#[test]
fn trailing_page_request_after_a_declaration_is_retained_as_metadata() {
    let result = convert(
        r"\documentclass[twocolumn]{article}\begin{document}Alpha.\onecolumn\clearpage\end{document}",
    );
    let recovered = read_docx(&result.docx, None).unwrap();
    assert_eq!(recovered.meta.columns, 2);
    assert_eq!(changes(&recovered), [1]);
    assert!(
        matches!(recovered.blocks.last(), Some(Block::PageBreak(page)) if page.kind == "clearpage")
    );
    let archive = Archive::new(&result.docx).unwrap();
    let tree = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    assert_eq!(tree.iter(Some(&qn("w:sectPr"))).len(), 1);
}

#[test]
fn ordinary_sdt_content_is_not_consumed_as_column_metadata() {
    use tex2word_backend::DocxPackage;
    let make = |tag: &str| {
        DocxPackage {
        document_xml: format!(r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:sdt><w:sdtPr><w:tag w:val="{tag}"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>User content.</w:t></w:r></w:p></w:sdtContent></w:sdt></w:body></w:document>"#).into_bytes(),
        styles_xml: tex2word_backend::templates::load_styles_xml(),
        ..Default::default()
    }.to_bytes()
    };
    let ordinary = read_docx(&make("customer:column-change:1:2:"), None).unwrap();
    assert!(changes(&ordinary).is_empty());
    assert!(
        matches!(&ordinary.blocks[0], Block::Paragraph(p) if tex2word_ir::crossref::inline_text(&p.inlines) == "User content.")
    );
    for controlled in [
        "tex2word:column-change:1:2:",
        "tex2word:initial-columns:1:2",
    ] {
        let error = read_docx(&make(controlled), None).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("must not contain document content"),
            "{error}"
        );
    }
}

fn edit_document_xml(docx: &[u8], edit: impl FnOnce(&mut tex2word_ooxml::xml::Element)) -> Vec<u8> {
    let archive = Archive::new(docx).unwrap();
    let mut document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    edit(&mut document);
    let replacement = tex2word_ooxml::xml::serialize(&document).unwrap();
    let parts = archive
        .names()
        .into_iter()
        .map(|name| {
            (
                name.to_string(),
                if name == "word/document.xml" {
                    replacement.clone()
                } else {
                    archive.read(name).unwrap()
                },
            )
        })
        .collect::<Vec<_>>();
    tex2word_ooxml::zip::write(&parts)
}

#[test]
fn changed_or_deleted_native_column_sections_are_rejected_before_source_recovery() {
    let converted = convert(
        r"\documentclass[twocolumn]{article}\begin{document}Alpha.\onecolumn Beta.\end{document}",
    );
    for change in [
        "columns",
        "start",
        "delete",
        "gap",
        "width",
        "remove_cols",
        "move_section",
    ] {
        let edited = edit_document_xml(&converted.docx, |tree| {
            let body = tree.find_mut(&qn("w:body")).unwrap();
            match change {
                "columns" => body
                    .find_mut(&qn("w:sectPr"))
                    .unwrap()
                    .append(tex2word_ooxml::xml::el("w:cols", &[("w:num", "2")])),
                "start" => body
                    .find_mut(&qn("w:sectPr"))
                    .unwrap()
                    .find_mut(&qn("w:type"))
                    .unwrap()
                    .set(&qn("w:val"), "continuous"),
                "delete" => {
                    body.children.retain(|node| !node.is(&qn("w:sectPr")));
                }
                "gap" | "width" | "remove_cols" | "move_section" => {
                    let paragraph = body
                        .children
                        .iter_mut()
                        .find(|node| node.is(&qn("w:p")))
                        .unwrap();
                    let properties = paragraph.find_mut(&qn("w:pPr")).unwrap();
                    let section = properties.find_mut(&qn("w:sectPr")).unwrap();
                    if change == "move_section" {
                        let index = properties
                            .children
                            .iter()
                            .position(|node| node.is(&qn("w:sectPr")))
                            .unwrap();
                        let section = properties.children.remove(index);
                        let last_paragraph = body
                            .children
                            .iter_mut()
                            .rfind(|node| node.is(&qn("w:p")))
                            .unwrap();
                        if last_paragraph.find(&qn("w:pPr")).is_none() {
                            last_paragraph.insert(0, tex2word_ooxml::xml::el("w:pPr", &[]));
                        }
                        last_paragraph
                            .find_mut(&qn("w:pPr"))
                            .unwrap()
                            .append(section);
                    } else if change == "remove_cols" {
                        section.children.retain(|node| !node.is(&qn("w:cols")));
                    } else {
                        let columns = section.find_mut(&qn("w:cols")).unwrap();
                        if change == "gap" {
                            columns.set(&qn("w:space"), "1440");
                        } else {
                            columns.append(tex2word_ooxml::xml::el(
                                "w:col",
                                &[("w:w", "4000"), ("w:space", "720")],
                            ));
                        }
                    }
                }
                _ => unreachable!(),
            }
        });
        let error = read_docx(&edited, None).expect_err(change);
        assert!(
            error.to_string().contains("native column layout changed"),
            "{error}"
        );
        assert!(roundtrip::to_latex(&edited, true).is_err(), "{change}");
        assert!(roundtrip::to_latex(&edited, false)
            .unwrap()
            .unwrap()
            .contains(r"\onecolumn"));
        let archive = Archive::new(&edited).unwrap();
        let mut tree = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
        let unchanged = tree.clone();
        assert!(
            tex2word_ooxml::column_state::bind(tree.find_mut(&qn("w:body")).unwrap()).is_err(),
            "{change}"
        );
        assert_eq!(
            tree, unchanged,
            "binding must never repair an edited control: {change}"
        );
    }
}

#[test]
fn deleted_or_moved_source_markers_cannot_revive_column_declarations() {
    let converted = convert(
        r"\documentclass[twocolumn]{article}\begin{document}Alpha.\onecolumn Beta.\end{document}",
    );
    for change in ["delete", "move", "initial"] {
        let edited = edit_document_xml(&converted.docx, |tree| {
            let body = tree.find_mut(&qn("w:body")).unwrap();
            let position = body
                .children
                .iter()
                .position(|node| {
                    node.find(&qn("w:sdtPr"))
                        .and_then(|p| p.find(&qn("w:tag")))
                        .and_then(|t| t.get(&qn("w:val")))
                        .is_some_and(|tag| {
                            tag.starts_with(if change == "initial" {
                                "tex2word:initial-columns:"
                            } else {
                                "tex2word:column-change:"
                            })
                        })
                })
                .unwrap();
            let marker = body.children.remove(position);
            if change == "move" {
                body.insert(0, marker);
            }
        });
        let error = read_docx(&edited, None).expect_err(change);
        assert!(
            error.to_string().contains("native column layout changed"),
            "{error}"
        );
        assert!(roundtrip::to_latex(&edited, true).is_err(), "{change}");
    }
}

#[test]
fn moving_a_section_within_the_same_marker_interval_is_rejected() {
    let converted = convert(
        r"\documentclass[twocolumn]{article}\begin{document}Alpha.\par Beta.\onecolumn Gamma.\end{document}",
    );
    let edited = edit_document_xml(&converted.docx, |tree| {
        let body = tree.find_mut(&qn("w:body")).unwrap();
        let paragraphs = body
            .children
            .iter()
            .enumerate()
            .filter_map(|(index, node)| node.is(&qn("w:p")).then_some(index))
            .collect::<Vec<_>>();
        let properties = body.children[paragraphs[1]].find_mut(&qn("w:pPr")).unwrap();
        let index = properties
            .children
            .iter()
            .position(|node| node.is(&qn("w:sectPr")))
            .unwrap();
        let section = properties.children.remove(index);
        let first = &mut body.children[paragraphs[0]];
        if first.find(&qn("w:pPr")).is_none() {
            first.insert(0, tex2word_ooxml::xml::el("w:pPr", &[]));
        }
        first.find_mut(&qn("w:pPr")).unwrap().append(section);
    });
    let error = read_docx(&edited, None).unwrap_err();
    assert!(
        error.to_string().contains("native column layout changed"),
        "{error}"
    );
    assert!(roundtrip::to_latex(&edited, true).is_err());
}

#[test]
fn deleting_all_column_markers_cannot_resurrect_manifest_declarations() {
    let converted = convert(
        r"\documentclass[twocolumn]{article}\begin{document}Alpha.\onecolumn Beta.\end{document}",
    );
    let edited = edit_document_xml(&converted.docx, |tree| {
        tree.find_mut(&qn("w:body"))
            .unwrap()
            .children
            .retain(|node| {
                !node
                    .find(&qn("w:sdtPr"))
                    .and_then(|properties| properties.find(&qn("w:tag")))
                    .and_then(|tag| tag.get(&qn("w:val")))
                    .is_some_and(|tag| {
                        tag.starts_with("tex2word:initial-columns:")
                            || tag.starts_with("tex2word:column-change:")
                    })
            });
    });
    assert!(changes(&read_docx(&edited, None).unwrap()).is_empty());
    let error = roundtrip::to_latex(&edited, true).unwrap_err();
    assert!(
        error.to_string().contains("native column layout"),
        "{error}"
    );
    assert_eq!(
        changes(&roundtrip::recover_ir(&edited).unwrap().unwrap()),
        [1]
    );
    assert!(roundtrip::to_latex(&edited, false)
        .unwrap()
        .unwrap()
        .contains(r"\onecolumn"));
}

#[test]
fn prose_edits_and_equivalent_native_defaults_keep_column_recovery() {
    let converted = convert(
        r"\documentclass[twocolumn]{article}\begin{document}Alpha.\onecolumn Beta.\end{document}",
    );
    let edited = edit_document_xml(&converted.docx, |tree| {
        let body = tree.find_mut(&qn("w:body")).unwrap();
        let section = body.find_mut(&qn("w:sectPr")).unwrap();
        section.children.retain(|node| !node.is(&qn("w:type")));
        section.append(tex2word_ooxml::xml::el(
            "w:cols",
            &[("w:num", "01"), ("w:space", "720")],
        ));
        let first_section = body
            .children
            .iter_mut()
            .find(|node| node.is(&qn("w:p")))
            .unwrap()
            .find_mut(&qn("w:pPr"))
            .unwrap()
            .find_mut(&qn("w:sectPr"))
            .unwrap();
        let columns = first_section.find_mut(&qn("w:cols")).unwrap();
        columns.set(&qn("w:num"), "02");
        columns.set(&qn("w:equalWidth"), "true");
        columns.set(&qn("w:sep"), "off");
        columns.attrs.retain(|attribute| attribute.local != "space");
        let paragraph = body
            .children
            .iter_mut()
            .find(|node| node.is(&qn("w:p")))
            .unwrap();
        paragraph
            .children
            .iter_mut()
            .find(|node| node.is(&qn("w:r")))
            .unwrap()
            .find_mut(&qn("w:t"))
            .unwrap()
            .text = Some("Edited prose.".into());
    });
    let recovered = read_docx(&edited, None).unwrap();
    assert_eq!(changes(&recovered), [1]);
    assert!(
        matches!(&recovered.blocks[0], Block::Paragraph(p) if tex2word_ir::crossref::inline_text(&p.inlines) == "Edited prose.")
    );
    let latex = roundtrip::to_latex(&edited, true).unwrap().unwrap();
    assert!(
        latex.contains("Edited prose.") && latex.contains(r"\onecolumn"),
        "{latex}"
    );
}

#[test]
fn inserting_and_deleting_ordinary_paragraphs_keeps_native_column_boundaries() {
    let converted = convert(
        r"\documentclass[twocolumn]{article}\begin{document}Alpha.\par Beta.\onecolumn Gamma.\par Delta.\end{document}",
    );
    for edit in ["insert", "delete_first", "delete_after_change"] {
        let edited = edit_document_xml(&converted.docx, |tree| {
            let body = tree.find_mut(&qn("w:body")).unwrap();
            let paragraphs = body
                .children
                .iter()
                .enumerate()
                .filter_map(|(index, node)| node.is(&qn("w:p")).then_some(index))
                .collect::<Vec<_>>();
            if edit == "insert" {
                let paragraph = fromstring(br#"<w:p xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:r><w:t>Inserted paragraph.</w:t></w:r></w:p>"#).unwrap();
                body.insert(paragraphs[0] + 1, paragraph);
            } else {
                let index = paragraphs[if edit == "delete_first" { 0 } else { 2 }];
                assert!(
                    body.children[index].iter(Some(&qn("w:sectPr"))).is_empty(),
                    "the test must delete ordinary prose only"
                );
                body.children.remove(index);
            }
        });
        let recovered = read_docx(&edited, None).unwrap_or_else(|error| panic!("{edit}: {error}"));
        assert_eq!(recovered.meta.columns, 2);
        assert_eq!(changes(&recovered), [1]);
        let latex = roundtrip::to_latex(&edited, true).unwrap().unwrap();
        assert!(latex.contains(r"\onecolumn"), "{edit}: {latex}");
        match edit {
            "insert" => assert!(latex.contains("Inserted paragraph."), "{latex}"),
            "delete_first" => assert!(!latex.contains("Alpha."), "{latex}"),
            _ => assert!(!latex.contains("Gamma."), "{latex}"),
        }
    }
}

#[test]
fn moving_owned_boundary_paragraphs_or_markers_across_prose_is_rejected() {
    let converted = convert(
        r"\documentclass[twocolumn]{article}\begin{document}Alpha.\par Beta.\onecolumn Gamma.\par Delta.\end{document}",
    );
    for edit in [
        "move_carrier",
        "move_marker",
        "delete_carrier",
        "delete_owner",
        "delete_owner_end",
        "duplicate_owner",
    ] {
        let edited = edit_document_xml(&converted.docx, |tree| {
            let body = tree.find_mut(&qn("w:body")).unwrap();
            let paragraphs = body
                .children
                .iter()
                .enumerate()
                .filter_map(|(index, node)| node.is(&qn("w:p")).then_some(index))
                .collect::<Vec<_>>();
            match edit {
                "move_carrier" => {
                    let paragraph = body.children.remove(paragraphs[1]);
                    body.insert(paragraphs[0], paragraph);
                }
                "move_marker" => {
                    let index = body
                        .children
                        .iter()
                        .position(|child| {
                            child
                                .find(&qn("w:sdtPr"))
                                .and_then(|properties| properties.find(&qn("w:tag")))
                                .and_then(|tag| tag.get(&qn("w:val")))
                                .is_some_and(|tag| tag.starts_with("tex2word:column-change:"))
                        })
                        .unwrap();
                    let marker = body.children.remove(index);
                    let gamma = body
                        .children
                        .iter()
                        .enumerate()
                        .filter_map(|(index, node)| node.is(&qn("w:p")).then_some(index))
                        .nth(2)
                        .unwrap();
                    body.insert(gamma + 1, marker);
                }
                "delete_carrier" => {
                    body.children.remove(paragraphs[1]);
                }
                "duplicate_owner" => {
                    let owned = body.children[paragraphs[1]]
                        .children
                        .iter()
                        .filter(|child| {
                            child.is(&qn("w:bookmarkStart")) || child.is(&qn("w:bookmarkEnd"))
                        })
                        .cloned()
                        .collect::<Vec<_>>();
                    body.children[paragraphs[0]].children.extend(owned);
                }
                _ => {
                    let local = if edit == "delete_owner" {
                        "w:bookmarkStart"
                    } else {
                        "w:bookmarkEnd"
                    };
                    body.children[paragraphs[1]]
                        .children
                        .retain(|child| !child.is(&qn(local)));
                }
            }
        });
        let error = read_docx(&edited, None).expect_err(edit);
        assert!(
            error.to_string().contains("native column layout changed"),
            "{edit}: {error}"
        );
        assert!(roundtrip::to_latex(&edited, true).is_err(), "{edit}");
    }
}

#[test]
fn ordinary_paragraphs_can_split_or_merge_within_a_column_region() {
    let converted = convert(
        r"\documentclass[twocolumn]{article}\begin{document}Alpha. More.\par Beta.\par Carrier.\onecolumn Gamma.\end{document}",
    );
    for edit in ["split", "merge"] {
        let edited = edit_document_xml(&converted.docx, |tree| {
            let body = tree.find_mut(&qn("w:body")).unwrap();
            let paragraphs = body
                .children
                .iter()
                .enumerate()
                .filter_map(|(index, node)| node.is(&qn("w:p")).then_some(index))
                .collect::<Vec<_>>();
            if edit == "split" {
                body.children[paragraphs[0]]
                    .find_mut(&qn("w:r"))
                    .unwrap()
                    .find_mut(&qn("w:t"))
                    .unwrap()
                    .text = Some("Alpha.".into());
                let paragraph = fromstring(br#"<w:p xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:r><w:t>More.</w:t></w:r></w:p>"#).unwrap();
                body.insert(paragraphs[0] + 1, paragraph);
            } else {
                let paragraph = body.children.remove(paragraphs[1]);
                body.children[paragraphs[0]].children.extend(
                    paragraph
                        .children
                        .into_iter()
                        .filter(|child| !child.is(&qn("w:pPr"))),
                );
            }
        });
        let recovered = read_docx(&edited, None).unwrap_or_else(|error| panic!("{edit}: {error}"));
        assert_eq!(changes(&recovered), [1]);
        let latex = roundtrip::to_latex(&edited, true).unwrap().unwrap();
        assert!(
            latex.contains("Alpha.")
                && latex.contains("More.")
                && latex.contains("Beta.")
                && latex.contains(r"\onecolumn"),
            "{edit}: {latex}"
        );
        assert_eq!(
            recovered
                .blocks
                .iter()
                .filter(|block| matches!(block, Block::Paragraph(_)))
                .count(),
            if edit == "split" { 5 } else { 3 }
        );
    }
}

#[test]
fn paragraph_ownership_bookmarks_do_not_replace_source_labels() {
    let converted = convert(
        r"\documentclass[twocolumn]{article}\begin{document}Alpha.\onecolumn\section{Heading}\label{sec:real}\begin{equation}x=1\label{eq:real}\end{equation}\end{document}",
    );
    let recovered = read_docx(&converted.docx, None).unwrap();
    let latex = tex2word_latex::write_latex(&recovered).unwrap();
    assert!(
        latex.contains(r"\label{sec:real}") && latex.contains(r"\label{eq:real}"),
        "{latex}"
    );
    assert!(!latex.contains("Tex2WordColumnP2"), "{latex}");
}

#[test]
fn legacy_positional_bindings_remain_strict_and_are_never_rebound() {
    let mut body = fromstring(br#"<w:body xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:sdt><w:sdtPr><w:tag w:val="tex2word:initial-columns:1:2|I2@b0|SnextPage/2/1/0/720/@p1|C1:@b1|SnextPage/1/1/0/0/@b2|P2"/></w:sdtPr><w:sdtContent/></w:sdt><w:p><w:pPr><w:sectPr><w:cols w:num="2"/></w:sectPr></w:pPr><w:r><w:t>Alpha.</w:t></w:r></w:p><w:sdt><w:sdtPr><w:tag w:val="tex2word:column-change:1:1:"/></w:sdtPr><w:sdtContent/></w:sdt><w:p><w:r><w:t>Beta.</w:t></w:r></w:p><w:sectPr/></w:body>"#).unwrap();
    tex2word_ooxml::column_state::validate(&body).unwrap();
    tex2word_ooxml::column_state::bind(&mut body).unwrap();
    assert!(body.iter(Some(&qn("w:bookmarkStart"))).is_empty());
    body.insert(2, fromstring(br#"<w:p xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:r><w:t>Inserted paragraph.</w:t></w:r></w:p>"#).unwrap());
    assert!(tex2word_ooxml::column_state::validate(&body).is_err());
    assert!(tex2word_ooxml::column_state::bind(&mut body).is_err());
    assert!(body.iter(Some(&qn("w:bookmarkStart"))).is_empty());
}

#[test]
fn recorded_reverse_edits_distinguish_prose_from_native_column_boundaries() {
    let golden_root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tex2word-goldens/goldens");
    let output = std::env::var_os("TEX2WORD_TEST_ARTIFACT_DIR").map(std::path::PathBuf::from);
    if let Some(output) = &output {
        std::fs::create_dir_all(output).unwrap();
    }
    for case_id in ["fbcbe32195b64fc2", "f1b2c971c6da8b02"] {
        let captured =
            std::fs::read_to_string(golden_root.join("cases").join(case_id).join("case.json"))
                .unwrap();
        let case = tex2word_ir::json::parse(&captured).unwrap();
        let source = case
            .get("args")
            .unwrap()
            .get("source")
            .and_then(|value| value.as_str())
            .unwrap();
        let temporary = std::env::temp_dir().join(format!(
            "tex2word-column-state-{}-{case_id}",
            std::process::id()
        ));
        std::fs::create_dir_all(&temporary).unwrap();
        for (path, sha) in case
            .get("files")
            .and_then(|value| value.as_object())
            .unwrap()
        {
            let target = temporary.join(path);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(
                target,
                std::fs::read(golden_root.join("blobs").join(sha.as_str().unwrap())).unwrap(),
            )
            .unwrap();
        }
        let base = if case.get("base_dir").and_then(|value| value.as_str()) == Some("base") {
            temporary.join("base")
        } else {
            temporary.clone()
        };
        let converted =
            convert_source(source, &base.to_string_lossy(), &ConvertOptions::default()).unwrap();
        let archive = Archive::new(&converted.docx).unwrap();
        let xml = archive.read("word/document.xml").unwrap();
        let find = |needle: &[u8], from: usize| {
            xml[from..]
                .windows(needle.len())
                .position(|window| window == needle)
                .map(|index| index + from)
                .unwrap()
        };
        // Keep the exact byte-level edit from reverse_all.rs; paragraph identity
        // must never make its literal <w:p> search disappear or select a new p.
        let start = find(b"<w:p>", 0);
        let end = find(b"</w:p>", start) + 6;
        let tree = fromstring(&xml).unwrap();
        let first = tree
            .find(&qn("w:body"))
            .unwrap()
            .children
            .iter()
            .find(|child| child.is(&qn("w:p")))
            .unwrap();
        let carries_section = !first.iter(Some(&qn("w:sectPr"))).is_empty();
        assert_eq!(carries_section, case_id == "fbcbe32195b64fc2", "{case_id}");
        if let Some(output) = &output {
            std::fs::write(output.join(format!("{case_id}.docx")), &converted.docx).unwrap();
            std::fs::write(output.join(format!("{case_id}.document.xml")), &xml).unwrap();
        }
        for kind in ["insert", "delete"] {
            let edited_xml = if kind == "insert" {
                [
                    &xml[..end],
                    b"<w:p><w:r><w:t>Inserted paragraph.</w:t></w:r></w:p>",
                    &xml[end..],
                ]
                .concat()
            } else {
                [&xml[..start], &xml[end..]].concat()
            };
            let parts = archive
                .names()
                .into_iter()
                .map(|name| {
                    (
                        name.to_string(),
                        if name == "word/document.xml" {
                            edited_xml.clone()
                        } else {
                            archive.read(name).unwrap()
                        },
                    )
                })
                .collect::<Vec<_>>();
            let edited = tex2word_ooxml::zip::write(&parts);
            let recovered = roundtrip::to_latex(&edited, true);
            if let Some(output) = &output {
                std::fs::write(output.join(format!("{case_id}-{kind}.docx")), &edited).unwrap();
                let text = match &recovered {
                    Ok(Some(latex)) => latex.clone(),
                    other => format!("{other:?}"),
                };
                std::fs::write(output.join(format!("{case_id}-{kind}.tex")), text).unwrap();
            }
            eprintln!("case={case_id} first_paragraph_has_section={carries_section} edit={kind} success={}", recovered.is_ok());
            if carries_section {
                // Deletion removes sectPr. Insertion is between that native
                // section boundary and the source column declaration markers;
                // it must not be recovered on the old-column side by guessing.
                let error = recovered
                    .expect_err("native boundary edits must not be revived from source metadata");
                assert!(
                    error.to_string().contains("native column layout changed"),
                    "{case_id}/{kind}: {error}"
                );
            } else {
                let latex = recovered.unwrap().unwrap();
                assert_eq!(
                    latex.contains("Inserted paragraph."),
                    kind == "insert",
                    "{case_id}/{kind}: {latex}"
                );
                assert!(latex.contains(r"\onecolumn"), "{case_id}/{kind}: {latex}");
            }
        }
        std::fs::remove_dir_all(temporary).unwrap();
    }
}

#[test]
fn new_prose_cannot_activate_a_trailing_metadata_only_column_declaration() {
    let converted = convert(
        r"\documentclass[twocolumn]{article}\begin{document}Alpha.\onecolumn Beta.\twocolumn\end{document}",
    );
    let edited = edit_document_xml(&converted.docx, |tree| {
        let body = tree.find_mut(&qn("w:body")).unwrap();
        let marker = body
            .children
            .iter()
            .rposition(|child| {
                child
                    .find(&qn("w:sdtPr"))
                    .and_then(|properties| properties.find(&qn("w:tag")))
                    .and_then(|tag| tag.get(&qn("w:val")))
                    .is_some_and(|tag| tag.starts_with("tex2word:column-change:"))
            })
            .unwrap();
        body.insert(marker + 1, fromstring(br#"<w:p xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:r><w:t>New trailing prose.</w:t></w:r></w:p>"#).unwrap());
    });
    let error = roundtrip::to_latex(&edited, true).expect_err(
        "a metadata-only declaration cannot change the native column count of new prose",
    );
    assert!(
        error.to_string().contains("native column layout changed"),
        "{error}"
    );
}

#[test]
fn new_prose_before_an_existing_section_carrier_keeps_its_column_region() {
    let converted = convert(
        r"\documentclass[twocolumn]{article}\begin{document}Alpha.\onecolumn Beta.\end{document}",
    );
    let edited = edit_document_xml(&converted.docx, |tree| {
        let body = tree.find_mut(&qn("w:body")).unwrap();
        let first = body
            .children
            .iter()
            .position(|child| child.is(&qn("w:p")))
            .unwrap();
        body.insert(first, fromstring(br#"<w:p xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:r><w:t>New leading prose.</w:t></w:r></w:p>"#).unwrap());
    });
    let recovered = roundtrip::to_latex(&edited, true).unwrap().unwrap();
    assert!(
        recovered.find("New leading prose.").unwrap() < recovered.find(r"\onecolumn").unwrap(),
        "{recovered}"
    );
}
