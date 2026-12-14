//! OMML -> LaTeX, the round-trip math reader (port of `mathml/omml_reader.py`).
//!
//! Parses an `m:oMath` element back into the math AST of [`crate::latex_math`]
//! and serializes that AST to LaTeX. It is the inverse of [`crate::omml`] for
//! the constructs that writer emits.

use tex2word_ir::pystr;
use tex2word_ooxml::xml::Element;

use crate::latex_math::{Lit, MNode, MathBoxKind, MathStyle, Nary, Row};
use crate::symbols;

const M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// Marks content errors that must not be hidden by an older source manifest.
pub const UNSUPPORTED_ELEMENT_ERROR_PREFIX: &str = "unsupported native math element";

/// lxml's `ValueError` from `etree.QName(e)` on a comment or processing
/// instruction: the reference raises it for any non-element child it walks.
pub const QNAME_ERROR: &str =
    "Invalid input tag of type <class '_cython_3_2_9.cython_function_or_method'>";

/// `etree.QName(e).localname`, failing like lxml on a comment or PI.
pub fn localname(e: &Element) -> Result<&str, String> {
    if e.is_element() {
        Ok(&e.local)
    } else {
        Err(QNAME_ERROR.to_string())
    }
}

fn mq(name: &str) -> String {
    format!("{{{M}}}{name}")
}

/// The first `(cmd, glyph)` entry whose glyph is `glyph` (a reversed dict where
/// the first definition wins).
fn reverse(table: &'static [(&'static str, &'static str)], glyph: &str) -> Option<&'static str> {
    table.iter().find(|(_, g)| *g == glyph).map(|(c, _)| *c)
}

fn children_to_row(parent: Option<&Element>) -> Result<Row, String> {
    let mut items = Vec::new();
    if let Some(p) = parent {
        for child in &p.children {
            if let Some(node) = parse(child)? {
                items.push(node);
            }
        }
    }
    Ok(Row(items))
}

fn flat(parent: Option<&Element>) -> Result<MNode, String> {
    let mut row = children_to_row(parent)?;
    Ok(if row.0.len() == 1 {
        row.0.pop().unwrap()
    } else {
        MNode::Group(row)
    })
}

fn find<'a>(e: &'a Element, name: &str) -> Option<&'a Element> {
    e.find(&mq(name))
}

fn chr_val(pr: Option<&Element>, name: &str, default: &str) -> String {
    let Some(pr) = pr else {
        return default.to_string();
    };
    match pr.find(&mq(name)) {
        Some(el) => el.get(&mq("val")).unwrap_or(default).to_string(),
        None => default.to_string(),
    }
}

/// CT_OnOff: absence is false, presence without a value is true.
fn on_off(pr: Option<&Element>, name: &str) -> bool {
    pr.and_then(|properties| find(properties, name))
        .is_some_and(|property| !matches!(property.get(&mq("val")), Some("0" | "false")))
}

/// A non-empty child element list (`len(el)` counts every child node).
fn has_children(e: Option<&Element>) -> Option<&Element> {
    e.filter(|e| !e.children.is_empty())
}

fn parse_phantom(element: &Element) -> Result<MNode, String> {
    let properties = find(element, "phantPr");
    // Unlike the zero-extent switches, show defaults to true when omitted.
    let show = properties.and_then(|pr| find(pr, "show")).is_none() || on_off(properties, "show");
    let zero_ascent = on_off(properties, "zeroAsc");
    let zero_descent = on_off(properties, "zeroDesc");
    let zero_width = on_off(properties, "zeroWid");
    // These properties need spacing/alignment models the LaTeX writer does
    // not yet have. Never silently hide or enlarge the native expression.
    let unsupported = if on_off(properties, "transp") {
        Some("transp: transparent phantom spacing")
    } else if show && zero_width {
        Some("zeroWid: visible zero-width phantom alignment")
    } else {
        None
    };
    if let Some(property) = unsupported {
        return Err(format!(
            "{UNSUPPORTED_ELEMENT_ERROR_PREFIX} {{{M}}}phant; cannot preserve {property}"
        ));
    }
    let body = children_to_row(find(element, "e"))?;
    let base = if show {
        MNode::MathBox(body, MathBoxKind::Ordinary)
    } else if zero_width {
        MNode::MathBox(body, MathBoxKind::VerticalPhantom)
    } else if zero_ascent && zero_descent {
        return Ok(MNode::MathBox(body, MathBoxKind::HorizontalPhantom));
    } else {
        MNode::Phantom(body)
    };
    let kind = match (zero_ascent, zero_descent) {
        (true, true) => MathBoxKind::Smash,
        (true, false) => MathBoxKind::SmashTop,
        (false, true) => MathBoxKind::SmashBottom,
        (false, false) => return Ok(base),
    };
    // Visible ordinary boxes do not need an extra nested ordinary wrapper.
    let body = match base {
        MNode::MathBox(body, MathBoxKind::Ordinary) => body,
        base => Row(vec![base]),
    };
    Ok(MNode::MathBox(body, kind))
}

