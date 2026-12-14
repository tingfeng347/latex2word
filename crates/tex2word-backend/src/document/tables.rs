//! Table geometry, borders, and the vertical merge contract.

mod natural;

use super::{set_align, styled_paragraph, suppress_first_line_indent, DocumentWriter};
use std::collections::HashMap;
use tex2word_ir::{Block, Inline, Table, TableCell};
use tex2word_ooxml::native_controls::TOP_TABLE_SDT_PREFIX;
use tex2word_ooxml::xml::{el, qn, sub, Element};

impl DocumentWriter<'_> {
    pub(super) fn table(&mut self, block: &Table, body: &mut Element) {
        let root = body.is(&qn("w:body"));
        let table = self.table_element(block, root);
        // Adjacent native tables can be imported as a single grid using the
        // last table's width. Only separate pairs affected by our new widths.
        if root
            && body.children.last().is_some_and(|previous| {
                previous.is(&qn("w:tbl"))
                    && (has_preferred_width(previous) || has_preferred_width(&table))
            })
        {
            let paragraph = sub(body, "w:p", &[]);
            let properties = sub(paragraph, "w:pPr", &[]);
            sub(
                properties,
                "w:spacing",
                &[
                    ("w:before", "0"),
                    ("w:after", "0"),
                    ("w:line", "1"),
                    ("w:lineRule", "exact"),
                ],
            );
        }
        body.append(table);
        if let Some(caption) = &block.caption {
            let c = self.caption(
                "Table",
                caption,
                block.label.as_deref(),
                None,
                block.caption_numbered,
            );
            body.append(c);
        }
    }

    pub(super) fn top_table(&mut self, block: &Table, body: &mut Element) {
        let mut sdt = el("w:sdt", &[]);
        let properties = sub(&mut sdt, "w:sdtPr", &[]);
        let numbered = if block.caption_numbered { "1" } else { "0" };
        let tag = format!("{TOP_TABLE_SDT_PREFIX}{numbered}");
        sub(properties, "w:tag", &[("w:val", &tag)]);
        let content = sub(&mut sdt, "w:sdtContent", &[]);
        if let Some(caption) = &block.caption {
            content.append(self.caption(
                "Table",
                caption,
                block.label.as_deref(),
                None,
                block.caption_numbered,
            ));
        }
        content.append(self.table_element(block, true));
        body.append(sdt);
    }

    fn table_element(&mut self, block: &Table, root: bool) -> Element {
        let mut tbl = el("w:tbl", &[]);
        let ncols = block
            .rows
            .iter()
            .map(|r| r.cells.iter().map(|c| c.colspan).sum::<i64>())
            .max()
            .unwrap_or(1);
        let text_width_twips = self.text_width_emu / 635;
        let infer_merged_widths = !block.layout
            && block
                .rows
                .iter()
                .any(|row| row.cells.iter().any(|cell| cell.colspan > 1))
            && (0..ncols.max(0) as usize).any(|column| {
                block
                    .colwidths
                    .get(column)
                    .copied()
                    .flatten()
                    .is_none_or(|width| width == 0.0)
            });
        let mut widths: Vec<Option<i64>>;
        let mut cell_margin_twips = 108;
        {
            let tpr = sub(&mut tbl, "w:tblPr", &[]);
            if block.layout {
                // side-by-side minipages: a borderless grid spanning the column
                sub(tpr, "w:tblW", &[("w:w", "5000"), ("w:type", "pct")]);
                let borders = sub(tpr, "w:tblBorders", &[]);
                for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
                    sub(borders, &format!("w:{side}"), &[("w:val", "nil")]);
                }
                let col_tw = (self.text_width_emu as f64 / 635.0 / ncols.max(1) as f64) as i64;
                widths = vec![Some(col_tw); ncols.max(0) as usize];
            } else {
                if let Some(grid) = root
                    .then(|| {
                        natural::widths(block, &self.preamble, text_width_twips, cell_margin_twips)
                    })
                    .flatten()
                {
                    let total = grid.iter().sum::<i64>();
                    sub(
                        tpr,
                        "w:tblW",
                        &[("w:w", &total.to_string()), ("w:type", "dxa")],
                    );
                    widths = grid.into_iter().map(Some).collect();
                } else {
                    sub(tpr, "w:tblW", &[("w:w", "0"), ("w:type", "auto")]);
                    // p{width} column widths -> twips (dxa); 914400 EMU = 1440 twips
                    widths = block
                        .colwidths
                        .iter()
                        .map(|w| w.filter(|w| *w != 0.0).map(|w| (w / 635.0) as i64))
                        .collect();
                }
                let borders = sub(tpr, "w:tblBorders", &[]);
                for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
                    if block.booktabs {
                        sub(borders, &format!("w:{side}"), &[("w:val", "nil")]);
                    } else {
                        sub(
                            borders,
                            &format!("w:{side}"),
                            &[("w:val", "single"), ("w:sz", "4"), ("w:color", "auto")],
                        );
                    }
                }
            }
            if let Some(alignment) = block
                .align
                .as_deref()
                .filter(|alignment| matches!(*alignment, "left" | "center" | "right"))
            {
                // CT_TblPr orders jc after tblW and before tblBorders.
                tpr.insert(1, el("w:jc", &[("w:val", alignment)]));
            }
            if infer_merged_widths {
                // Give every column in a merged table a common measurable
                // grid. Without it some readers assign a spanning header the
                // width of one cell, despite its correct gridSpan.
                widths.resize(ncols.max(0) as usize, None);
                let fixed_width: i64 = widths.iter().flatten().sum();
                let auto_columns = widths.iter().filter(|width| width.is_none()).count() as i64;
                let remaining_width = (text_width_twips - fixed_width).max(auto_columns);
                let auto_width = remaining_width / auto_columns;
                let mut remainder = remaining_width % auto_columns;
                for width in &mut widths {
                    if width.is_none() {
                        *width = Some(auto_width + i64::from(remainder > 0));
                        remainder = (remainder - 1).max(0);
                    }
                }
                // Preserve at least 90% of even a narrow column for its
                // content. The normal 108-twip side margins can consume nearly
                // half of a dense numeric column and split editable numbers.
                cell_margin_twips = widths.iter().flatten().min().copied().unwrap_or(2160) / 20;
                cell_margin_twips = cell_margin_twips.min(108);
                let margins = sub(tpr, "w:tblCellMar", &[]);
                for side in ["left", "right"] {
                    sub(
                        margins,
                        &format!("w:{side}"),
                        &[("w:w", &cell_margin_twips.to_string()), ("w:type", "dxa")],
                    );
                }
            }
        }
        {
            let grid = sub(&mut tbl, "w:tblGrid", &[]);
            for i in 0..ncols.max(0) as usize {
                match widths.get(i).copied().flatten().filter(|w| *w != 0) {
                    Some(w) => {
                        sub(grid, "w:gridCol", &[("w:w", &w.to_string())]);
                    }
                    None => {
                        sub(grid, "w:gridCol", &[]);
                    }
                }
            }
        }
        // vertical-merge continuations keyed by starting column index ->
        // (rows still to merge, vertical grid span, proven vertical alignment)
        let fixed_width: i64 = widths.iter().flatten().sum();
        let auto_columns = (0..ncols.max(0) as usize)
            .filter(|&i| widths.get(i).copied().flatten().is_none())
            .count();
        let auto_width = if auto_columns > 0 {
            ((text_width_twips - fixed_width).max(0) / auto_columns as i64).max(1)
        } else {
            0
        };
        let mut vmerge_pending: HashMap<i64, (i64, i64, Option<&str>)> = HashMap::new();
        for row in &block.rows {
            let mut tr = el("w:tr", &[]);
            if row.is_header {
                let trpr = sub(&mut tr, "w:trPr", &[]);
                sub(trpr, "w:tblHeader", &[]); // repeat header on each page
            }
            let mut col: i64 = 0;
            let mut cell_index = 0;
            while cell_index < row.cells.len() {
                let cell = &row.cells[cell_index];
                if let Some(&(remaining, merged_colspan, vertical_align)) = vmerge_pending.get(&col)
                {
                    if remaining > 0 {
                        let consumed =
                            merge_placeholder_count(&row.cells[cell_index..], merged_colspan)
                                .expect("table merge placeholders were validated before export");
                        merge_continue_cell(&mut tr, merged_colspan, vertical_align);
                        vmerge_pending.insert(col, (remaining - 1, merged_colspan, vertical_align));
                        cell_index += consumed;
                        col += merged_colspan;
                        continue;
                    }
                }
                let span_w: i64 = (col..col + cell.colspan)
                    .filter(|&c| c >= 0 && (c as usize) < widths.len())
                    .map(|c| widths[c as usize].unwrap_or(0))
                    .sum();
                let available_width: i64 = (col..col + cell.colspan)
                    .map(|c| {
                        widths
                            .get(c as usize)
                            .copied()
                            .flatten()
                            .unwrap_or(auto_width)
                    })
                    .sum();
                self.table_cell(
                    &mut tr,
                    cell,
                    if span_w != 0 { Some(span_w) } else { None },
                    available_width,
                    cell_margin_twips,
                );
                if block.booktabs {
                    if let Some(cell_xml) = tr.children.last_mut() {
                        if row.rule_above {
                            set_table_cell_border(cell_xml, "top", "8");
                        }
                        if row.rule_below {
                            set_table_cell_border(cell_xml, "bottom", "6");
                        }
                    }
                }
                if cell.rowspan > 1 {
                    let vertical_align = cell
                        .vertical_align
                        .as_deref()
                        .filter(|value| matches!(*value, "top" | "center" | "bottom"));
                    vmerge_pending.insert(col, (cell.rowspan - 1, cell.colspan, vertical_align));
                }
                col += cell.colspan;
                cell_index += 1;
            }
            tbl.append(tr);
        }
        tbl
    }

    fn table_cell(
        &mut self,
        tr: &mut Element,
        cell: &TableCell,
        width: Option<i64>,
        available_width: i64,
        horizontal_margin: i64,
    ) {
        let mut tc = el("w:tc", &[]);
        {
            let tcpr = sub(&mut tc, "w:tcPr", &[]);
            // CT_TcPr child order: tcW, gridSpan, vMerge, ..., shd
            if let Some(w) = width {
                sub(tcpr, "w:tcW", &[("w:w", &w.to_string()), ("w:type", "dxa")]);
            }
            if cell.colspan > 1 {
                sub(tcpr, "w:gridSpan", &[("w:val", &cell.colspan.to_string())]);
            }
            if cell.rowspan > 1 {
                sub(tcpr, "w:vMerge", &[("w:val", "restart")]);
            }
            if cell.border_bottom {
                let borders = sub(tcpr, "w:tcBorders", &[]);
                sub(
                    borders,
                    "w:bottom",
                    &[
                        ("w:val", "single"),
                        ("w:sz", "4"),
                        ("w:space", "0"),
                        ("w:color", "auto"),
                    ],
                );
            }
            if let Some(shade) = cell.shade.as_deref().filter(|s| !s.is_empty()) {
                sub(
                    tcpr,
                    "w:shd",
                    &[("w:val", "clear"), ("w:color", "auto"), ("w:fill", shade)],
                );
            }
            if let Some(position) = cell.vertical_align.as_deref() {
                if matches!(position, "top" | "center" | "bottom") {
                    sub(tcpr, "w:vAlign", &[("w:val", position)]);
                } else {
                    self.report.warn(
                        "table-cell-vertical-align",
                        "unsupported native cell vertical alignment",
                    );
                }
            }
        }
        // Images and relative widths use the same content box as cell text,
        // including inside a Figure, an inline wrapper or another table.
        let page_width = self.text_width_emu;
        self.text_width_emu =
            ((available_width - horizontal_margin * 2).max(1) * 635).min(page_width);
        let mut last_is_para = false;
        for cb in &cell.blocks {
            if let Block::Paragraph(para) = cb {
                let mut p = styled_paragraph("Normal");
                set_align(&mut p, &cell.align);
                if para.indent == Some(false) {
                    suppress_first_line_indent(&mut p);
                }
                self.inlines(&para.inlines, &mut p);
                tc.append(p);
                last_is_para = true;
            } else {
                self.block(cb, &mut tc, "Normal");
                last_is_para = false;
            }
        }
        // a table cell must end with a paragraph
        if !last_is_para {
            tc.append(styled_paragraph("Normal"));
        }
        self.text_width_emu = page_width;
        tr.append(tc);
    }
}

