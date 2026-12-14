//! Restore only the column semantics proven inside an audited committee body.
//!
//! This does not infer a globally available custom column type, expand TeX
//! programs, or make a general claim that committee tables have no borders.
use std::sync::Arc;

use crate::macros::protect_literal_regions;
use crate::parser::helpers::{argnlist, env_colspec, group_parts, multirow_parts, parse_colspec};
use crate::preprocess::strip_comments;
use tex2word_ir::{Block, Table};
use tex2word_latexwalker::{EnvironmentSpec, LatexWalker, Node, NodeKind, ParsingState, Stop};

const C_DEFINITION: &str = r"@{}>{\centering\arraybackslash}p{#1}";

struct Columns {
    alignment: Vec<String>,
    widths: Vec<Option<f64>>,
    borderless: bool,
}

fn compact(source: &str) -> String {
    source.chars().filter(|c| !c.is_whitespace()).collect()
}

fn group_inner(node: &Node, open: &str, close: &str) -> Result<String, String> {
    let Some((children, delimiters)) = group_parts(node) else {
        return Err("committee argument is not a complete group".into());
    };
    if delimiters.0 != open || delimiters.1 != close {
        return Err("committee argument has the wrong delimiters".into());
    }
    Ok(children.iter().map(Node::latex_verbatim).collect())
}

fn static_dimension(source: &str) -> bool {
    let source = compact(source);
    let split = source
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(source.len());
    let (number, unit) = source.split_at(split);
    !number.is_empty()
        && number.chars().filter(|c| *c == '.').count() <= 1
        && number
            .parse::<f64>()
            .is_ok_and(|value| value.is_finite() && value > 0.0)
        && matches!(unit, "cm" | "mm" | "in" | "pt" | "bp")
}

/// Return one complete brace group, rejecting tolerant/incomplete recovery.
fn brace(source: &str, start: usize) -> Result<(&str, usize), String> {
    if source.as_bytes().get(start) != Some(&b'{') {
        return Err("committee column width is not a literal brace group".into());
    }
    let mut depth = 0usize;
    for (offset, byte) in source.as_bytes()[start..].iter().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    let end = start + offset;
                    return Ok((&source[start + 1..end], end + 1));
                }
            }
            _ => {}
        }
    }
    Err("unbalanced committee column argument".into())
}

fn columns(source: &str, audited_c: bool) -> Result<Columns, String> {
    let source = compact(source);
    let mut expanded = String::new();
    let mut pos = 0usize;
    let mut vertical_rules = false;
    while pos < source.len() {
        match source.as_bytes()[pos] {
            b'l' | b'c' | b'r' => {
                expanded.push(char::from(source.as_bytes()[pos]));
                pos += 1;
            }
            b'p' | b'C' => {
                let centered = source.as_bytes()[pos] == b'C';
                if centered && !audited_c {
                    return Err(
                        "committee C column has no preceding unique audited local definition"
                            .into(),
                    );
                }
                let (width, end) = brace(&source, pos + 1)?;
                if !static_dimension(width) {
                    return Err("committee column width is dynamic, relative, or outside the static unit subset".into());
                }
                if centered {
                    expanded.push_str(r">{\centering\arraybackslash}");
                }
                expanded.push_str(&format!("p{{{width}}}"));
                pos = end;
            }
            b'@' => {
                let (spacing, end) = brace(&source, pos + 1)?;
                if !spacing.is_empty() {
                    return Err("nonempty committee intercolumn material is not audited".into());
                }
                pos = end;
            }
            b'|' => {
                vertical_rules = true;
                pos += 1;
            }
            _ => return Err("unknown, redefined, or dynamic committee column token".into()),
        }
    }
    let (alignment, widths) = parse_colspec(&expanded);
    if alignment.is_empty()
        || alignment.len() != widths.len()
        || widths
            .iter()
            .flatten()
            .any(|width| !width.is_finite() || *width <= 0.0)
    {
        return Err("committee column specification could not be proven".into());
    }
    Ok(Columns {
        alignment,
        widths,
        borderless: !vertical_rules,
    })
}