fn equation_array_cells(argument: &Element) -> Result<Vec<Row>, String> {
    fn append(element: &Element, cells: &mut Vec<Row>) -> Result<(), String> {
        if element.ns.as_deref() == Some(W) && matches!(element.local.as_str(), "ins" | "moveTo") {
            for child in &element.children {
                append(child, cells)?;
            }
        } else if element.is(&mq("r")) {
            let run = parse_run(element);
            if on_off(find(element, "rPr"), "aln") {
                cells.push(Row::default());
            }
            // In an equation array, ampersands are alignment/spacer
            // controls, including consecutive controls with empty cells.
            for (index, text) in run.text.split('&').enumerate() {
                if index > 0 {
                    cells.push(Row::default());
                }
                if !text.is_empty() {
                    let mut part = run.clone();
                    part.text = text.to_string();
                    cells.last_mut().unwrap().0.push(MNode::Lit(part));
                }
            }
        } else {
            if element.is(&mq("box"))
                && on_off(find(element, "boxPr"), "opEmu")
                && on_off(find(element, "boxPr"), "aln")
            {
                cells.push(Row::default());
            }
            if let Some(node) = parse(element)? {
                cells.last_mut().unwrap().0.push(node);
            }
        }
        Ok(())
    }
    let mut cells = vec![Row::default()];
    for child in &argument.children {
        append(child, &mut cells)?;
    }
    Ok(cells)
}

