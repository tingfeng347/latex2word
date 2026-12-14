//! Editable listing grids in tcolorbox rasters and panel-local typography.

use super::{get_ppr, styled_paragraph, DocumentWriter};
use std::collections::HashMap;
use tex2word_ir::{Block, Figure};
use tex2word_ooxml::xml::{el, qn, sub, Element};

impl DocumentWriter<'_> {
    /// Restore an explicitly declared tcolorbox listing raster without
    /// guessing columns for ordinary sequences of listings. The frontend
    /// preserves the raster source but flattens its CodeBlocks, so only a
    /// single raster containing exclusively code has an unambiguous mapping.
    pub(super) fn code_raster(&mut self, block: &Figure, body: &mut Element) -> bool {
        if block.blocks.len() < 2
            || !block
                .blocks
                .iter()
                .all(|inner| matches!(inner, Block::CodeBlock(_)))
        {
            return false;
        }
        let raster =
            tex2word_ir::re::Regex::new(r"\\begin\s*\{tcbraster\}\s*\[(?P<options>[^\]]*)\]");
        let matches = raster.find_iter(&block.source);
        let [declaration] = matches.as_slice() else {
            return false;
        };
        let Some(columns) = declaration
            .name("options")
            .and_then(|options| {
                options.split(',').rev().find_map(|option| {
                    let (key, value) = option.split_once('=')?;
                    (key.trim() == "raster columns")
                        .then(|| {
                            value
                                .trim()
                                .trim_matches(['{', '}'])
                                .trim()
                                .parse::<usize>()
                                .ok()
                        })
                        .flatten()
                })
            })
            .filter(|columns| (2..=16).contains(columns))
        else {
            return false;
        };
        let width = self.text_width_emu / 635;
        let column_width = width / columns as i64;
        let widths: Vec<_> = (0..columns)
            .map(|i| column_width + i64::from((i as i64) < width % columns as i64))
            .collect();
        let mut table = el("w:tbl", &[]);
        let properties = sub(&mut table, "w:tblPr", &[]);
        sub(
            properties,
            "w:tblW",
            &[("w:w", &width.to_string()), ("w:type", "dxa")],
        );
        let borders = sub(properties, "w:tblBorders", &[]);
        for edge in ["top", "left", "bottom", "right", "insideH", "insideV"] {
            sub(borders, &format!("w:{edge}"), &[("w:val", "nil")]);
        }
        sub(properties, "w:tblLayout", &[("w:type", "fixed")]);
        let margins = sub(properties, "w:tblCellMar", &[]);
        for edge in ["top", "left", "bottom", "right"] {
            sub(
                margins,
                &format!("w:{edge}"),
                &[("w:w", "0"), ("w:type", "dxa")],
            );
        }
        let grid = sub(&mut table, "w:tblGrid", &[]);
        for width in &widths {
            sub(grid, "w:gridCol", &[("w:w", &width.to_string())]);
        }
        let listing_options = code_raster_listing_options(&block.source);
        if listing_options.iter().any(code_panel_uses_newtxtt_metrics) {
            self.report.info("code", "mapped declared newtxtt listing metrics to Courier New at 87% character width; glyph shapes may differ");
        }
        for (row_index, row) in block.blocks.chunks(columns).enumerate() {
            let mut tr = el("w:tr", &[]);
            // A LaTeX figure raster is one unbreakable float. Keep each row
            // intact and bind it to the following row; ordinary tables retain
            // their existing pagination behavior.
            sub(sub(&mut tr, "w:trPr", &[]), "w:cantSplit", &[]);
            for (index, width) in widths.iter().enumerate() {
                let mut cell = el("w:tc", &[]);
                let properties = sub(&mut cell, "w:tcPr", &[]);
                sub(
                    properties,
                    "w:tcW",
                    &[("w:w", &width.to_string()), ("w:type", "dxa")],
                );
                sub(properties, "w:vAlign", &[("w:val", "top")]);
                if let Some(Block::CodeBlock(code)) = row.get(index) {
                    self.code_block(code, &mut cell);
                    if let Some(options) = listing_options.get(row_index * columns + index) {
                        style_code_panel(&mut cell, options);
                    }
                } else {
                    // Word requires even an unused trailing cell to end in a paragraph.
                    cell.append(styled_paragraph("Normal"));
                }
                if (row_index + 1) * columns < block.blocks.len() {
                    for paragraph in &mut cell.children {
                        if paragraph.is(&qn("w:p")) {
                            let properties = get_ppr(paragraph);
                            if properties.find(&qn("w:keepNext")).is_none() {
                                sub(properties, "w:keepNext", &[]);
                            }
                        }
                    }
                }
                tr.append(cell);
            }
            table.append(tr);
        }
        body.append(table);
        true
    }
}

