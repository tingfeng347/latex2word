//! Source widetext must remain an explicit region, including its editable body.

use tex2word::{convert_source, roundtrip, ConvertOptions};
use tex2word_ir::{
    walk, Block, Comment, Document, FromJson, Inline, LayoutRegion, Paragraph, ToJson,
};
use tex2word_ooxml::{parse::fromstring, xml::qn, zip::Archive};

const SOURCE: &str = r"\documentclass[twocolumn]{article}
\begin{document}
Before \eqref{eq:wide}.
\begin{equation}a=1\end{equation}
\begin{widetext}
Wide prose with a note\footnote{Note inside the wide region.} and \eqref{eq:wide}.
\begin{equation}E=mc^2\label{eq:wide}\end{equation}
\end{widetext}
After the wide region.
\begin{equation}b=2\end{equation}
\end{document}";

#[test]
fn source_widetext_has_a_real_region_and_restores_column_equation_widths() {
    let result = convert_source(SOURCE, ".", &ConvertOptions::default()).unwrap();
    let doc = roundtrip::recover_ir(&result.docx).unwrap().unwrap();
    let json = doc.to_json();
    let blocks = json.get("blocks").unwrap().as_array().unwrap();
    let regions: Vec<_> = blocks
        .iter()
        .filter(|b| b.get("@type").and_then(|v| v.as_str()) == Some("LayoutRegion"))
        .collect();
    assert_eq!(regions.len(), 1, "source widetext must not be flattened");
    assert_eq!(regions[0].get("columns").and_then(|v| v.as_i64()), Some(1));
    assert_eq!(
        regions[0]
            .get("source_environment")
            .and_then(|v| v.as_str()),
        Some("widetext")
    );
    let archive = Archive::new(&result.docx).unwrap();
    let root = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let widths: Vec<Vec<i64>> = root
        .iter(Some(&qn("w:tabs")))
        .iter()
        .map(|tabs| tabs.findall(&qn("w:tab")))
        .map(|tabs| {
            tabs.iter()
                .map(|tab| tab.get(&qn("w:pos")).unwrap().parse().unwrap())
                .collect()
        })
        .collect();
    assert_eq!(
        widths,
        vec![vec![2160, 4320], vec![4680, 9360], vec![2160, 4320]]
    );
    assert_eq!(root.iter(Some(&qn("m:oMath"))).len(), 3);
    assert!(tex2word_validate::validate_docx(&result.docx)
        .unwrap()
        .is_empty());
    let regions: Vec<_> = root
        .iter(Some(&qn("w:sdt")))
        .into_iter()
        .filter(|sdt| {
            sdt.find(&qn("w:sdtPr"))
                .and_then(|pr| pr.find(&qn("w:tag")))
                .and_then(|tag| tag.get(&qn("w:val")))
                == Some("tex2word:layout:widetext:1")
        })
        .collect();
    assert_eq!(regions.len(), 1);
    assert!(
        regions[0].iter(Some(&qn("w:sectPr"))).is_empty(),
        "section changes must stay outside the SDT"
    );
    assert_eq!(root.iter(Some(&qn("w:sectPr"))).len(), 3);
}

fn region(blocks: Vec<Block>) -> Block {
    Block::LayoutRegion(LayoutRegion {
        blocks,
        source_environment: "widetext".into(),
        columns: 1,
    })
}

fn paragraph(text: &str) -> Block {
    Block::Paragraph(Paragraph {
        inlines: vec![Inline::text(text)],
        ..Default::default()
    })
}