fn parse(e: &Element) -> Result<Option<MNode>, String> {
    let name = localname(e)?;
    let unsupported = || {
        format!(
            "{UNSUPPORTED_ELEMENT_ERROR_PREFIX} {{{}}}{name}; refusing to discard formula content",
            e.ns.as_deref().unwrap_or_default()
        )
    };
    if e.ns.as_deref() != Some(M) {
        if e.ns.as_deref() == Some(W) {
            match name {
                "ins" | "moveTo" => {
                    return children_to_row(Some(e)).map(|row| Some(MNode::Group(row)))
                }
                "del" | "moveFrom" | "bookmarkStart" | "bookmarkEnd" | "proofErr"
                | "commentRangeStart" | "commentRangeEnd" | "permStart" | "permEnd"
                | "moveFromRangeStart" | "moveFromRangeEnd" | "moveToRangeStart"
                | "moveToRangeEnd" => return Ok(None),
                _ => {}
            }
        }
        return Err(unsupported());
    }
    let node = match name {
        "r" => MNode::Lit(parse_run(e)),
        "bar" => MNode::Bar(
            children_to_row(find(e, "e"))?,
            chr_val(find(e, "barPr"), "pos", "top") == "top",
        ),
        "box" => {
            let body = children_to_row(find(e, "e"))?;
            if on_off(find(e, "boxPr"), "opEmu") {
                MNode::Operator(body)
            } else {
                MNode::Group(body)
            }
        }
        "eqArr" => MNode::EquationArray(
            e.findall(&mq("e"))
                .into_iter()
                .map(equation_array_cells)
                .collect::<Result<_, _>>()?,
        ),
        "f" => {
            let numerator = children_to_row(find(e, "num"))?;
            let denominator = children_to_row(find(e, "den"))?;
            // Both an omitted type and a type without val default to bar.
            match chr_val(find(e, "fPr"), "type", "bar").as_str() {
                "bar" => MNode::Frac(numerator, denominator),
                "noBar" => MNode::NoBarFrac(numerator, denominator),
                kind => return Err(format!(
                    "{UNSUPPORTED_ELEMENT_ERROR_PREFIX} {{{M}}}f; cannot preserve fraction type {kind:?}"
                )),
            }
        }
        "func" => {
            // Native editors may wrap a name (including its limits) and its
            // argument in a function object. Neither child is a property:
            // skipping the wrapper used to silently erase the whole formula.
            MNode::Function(
                children_to_row(find(e, "fName"))?,
                children_to_row(find(e, "e"))?,
            )
        }
        "sSup" => MNode::Sup(
            Box::new(flat(find(e, "e"))?),
            Box::new(flat(find(e, "sup"))?),
        ),
        "sSub" => MNode::Sub(
            Box::new(flat(find(e, "e"))?),
            Box::new(flat(find(e, "sub"))?),
        ),
        "sSubSup" => MNode::SubSup(
            Box::new(flat(find(e, "e"))?),
            Box::new(flat(find(e, "sub"))?),
            Box::new(flat(find(e, "sup"))?),
        ),
        "rad" => {
            let pr = find(e, "radPr");
            let deg_hidden = on_off(pr, "degHide");
            let deg = find(e, "deg");
            match deg {
                Some(d) if !deg_hidden && !d.children.is_empty() => {
                    MNode::Root(children_to_row(Some(d))?, children_to_row(find(e, "e"))?)
                }
                _ => MNode::Sqrt(children_to_row(find(e, "e"))?),
            }
        }
        "nary" => {
            let pr = find(e, "naryPr");
            let op = chr_val(pr, "chr", "∫");
            let sub = has_children(find(e, "sub"))
                .map(|s| flat(Some(s)))
                .transpose()?;
            let sup = has_children(find(e, "sup"))
                .map(|s| flat(Some(s)))
                .transpose()?;
            let body = has_children(find(e, "e"))
                .map(|s| flat(Some(s)))
                .transpose()?;
            MNode::Nary(Nary {
                op,
                body: body.map(Box::new),
                sub: sub.map(Box::new),
                sup: sup.map(Box::new),
                limloc: "undOvr".into(),
            })
        }
        "acc" => MNode::Accent(
            children_to_row(find(e, "e"))?,
            chr_val(find(e, "accPr"), "chr", "\u{0302}"),
        ),
        "d" => {
            let pr = find(e, "dPr");
            // A delimiter may contain multiple base arguments. The default
            // separator is a vertical bar; a present sepChr without val
            // explicitly removes it (unlike an omitted sepChr).
            let separator = pr
                .and_then(|pr| find(pr, "sepChr"))
                .map_or("|", |separator| separator.get(&mq("val")).unwrap_or(""));
            let separator = if separator == "│" { "|" } else { separator };
            let mut body = Row::default();
            for (index, argument) in e.findall(&mq("e")).into_iter().enumerate() {
                if index > 0 && !separator.is_empty() {
                    body.0.push(MNode::Lit(Lit::upright(separator)));
                }
                body.0.extend(children_to_row(Some(argument))?.0);
            }
            MNode::Fenced(chr_val(pr, "begChr", "("), chr_val(pr, "endChr", ")"), body)
        }
        "limLow" => MNode::LimLow(
            Box::new(flat(find(e, "e"))?),
            Box::new(flat(find(e, "lim"))?),
        ),
        "limUpp" => MNode::LimUpp(
            Box::new(flat(find(e, "e"))?),
            Box::new(flat(find(e, "lim"))?),
        ),
        "sPre" => MNode::SPre(
            Box::new(flat(find(e, "e"))?),
            has_children(find(e, "sub"))
                .map(|s| flat(Some(s)).map(Box::new))
                .transpose()?,
            has_children(find(e, "sup"))
                .map(|s| flat(Some(s)).map(Box::new))
                .transpose()?,
        ),
        "borderBox" => MNode::BorderBox(children_to_row(find(e, "e"))?),
        "phant" => parse_phantom(e)?,
        "groupChr" => {
            let pr = find(e, "groupChrPr");
            MNode::GroupChr(
                children_to_row(find(e, "e"))?,
                chr_val(pr, "chr", "⏞"),
                chr_val(pr, "pos", "top"),
            )
        }
        "m" => {
            let mut rows = Vec::new();
            for mr in e.findall(&mq("mr")) {
                let mut cells = Vec::new();
                for cell in mr.findall(&mq("e")) {
                    cells.push(children_to_row(Some(cell))?);
                }
                rows.push(cells);
            }
            MNode::Matrix(rows, false)
        }
        "oMath" | "oMathPara" => MNode::Group(children_to_row(Some(e))?),
        "argPr" | "oMathParaPr" | "ctrlPr" => return Ok(None),
        _ => return Err(unsupported()),
    };
    Ok(Some(node))
}

