use std::path::PathBuf;
use tex2word_backend::{DocumentWriter, DocxPackage, WriterOptions};
use tex2word_frontend::{docx_reader::read_docx, parser::parse_document};
use tex2word_ir::{Block, ClassPage, ConversionReport, Document, Table};
use tex2word_ooxml::{
    parse::fromstring,
    xml::{qn, serialize, Element},
};

fn committee(document: &Document) -> &ClassPage {
    document
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::ClassPage(page) if page.source_command == "committee" => Some(page),
            _ => None,
        })
        .expect("audited source must yield one native committee")
}

#[test]
fn native_committee_merged_alignment_is_readable_and_survives_source_roundtrip() {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    for (option, position) in [
        ("", "center"),
        ("[c]", "center"),
        ("[t]", "top"),
        ("[b]", "bottom"),
    ] {
        let source = format!(
            r"\documentclass[degree=master]{{thuthesis}}\begin{{document}}
\begin{{committee}}\begin{{tabular}}{{lc}}
\multirow{option}{{2}}{{*}}{{Member}} & University first \\
& University second\end{{tabular}}\end{{committee}}After.\end{{document}}"
        );
        let (document, _) = parse_document(&source, directory.to_str().unwrap(), None).unwrap();
        let mut report = ConversionReport::default();
        let xml = DocumentWriter::new(&mut report, WriterOptions::default())
            .build(&document)
            .unwrap();
        let tree = fromstring(&xml).unwrap();
        let restarts: Vec<_> = tree
            .iter(Some(&qn("w:tc")))
            .into_iter()
            .filter(|cell| {
                cell.find(&qn("w:tcPr"))
                    .and_then(|properties| properties.find(&qn("w:vMerge")))
                    .and_then(|merge| merge.get(&qn("w:val")))
                    == Some("restart")
            })
            .collect();
        assert_eq!(restarts.len(), 1);
        let alignment = restarts[0]
            .find(&qn("w:tcPr"))
            .unwrap()
            .find(&qn("w:vAlign"))
            .unwrap();
        assert_eq!(alignment.get(&qn("w:val")), Some(position));
        let continuations: Vec<_> = tree
            .iter(Some(&qn("w:tc")))
            .into_iter()
            .filter(|cell| {
                cell.find(&qn("w:tcPr"))
                    .and_then(|properties| properties.find(&qn("w:vMerge")))
                    .is_some_and(|merge| merge.get(&qn("w:val")) != Some("restart"))
            })
            .collect();
        assert_eq!(continuations.len(), 1);
        assert_eq!(
            continuations[0]
                .find(&qn("w:tcPr"))
                .unwrap()
                .find(&qn("w:vAlign"))
                .unwrap()
                .get(&qn("w:val")),
            Some(position)
        );
        assert_eq!(
            tree.iter(Some(&qn("w:vAlign"))).len(),
            2,
            "ordinary cells must not gain overrides"
        );
        for manifest in [None, Some(&document)] {
            let bytes = DocxPackage {
                document_xml: xml.clone(),
                styles_xml: tex2word_backend::templates::load_styles_xml(),
                manifest: manifest.map(tex2word::roundtrip::build_manifest),
                ..Default::default()
            }
            .to_bytes();
            let current = read_docx(&bytes, None).unwrap();
            let table = committee(&current)
                .blocks
                .iter()
                .find_map(|block| match block {
                    Block::Table(table) => Some(table),
                    _ => None,
                })
                .unwrap();
            let cell = &table.rows[0].cells[0];
            assert_eq!(cell.rowspan, 2);
            assert_eq!(cell.vertical_align.as_deref(), Some(position));
            let latex = tex2word::roundtrip::to_latex(&bytes, true)
                .unwrap()
                .unwrap();
            let prefix = match position {
                "top" => r"\multirow[t]",
                "bottom" => r"\multirow[b]",
                _ => r"\multirow{",
            };
            assert!(latex.contains(prefix), "{latex}");
            for kept in ["Member", "University first", "University second", "After."] {
                assert!(latex.contains(kept), "{latex}");
            }
        }
    }
}

fn article() -> Document {
    parse_document(r"\documentclass{article}\usepackage{multirow}\begin{document}
Before.\begin{tabular}{rl}\multirow{2}{*}{Member} & First \\ & Second\end{tabular}After.\end{document}", ".", None).unwrap().0
}

fn table(document: &Document) -> &Table {
    document
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Table(table) => Some(table),
            _ => None,
        })
        .expect("native table must survive")
}