#[test]
fn bibliography_inside_a_source_region_keeps_its_position_and_entries() {
    let source = r"\documentclass[twocolumn]{article}\begin{document}
Before \cite{inside}.
\begin{widetext}
Wide text \cite{inside}.
\begin{thebibliography}{1}\bibitem{inside}Reference inside the wide region.\end{thebibliography}
\end{widetext}
After the references.\end{document}";
    let converted = convert_source(
        source,
        ".",
        &ConvertOptions {
            citation_mode: "zotero".into(),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        !converted
            .document
            .blocks
            .iter()
            .any(|block| matches!(block, Block::Bibliography(_))),
        "filling a region bibliography must not append one at the document end"
    );
    let Block::LayoutRegion(region) = &converted.document.blocks[1] else {
        panic!("expected region between the surrounding prose")
    };
    let Block::Bibliography(bibliography) = &region.blocks[1] else {
        panic!("expected bibliography after the wide prose")
    };
    assert_eq!(bibliography.entries.len(), 1);
    assert_eq!(bibliography.entries[0].id, "inside");
    let archive = Archive::new(&converted.docx).unwrap();
    let xml = archive.read("word/document.xml").unwrap();
    let root = fromstring(&xml).unwrap();
    let layout = root
        .iter(Some(&qn("w:sdt")))
        .into_iter()
        .find(|sdt| {
            sdt.find_path(&[&qn("w:sdtPr"), &qn("w:tag")])
                .and_then(|tag| tag.get(&qn("w:val")))
                == Some("tex2word:layout:widetext:1")
        })
        .unwrap();
    assert!(layout.iter(Some(&qn("w:t"))).iter().any(|text| text
        .text
        .as_deref()
        .is_some_and(|text| text.contains("Reference inside the wide region."))));
    let text = String::from_utf8(xml).unwrap();
    assert_eq!(text.matches("ADDIN ZOTERO_ITEM CSL_CITATION").count(), 2);
    assert_eq!(text.matches("ADDIN ZOTERO_BIBL").count(), 1);
    assert!(
        text.find("Reference inside the wide region.").unwrap()
            < text.find("After the references.").unwrap()
    );
}

#[test]
fn region_bibliography_supplies_live_zotero_citation_data() {
    use tex2word_backend::{DocumentWriter, WriterOptions};
    use tex2word_ir::{Bibliography, CSLItem, Cite, ConversionReport};
    let doc = Document {
        blocks: vec![
            Block::Paragraph(Paragraph {
                inlines: vec![Inline::Cite(Cite {
                    keys: vec!["inside".into()],
                    rendered: Some("[1]".into()),
                    ..Default::default()
                })],
                ..Default::default()
            }),
            region(vec![Block::Bibliography(Bibliography {
                entries: vec![CSLItem {
                    id: "inside".into(),
                    ..Default::default()
                }],
                style: "numeric".into(),
                ..Bibliography::default()
            })]),
        ],
        ..Default::default()
    };
    let mut report = ConversionReport::default();
    let xml = DocumentWriter::new(
        &mut report,
        WriterOptions {
            citation_mode: "zotero".into(),
            ..Default::default()
        },
    )
    .build(&doc)
    .unwrap();
    let xml = String::from_utf8(xml).unwrap();
    assert!(
        xml.contains("ADDIN ZOTERO_ITEM CSL_CITATION"),
        "a region bibliography must supply live field item data"
    );
    assert!(xml.contains("itemData"));
}

#[test]
fn body_region_reuses_plain_prose_indent_and_run_in_layout_only_at_body_level() {
    use tex2word_backend::{DocumentWriter, WriterOptions};
    use tex2word_ir::{ConversionReport, Heading, Quote};
    let blocks = vec![
        paragraph("Opening prose."),
        Block::Heading(Heading {
            level: 4,
            inlines: vec![Inline::text("Run in.")],
            ..Default::default()
        }),
        paragraph("Following prose."),
    ];
    for indent in [0, 240, -240] {
        let build = |blocks: Vec<Block>| {
            let mut report = ConversionReport::default();
            let xml = DocumentWriter::new(
                &mut report,
                WriterOptions {
                    body_first_line_indent_twips: Some(indent),
                    run_in_heading_levels: vec![4],
                    columns: 2,
                    ..Default::default()
                },
            )
            .build(&Document {
                blocks,
                ..Default::default()
            })
            .unwrap();
            fromstring(&xml).unwrap()
        };
        let plain = build(blocks.clone());
        let scoped = build(vec![region(blocks.clone())]);
        let plain_paragraphs = plain.find(&qn("w:body")).unwrap().findall(&qn("w:p"));
        let scoped_paragraphs = scoped
            .find_path(&[&qn("w:body"), &qn("w:sdt"), &qn("w:sdtContent")])
            .unwrap()
            .findall(&qn("w:p"));
        assert_eq!(plain_paragraphs.len(), scoped_paragraphs.len());
        for (ordinary, wide) in plain_paragraphs.iter().zip(&scoped_paragraphs) {
            assert_eq!(
                ordinary.find(&qn("w:pPr")),
                wide.find(&qn("w:pPr")),
                "the same body sequence must retain paragraph defaults inside widetext"
            );
        }
        assert_eq!(scoped.iter(Some(&qn("w:specVanish"))).len(), 1);
        assert!(scoped
            .iter(Some(&qn("w:tag")))
            .iter()
            .any(|tag| tag.get(&qn("w:val")) == Some("tex2word:run-in-gap")));
        let nested = build(vec![Block::Quote(Quote {
            blocks: vec![region(blocks.clone())],
            ..Default::default()
        })]);
        assert!(nested.iter(Some(&qn("w:ind"))).is_empty());
        assert!(nested.iter(Some(&qn("w:specVanish"))).is_empty());
        assert!(!nested
            .iter(Some(&qn("w:tag")))
            .iter()
            .any(|tag| tag.get(&qn("w:val")) == Some("tex2word:run-in-gap")));
    }
}

#[test]
fn region_json_walk_and_crossrefs_include_notes_citations_and_targets() {
    let source = r"\documentclass[twocolumn]{article}
\begin{document}Before \eqref{eq:inside}.
\begin{widetext}Wide \cite{widekey} with \eqref{eq:inside} and note\footnote{Footnote text.}.
\begin{equation}x=1\label{eq:inside}\end{equation}
\end{widetext}
\begin{thebibliography}{1}\bibitem{widekey}Wide bibliography item.\end{thebibliography}
\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    assert!(!converted
        .report
        .entries
        .iter()
        .any(|e| e.message.contains("unresolved reference")));
    let doc = &converted.document;
    assert_eq!(Document::from_json(&doc.to_json()).unwrap(), *doc);
    let mut counts = [0, 0, 0, 0];
    walk::for_each_node(&doc.blocks, |node| match node {
        walk::NodeRef::Block(Block::LayoutRegion(_)) => counts[0] += 1,
        walk::NodeRef::Inline(Inline::Ref(reference)) => {
            counts[1] += 1;
            assert!(
                reference.bookmark.is_some(),
                "region reference must resolve"
            );
        }
        walk::NodeRef::Inline(Inline::Cite(_)) => counts[2] += 1,
        walk::NodeRef::Inline(Inline::Footnote(_)) => counts[3] += 1,
        _ => {}
    });
    assert_eq!(counts, [1, 2, 1, 1]);
    let mut edited = doc.clone();
    walk::inline_lists_mut(&mut edited.blocks, |inlines| {
        for inline in inlines {
            if let Inline::Text(text) = inline {
                text.value = text.value.replace("Footnote text.", "Walk changed note.");
            }
        }
    });
    assert!(edited.to_json().py_str().contains("Walk changed note."));
    let archive = Archive::new(&converted.docx).unwrap();
    let notes = String::from_utf8(archive.read("word/footnotes.xml").unwrap()).unwrap();
    assert!(notes.contains("Footnote text."));
}

#[test]
fn region_readback_and_reconcile_keep_word_edits_and_comments() {
    let source = r"\documentclass[twocolumn]{article}\begin{document}
Before.\begin{widetext}Wide editable original.\begin{equation}x=1\end{equation}\end{widetext}After.\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let members: Vec<_> = archive
        .names()
        .iter()
        .map(|name| {
            let bytes = archive.read(name).unwrap();
            let bytes = if *name == "word/document.xml" {
                String::from_utf8(bytes)
                    .unwrap()
                    .replace("Wide editable original.", "Wide editable changed.")
                    .into_bytes()
            } else {
                bytes
            };
            ((*name).to_string(), bytes)
        })
        .collect();
    let edited = tex2word_ooxml::zip::write(&members);
    let read = tex2word_frontend::docx_reader::read_docx(&edited, None).unwrap();
    assert!(read
        .blocks
        .iter()
        .any(|b| matches!(b, Block::LayoutRegion(_))));
    let latex = roundtrip::to_latex(&edited, true).unwrap().unwrap();
    assert!(latex.contains("Wide editable changed."));
    assert!(!latex.contains("Wide editable original."));
    assert!(latex.contains("\\begin{strip}"));
    let original = vec![region(vec![paragraph("Original.")])];
    let mut current = vec![region(vec![paragraph("Edited.")])];
    let Block::LayoutRegion(current_region) = &mut current[0] else {
        unreachable!()
    };
    let Block::Paragraph(p) = &mut current_region.blocks[0] else {
        unreachable!()
    };
    p.inlines.push(Inline::Comment(Comment {
        text: "Review inside region".into(),
        ..Default::default()
    }));
    let merged = roundtrip::reconcile_blocks(&original, &current);
    let json = merged[0].to_json().py_str();
    assert!(json.contains("Edited."));
    assert!(json.contains("Review inside region"));
}

#[test]
fn untrusted_sdt_tags_do_not_create_a_supported_region() {
    let converted = convert_source(SOURCE, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let members: Vec<_> = archive
        .names()
        .iter()
        .map(|name| {
            let bytes = archive.read(name).unwrap();
            let bytes = if *name == "word/document.xml" {
                String::from_utf8(bytes)
                    .unwrap()
                    .replace("tex2word:layout:widetext:1", "tex2word:layout:widetext:2")
                    .into_bytes()
            } else {
                bytes
            };
            ((*name).to_string(), bytes)
        })
        .collect();
    let docx = tex2word_ooxml::zip::write(&members);
    let read = tex2word_frontend::docx_reader::read_docx(&docx, None).unwrap();
    let mut count = 0;
    walk::for_each_node(&read.blocks, |node| {
        if matches!(node, walk::NodeRef::Block(Block::LayoutRegion(_))) {
            count += 1;
        }
    });
    assert_eq!(count, 0);
    assert!(read.to_json().py_str().contains("Wide prose"));
}

#[test]
fn unsafe_nested_regions_keep_content_but_never_insert_nested_section_breaks() {
    for body in [
        r"\begin{itemize}\item \begin{widetext}Kept region text.\end{widetext}\end{itemize}",
        r"\begin{tabular}{l}\begin{widetext}Kept region text.\end{widetext}\\\end{tabular}",
        r"Body\footnote{\begin{widetext}Kept region text.\end{widetext}}",
        r"\begin{widetext}Outer.\begin{widetext}Kept region text.\end{widetext}\end{widetext}",
    ] {
        let source = format!(
            r"\documentclass[twocolumn]{{article}}\begin{{document}}{body}\end{{document}}"
        );
        let converted = convert_source(&source, ".", &ConvertOptions::default()).unwrap();
        assert!(
            converted
                .report
                .entries
                .iter()
                .any(|e| e.construct == "layout-region" && e.message.contains("degraded")),
            "{body}: {:?}",
            converted.report.entries
        );
        let archive = Archive::new(&converted.docx).unwrap();
        let mut found = false;
        for part in ["word/document.xml", "word/footnotes.xml"] {
            if !archive.names().contains(&part) {
                continue;
            }
            let xml = archive.read(part).unwrap();
            found |= String::from_utf8_lossy(&xml).contains("Kept region text.");
            let root = fromstring(&xml).unwrap();
            for sdt in root.iter(Some(&qn("w:sdt"))) {
                assert!(sdt.iter(Some(&qn("w:sectPr"))).is_empty(), "{body}");
            }
            if part == "word/footnotes.xml" {
                assert!(root.iter(Some(&qn("w:sectPr"))).is_empty());
            }
        }
        assert!(found, "{body}: nested region content was lost");
        assert!(tex2word_latex::write_latex(&converted.document).is_err());
    }
}

#[test]
fn latex_export_has_an_explicit_layout_support_boundary() {
    let mut doc = Document {
        blocks: vec![region(vec![paragraph("Wide body.")])],
        ..Default::default()
    };
    let single = tex2word_latex::write_latex(&doc).unwrap();
    assert!(single.contains("Wide body."));
    assert!(!single.contains("strip"));
    doc.meta.columns = 2;
    let double = tex2word_latex::write_latex(&doc).unwrap();
    assert!(double.contains("\\documentclass[twocolumn]{article}"));
    assert!(double.contains("\\usepackage{cuted}"));
    assert!(double.contains("\\begin{strip}"));
    doc.meta.columns = 3;
    assert!(tex2word_latex::write_latex(&doc)
        .unwrap_err()
        .0
        .contains("one or two"));
    doc.meta.columns = 2;
    let Block::LayoutRegion(region) = &mut doc.blocks[0] else {
        unreachable!()
    };
    region.source_environment = "unknown".into();
    assert!(tex2word_latex::write_latex(&doc).is_err());
}

#[test]
fn native_region_widths_handle_single_three_and_adjacent_scopes() {
    use tex2word_backend::{DocumentWriter, WriterOptions};
    use tex2word_ir::{ConversionReport, MathBlock};
    let equation = || {
        Block::MathBlock(MathBlock {
            latex: "x=1".into(),
            numbered: true,
            env: "equation".into(),
            ..Default::default()
        })
    };
    for columns in [1, 3] {
        let doc = Document {
            blocks: vec![
                equation(),
                region(vec![equation()]),
                region(vec![]),
                region(vec![equation()]),
                equation(),
            ],
            ..Default::default()
        };
        let mut report = ConversionReport::default();
        let mut writer = DocumentWriter::new(
            &mut report,
            WriterOptions {
                columns,
                ..Default::default()
            },
        );
        let root = fromstring(&writer.build(&doc).unwrap()).unwrap();
        let width = (9360 - (columns - 1) * 720) / columns;
        let right_tabs: Vec<i64> = root
            .iter(Some(&qn("w:tabs")))
            .iter()
            .map(|tabs| {
                tabs.findall(&qn("w:tab"))[1]
                    .get(&qn("w:pos"))
                    .unwrap()
                    .parse()
                    .unwrap()
            })
            .collect();
        assert_eq!(right_tabs, vec![width, 9360, 9360, width]);
        assert!(report.warnings().is_empty());
        assert_eq!(
            root.iter(Some(&qn("w:sectPr"))).len(),
            if columns == 1 { 1 } else { 3 }
        );
        for sdt in root.iter(Some(&qn("w:sdt"))) {
            assert!(sdt.iter(Some(&qn("w:sectPr"))).is_empty());
        }
    }
    for (environment, columns) in [("widetext", 2), ("arbitrary", 1), ("widetext", 0)] {
        let doc = Document {
            blocks: vec![Block::LayoutRegion(LayoutRegion {
                blocks: vec![paragraph("Unknown region content.")],
                source_environment: environment.into(),
                columns,
            })],
            ..Default::default()
        };
        let mut report = ConversionReport::default();
        let mut writer = DocumentWriter::new(
            &mut report,
            WriterOptions {
                columns: 2,
                ..Default::default()
            },
        );
        let xml = writer.build(&doc).unwrap();
        assert!(String::from_utf8_lossy(&xml).contains("Unknown region content."));
        assert_eq!(
            fromstring(&xml).unwrap().iter(Some(&qn("w:sectPr"))).len(),
            1
        );
        assert_eq!(report.warnings().len(), 1);
        assert!(report.warnings()[0].message.contains("degraded"));
    }
}

#[test]
fn literal_widetext_example_is_not_a_layout_region() {
    let source = r"\documentclass{article}\begin{document}
\begin{verbatim}
\begin{widetext}A literal example.\end{widetext}
\end{verbatim}
\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let mut count = 0;
    walk::for_each_node(&converted.document.blocks, |node| {
        if matches!(node, walk::NodeRef::Block(Block::LayoutRegion(_))) {
            count += 1;
        }
    });
    assert_eq!(count, 0);
}

#[test]
fn inline_layout_requests_report_degradation_and_retain_text() {
    let source = r"\documentclass{article}\begin{document}\textbf{\begin{widetext}Inline content retained.\end{widetext}}\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    assert!(converted.report.entries.iter().any(
        |entry| entry.construct == "layout-region" && entry.message.contains("inline context")
    ));
    let archive = Archive::new(&converted.docx).unwrap();
    let xml = archive.read("word/document.xml").unwrap();
    assert!(String::from_utf8_lossy(&xml).contains("Inline content retained."));
    assert_eq!(
        fromstring(&xml).unwrap().iter(Some(&qn("w:sectPr"))).len(),
        1
    );
}