fn parse_run(e: &Element) -> Lit {
    let text = e
        .find(&mq("t"))
        .and_then(|t| t.text.clone())
        .unwrap_or_default()
        // Remove only the writer's invisible protection after a backslash,
        // preserving the original symbol when reading native math back.
        .replace("\\\u{200b}", "\\");
    let rpr = e.find(&mq("rPr"));
    let upright = on_off(rpr, "nor");
    let mut script = None;
    let mut bold = false;
    let mut math_style = None;
    if let Some(rpr) = rpr {
        if let Some(scr) = rpr.find(&mq("scr")) {
            // Roman is the default both when scr is omitted and when its
            // value is omitted. Keep one representation for the same style.
            script = scr
                .get(&mq("val"))
                .filter(|value| *value != "roman")
                .map(str::to_string);
        }
        if let Some(sty) = rpr.find(&mq("sty")) {
            if matches!(sty.get(&mq("val")), Some("b" | "bi")) {
                bold = true;
            }
            math_style = match sty.get(&mq("val")) {
                Some("p")
                    if !upright
                        && (script.is_none() || script.as_deref() == Some("sans-serif")) =>
                {
                    Some(MathStyle::Plain)
                }
                Some("i") if !upright => Some(MathStyle::Italic),
                Some("bi") if !upright => Some(MathStyle::BoldItalic),
                Some("b") if !upright && script.as_deref() == Some("sans-serif") => {
                    Some(MathStyle::Bold)
                }
                _ => None,
            };
        }
    }
    Lit {
        text,
        upright,
        bold,
        script,
        math_style,
    }
}

// ---- math AST -> LaTeX ---------------------------------------------------------

// Preserve ties before trimming the formula. A literal tilde typed in
// OfficeMath needs an explicit glyph or it would become a tie on reimport.
fn push_literal(out: &mut String, ch: char) {
    match ch {
        '\u{a0}' => out.push('~'),
        '~' => out.push_str(r"\text{\textasciitilde}"),
        _ => out.push(ch),
    }
}

fn glyphs_to_latex(text: &str) -> String {
    let mut out = String::new();
    let mut buf = [0u8; 4];
    for ch in text.chars() {
        match reverse(symbols::SYMBOLS, ch.encode_utf8(&mut buf)) {
            Some(cmd) => {
                out.push('\\');
                out.push_str(cmd);
                out.push(' ');
            }
            // the minus sign the writer emits for `-` reads back as `-`
            None if ch == '\u{2212}' => out.push('-'),
            None => push_literal(&mut out, ch),
        }
    }
    out
}

fn script_cmd(script: &str) -> Option<&'static str> {
    Some(match script {
        "double-struck" => "mathbb",
        "script" => "mathcal",
        "fraktur" => "mathfrak",
        "sans-serif" => "mathsf",
        "monospace" => "mathtt",
        _ => return None,
    })
}

fn lit_latex(lit: &Lit) -> String {
    let text = &lit.text;
    if text.is_empty() {
        return String::new();
    }
    if let Some(style) = lit.math_style {
        if style == MathStyle::Plain && lit.script.is_none() {
            match text.as_str() {
                "∆" => return r"\increment".into(),
                "π" => return r"\uppi".into(),
                _ => {}
            }
        }
        let command = match (lit.script.as_deref(), style) {
            (None, MathStyle::Plain) => Some("symup"),
            (None, MathStyle::Italic) => Some("symit"),
            (None, MathStyle::Bold) => Some("symbfup"),
            (None, MathStyle::BoldItalic) => Some("symbfit"),
            (Some("sans-serif"), MathStyle::Bold) => Some("symbfsfup"),
            (Some("sans-serif"), MathStyle::BoldItalic) => Some("symbfsfit"),
            _ => None,
        };
        if let Some(command) = command {
            return format!("\\{command}{{{}}}", glyphs_to_latex(text).trim_end());
        }
    }
    if let Some(cmd) = lit.script.as_deref().and_then(script_cmd) {
        let mut body = String::with_capacity(text.len());
        for ch in text.chars() {
            push_literal(&mut body, ch);
        }
        return format!("\\{cmd}{{{body}}}");
    }
    // upright prose (spaces, hyphens: \text{ if }, \text{well-known}) -> \text
    if lit.upright
        && pystr::char_len(text) > 1
        && text.chars().any(pystr::is_alpha)
        && !(pystr::is_all_alpha(text) || text.chars().all(pystr::is_alnum))
    {
        let mut body = String::with_capacity(text.len());
        for c in text.chars() {
            if matches!(c, '{' | '}' | '%' | '&' | '#' | '_' | '$') {
                body.push('\\');
            }
            push_literal(&mut body, c);
        }
        return if lit.bold {
            format!("\\textbf{{{body}}}")
        } else {
            format!("\\text{{{body}}}")
        };
    }
    // genuine multi-letter upright text -> a function name or \mathrm{...}
    if lit.upright && pystr::char_len(text) > 1 && pystr::is_all_alpha(text) {
        if symbols::is_function(text) {
            return format!("\\{text} ");
        }
        return format!("\\mathrm{{{text}}}");
    }
    let body = glyphs_to_latex(text);
    if lit.bold {
        return format!("\\mathbf{{{body}}}");
    }
    body
}