fn rule(name: &str) -> bool {
    matches!(
        name,
        "hline"
            | "cline"
            | "toprule"
            | "midrule"
            | "bottomrule"
            | "cmidrule"
            | "hhline"
            | "hdashline"
            | "cdashline"
            | "Xhline"
            | "Xcline"
            | "specialrule"
            | "rule"
            | "morecmidrules"
    )
}

fn content(nodes: &[Node], has_rule: &mut bool) -> Result<(), String> {
    for node in nodes {
        match &node.kind {
            NodeKind::Chars { .. } | NodeKind::Comment { .. } => {}
            NodeKind::Specials { specials_chars, .. } if specials_chars == "&" => {}
            NodeKind::Group { nodelist, .. } => content(nodelist, has_rule)?,
            NodeKind::Macro { macroname, .. } => {
                if rule(macroname) {
                    *has_rule = true;
                } else if macroname == "multirow" {
                    multirow_parts(node)
                        .map_err(|reason| format!("unproven committee multirow: {reason}"))?;
                } else if !matches!(
                    macroname.as_str(),
                    "\\" | "tabularnewline"
                        | "textbf"
                        | "textit"
                        | "emph"
                        | "textrm"
                        | "textsf"
                        | "texttt"
                        | "textmd"
                        | "textup"
                        | "textnormal"
                        | "text"
                        | "mbox"
                        | "underline"
                        | "bfseries"
                        | "mdseries"
                        | "itshape"
                        | "upshape"
                        | "rmfamily"
                        | "sffamily"
                        | "ttfamily"
                        | "normalfont"
                        | "protect"
                        | "&"
                        | "%"
                        | "_"
                        | "#"
                        | "$"
                        | "{"
                        | "}"
                        | "textbackslash"
                        | "addlinespace"
                ) {
                    return Err(format!(
                        "unproven committee table content macro {macroname}"
                    ));
                }
                for arg in argnlist(node).iter().flatten() {
                    if let Some(children) = arg.nodelist() {
                        content(children, has_rule)?;
                    }
                }
            }
            // Nested tabulars and wrappers with unknown execution semantics
            // cannot be associated with the flat native tables safely.
            _ => return Err("nested or dynamic committee table content is not audited".into()),
        }
    }
    Ok(())
}

fn count_tables(nodes: &[Node]) -> usize {
    nodes
        .iter()
        .map(|node| match &node.kind {
            NodeKind::Environment {
                environmentname,
                nodelist,
                ..
            } => usize::from(environmentname == "tabular") + count_tables(nodelist),
            NodeKind::Group { nodelist, .. } => count_tables(nodelist),
            // A table written in a macro argument is not a top-level table call.
            _ => 0,
        })
        .sum()
}

fn inspect(
    nodes: &[Node],
    depth: usize,
    audited_c: &mut bool,
    specs: &mut Vec<Columns>,
) -> Result<(), String> {
    for node in nodes {
        match &node.kind {
            NodeKind::Chars { .. } | NodeKind::Comment { .. } | NodeKind::Specials { .. } => {}
            NodeKind::Group { nodelist, .. } => inspect(nodelist, depth + 1, audited_c, specs)?,
            NodeKind::Macro { macroname, .. } if macroname == "newcolumntype" => {
                let args = argnlist(node);
                if depth != 0 || *audited_c || args.len() != 3 {
                    return Err("scoped, repeated, or malformed committee column definition".into());
                }
                let name = group_inner(args[0].as_ref().ok_or("missing column name")?, "{", "}")?;
                let arity = group_inner(args[1].as_ref().ok_or("missing column arity")?, "[", "]")?;
                let body = group_inner(
                    args[2].as_ref().ok_or("missing column definition")?,
                    "{",
                    "}",
                )?;
                if name.trim() != "C" || arity.trim() != "1" || compact(&body) != C_DEFINITION {
                    return Err(
                        "committee custom column definition differs from the audited C form".into(),
                    );
                }
                *audited_c = true;
            }
            NodeKind::Macro { macroname, .. }
                if matches!(
                    macroname.as_str(),
                    "section" | "subsection" | "subsubsection" | "paragraph" | "par" | "noindent"
                ) =>
            {
                let mut ignored_rule = false;
                for arg in argnlist(node).iter().flatten() {
                    if let Some(children) = arg.nodelist() {
                        content(children, &mut ignored_rule)?;
                    }
                }
            }
            NodeKind::Environment {
                environmentname,
                nodelist,
                ..
            } if environmentname == "tabular" => {
                if count_tables(nodelist) != 0 {
                    return Err("nested committee tabular is not audited".into());
                }
                let args = argnlist(node);
                if args.len() != 2 {
                    return Err("unproven committee tabular signature".into());
                }
                if let Some(position) = &args[0] {
                    let value = group_inner(position, "[", "]")?;
                    if !matches!(value.trim(), "t" | "b" | "c") {
                        return Err("dynamic committee tabular position".into());
                    }
                }
                let mut spec = columns(&env_colspec(node), *audited_c)?;
                let mut has_rule = false;
                content(nodelist, &mut has_rule)?;
                spec.borderless &= !has_rule;
                specs.push(spec);
            }
            NodeKind::Environment {
                environmentname,
                nodelist,
                ..
            } if matches!(
                environmentname.as_str(),
                "center" | "flushleft" | "flushright"
            ) =>
            {
                inspect(nodelist, depth + 1, audited_c, specs)?;
            }
            _ => return Err("unproven macro or wrapper in committee table scope".into()),
        }
    }
    Ok(())
}