#[test]
fn latex_strip_notes_are_rejected_instead_of_silently_disappearing() {
    let converted = convert_source(SOURCE, ".", &ConvertOptions::default()).unwrap();
    let error = tex2word_latex::write_latex(&converted.document).unwrap_err();
    assert!(error.0.contains("cannot preserve notes"));
    let mut single = converted.document;
    single.meta.columns = 1;
    let latex = tex2word_latex::write_latex(&single).unwrap();
    assert!(latex.contains("Note inside the wide region."));
    assert!(latex.contains("\\footnote"));
}

#[test]
#[ignore = "requires TEX2WORD_TEST_TEX_ENGINE and an installed cuted package"]
fn emitted_latex_with_regions_compiles_in_the_actual_tex_engine() {
    let engine = std::env::var("TEX2WORD_TEST_TEX_ENGINE")
        .expect("set TEX2WORD_TEST_TEX_ENGINE to a pdflatex executable");
    for columns in [1, 2] {
        let result = convert_source(SOURCE, ".", &ConvertOptions::default()).unwrap();
        let mut doc = result.document;
        doc.meta.columns = columns;
        if columns == 2 {
            // The explicit error boundary above covers notes in strip; the
            // positive two-column compilation must use the supported subset.
            walk::inline_lists_mut(&mut doc.blocks, |inlines| {
                inlines.retain(|inline| !matches!(inline, Inline::Footnote(_) | Inline::Endnote(_)))
            });
        }
        let latex = tex2word_latex::write_latex(&doc).unwrap();
        println!("GENERATED LATEX ({columns} columns):\n{latex}");
        let directory = std::env::temp_dir().join(format!(
            "tex2word-widetext-compile-{}-{columns}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("main.tex"), &latex).unwrap();
        for pass in 1..=2 {
            let result = std::process::Command::new(&engine)
                .args([
                    "-interaction=nonstopmode",
                    "-halt-on-error",
                    "-no-shell-escape",
                    "main.tex",
                ])
                .current_dir(&directory)
                .output()
                .unwrap();
            println!(
                "COMPILER ({columns} columns, pass {pass}):\n{}\n{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            assert!(
                result.status.success(),
                "actual LaTeX compilation failed; files retained at {}",
                directory.display()
            );
        }
        assert!(std::fs::metadata(directory.join("main.pdf")).unwrap().len() > 0);
        if let Ok(artifact_directory) = std::env::var("TEX2WORD_TEST_ARTIFACT_DIR") {
            let artifact_directory = std::path::Path::new(&artifact_directory)
                .join(format!("latex-export-{columns}col"));
            std::fs::create_dir_all(&artifact_directory).unwrap();
            for name in ["main.tex", "main.pdf", "main.log"] {
                std::fs::copy(directory.join(name), artifact_directory.join(name)).unwrap();
            }
        }
        std::fs::remove_dir_all(directory).unwrap();
    }
}

#[test]
fn fixed_multicolumn_bodies_roundtrip_without_flattening() {
    for columns in [3, 4, 8] {
        let source = format!(
            r"\documentclass{{article}}\usepackage{{multicol}}\begin{{document}}\begin{{multicols}}{{{columns}}}First.\par Last.\end{{multicols}}\end{{document}}"
        );
        let result = convert_source(&source, ".", &ConvertOptions::default()).unwrap();
        for reconcile in [false, true] {
            let latex = roundtrip::to_latex(&result.docx, reconcile)
                .unwrap()
                .unwrap();
            assert!(latex.contains(r"\usepackage{multicol}"));
            assert!(latex.contains(&format!(r"\begin{{multicols}}{{{columns}}}")));
            assert_eq!(latex.matches(r"\end{multicols}").count(), 1);
            let doc = tex2word_frontend::parser::parse_document(&latex, ".", None)
                .unwrap()
                .0;
            assert_eq!(doc.meta.columns, columns);
            assert!(latex.contains("First.") && latex.contains("Last."));
        }
    }
}