fn has_preferred_width(table: &Element) -> bool {
    table
        .find_path(&[&qn("w:tblPr"), &qn("w:tblW")])
        .and_then(|w| w.get(&qn("w:type")))
        == Some("dxa")
}

/// Set one horizontal rule on a table cell, preserving any other cell borders
/// (for example a partial `\cmidrule` already emitted by the table parser).
fn set_table_cell_border(cell: &mut Element, side: &str, size: &str) {
    let tcpr = cell
        .find_mut(&qn("w:tcPr"))
        .expect("table cell properties exist");
    let borders = if let Some(borders) = tcpr.find_mut(&qn("w:tcBorders")) {
        borders
    } else {
        sub(tcpr, "w:tcBorders", &[])
    };
    let border = if let Some(border) = borders.find_mut(&qn(&format!("w:{side}"))) {
        border
    } else {
        sub(borders, &format!("w:{side}"), &[])
    };
    border.set(&qn("w:val"), "single");
    border.set(&qn("w:sz"), size);
    border.set(&qn("w:space"), "0");
    border.set(&qn("w:color"), "auto");
}

/// Source rows carry one empty slot per column; native read-back may instead
/// carry one empty cell spanning the continuation. Consume either form only
/// when it exactly covers the proven vertical merge and contains no content.
fn merge_placeholder_count(cells: &[TableCell], colspan: i64) -> Option<usize> {
    let mut covered = 0_i64;
    for (index, cell) in cells.iter().enumerate() {
        if cell.colspan < 1
            || cell.rowspan > 1
            || cell.shade.is_some()
            || cell.border_bottom
            || cell.vertical_align.is_some()
            || cell.blocks.iter().any(|block| {
                !matches!(block,
            Block::Paragraph(paragraph) if paragraph.inlines.iter().all(|inline| matches!(inline,
                Inline::Text(text) if text.value.trim().is_empty())))
            })
        {
            return None;
        }
        covered = covered.checked_add(cell.colspan)?;
        if covered == colspan {
            return Some(index + 1);
        }
        if covered > colspan {
            return None;
        }
    }
    None
}