fn validate_table(table: &Table, columns: usize) -> Result<(), String> {
    if table.rows.iter().any(|row| {
        row.cells.len() != columns
            || row
                .cells
                .iter()
                .any(|cell| cell.colspan != 1 || cell.rowspan < 1)
    }) {
        return Err("native committee rows do not match the proven source columns".into());
    }
    Ok(())
}

/// Apply source-owned widths (in EMU), cell alignment, and proven nil borders.
/// All source/IR checks finish before the first mutation.
pub(in crate::parser) fn apply(source_body: &str, blocks: &mut [Block]) -> Result<(), String> {
    let (protected, _) = protect_literal_regions(source_body);
    let source = strip_comments(&protected);
    let mut context = crate::parser::build_context(&[], &[]);
    context.add_context_category(
        "thuthesis-committee-tables",
        [],
        [EnvironmentSpec::new("tabular", "[{")],
        [],
        true,
    );
    let walker = LatexWalker::new(source, Arc::new(context));
    let (nodes, _, _) = walker
        .get_latex_nodes(0, &Stop::default(), &ParsingState::default())
        .map_err(|_| "committee table source could not be walked".to_string())?;
    let native_count = blocks
        .iter()
        .filter(|block| matches!(block, Block::Table(_)))
        .count();
    let source_count = count_tables(&nodes);
    if source_count == 0 && native_count == 0 {
        return Ok(());
    }
    if source_count != native_count {
        return Err("native committee table count differs from source tabular order".into());
    }
    let mut specs = Vec::new();
    inspect(&nodes, 0, &mut false, &mut specs)?;
    if specs.len() != native_count {
        return Err("committee tables could not be associated in source order".into());
    }
    for (table, spec) in blocks
        .iter()
        .filter_map(|block| match block {
            Block::Table(table) => Some(table),
            _ => None,
        })
        .zip(&specs)
    {
        validate_table(table, spec.alignment.len())?;
    }
    for (table, spec) in blocks
        .iter_mut()
        .filter_map(|block| match block {
            Block::Table(table) => Some(table),
            _ => None,
        })
        .zip(specs)
    {
        table.colspec = spec.alignment;
        table.colwidths = spec.widths;
        if spec.borderless {
            table.booktabs = true;
        }
        for row in &mut table.rows {
            for (cell, alignment) in row.cells.iter_mut().zip(&table.colspec) {
                cell.align = alignment.clone();
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tex2word_ir::{TableCell, TableRow};

    const DEFINITION: &str = r"\newcolumntype{C}[1]{@{}>{\centering\arraybackslash}p{#1}}";

    fn table(columns: usize) -> Block {
        Block::Table(Table {
            rows: vec![TableRow {
                cells: (0..columns).map(|_| TableCell::default()).collect(),
                ..Default::default()
            }],
            ..Default::default()
        })
    }

    #[test]
    fn audited_c_columns_restore_source_widths_and_center_alignment() {
        let source = format!(
            r"{DEFINITION}\section*{{名单}}\begin{{center}}\begin{{tabular}}{{C{{3cm}}C{{3cm}}C{{9cm}}@{{}}}}甲&乙&丙\\\end{{tabular}}\end{{center}}"
        );
        let mut blocks = vec![table(3)];
        apply(&source, &mut blocks).unwrap();
        let Block::Table(table) = &blocks[0] else {
            unreachable!()
        };
        assert_eq!(table.colspec, ["center", "center", "center"]);
        for (actual, expected) in
            table
                .colwidths
                .iter()
                .zip([1_080_000.0, 1_080_000.0, 3_240_000.0])
        {
            assert!((actual.unwrap() - expected).abs() < 0.001);
        }
        assert!(table.booktabs);
        assert!(table.rows[0]
            .cells
            .iter()
            .all(|cell| cell.align == "center"));
    }

    #[test]
    fn standard_columns_keep_explicit_rules_and_static_p_width() {
        let mut blocks = vec![table(4)];
        apply(
            r"\begin{tabular}{|lcrp{2cm}|}\hline 甲&乙&丙&丁\\\hline\end{tabular}",
            &mut blocks,
        )
        .unwrap();
        let Block::Table(table) = &blocks[0] else {
            unreachable!()
        };
        assert_eq!(table.colspec, ["left", "center", "right", "left"]);
        assert!(
            !table.booktabs,
            "explicit rules must not acquire nil borders"
        );
        assert!((table.colwidths[3].unwrap() - 720_000.0).abs() < 0.001);
    }

    #[test]
    fn literal_table_examples_do_not_change_real_table_order() {
        let source = r"\verb|\begin{tabular}{C{3cm}}example\end{tabular}|\begin{tabular}{c}甲\\\end{tabular}";
        let mut blocks = vec![table(1)];
        apply(source, &mut blocks).unwrap();
        assert!(matches!(&blocks[0], Block::Table(table) if table.booktabs));
    }

    #[test]
    fn unsupported_or_dynamic_semantics_fail_without_partial_mutation() {
        for source in [
            r"\begin{tabular}{C{3cm}}甲\\\end{tabular}".to_string(),
            format!(r"{DEFINITION}{DEFINITION}\begin{{tabular}}{{C{{3cm}}}}甲\\\end{{tabular}}"),
            format!(r"{{{DEFINITION}}}\begin{{tabular}}{{C{{3cm}}}}甲\\\end{{tabular}}"),
            format!(r"{DEFINITION}\begin{{tabular}}{{C{{\width}}}}甲\\\end{{tabular}}"),
            r"\begin{tabular}{p{2cmgarbage}}甲\\\end{tabular}".to_string(),
            r"\begin{tabular}{c}\myline 甲\\\end{tabular}".to_string(),
            r"\begin{tabular}{c}\begin{tabular}{c}甲\\\end{tabular}\\\end{tabular}".to_string(),
            r"\begin{tabular}{c}\multicolumn{1}{r}{甲}\\\end{tabular}".to_string(),
        ] {
            let mut blocks = vec![table(1)];
            let before = format!("{blocks:?}");
            assert!(apply(&source, &mut blocks).is_err(), "must reject {source}");
            assert_eq!(format!("{blocks:?}"), before);
        }
    }

    #[test]
    fn multirow_content_preserves_span_while_recovering_four_c_widths() {
        let source = format!(
            r"{DEFINITION}\begin{{tabular}}{{C{{2.75cm}}C{{2.98cm}}C{{4.63cm}}C{{4.63cm}}@{{}}}}甲&乙&\multirow{{2}}{{*}}{{丙}}&丁\\\end{{tabular}}"
        );
        let mut blocks = vec![table(4)];
        let Block::Table(table) = &mut blocks[0] else {
            unreachable!()
        };
        table.rows[0].cells[2].rowspan = 2;
        apply(&source, &mut blocks).unwrap();
        let Block::Table(table) = &blocks[0] else {
            unreachable!()
        };
        assert_eq!(table.rows[0].cells[2].rowspan, 2);
        for (actual, expected) in
            table
                .colwidths
                .iter()
                .zip([990_000.0, 1_072_800.0, 1_666_800.0, 1_666_800.0])
        {
            assert!((actual.unwrap() - expected).abs() < 0.001);
        }
    }

    #[test]
    fn no_tables_is_a_noop() {
        apply("No table here.", &mut []).unwrap();
    }
}
