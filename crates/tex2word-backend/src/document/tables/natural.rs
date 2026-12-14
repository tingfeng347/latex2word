//! Preferred widths for simple, explicitly aligned data floats. The IR does
//! not retain the environment name or distinguish `X` from `l`.
use tex2word_ir::{Block, Inline, Table};

#[derive(Default)]
struct Column {
    preferred: i64,
    minimum: i64,
    numeric: bool,
    prose: bool,
}

/// Estimate advances in hundredths of an em. These are deliberately coarse
/// groups for the default Calibri-compatible body face, not TeX source lengths.
fn advance(ch: char) -> Option<i64> {
    Some(match ch {
        ' ' | 'i' | 'l' | 'I' | '.' | ',' | ':' | ';' | '!' | '\'' | '|' => 26,
        'f' | 'j' | 'r' | 't' | '(' | ')' | '-' => 36,
        'w' | 'm' | 'M' | 'W' | '%' | '@' => 86,
        'A'..='Z' => 64,
        's' | 'c' | 'z' => 44,
        '0'..='9' => 52,
        'a'..='z' => 53,
        '\u{3400}'..='\u{9fff}' | '\u{3000}'..='\u{303f}' | '\u{ff01}'..='\u{ff60}' => 100,
        c if c.is_ascii_graphic() || matches!(c, '−' | '±') => 65,
        _ => return None,
    })
}

#[derive(Default)]
struct Line {
    total: i64,
    word: i64,
    longest: i64,
    digit: bool,
    other: bool,
}

impl Line {
    // Keep words intact across run boundaries. Never size a complex formula
    // from the characters in its LaTeX commands.
    fn measure(&mut self, runs: &[Inline], size: i64, bold: bool) -> Option<()> {
        for run in runs {
            let text = match run {
                Inline::Text(t) => &t.value,
                Inline::Math(m) if m.latex.chars().all(|c| c.is_ascii_digit() || c == '.') => {
                    &m.latex
                }
                Inline::FontSize(f) if (2..=1638).contains(&f.half_points) => {
                    self.measure(&f.inlines, f.half_points, bold)?;
                    continue;
                }
                Inline::Emphasis(e)
                    if matches!(e.kind.as_str(), "bold" | "italic" | "upright" | "underline") =>
                {
                    self.measure(&e.inlines, size, bold || e.kind == "bold")?;
                    continue;
                }
                Inline::Colored(c) => {
                    self.measure(&c.inlines, size, bold)?;
                    continue;
                }
                _ => return None,
            };
            for ch in text.chars() {
                // Half-points to twips, with a small allowance for bold runs.
                let width = (advance(ch)? * size * if bold { 11 } else { 10 } + 99) / 100;
                self.total += width;
                if ch == ' ' {
                    self.word = 0;
                } else {
                    self.word += width;
                    self.longest = self.longest.max(self.word);
                    self.digit |= ch.is_ascii_digit();
                    self.other |= !ch.is_ascii_digit()
                        && !matches!(ch, '.' | ',' | '-' | '+' | '−' | '±' | '%');
                }
            }
        }
        Some(())
    }
}

pub(super) fn widths(
    table: &Table,
    preamble: &str,
    available: i64,
    margin: i64,
) -> Option<Vec<i64>> {
    let count = table.colspec.len();
    if table.layout
        || !matches!(table.align.as_deref(), Some("center" | "left" | "right"))
        || count < 2
        || table.rows.len() < 2
        || table.colwidths.len() != count
        || table.colwidths.iter().any(Option::is_some)
        || [
            "tabularx",
            "tabulary",
            "ltablex",
            "longtable",
            "widetabular",
            "newcolumntype",
            "tabcolsep",
        ]
        .iter()
        .any(|marker| preamble.contains(marker))
    {
        return None;
    }
    let mut columns: Vec<_> = (0..count).map(|_| Column::default()).collect();
    for (index, row) in table.rows.iter().enumerate() {
        if row.cells.len() != count || (row.is_header && !row.rule_below) {
            return None;
        }
        for ((cell, align), col) in row.cells.iter().zip(&table.colspec).zip(&mut columns) {
            if cell.colspan != 1
                || cell.rowspan != 1
                || cell.align != *align
                || cell.vertical_align.is_some()
            {
                return None;
            }
            let [Block::Paragraph(p)] = cell.blocks.as_slice() else {
                return None;
            };
            let mut line = Line::default();
            line.measure(&p.inlines, 22, false)?; // data/styles.xml Normal, 11 pt
            col.preferred = col.preferred.max(line.total);
            col.minimum = col.minimum.max(line.longest);
            // A plain tabular need not mark the heading with a midrule.
            if index > 0 && !row.is_header {
                col.numeric |= line.digit && !line.other;
                col.prose |= line.other;
            }
        }
    }
    if !columns.iter().any(|c| c.numeric && !c.prose)
        || !columns.iter().any(|c| c.prose && !c.numeric)
    {
        return None;
    }
    for col in &mut columns {
        // Keep the whole numeric column, including its heading. Leave one
        // point for rounding and the outside rules in addition to cell padding.
        col.preferred += margin * 2 + 20;
        col.minimum = if col.numeric {
            col.preferred
        } else {
            col.minimum + margin * 2 + 20
        };
    }
    // Only override AutoFit for clear evidence of wasted space or wrapping:
    // two copies would fit, or an equal grid would split a line despite a
    // neighbouring column having space to spare.
    let preferred: i64 = columns.iter().map(|c| c.preferred).sum();
    let equal = available / count as i64;
    if preferred > available / 2
        && !(columns.iter().any(|c| c.preferred > equal)
            && columns.iter().any(|c| c.preferred < equal))
    {
        return None;
    }
    let minimum: i64 = columns.iter().map(|c| c.minimum).sum();
    if minimum > available {
        return None;
    }
    let mut slack = preferred - minimum;
    let mut remaining = (available - minimum).min(slack);
    // Share only the space above each minimum. Carry rounding to the next
    // flexible column so the grid and preferred table width agree exactly.
    let mut result = Vec::with_capacity(count);
    for col in columns {
        let flexible = col.preferred - col.minimum;
        let share = if slack == 0 {
            0
        } else {
            (i128::from(remaining) * i128::from(flexible) / i128::from(slack)) as i64
        };
        result.push(col.minimum + share);
        remaining -= share;
        slack -= flexible;
    }
    Some(result)
}