pub(super) fn validate_merge_placeholders(table: &Table) -> Result<(), String> {
    let mut pending: HashMap<i64, (i64, i64)> = HashMap::new();
    for (row_index, row) in table.rows.iter().enumerate() {
        let required: Vec<i64> = pending
            .iter()
            .filter_map(|(start, (remaining, _))| (*remaining > 0).then_some(*start))
            .collect();
        let mut continued = Vec::new();
        let (mut column, mut index) = (0_i64, 0_usize);
        while index < row.cells.len() {
            let cell = &row.cells[index];
            if cell.colspan < 1 {
                return Err(format!(
                    "table merge has a nonpositive cell span at row {}",
                    row_index + 1
                ));
            }
            let cell_end = column
                .checked_add(cell.colspan)
                .ok_or_else(|| "table merge column overflow".to_string())?;
            if let Some(&(remaining, span)) =
                pending.get(&column).filter(|(remaining, _)| *remaining > 0)
            {
                let span_end = column
                    .checked_add(span)
                    .ok_or_else(|| "table merge column overflow".to_string())?;
                if pending
                    .iter()
                    .any(|(start, (other_remaining, other_span))| {
                        *other_remaining > 0
                            && *start != column
                            && *start < span_end
                            && start.saturating_add(*other_span) > column
                    })
                {
                    return Err(format!(
                        "overlapping vertical table merges at row {}, column {}",
                        row_index + 1,
                        column + 1
                    ));
                }
                let consumed = merge_placeholder_count(&row.cells[index..], span).ok_or_else(|| format!(
                    "vertical table merge at row {}, column {} overlaps authored cell content or incomplete continuation slots; export refused to preserve the source",
                    row_index + 1, column + 1
                ))?;
                pending.insert(column, (remaining - 1, span));
                continued.push(column);
                index += consumed;
                column += span;
                continue;
            }
            if pending.iter().any(|(start, (remaining, span))| {
                *remaining > 0 && *start < cell_end && start.saturating_add(*span) > column
            }) {
                return Err(format!(
                    "vertical table merge at row {}, column {} is crossed by an authored cell",
                    row_index + 1,
                    column + 1
                ));
            }
            if cell.rowspan > 1 {
                let end_row = row_index
                    .checked_add(cell.rowspan as usize)
                    .ok_or_else(|| "table merge row overflow".to_string())?;
                if end_row > table.rows.len() {
                    return Err(format!(
                        "vertical table merge at row {} extends beyond the table",
                        row_index + 1
                    ));
                }
                pending.insert(column, (cell.rowspan - 1, cell.colspan));
            }
            column += cell.colspan;
            index += 1;
        }
        if required.iter().any(|start| !continued.contains(start)) {
            return Err(format!(
                "vertical table merge at row {} has an incomplete continuation row",
                row_index + 1
            ));
        }
    }
    if pending.values().any(|(remaining, _)| *remaining > 0) {
        return Err("vertical table merge extends beyond the table".into());
    }
    Ok(())
}

fn merge_continue_cell(tr: &mut Element, colspan: i64, vertical_align: Option<&str>) {
    let mut tc = el("w:tc", &[]);
    let tcpr = sub(&mut tc, "w:tcPr", &[]);
    if colspan > 1 {
        sub(tcpr, "w:gridSpan", &[("w:val", &colspan.to_string())]);
    }
    sub(tcpr, "w:vMerge", &[]); // continue the merge
    if let Some(position) = vertical_align {
        sub(tcpr, "w:vAlign", &[("w:val", position)]);
    }
    tc.append(styled_paragraph("Normal"));
    tr.append(tc);
}