fn native_xml(document: &Document) -> Vec<u8> {
    DocumentWriter::new(&mut ConversionReport::default(), WriterOptions::default())
        .build(document)
        .unwrap()
}

fn package(xml: Vec<u8>, manifest: Option<&Document>) -> Vec<u8> {
    DocxPackage {
        document_xml: xml,
        styles_xml: tex2word_backend::templates::load_styles_xml(),
        manifest: manifest.map(tex2word::roundtrip::build_manifest),
        ..Default::default()
    }
    .to_bytes()
}

fn set_alignments(node: &mut Element, position: &str) {
    if node.is(&qn("w:vAlign")) {
        node.set(&qn("w:val"), position);
    }
    for child in &mut node.children {
        set_alignments(child, position);
    }
}

fn remove_alignments(node: &mut Element) {
    node.children.retain(|child| !child.is(&qn("w:vAlign")));
    for child in &mut node.children {
        remove_alignments(child);
    }
}

fn restart_properties(node: &mut Element) -> Option<&mut Element> {
    if node.is(&qn("w:tcPr"))
        && node
            .find(&qn("w:vMerge"))
            .and_then(|merge| merge.get(&qn("w:val")))
            == Some("restart")
    {
        return Some(node);
    }
    node.children.iter_mut().find_map(restart_properties)
}

#[test]
fn generic_reader_preserves_merged_cells_without_a_manifest_and_reconciliation_keeps_source_columns(
) {
    let original = article();
    for position in ["top", "center", "bottom"] {
        let mut tree = fromstring(&native_xml(&original)).unwrap();
        set_alignments(&mut tree, position);
        let xml = serialize(&tree).unwrap();
        for manifest in [None, Some(&original)] {
            let bytes = package(xml.clone(), manifest);
            let current = read_docx(&bytes, None).unwrap();
            let cell = &table(&current).rows[0].cells[0];
            assert_eq!(cell.rowspan, 2);
            assert_eq!(cell.vertical_align.as_deref(), Some(position));
            assert!(table(&current).rows[0].cells[1].vertical_align.is_none());
            let latex = tex2word::roundtrip::to_latex(&bytes, true)
                .unwrap()
                .unwrap();
            let prefix = match position {
                "top" => r"\multirow[t]",
                "bottom" => r"\multirow[b]",
                _ => r"\multirow{",
            };
            assert!(
                latex.contains(prefix),
                "current native position was replaced: {latex}"
            );
            if manifest.is_some() {
                assert!(latex.contains("{rl}"), "source colspec lost: {latex}");
            }
            for kept in ["Before.", "Member", "First", "Second", "After."] {
                assert!(latex.contains(kept), "{latex}");
            }
        }
    }
}