/// A braced argument for sub/sup/frac/....
fn arg(node: &MNode) -> String {
    format!("{{{}}}", ast_to_latex(node))
}

fn row_latex(row: &Row) -> String {
    row.0.iter().map(ast_to_latex).collect()
}

/// A function name is an operator even when the editor represents its
/// upright letters with math styling rather than normal-text runs. Join
/// split name runs before choosing a built-in command or operatorname.
fn function_name_latex(node: &MNode) -> String {
    let name_run = |lit: &Lit| {
        !lit.bold
            && matches!(lit.script.as_deref(), None | Some("roman"))
            && matches!(lit.math_style, None | Some(MathStyle::Plain))
            && lit.text.trim().chars().all(char::is_alphabetic)
    };
    let name = match node {
        MNode::Lit(lit) if name_run(lit) => Some(lit.text.trim().to_string()),
        MNode::Row(row) | MNode::Group(row)
            if row
                .0
                .iter()
                .all(|item| matches!(item, MNode::Lit(lit) if name_run(lit))) =>
        {
            Some(
                row.0
                    .iter()
                    .filter_map(|item| match item {
                        MNode::Lit(lit) => Some(lit.text.trim()),
                        _ => None,
                    })
                    .collect::<String>(),
            )
        }
        _ => None,
    };
    if let Some(name) = name.filter(|name| !name.is_empty()) {
        return if symbols::is_function(&name) {
            format!("\\{name} ")
        } else {
            format!("\\operatorname{{{name}}}")
        };
    }
    match node {
        MNode::Row(row) | MNode::Group(row) => row.0.iter().map(function_name_latex).collect(),
        MNode::LimLow(base, sub) | MNode::Sub(base, sub) => {
            format!("{}_{}", function_name_latex(base), arg(sub))
        }
        MNode::Sup(base, sup) => format!("{}^{}", function_name_latex(base), arg(sup)),
        MNode::SubSup(base, sub, sup) => {
            format!("{}_{}^{}", function_name_latex(base), arg(sub), arg(sup))
        }
        MNode::LimUpp(base, sup) => {
            format!(
                "\\overset{{{}}}{{{}}}",
                ast_to_latex(sup),
                function_name_latex(base)
            )
        }
        _ => ast_to_latex(node),
    }
}