/// Internal listing tokens keep static tcolorbox presentation options next
/// to their source-order code blocks; no program text is parsed as markup.
fn code_raster_listing_options(source: &str) -> Vec<HashMap<String, String>> {
    let listing = tex2word_ir::re::Regex::new(
        r"\\twinputlisting(?![A-Za-z@])\s*(?:\[(?P<options>[^\]]*)\])?",
    );
    listing
        .find_iter(source)
        .iter()
        .map(|found| {
            let mut options = HashMap::new();
            let source = found.name("options").unwrap_or("");
            let mut depth = 0i64;
            let mut start = 0;
            for (offset, c) in source
                .char_indices()
                .chain(std::iter::once((source.len(), ',')))
            {
                match c {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    ',' if depth == 0 => {
                        if let Some((key, value)) = source[start..offset].split_once('=') {
                            options.insert(key.trim().to_string(), value.trim().to_string());
                        }
                        start = offset + 1;
                    }
                    _ => {}
                }
            }
            options
        })
        .collect()
}

fn code_panel_size(value: &str) -> Option<(i64, i64)> {
    let size = tex2word_ir::re::Regex::new(
        r"\\fontsize\s*\{\s*(?P<size>[0-9]+(?:\.[0-9]+)?)\s*\}\s*\{\s*(?P<leading>[0-9]+(?:\.[0-9]+)?)\s*\}",
    );
    let found = size.search(value)?;
    let points = found.name("size")?.parse::<f64>().ok()?;
    let leading = found.name("leading")?.parse::<f64>().ok()?;
    if !(0.5..=72.0).contains(&points) || !(0.5..=144.0).contains(&leading) {
        return None;
    }
    Some((
        (points * 2.0).round() as i64,
        (leading * 20.0).round() as i64,
    ))
}

fn code_panel_uses_newtxtt_metrics(options: &HashMap<String, String>) -> bool {
    options
        .get("fontupper")
        .and_then(|value| code_panel_size(value))
        .is_some()
        && options
            .get("fontfamily")
            .is_some_and(|family| family.trim().trim_matches(['{', '}']).trim() == "newtxtt")
}

/// newtxtt has a 0.525-em advance, while Courier New has a 0.6-em
/// advance. Converting TeX points to Word points gives 87.17%; OOXML's
/// integer-percent text scale is 87%. This preserves the declared font
/// size/leading and avoids an unavailable Consolas silently becoming a
/// proportional face. It is a metric fallback, not an identical font.
fn apply_newtxtt_metric_fallback(properties: &mut Element) {
    properties
        .children
        .retain(|child| !child.is(&qn("w:rFonts")) && !child.is(&qn("w:w")));
    sub(
        properties,
        "w:rFonts",
        &[
            ("w:ascii", "Courier New"),
            ("w:hAnsi", "Courier New"),
            ("w:eastAsia", "Courier New"),
            ("w:cs", "Courier New"),
            ("w:hint", "default"),
        ],
    );
    sub(properties, "w:w", &[("w:val", "87")]);
}