#[test]
fn committee_native_position_edit_is_not_replaced_by_the_old_manifest() {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    let original = parse_document(r"\documentclass[degree=master]{thuthesis}\begin{document}
\begin{committee}\begin{tabular}{lc}\multirow{2}{*}{Member} & First \\ & Second\end{tabular}\end{committee}After.\end{document}", directory.to_str().unwrap(), None).unwrap().0;
    for position in ["top", "bottom"] {
        let mut tree = fromstring(&native_xml(&original)).unwrap();
        set_alignments(&mut tree, position);
        let bytes = package(serialize(&tree).unwrap(), Some(&original));
        let latex = tex2word::roundtrip::to_latex(&bytes, true)
            .unwrap()
            .unwrap();
        let prefix = if position == "top" {
            r"\multirow[t]"
        } else {
            r"\multirow[b]"
        };
        assert!(
            latex.contains(prefix),
            "manifest restored the old center setting: {latex}"
        );
    }
}

#[test]
fn unsupported_duplicate_or_missing_native_alignment_cannot_be_silently_recovered_from_a_manifest()
{
    let original = article();
    for invalid in ["unknown", "duplicate", "missing"] {
        let mut tree = fromstring(&native_xml(&original)).unwrap();
        let properties = restart_properties(&mut tree).unwrap();
        match invalid {
            "unknown" => properties
                .find_mut(&qn("w:vAlign"))
                .unwrap()
                .set(&qn("w:val"), "both"),
            "duplicate" => properties.append(properties.find(&qn("w:vAlign")).unwrap().clone()),
            "missing" => {
                properties
                    .find_mut(&qn("w:vAlign"))
                    .unwrap()
                    .remove_attr(&qn("w:val"));
            }
            _ => unreachable!(),
        }
        let xml = serialize(&tree).unwrap();
        let error = read_docx(&package(xml.clone(), None), None).unwrap_err();
        assert!(error.is_native_table_error(), "{error:?}");
        assert!(
            tex2word::roundtrip::to_latex(&package(xml, Some(&original)), true).is_err(),
            "{invalid}: the old manifest must not overwrite an unsupported native setting"
        );
    }
}

#[test]
fn conflicting_continuation_alignment_is_rejected_instead_of_silently_discarded() {
    let original = article();
    let mut tree = fromstring(&native_xml(&original)).unwrap();
    restart_properties(&mut tree)
        .unwrap()
        .find_mut(&qn("w:vAlign"))
        .unwrap()
        .set(&qn("w:val"), "bottom");
    let xml = serialize(&tree).unwrap();
    assert!(read_docx(&package(xml.clone(), None), None)
        .unwrap_err()
        .is_native_table_error());
    assert!(tex2word::roundtrip::to_latex(&package(xml, Some(&original)), true).is_err());
}

#[test]
fn absent_native_alignment_means_top_for_a_legacy_merge_and_never_centers_ordinary_headers() {
    let mut original = article();
    let Block::Table(table) = original
        .blocks
        .iter_mut()
        .find(|block| matches!(block, Block::Table(_)))
        .unwrap()
    else {
        unreachable!();
    };
    table.rows[0].cells[0].vertical_align = None;
    table.rows[0].is_header = true;
    let xml = native_xml(&original);
    let tree = fromstring(&xml).unwrap();
    assert!(tree.iter(Some(&qn("w:vAlign"))).is_empty());
    let current = read_docx(&package(xml.clone(), None), None).unwrap();
    let recovered = self::table(&current);
    assert!(recovered.rows[0].is_header);
    assert_eq!(
        recovered.rows[0].cells[0].vertical_align.as_deref(),
        Some("top")
    );
    assert!(recovered.rows[0].cells[1].vertical_align.is_none());
    let latex = tex2word::roundtrip::to_latex(&package(xml, Some(&original)), true)
        .unwrap()
        .unwrap();
    assert!(
        latex.contains(r"\multirow{"),
        "missing native alignment must preserve the source's omitted position: {latex}"
    );
    assert!(
        !latex.contains(r"\multirow[t]"),
        "reader-inferred top must not override the source during roundtrip: {latex}"
    );
}

#[test]
fn absent_native_alignment_does_not_override_source_multirow_default() {
    let original = article();
    assert_eq!(
        table(&original).rows[0].cells[0].vertical_align.as_deref(),
        Some("center")
    );

    let mut tree = fromstring(&native_xml(&original)).unwrap();
    remove_alignments(&mut tree);
    let xml = serialize(&tree).unwrap();
    assert!(fromstring(&xml)
        .unwrap()
        .iter(Some(&qn("w:vAlign")))
        .is_empty());

    // A standalone OOXML read follows the format's default interpretation. In
    // roundtrip mode, the synthesized value must not masquerade as an explicit
    // native edit and replace the source command's centered default.
    let standalone = read_docx(&package(xml.clone(), None), None).unwrap();
    assert_eq!(
        table(&standalone).rows[0].cells[0]
            .vertical_align
            .as_deref(),
        Some("top")
    );

    let latex = tex2word::roundtrip::to_latex(&package(xml, Some(&original)), true)
        .unwrap()
        .unwrap();
    assert!(
        latex.contains(r"\multirow{2}{*}{Member}"),
        "inferred top alignment changed the source default: {latex}"
    );
    assert!(
        !latex.contains(r"\multirow[t]"),
        "missing native w:vAlign must not be treated as an explicit top edit: {latex}"
    );
}

fn two_dimensional_merge() -> Document {
    parse_document(
        r"\documentclass{article}\usepackage{multirow}\begin{document}
\begin{tabular}{ccc}\multicolumn{2}{c}{\multirow[t]{2}{*}{X}} & A \\ & & B\end{tabular}
\end{document}",
        ".",
        None,
    )
    .unwrap()
    .0
}

fn build_rejects_table_merge(document: &Document, context: &str) {
    let mut report = ConversionReport::default();
    let error = DocumentWriter::new(&mut report, WriterOptions::default())
        .build(document)
        .unwrap_err();
    assert!(
        error.0.contains("vertical table merge"),
        "{context}: {error}"
    );
    assert!(
        report
            .warnings()
            .iter()
            .any(|warning| warning.construct == "table-merge"),
        "{context}: {:?}",
        report.entries
    );
}

#[test]
fn missing_crossed_and_out_of_table_merge_continuations_are_rejected() {
    let mut missing = article();
    let Block::Table(table) = missing
        .blocks
        .iter_mut()
        .find(|block| matches!(block, Block::Table(_)))
        .unwrap()
    else {
        unreachable!();
    };
    table.rows[1].cells.clear();
    build_rejects_table_merge(&missing, "missing continuation slot");

    let mut crossed = article();
    let Block::Table(table) = crossed
        .blocks
        .iter_mut()
        .find(|block| matches!(block, Block::Table(_)))
        .unwrap()
    else {
        unreachable!();
    };
    table.rows[0].cells[0].rowspan = 1;
    table.rows[0].cells[1].rowspan = 2;
    table.rows[1].cells = vec![tex2word_ir::TableCell {
        colspan: 2,
        blocks: vec![Block::Paragraph(tex2word_ir::Paragraph {
            inlines: vec![tex2word_ir::Inline::text("must remain recoverable")],
            ..Default::default()
        })],
        ..Default::default()
    }];
    build_rejects_table_merge(&crossed, "spanning authored cell crosses active merge");
    let source = tex2word_latex::write_latex(&crossed).unwrap();
    assert!(source.contains("must remain recoverable"), "{source}");

    let mut beyond = article();
    let Block::Table(table) = beyond
        .blocks
        .iter_mut()
        .find(|block| matches!(block, Block::Table(_)))
        .unwrap()
    else {
        unreachable!();
    };
    table.rows[1].cells[1].rowspan = 2;
    build_rejects_table_merge(&beyond, "merge extends beyond final table row");
}

fn assert_two_dimensional_native_grid(xml: &[u8]) {
    let tree = fromstring(xml).unwrap();
    let tables = tree.iter(Some(&qn("w:tbl")));
    assert_eq!(tables.len(), 1);
    let table = tables[0];
    assert_eq!(
        table
            .find(&qn("w:tblGrid"))
            .unwrap()
            .findall(&qn("w:gridCol"))
            .len(),
        3
    );
    let rows = table.findall(&qn("w:tr"));
    assert_eq!(rows.len(), 2);
    for row in &rows {
        let mut column = 0;
        let cells = row.findall(&qn("w:tc"));
        assert_eq!(
            cells.len(),
            2,
            "two logical empty source slots must become one native continuation"
        );
        for cell in cells {
            let span = cell
                .find(&qn("w:tcPr"))
                .and_then(|pr| pr.find(&qn("w:gridSpan")))
                .and_then(|span| span.get(&qn("w:val")))
                .map(|value| value.parse::<usize>().unwrap())
                .unwrap_or(1);
            let text = cell
                .iter(Some(&qn("w:t")))
                .iter()
                .map(|node| node.text.as_deref().unwrap_or(""))
                .collect::<String>();
            if text == "B" {
                assert_eq!(column, 2, "B must remain in the third grid column");
            }
            column += span;
        }
        assert_eq!(
            column, 3,
            "native row span total must match the three-column grid"
        );
    }
    let last_text = rows[1]
        .iter(Some(&qn("w:t")))
        .iter()
        .map(|node| node.text.as_deref().unwrap_or(""))
        .collect::<String>();
    assert_eq!(last_text, "B");
}

#[test]
fn two_dimensional_merge_consumes_source_slots_and_native_spanning_placeholders() {
    let original = two_dimensional_merge();
    assert_eq!(
        table(&original).rows[1].cells.len(),
        3,
        "exercise separate source column placeholders"
    );
    let xml = native_xml(&original);
    assert_two_dimensional_native_grid(&xml);
    for manifest in [None, Some(&original)] {
        let bytes = package(xml.clone(), manifest);
        let current = read_docx(&bytes, None).unwrap();
        let recovered = table(&current);
        let owner = &recovered.rows[0].cells[0];
        assert_eq!((owner.colspan, owner.rowspan), (2, 2));
        assert_eq!(owner.vertical_align.as_deref(), Some("top"));
        assert_eq!(
            recovered.rows[1].cells[0].colspan, 2,
            "reader uses one spanning continuation slot"
        );
        assert_eq!(recovered.rows[1].cells.len(), 2);
        assert_two_dimensional_native_grid(&native_xml(&current));
        let latex = tex2word::roundtrip::to_latex(&bytes, true)
            .unwrap()
            .unwrap();
        let multirow = latex.find(r"\multirow[t]{2}{*}{X}").expect(&latex);
        let multicolumn = latex[..multirow].rfind(r"\multicolumn{2}{").expect(&latex);
        assert!(
            multicolumn < multirow,
            "multicolumn must be outermost so its omit begins the alignment cell: {latex}"
        );
        assert!(
            !latex.contains(r"\multirow[t]{2}{*}{\multicolumn"),
            "invalid TeX wrapper order: {latex}"
        );
        let reparsed = parse_document(&latex, ".", None).unwrap().0;
        assert_two_dimensional_native_grid(&native_xml(&reparsed));
    }
}

#[test]
fn overlapping_authored_continuation_content_is_rejected_without_silent_deletion() {
    let mut original = two_dimensional_merge();
    let Block::Table(table) = original
        .blocks
        .iter_mut()
        .find(|block| matches!(block, Block::Table(_)))
        .unwrap()
    else {
        unreachable!();
    };
    table.rows[1].cells[1].blocks = vec![Block::Paragraph(tex2word_ir::Paragraph {
        inlines: vec![tex2word_ir::Inline::text("Must never be discarded")],
        ..Default::default()
    })];
    let mut report = ConversionReport::default();
    let error = DocumentWriter::new(&mut report, WriterOptions::default())
        .build(&original)
        .unwrap_err();
    assert!(
        error.0.contains("overlaps authored cell content"),
        "{error}"
    );
    assert!(report
        .warnings()
        .iter()
        .any(|warning| warning.construct == "table-merge"));
    let source = tex2word_latex::write_latex(&original).unwrap();
    assert!(
        source.contains("Must never be discarded"),
        "the source IR must remain recoverable: {source}"
    );
}

#[test]
fn unsupported_continuation_formatting_is_rejected_without_silent_deletion() {
    for kind in ["shade", "border", "alignment"] {
        let mut original = article();
        let Block::Table(table) = original
            .blocks
            .iter_mut()
            .find(|block| matches!(block, Block::Table(_)))
            .unwrap()
        else {
            unreachable!();
        };
        let continuation = &mut table.rows[1].cells[0];
        match kind {
            "shade" => continuation.shade = Some("FF0000".into()),
            "border" => continuation.border_bottom = true,
            _ => continuation.vertical_align = Some("bottom".into()),
        }
        build_rejects_table_merge(&original, kind);
    }
}

#[test]
#[ignore = "requires TEX2WORD_TEST_TEX_ENGINE and an installed multirow package"]
fn two_dimensional_roundtrip_latex_compiles_in_the_actual_tex_engine() {
    let engine = std::env::var("TEX2WORD_TEST_TEX_ENGINE")
        .expect("set TEX2WORD_TEST_TEX_ENGINE to a pdflatex executable");
    let original = two_dimensional_merge();
    let xml = native_xml(&original);
    for (index, manifest) in [None, Some(&original)].into_iter().enumerate() {
        let latex = tex2word::roundtrip::to_latex(&package(xml.clone(), manifest), true)
            .unwrap()
            .unwrap();
        let directory = std::env::temp_dir().join(format!(
            "tex2word-multirow-compile-{}-{index}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("main.tex"), &latex).unwrap();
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
            "COMPILER (manifest={}):\n{}\n{}",
            manifest.is_some(),
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(
            result.status.success(),
            "actual roundtrip LaTeX compilation failed; files retained at {}",
            directory.display()
        );
        assert!(std::fs::metadata(directory.join("main.pdf")).unwrap().len() > 0);
        if let Ok(artifact_directory) = std::env::var("TEX2WORD_TEST_ARTIFACT_DIR") {
            let artifact_directory =
                PathBuf::from(artifact_directory).join(format!("multirow-latex-manifest-{index}"));
            std::fs::create_dir_all(&artifact_directory).unwrap();
            for name in ["main.tex", "main.pdf", "main.log"] {
                std::fs::copy(directory.join(name), artifact_directory.join(name)).unwrap();
            }
        }
        std::fs::remove_dir_all(directory).unwrap();
    }
}