/// Serialize a math AST node to LaTeX.
pub fn ast_to_latex(node: &MNode) -> String {
    match node {
        MNode::Lit(l) => lit_latex(l),
        MNode::Row(r) | MNode::Group(r) => row_latex(r),
        MNode::Frac(n, d) => format!("\\frac{{{}}}{{{}}}", row_latex(n), row_latex(d)),
        MNode::NoBarFrac(n, d) => format!(
            "\\genfrac{{}}{{}}{{0pt}}{{}}{{{}}}{{{}}}",
            row_latex(n),
            row_latex(d)
        ),
        MNode::Function(name, argument) => format!(
            "{}{}",
            function_name_latex(&MNode::Row(name.clone())),
            row_latex(argument)
        ),
        MNode::Sup(b, s) => format!("{}^{}", arg(b), arg(s)),
        MNode::Sub(b, s) => format!("{}_{}", arg(b), arg(s)),
        MNode::SubSup(b, sub, sup) => format!("{}_{}^{}", arg(b), arg(sub), arg(sup)),
        MNode::Sqrt(r) => format!("\\sqrt{{{}}}", row_latex(r)),
        MNode::Root(i, r) => format!("\\sqrt[{}]{{{}}}", row_latex(i), row_latex(r)),
        MNode::Nary(n) => {
            // Older writer versions incorrectly encoded the multi-letter
            // function lim as an n-ary glyph. Keep those documents readable.
            let command = if n.op == "lim" {
                "lim"
            } else {
                reverse(symbols::NARY, &n.op).unwrap_or("int")
            };
            let mut op = format!("\\{command} ");
            if let Some(s) = &n.sub {
                op.push('_');
                op.push_str(&arg(s));
            }
            if let Some(s) = &n.sup {
                op.push('^');
                op.push_str(&arg(s));
            }
            if let Some(b) = &n.body {
                // The legacy nary representation of lim must serialize like
                // today's limLow plus its following expression. An extra
                // separator here falsely reports an edit to old documents.
                if n.op != "lim" {
                    op.push(' ');
                }
                op.push_str(&ast_to_latex(b));
            }
            op
        }
        MNode::Accent(base, ch) => {
            let cmd = reverse(symbols::ACCENTS, ch).unwrap_or("hat");
            format!("\\{cmd}{{{}}}", row_latex(base))
        }
        MNode::Bar(base, top) => {
            let command = if *top { "overline" } else { "underline" };
            format!("\\{command}{{{}}}", row_latex(base))
        }
        MNode::Operator(base) => format!("\\mathop{{{}}}", row_latex(base)),
        MNode::EquationArray(rows) => {
            let environment = if rows.iter().any(|row| row.len() > 1) {
                "aligned"
            } else {
                "gathered"
            };
            let lines = rows
                .iter()
                .map(|row| row.iter().map(row_latex).collect::<Vec<_>>().join(" & "))
                .collect::<Vec<_>>()
                .join(" \\\\ ");
            format!("\\begin{{{environment}}} {lines} \\end{{{environment}}}")
        }
        MNode::Fenced(open, close, body) => {
            let op = if open.is_empty() { "." } else { open };
            let cl = if close.is_empty() { "." } else { close };
            format!(
                "\\left{} {} \\right{}",
                delim(op),
                row_latex(body),
                delim(cl)
            )
        }
        // several atoms under one limit (`\underset{x}{\arg\min}`): `\arg\min_{x}`
        // would hang the limit on `\min` alone and read back differently
        MNode::LimLow(base, lim) if matches!(**base, MNode::Group(_)) => format!(
            "\\underset{{{}}}{{{}}}",
            ast_to_latex(lim),
            ast_to_latex(base)
        ),
        MNode::LimLow(base, lim) => format!("{}_{}", ast_to_latex(base), arg(lim)),
        MNode::LimUpp(base, over) => {
            format!(
                "\\overset{{{}}}{{{}}}",
                ast_to_latex(over),
                ast_to_latex(base)
            )
        }
        MNode::SPre(base, sub, sup) => format!(
            "\\prescript{{{}}}{{{}}}{{{}}}",
            sup.as_deref().map(ast_to_latex).unwrap_or_default(),
            sub.as_deref().map(ast_to_latex).unwrap_or_default(),
            ast_to_latex(base)
        ),
        MNode::BorderBox(r) => format!("\\boxed{{{}}}", row_latex(r)),
        MNode::Phantom(r) => format!("\\phantom{{{}}}", row_latex(r)),
        MNode::MathBox(body, kind) => {
            let command = match kind {
                MathBoxKind::Ordinary => "mathord",
                MathBoxKind::HorizontalPhantom => "hphantom",
                MathBoxKind::VerticalPhantom => "vphantom",
                MathBoxKind::Smash => "smash",
                MathBoxKind::SmashTop => "smash[t]",
                MathBoxKind::SmashBottom => "smash[b]",
            };
            format!("\\{command}{{{}}}", row_latex(body))
        }
        MNode::GroupChr(body, _, pos) => {
            let cmd = if pos == "top" {
                "overbrace"
            } else {
                "underbrace"
            };
            format!("\\{cmd}{{{}}}", row_latex(body))
        }
        MNode::Matrix(rows, _) => {
            let rows: Vec<String> = rows
                .iter()
                .map(|r| r.iter().map(row_latex).collect::<Vec<_>>().join(" & "))
                .collect();
            format!("\\begin{{matrix}} {} \\end{{matrix}}", rows.join(" \\\\ "))
        }
    }
}

/// A delimiter for `\left`/`\right` (Python's `ch in "()[]|/."` is a
/// substring test).
fn delim(ch: &str) -> String {
    if "()[]|/.".contains(ch) {
        return ch.to_string();
    }
    if ch == "{" || ch == "}" {
        return format!("\\{ch}");
    }
    format!("\\{}", reverse(symbols::SYMBOLS, ch).unwrap_or(ch))
}