fn style_code_panel(cell: &mut Element, options: &HashMap<String, String>) {
    let code_size = options
        .get("fontupper")
        .and_then(|value| code_panel_size(value));
    let title_size = options
        .get("fonttitle")
        .and_then(|value| code_panel_size(value));
    let newtxtt_metrics = code_panel_uses_newtxtt_metrics(options);
    let highlighted: Vec<_> = options
        .get("highlightlines")
        .into_iter()
        .flat_map(|value| {
            value
                .trim()
                .trim_matches(['{', '}'])
                .split(',')
                .filter_map(|n| n.trim().parse::<usize>().ok())
        })
        .collect();
    let mut line_number = 0;
    for paragraph in &mut cell.children {
        if !paragraph.is(&qn("w:p")) {
            continue;
        }
        let code = paragraph
            .find_path(&[&qn("w:pPr"), &qn("w:pStyle")])
            .is_some_and(|style| style.get(&qn("w:val")) == Some("SourceCode"));
        if let Some((size, leading)) = if code { code_size } else { title_size } {
            let ppr = get_ppr(paragraph);
            ppr.children.retain(|child| !child.is(&qn("w:spacing")));
            sub(
                ppr,
                "w:spacing",
                &[
                    ("w:before", "0"),
                    ("w:after", "0"),
                    ("w:line", &leading.to_string()),
                    ("w:lineRule", "atLeast"),
                ],
            );
            if ppr.find(&qn("w:rPr")).is_none() {
                ppr.append(el("w:rPr", &[]));
            }
            let mark = ppr.find_mut(&qn("w:rPr")).unwrap();
            mark.children
                .retain(|child| !child.is(&qn("w:sz")) && !child.is(&qn("w:szCs")));
            sub(mark, "w:sz", &[("w:val", &size.to_string())]);
            sub(mark, "w:szCs", &[("w:val", &size.to_string())]);
            if code && newtxtt_metrics {
                apply_newtxtt_metric_fallback(mark);
            }
            paragraph.for_each_mut(&mut |run| {
                if run.is(&qn("w:r")) {
                    if run.find(&qn("w:rPr")).is_none() {
                        run.insert(0, el("w:rPr", &[]));
                    }
                    let rpr = run.find_mut(&qn("w:rPr")).unwrap();
                    rpr.children
                        .retain(|child| !child.is(&qn("w:sz")) && !child.is(&qn("w:szCs")));
                    sub(rpr, "w:sz", &[("w:val", &size.to_string())]);
                    sub(rpr, "w:szCs", &[("w:val", &size.to_string())]);
                    if code && newtxtt_metrics {
                        apply_newtxtt_metric_fallback(rpr);
                    }
                }
            });
        }
        if code {
            line_number += 1;
            if highlighted.contains(&line_number) {
                sub(
                    get_ppr(paragraph),
                    "w:shd",
                    &[("w:val", "clear"), ("w:fill", "FFFF00")],
                );
            }
        }
    }
    if options
        .get("title position")
        .is_some_and(|position| position.trim().trim_matches(['{', '}']).trim() == "bottom")
    {
        if let Some(index) = cell.children.iter().position(|paragraph| {
            paragraph
                .find_path(&[&qn("w:pPr"), &qn("w:pStyle")])
                .is_some_and(|style| style.get(&qn("w:val")) == Some("Caption"))
        }) {
            let title = cell.children.remove(index);
            cell.append(title);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{run, RunStyle, WriterOptions};
    use tex2word_ir::{
        CodeBlock, ConversionReport, Document, Emphasis, Inline, Link, Paragraph, Text,
    };
    use tex2word_ooxml::parse::fromstring;

    fn code(text: &str) -> Block {
        Block::CodeBlock(CodeBlock {
            text: text.into(),
            ..CodeBlock::default()
        })
    }

    fn render(source: &str, blocks: Vec<Block>) -> Element {
        let doc = Document {
            blocks: vec![Block::Figure(Figure {
                source: source.into(),
                blocks,
                caption: Some(vec![Inline::Text(Text {
                    value: "Code comparison".into(),
                })]),
                ..Figure::default()
            })],
            ..Document::default()
        };
        let original = doc.clone();
        let mut report = ConversionReport::default();
        let xml = DocumentWriter::new(&mut report, WriterOptions::default())
            .build(&doc)
            .unwrap();
        assert_eq!(doc, original, "layout must not alter recoverable source IR");
        fromstring(&xml).unwrap()
    }

    #[test]
    fn explicit_code_raster_preserves_native_lines_in_row_major_cells() {
        let root = render(
            r"\begin{figure}\begin{tcbraster}[raster columns=2,raster equal height=rows]\end{tcbraster}\end{figure}",
            vec![
                code("one\n  indented"),
                code("two"),
                code("three"),
                code("four"),
            ],
        );
        let tables = root.iter(Some(&qn("w:tbl")));
        assert_eq!(
            tables.len(),
            1,
            "an explicit raster must remain side by side"
        );
        let table = tables[0];
        let rows = table.findall(&qn("w:tr"));
        assert_eq!(rows.len(), 2);
        for (index, row) in rows.iter().enumerate() {
            assert!(row
                .find_path(&[&qn("w:trPr"), &qn("w:cantSplit")])
                .is_some());
            for paragraph in row.iter(Some(&qn("w:p"))) {
                assert_eq!(
                    paragraph
                        .find_path(&[&qn("w:pPr"), &qn("w:keepNext")])
                        .is_some(),
                    index == 0
                );
            }
        }
        let cells: Vec<_> = rows
            .iter()
            .flat_map(|row| row.findall(&qn("w:tc")))
            .collect();
        assert_eq!(cells.len(), 4);
        let texts: Vec<Vec<String>> = cells
            .iter()
            .map(|cell| {
                cell.findall(&qn("w:p"))
                    .iter()
                    .map(|p| {
                        p.iter(Some(&qn("w:t")))
                            .iter()
                            .filter_map(|t| t.text.as_deref())
                            .collect::<String>()
                    })
                    .collect()
            })
            .collect();
        assert_eq!(
            texts,
            vec![
                vec!["one", "  indented"],
                vec!["two"],
                vec!["three"],
                vec!["four"]
            ]
        );
        let grid = table.find(&qn("w:tblGrid")).unwrap();
        let widths: Vec<_> = grid
            .findall(&qn("w:gridCol"))
            .iter()
            .map(|c| c.get(&qn("w:w")).unwrap().parse::<i64>().unwrap())
            .collect();
        assert_eq!(widths.iter().sum::<i64>(), 9360);
        assert_eq!(
            table
                .find_path(&[&qn("w:tblPr"), &qn("w:tblLayout")])
                .unwrap()
                .get(&qn("w:type")),
            Some("fixed")
        );
        let sdt = root.iter(Some(&qn("w:sdtContent")))[0];
        assert!(
            sdt.children.last().unwrap().is(&qn("w:p")),
            "the figure caption follows the raster"
        );
    }

    #[test]
    fn an_incomplete_code_raster_row_ends_in_a_valid_empty_cell() {
        let root = render(
            r"\begin{tcbraster}[raster columns = {2}]\end{tcbraster}",
            vec![code("one"), code("two"), code("three")],
        );
        let rows = root.iter(Some(&qn("w:tr")));
        assert_eq!(rows.len(), 2);
        let cells = rows[1].findall(&qn("w:tc"));
        assert_eq!(cells.len(), 2);
        assert_eq!(cells[1].findall(&qn("w:p")).len(), 1);
        assert!(cells[1].iter(Some(&qn("w:t"))).is_empty());
    }

    #[test]
    fn code_without_an_explicit_supported_raster_stays_in_source_order() {
        for source in [
            "",
            r"\begin{tcbraster}[raster columns=invalid]\end{tcbraster}",
            r"\begin{tcbraster}[raster columns=0]\end{tcbraster}",
            r"\begin{tcbraster}[raster columns=2]\begin{tcbraster}[raster columns=2]\end{tcbraster}\end{tcbraster}",
        ] {
            let root = render(source, vec![code("one"), code("two")]);
            assert!(root.iter(Some(&qn("w:tbl"))).is_empty(), "{source}");
        }
        let root = render(
            r"\begin{tcbraster}[raster columns=2]\end{tcbraster}",
            vec![
                code("one"),
                Block::Paragraph(Paragraph {
                    inlines: vec![Inline::Text(Text {
                        value: "explanation".into(),
                    })],
                    ..Paragraph::default()
                }),
            ],
        );
        assert!(
            root.iter(Some(&qn("w:tbl"))).is_empty(),
            "mixed contents cannot be safely grouped by the flattened IR"
        );
    }

    #[test]
    fn raster_listing_typography_is_local_and_preserves_every_literal_line() {
        let root = render(
            r"\begin{tcbraster}[raster columns=2]\twinputlisting[fontupper={\fontsize{6}{7}},fonttitle={\fontsize{7}{8}},highlightlines={2}]{Panel A}{1}\twinputlisting[fontupper={\fontsize{8}{10}}]{Panel B}{2}\end{tcbraster}",
            vec![
                Block::CodeBlock(CodeBlock {
                    text: "one\n  two".into(),
                    caption: Some(vec![Inline::Text(Text {
                        value: "Panel A".into(),
                    })]),
                    caption_numbered: false,
                    ..CodeBlock::default()
                }),
                code("three"),
            ],
        );
        let cells = root.iter(Some(&qn("w:tc")));
        let paragraphs = cells[0].findall(&qn("w:p"));
        assert_eq!(
            paragraphs[0]
                .find_path(&[&qn("w:r"), &qn("w:rPr"), &qn("w:sz")])
                .unwrap()
                .get(&qn("w:val")),
            Some("14")
        );
        for paragraph in &paragraphs[1..] {
            assert_eq!(
                paragraph
                    .find_path(&[&qn("w:r"), &qn("w:rPr"), &qn("w:sz")])
                    .unwrap()
                    .get(&qn("w:val")),
                Some("12")
            );
            assert_eq!(
                paragraph
                    .find_path(&[&qn("w:pPr"), &qn("w:spacing")])
                    .unwrap()
                    .get(&qn("w:line")),
                Some("140")
            );
        }
        assert!(paragraphs[1]
            .find_path(&[&qn("w:pPr"), &qn("w:shd")])
            .is_none());
        assert_eq!(
            paragraphs[2]
                .find_path(&[&qn("w:pPr"), &qn("w:shd")])
                .unwrap()
                .get(&qn("w:fill")),
            Some("FFFF00")
        );
        assert_eq!(
            cells[1]
                .find_path(&[&qn("w:p"), &qn("w:r"), &qn("w:rPr"), &qn("w:sz")])
                .unwrap()
                .get(&qn("w:val")),
            Some("16")
        );
        let text: Vec<_> = root
            .iter(Some(&qn("w:t")))
            .into_iter()
            .filter_map(|t| t.text.as_deref())
            .collect();
        assert!(text.contains(&"  two"));
    }

    #[test]
    fn source_newtxtt_metrics_map_only_explicitly_sized_code_runs() {
        for (options, mapped) in [
            (r"fontfamily={newtxtt},fontupper={\fontsize{6}{7}}", true),
            (r"fontfamily={newtxtt}", false),
            (r"fontupper={\fontsize{6}{7}}", false),
            (r"fontfamily={other},fontupper={\fontsize{6}{7}}", false),
            (r"fontfamily={newtxtt},fontupper={unknown}", false),
        ] {
            let source = format!(
                r"\begin{{tcbraster}}[raster columns=2]\twinputlisting[{options},fonttitle={{\fontsize{{7}}{{8}}}}]{{Title}}{{1}}\twinputlisting{{Other}}{{2}}\end{{tcbraster}}"
            );
            let root = render(
                &source,
                vec![
                    Block::CodeBlock(CodeBlock {
                        text: "literal code\n  indented".into(),
                        caption: Some(vec![Inline::Text(Text {
                            value: "Title".into(),
                        })]),
                        caption_numbered: false,
                        ..CodeBlock::default()
                    }),
                    code("other"),
                ],
            );
            let cells = root.iter(Some(&qn("w:tc")));
            let paragraphs = cells[0].findall(&qn("w:p"));
            assert!(
                paragraphs[0].iter(Some(&qn("w:w"))).is_empty(),
                "titles retain their own face: {options}"
            );
            for paragraph in &paragraphs[1..] {
                let fonts = paragraph.find_path(&[&qn("w:r"), &qn("w:rPr"), &qn("w:rFonts")]);
                assert_eq!(fonts.is_some(), mapped, "{options}");
                if let Some(fonts) = fonts {
                    for slot in ["w:ascii", "w:hAnsi", "w:eastAsia", "w:cs"] {
                        assert_eq!(fonts.get(&qn(slot)), Some("Courier New"));
                    }
                    assert_eq!(fonts.get(&qn("w:hint")), Some("default"));
                    assert_eq!(
                        paragraph
                            .find_path(&[&qn("w:r"), &qn("w:rPr"), &qn("w:w")])
                            .unwrap()
                            .get(&qn("w:val")),
                        Some("87")
                    );
                    assert_eq!(
                        paragraph
                            .find_path(&[&qn("w:r"), &qn("w:rPr"), &qn("w:sz")])
                            .unwrap()
                            .get(&qn("w:val")),
                        Some("12")
                    );
                    assert_eq!(
                        paragraph
                            .find_path(&[&qn("w:pPr"), &qn("w:spacing")])
                            .unwrap()
                            .get(&qn("w:line")),
                        Some("140")
                    );
                }
            }
            assert!(
                cells[1].iter(Some(&qn("w:rFonts"))).is_empty(),
                "mapping does not leak to adjacent code"
            );
        }
    }

    #[test]
    fn a_bottom_title_styles_nested_hyperlinks_without_changing_their_targets() {
        let root = render(
            r"\begin{tcbraster}[raster columns=2]\twinputlisting[fonttitle={\fontsize{7}{8}},title position={bottom}]{Panel}{1}\twinputlisting{Other}{2}\end{tcbraster}",
            vec![
                Block::CodeBlock(CodeBlock {
                    text: "literal code".into(),
                    caption: Some(vec![Inline::Link(Link {
                        url: "https://example.test/panel".into(),
                        inlines: vec![Inline::Emphasis(Emphasis {
                            kind: "smallcaps".into(),
                            inlines: vec![Inline::Text(Text {
                                value: "Panel".into(),
                            })],
                        })],
                        ..Link::default()
                    })]),
                    caption_numbered: false,
                    ..CodeBlock::default()
                }),
                code("other code"),
            ],
        );
        let cells = root.iter(Some(&qn("w:tc")));
        let paragraphs = cells[0].findall(&qn("w:p"));
        assert_eq!(paragraphs[0].itertext(), "literal code");
        let title_text: String = paragraphs[1]
            .iter(Some(&qn("w:t")))
            .iter()
            .filter_map(|t| t.text.as_deref())
            .collect();
        assert_eq!(title_text, "Panel");
        assert!(paragraphs[1]
            .iter(Some(&qn("w:instrText")))
            .iter()
            .any(|instruction| {
                instruction
                    .text
                    .as_deref()
                    .is_some_and(|code| code.contains("https://example.test/panel"))
            }));
        let runs = paragraphs[1].iter(Some(&qn("w:r")));
        assert!(!runs.is_empty());
        for run in runs {
            assert_eq!(
                run.find_path(&[&qn("w:rPr"), &qn("w:sz")])
                    .unwrap()
                    .get(&qn("w:val")),
                Some("14")
            );
            if !run.findall(&qn("w:t")).is_empty() {
                assert!(run.find_path(&[&qn("w:rPr"), &qn("w:smallCaps")]).is_some());
            }
        }
        // Word also allows actual nested w:hyperlink runs, unlike the
        // HYPERLINK fields emitted above; apply the same local typography.
        let mut cell = el("w:tc", &[]);
        let mut caption = styled_paragraph("Caption");
        let link = sub(&mut caption, "w:hyperlink", &[("r:id", "rIdLink")]);
        link.append(run(
            "Nested title",
            &RunStyle::default().with_flag("smallcaps"),
        ));
        cell.append(caption);
        style_code_panel(
            &mut cell,
            &HashMap::from([("fonttitle".into(), r"\fontsize{7}{8}".into())]),
        );
        let link = cell.iter(Some(&qn("w:hyperlink")))[0];
        assert_eq!(link.get(&qn("r:id")), Some("rIdLink"));
        assert_eq!(
            link.find_path(&[&qn("w:r"), &qn("w:rPr"), &qn("w:sz")])
                .unwrap()
                .get(&qn("w:val")),
            Some("14")
        );
    }
}