/// Convert an `m:oMath` element to a LaTeX math string. Fails (with lxml's
/// `ValueError` text) when the math holds a comment or processing instruction.
pub fn omath_to_latex(element: &Element) -> Result<String, String> {
    let row = children_to_row(Some(element))?;
    Ok(pystr::strip(&row_latex(&row)).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::omml::render_inline;
    use tex2word_ooxml::parse::fromstring;

    fn read_math(body: &str) -> String {
        let xml = format!(r#"<m:oMath xmlns:m="{M}">{body}</m:oMath>"#);
        omath_to_latex(&fromstring(xml.as_bytes()).unwrap()).unwrap()
    }

    #[test]
    fn native_function_keeps_its_name_and_argument() {
        assert_eq!(
            read_math(
                r#"<m:func><m:funcPr/><m:fName><m:r><m:rPr><m:nor/></m:rPr><m:t>sin</m:t></m:r></m:fName><m:e><m:r><m:t>x</m:t></m:r></m:e></m:func>"#
            ),
            r"\sin x"
        );
    }

    #[test]
    fn native_function_keeps_limits_and_nested_argument() {
        assert_eq!(
            read_math(
                r#"<m:func><m:fName><m:limLow><m:e><m:r><m:rPr><m:nor/></m:rPr><m:t>lim</m:t></m:r></m:e><m:lim><m:r><m:t>n→∞</m:t></m:r></m:lim></m:limLow></m:fName><m:e><m:f><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:r><m:t>n</m:t></m:r></m:den></m:f></m:e></m:func>"#
            ),
            r"\lim _{n\rightarrow \infty }\frac{1}{n}"
        );
    }

    #[test]
    fn native_function_contents_work_without_the_container() {
        assert_eq!(
            read_math(r#"<m:r><m:rPr><m:nor/></m:rPr><m:t>sin</m:t></m:r><m:r><m:t>x</m:t></m:r>"#),
            r"\sin x"
        );
    }

    #[test]
    fn native_function_names_keep_operator_semantics_across_editor_run_shapes() {
        for (name, expected) in [
            (
                r#"<m:r><m:rPr><m:scr m:val="roman"/><m:sty m:val="p"/></m:rPr><m:t>sin</m:t></m:r>"#,
                r"\sin x",
            ),
            (
                r#"<m:r><m:t>s</m:t></m:r><m:r><m:t>in</m:t></m:r>"#,
                r"\sin x",
            ),
            (r#"<m:r><m:t>rank</m:t></m:r>"#, r"\operatorname{rank}x"),
            (
                r#"<m:sSup><m:e><m:r><m:t>sin</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup>"#,
                r"\sin ^{2}x",
            ),
        ] {
            assert_eq!(
                read_math(&format!(
                    "<m:func><m:fName>{name}</m:fName><m:e><m:r><m:t>x</m:t></m:r></m:e></m:func>"
                )),
                expected,
                "function name: {name}"
            );
        }
    }

    #[test]
    fn explicit_roman_script_matches_the_default_math_alphabet() {
        for style in ["p", "i", "b", "bi"] {
            let default = read_math(&format!(
                r#"<m:r><m:rPr><m:sty m:val="{style}"/></m:rPr><m:t>x</m:t></m:r>"#
            ));
            for script in ["<m:scr/>", r#"<m:scr m:val="roman"/>"#] {
                assert_eq!(
                    read_math(&format!(
                        r#"<m:r><m:rPr>{script}<m:sty m:val="{style}"/></m:rPr><m:t>x</m:t></m:r>"#
                    )),
                    default,
                    "script={script}, style={style}"
                );
            }
        }
    }

    #[test]
    fn normal_text_respects_explicit_false_values() {
        for (normal, expected) in [
            ("", "ab"),
            (r#"<m:nor m:val="0"/>"#, "ab"),
            (r#"<m:nor m:val="false"/>"#, "ab"),
            ("<m:nor/>", r"\mathrm{ab}"),
            (r#"<m:nor m:val="1"/>"#, r"\mathrm{ab}"),
            (r#"<m:nor m:val="true"/>"#, r"\mathrm{ab}"),
        ] {
            assert_eq!(
                read_math(&format!("<m:r><m:rPr>{normal}</m:rPr><m:t>ab</m:t></m:r>")),
                expected,
                "normal-text property: {normal}"
            );
        }
    }

    #[test]
    fn degree_visibility_uses_the_complete_on_off_value_contract() {
        for (hidden, expected) in [
            ("", r"\sqrt[3]{x}"),
            (r#"<m:degHide m:val="0"/>"#, r"\sqrt[3]{x}"),
            (r#"<m:degHide m:val="false"/>"#, r"\sqrt[3]{x}"),
            ("<m:degHide/>", r"\sqrt{x}"),
            (r#"<m:degHide m:val="1"/>"#, r"\sqrt{x}"),
            (r#"<m:degHide m:val="true"/>"#, r"\sqrt{x}"),
        ] {
            assert_eq!(
                read_math(&format!(
                    "<m:rad><m:radPr>{hidden}</m:radPr><m:deg><m:r><m:t>3</m:t></m:r></m:deg><m:e><m:r><m:t>x</m:t></m:r></m:e></m:rad>"
                )),
                expected,
                "degree visibility property: {hidden}"
            );
        }
    }

    #[test]
    fn native_delimiter_keeps_all_arguments_and_its_separator() {
        for (properties, expected) in [
            ("", r"\left( a\vert b \right)"),
            (
                r#"<m:dPr><m:sepChr m:val=";"/></m:dPr>"#,
                r"\left( a;b \right)",
            ),
            (
                r#"<m:dPr><m:sepChr m:val=""/></m:dPr>"#,
                r"\left( ab \right)",
            ),
            ("<m:dPr><m:sepChr/></m:dPr>", r"\left( ab \right)"),
            (
                r#"<m:dPr><m:sepChr m:val="│"/></m:dPr>"#,
                r"\left( a\vert b \right)",
            ),
        ] {
            assert_eq!(
                read_math(&format!(
                    "<m:d>{properties}<m:e><m:r><m:t>a</m:t></m:r></m:e><m:e><m:r><m:t>b</m:t></m:r></m:e></m:d>"
                )),
                expected
            );
        }
    }

    #[test]
    fn unsupported_content_cannot_disappear_inside_an_argument() {
        for body in [
            "<m:unknownContent><m:r><m:t>x</m:t></m:r></m:unknownContent>",
            "<m:f><m:num><m:unknownContent/></m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f>",
            r#"<foreign:r xmlns:foreign="urn:foreign-math"><foreign:t>x</foreign:t></foreign:r>"#,
        ] {
            let xml = format!(r#"<m:oMath xmlns:m="{M}">{body}</m:oMath>"#);
            let error = omath_to_latex(&fromstring(xml.as_bytes()).unwrap()).unwrap_err();
            assert!(
                error.starts_with(UNSUPPORTED_ELEMENT_ERROR_PREFIX),
                "{error}"
            );
        }
    }

    #[test]
    fn math_revisions_recover_current_content_and_skip_deleted_content() {
        let xml = format!(
            r#"<m:oMath xmlns:m="{M}" xmlns:w="{W}"><w:bookmarkStart/><m:r><m:t>a</m:t></m:r><w:del><m:unknownContent/></w:del><w:ins><m:r><m:t>+b</m:t></m:r></w:ins><w:moveFrom><m:r><m:t>OLD</m:t></m:r></w:moveFrom><w:moveTo><m:r><m:t>+c</m:t></m:r></w:moveTo><w:bookmarkEnd/></m:oMath>"#
        );
        assert_eq!(
            omath_to_latex(&fromstring(xml.as_bytes()).unwrap()).unwrap(),
            "a+b+c"
        );
    }

    fn lit(text: &str, upright: bool, bold: bool) -> Lit {
        Lit {
            text: text.into(),
            upright,
            bold,
            script: None,
            math_style: None,
        }
    }

    // Expected values below were produced by the Python reference (1.1.0).

    #[test]
    fn upright_prose_reads_back_as_text() {
        assert_eq!(lit_latex(&lit("a b", true, false)), r"\text{a b}");
        assert_eq!(lit_latex(&lit("x y", true, true)), r"\textbf{x y}");
        assert_eq!(
            lit_latex(&lit("a_b {c} 50% & #$", true, false)),
            r"\text{a\_b \{c\} 50\% \& \#\$}"
        );
        assert_eq!(lit_latex(&lit("é-ü", true, false)), r"\text{é-ü}");
        // words, alphanumerics and italic runs keep their old forms
        assert_eq!(lit_latex(&lit("ab", true, false)), r"\mathrm{ab}");
        assert_eq!(lit_latex(&lit("x2", true, false)), "x2");
        assert_eq!(lit_latex(&lit("a²", true, false)), "a²");
        assert_eq!(lit_latex(&lit("١٢a", true, false)), "١٢a");
        assert_eq!(lit_latex(&lit("a b", false, false)), "a b");
    }

    #[test]
    fn round_trips_text_and_minus() {
        let rt = |latex: &str| omath_to_latex(&render_inline(latex).unwrap()).unwrap();
        assert_eq!(rt(r"a \text{ if } b"), r"a\text{ if }b");
        assert_eq!(rt(r"\text{well-known}"), r"\text{well-known}");
        assert_eq!(rt(r"\textbf{x y}"), r"\textbf{x y}");
        assert_eq!(rt(r"\text{a_b {c} 50%}"), "{a}_{b} c 50%");
        assert_eq!(rt(r"\mathrm{Beta}"), r"\mathrm{Beta}");
        assert_eq!(rt(r"\text{x2}"), "x2");
        assert_eq!(rt(r"\text{a1 b}"), r"\text{a1 b}");
        assert_eq!(rt(r"\text{ab}"), r"\mathrm{ab}");
        assert_eq!(rt(r"a - b"), "a-b");
        assert_eq!(rt(r"\text{-}"), "-");
    }
}
