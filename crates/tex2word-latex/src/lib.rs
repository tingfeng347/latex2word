//! IR -> LaTeX writer, the round-trip back end (port of
//! `backend/latex_writer.py`).
//!
//! Walks the IR and emits compilable LaTeX. Each node's retained original
//! source is spliced in where present (figures, raw passthroughs) and the
//! rest is rebuilt structurally. This is a structural round trip, not a
//! byte-identical one.

use std::collections::BTreeMap;
use std::fmt;

use tex2word_ir::{pystr, *};

/// A `KeyError` the reference raises for a value outside its lookup tables
/// (a table alignment or TOC kind it doesn't know).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatexError(pub String);

impl fmt::Display for LatexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LatexError {}

type R<T> = Result<T, LatexError>;

fn key_error(key: &str) -> LatexError {
    LatexError(json::py_str_repr(key))
}

fn multirow_position(cell: &TableCell) -> R<&'static str> {
    match cell.vertical_align.as_deref() {
        None | Some("center") => Ok(""),
        Some("top") => Ok("[t]"),
        Some("bottom") => Ok("[b]"),
        Some(other) => Err(LatexError(format!(
            "unsupported multirow vertical alignment {other:?}"
        ))),
    }
}

fn heading_cmd(level: i64, book: bool) -> &'static str {
    let cmd = if book {
        match level {
            1 => "chapter",
            2 => "section",
            3 => "subsection",
            4 => "subsubsection",
            5 => "paragraph",
            _ => "",
        }
    } else {
        match level {
            1 => "section",
            2 => "subsection",
            3 => "subsubsection",
            4 => "paragraph",
            _ => "",
        }
    };
    if cmd.is_empty() {
        "section"
    } else {
        cmd
    }
}

fn emph_cmd(kind: &str) -> &'static str {
    match kind {
        "bold" => "textbf",
        "italic" => "emph",
        "upright" => "textup",
        "underline" => "underline",
        "typewriter" => "texttt",
        "smallcaps" => "textsc",
        "superscript" => "textsuperscript",
        "subscript" => "textsubscript",
        "strike" => "sout",
        "highlight" => "hl",
        _ => "emph",
    }
}

/// `w:sz` half-points -> the LaTeX size declaration.
fn hp_size_cmd(hp: i64) -> Option<&'static str> {
    Some(match hp {
        10 => "tiny",
        14 => "scriptsize",
        16 => "footnotesize",
        18 => "small",
        24 => "large",
        29 => "Large",
        34 => "LARGE",
        41 => "huge",
        50 => "Huge",
        _ => return None,
    })
}

fn cite_cmd(mode: &str) -> &'static str {
    match mode {
        "paren" => "citep",
        "text" => "citet",
        "bare" => "citealp",
        "text-bare" => "citealt",
        "foot" => "footcite",
        "author" => "citeauthor",
        "year" => "citeyear",
        "num" => "citenum",
        _ => "cite",
    }
}

/// BCP-47 -> babel option (common languages).
fn babel_name(lang: &str) -> Option<&'static str> {
    Some(match lang {
        "en-US" => "english",
        "en-GB" => "british",
        "de-DE" => "ngerman",
        "de-AT" => "naustrian",
        "fr-FR" => "french",
        "fr-CA" => "canadien",
        "es-ES" => "spanish",
        "it-IT" => "italian",
        "pt-PT" => "portuguese",
        "pt-BR" => "brazilian",
        "nl-NL" => "dutch",
        "ru-RU" => "russian",
        "pl-PL" => "polish",
        "sv-SE" => "swedish",
        "da-DK" => "danish",
        "nb-NO" => "norsk",
        "fi-FI" => "finnish",
        "cs-CZ" => "czech",
        "el-GR" => "greek",
        "tr-TR" => "turkish",
        "ja-JP" => "japanese",
        "zh-CN" => "chinese",
        _ => return None,
    })
}

fn align_letter(align: &str) -> R<&'static str> {
    match align {
        "left" => Ok("l"),
        "center" => Ok("c"),
        "right" => Ok("r"),
        other => Err(key_error(other)),
    }
}

/// `\cmidrule` lines for the bordered (`border_bottom`) cells of a row.
fn partial_rule_latex(row: &TableRow) -> String {
    let mut cols: Vec<i64> = Vec::new();
    let mut col = 1;
    for cell in &row.cells {
        if cell.border_bottom {
            cols.extend(col..col + cell.colspan);
        }
        col += cell.colspan;
    }
    if cols.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    let (mut start, mut prev) = (cols[0], cols[0]);
    for c in cols[1..].iter().copied().chain([-1]) {
        if c != prev + 1 {
            out.push_str(&format!("\\cmidrule{{{start}-{prev}}}"));
            start = c;
        }
        prev = c;
    }
    out
}

/// Escape LaTeX specials in plain text.
pub fn latex_escape(text: &str) -> String {
    let text = text.replace('\\', "\\textbackslash{}");
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '&' | '%' | '$' | '#' | '_' | '{' | '}') {
            out.push('\\');
        }
        out.push(c);
    }
    out.replace('~', "\\textasciitilde{}")
        .replace('^', "\\textasciicircum{}")
}

fn truthy<T>(v: &Option<Vec<T>>) -> Option<&Vec<T>> {
    v.as_ref().filter(|x| !x.is_empty())
}

fn nonempty(v: &Option<String>) -> Option<&str> {
    v.as_deref().filter(|x| !x.is_empty())
}

fn theorem_env(kind: &str) -> String {
    if kind == "Proof" {
        "proof".into()
    } else {
        pystr::lower(kind)
    }
}

/// The IR -> LaTeX writer.
#[derive(Debug, Default)]
pub struct LatexWriter {
    book: bool,
    appendix_emitted: bool,
    columns: i64,
    source_chapter: bool,
    source_toc: bool,
    italic: bool,
}

enum ClassSignatureToken {
    Text(String),
    Tab(bool),
}

impl LatexWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// IR shapes are absolute. Keep nested explicit italics from becoming
    /// a second \emph, which would switch them back to upright in LaTeX.
    fn emphasis_content<T>(
        &mut self,
        emphasis: &Emphasis,
        render: impl FnOnce(&mut Self, &[Inline]) -> R<T>,
    ) -> R<(&'static str, T)> {
        let previous = self.italic;
        let command = if emphasis.kind == "italic" && previous {
            "textit"
        } else {
            emph_cmd(&emphasis.kind)
        };
        match emphasis.kind.as_str() {
            "italic" => self.italic = true,
            "upright" => self.italic = false,
            _ => {}
        }
        let result = render(self, &emphasis.inlines);
        self.italic = previous;
        result.map(|content| (command, content))
    }

    /// Serialize a document.
    pub fn write(&mut self, doc: &Document) -> R<String> {
        // The supported adapter is a body-level widetext region. Count using
        // the shared walk as well as at the root so regions hidden in a table,
        // list, note, abstract or another region cannot silently disappear.
        let supported_top = doc
            .blocks
            .iter()
            .filter(|block| {
                matches!(block, Block::LayoutRegion(region)
                if region.source_environment == "widetext" && region.columns == 1)
            })
            .count();
        let mut region_count = 0;
        let supported_column_changes = doc
            .blocks
            .iter()
            .filter(|block| matches!(block, Block::ColumnChange(_)))
            .count();
        let mut column_changes = 0;
        let mut source_chapter = false;
        let mut source_toc = false;
        let mut count = |node: walk::NodeRef<'_>| {
            if matches!(node, walk::NodeRef::Block(Block::ColumnChange(_))) {
                column_changes += 1;
            }
            if matches!(node, walk::NodeRef::Block(Block::LayoutRegion(_))) {
                region_count += 1;
            }
            if matches!(node, walk::NodeRef::Block(Block::Heading(heading))
                if heading.source_command.as_deref() == Some("chapter"))
            {
                source_chapter = true;
            }
            if matches!(node, walk::NodeRef::Block(Block::TableOfContents(toc))
                if toc.page_break_before.is_some())
            {
                source_toc = true;
            }
        };
        walk::for_each_node(&doc.blocks, &mut count);
        walk::meta_for_each_node(&doc.meta, &mut count);
        let multicol =
            (3..=8).contains(&doc.meta.columns) && column_changes == 0 && region_count == 0;
        if !matches!(doc.meta.columns, 1 | 2) && !multicol {
            return Err(LatexError(format!(
                "LaTeX export supports one or two columns with layout changes or 3–8 fixed columns, not {} in this layout",
                doc.meta.columns
            )));
        }
        if column_changes != supported_column_changes {
            return Err(LatexError(
                "persistent column declarations can be exported only at document body level".into(),
            ));
        }
        if region_count != supported_top {
            return Err(LatexError(
                "LaTeX export supports only body-level widetext regions with one column; nested or unknown layout regions cannot be exported".into(),
            ));
        }
        self.book = doc.book || source_chapter;
        self.source_chapter = source_chapter;
        self.source_toc = source_toc;
        self.columns = doc.meta.columns;
        let top_table_index = {
            let first_table = doc
                .blocks
                .iter()
                .position(|block| matches!(block, Block::Table(_)));
            doc.blocks.iter().enumerate().find_map(|(index, block)| {
                matches!(block, Block::Table(table) if table.float_placement.as_deref() == Some("t"))
                    .then_some(index)
            }).filter(|index| {
                *index == first_table.unwrap_or(usize::MAX)
                    && truthy(&doc.meta.title).is_some()
                    && truthy(&doc.meta.abstract_).is_some()
            })
        };
        let mut body_parts = Vec::with_capacity(doc.blocks.len());
        for (index, block) in doc.blocks.iter().enumerate() {
            if Some(index) != top_table_index {
                body_parts.push(self.block(block)?);
            }
        }
        let body = body_parts.join("\n\n");
        let mut preamble = self.preamble(doc);
        let body = if multicol {
            preamble.push_str("\n\\usepackage{multicol}");
            format!(
                "\\begin{{multicols}}{{{}}}\n{body}\n\\end{{multicols}}",
                doc.meta.columns
            )
        } else {
            body
        };
        let top_table = top_table_index.and_then(|index| match &doc.blocks[index] {
            Block::Table(table) => Some(table),
            _ => None,
        });
        let meta = self.frontmatter(&doc.meta, top_table)?;
        let parts = [
            preamble.as_str(),
            "\\begin{document}",
            &meta,
            &body,
            "\\end{document}",
            "",
        ];
        Ok(parts
            .iter()
            .filter(|p| !p.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join("\n"))
    }

    // -- preamble ---------------------------------------------------------------

    fn preamble(&self, doc: &Document) -> String {
        let mut feat = Features::default();
        scan(&doc.blocks, &mut feat);
        if let Some(a) = truthy(&doc.meta.abstract_) {
            scan(a, &mut feat);
        }
        for inlines in doc
            .meta
            .title
            .iter()
            .chain(doc.meta.authors.iter())
            .chain(doc.meta.date.iter())
            .chain(doc.meta.affiliations.iter())
            .chain(doc.meta.keywords.iter())
        {
            scan_inlines(inlines, &mut feat);
        }
        let cls = if self.book { "report" } else { "article" };
        let column_option = if doc.meta.columns == 2 {
            "[twocolumn]"
        } else {
            ""
        };
        let mut lines = vec![
            format!("\\documentclass{column_option}{{{cls}}}"),
            "\\usepackage[utf8]{inputenc}".to_string(),
        ];
        if let Some(b) = babel_name(doc.meta.language.as_deref().unwrap_or("")) {
            lines.push(format!("\\usepackage[{b}]{{babel}}"));
        }
        if feat.backmatter_colors {
            lines.push("\\usepackage{xcolor}".into());
        }
        if feat.backmatter_strike {
            lines.push("\\usepackage[normalem]{ulem}".into());
        }
        if feat.backmatter_highlight {
            lines.push("\\usepackage{soul}".into());
        }
        let m = &doc.meta;
        if nonempty(&m.cjk_main_font).is_some()
            || nonempty(&m.cjk_sans_font).is_some()
            || nonempty(&m.cjk_mono_font).is_some()
        {
            lines.push("\\usepackage{xeCJK}".into());
        } else if nonempty(&m.main_font).is_some() {
            lines.push("\\usepackage{fontspec}".into());
        }
        if let Some(f) = nonempty(&m.main_font) {
            lines.push(format!("\\setmainfont{{{f}}}"));
        }
        if let Some(f) = nonempty(&m.cjk_main_font) {
            lines.push(format!("\\setCJKmainfont{{{f}}}"));
        }
        if let Some(f) = nonempty(&m.cjk_sans_font) {
            lines.push(format!("\\setCJKsansfont{{{f}}}"));
        }
        if let Some(f) = nonempty(&m.cjk_mono_font) {
            lines.push(format!("\\setCJKmonofont{{{f}}}"));
        }
        let mut add = |cond: bool, pkgs: &[&str]| {
            if cond {
                lines.extend(pkgs.iter().map(|p| p.to_string()));
            }
        };
        add(
            feat.math,
            &["\\usepackage{amsmath}", "\\usepackage{amssymb}"],
        );
        add(feat.mathtools, &["\\usepackage{mathtools}"]);
        add(feat.graphics, &["\\usepackage{graphicx}"]);
        add(feat.tikz, &["\\usepackage{tikz}"]);
        add(
            feat.layout_region && doc.meta.columns == 2,
            &["\\usepackage{cuted}"],
        );
        add(feat.subfig, &["\\usepackage{subcaption}"]);
        add(feat.booktabs, &["\\usepackage{booktabs}"]);
        add(feat.multirow, &["\\usepackage{multirow}"]);
        add(
            feat.algorithm,
            &["\\usepackage{algorithm}", "\\usepackage{algpseudocode}"],
        );
        add(feat.links || feat.refs, &["\\usepackage{hyperref}"]);
        add(feat.cleveref, &["\\usepackage{cleveref}"]);
        add(feat.cites, &["\\usepackage{natbib}"]);
        add(feat.index, &["\\usepackage{makeidx}", "\\makeindex"]);
        add(
            feat.abstract_section,
            &[
                "\\newenvironment{tex2wordabstractsection}{%",
                "  \\begingroup",
                "  \\def\\abstract{\\par\\ignorespaces}%",
                "  \\def\\endabstract{\\par}%",
                "  \\expandafter\\def\\csname abstract*\\endcsname{\\par\\ignorespaces}%",
                "  \\expandafter\\def\\csname endabstract*\\endcsname{\\par}%",
                "}{\\endgroup}",
            ],
        );
        add(
            self.source_chapter || self.source_toc,
            &[
                "\\newcommand{\\tex2wordchapterstart}{%",
                "  \\let\\tex2wordsavedclearpage\\clearpage",
                "  \\let\\tex2wordsavedcleardoublepage\\cleardoublepage",
                "  \\let\\clearpage\\relax",
                "  \\let\\cleardoublepage\\relax",
                "}",
                "\\newcommand{\\tex2wordchapterfinish}{%",
                "  \\let\\clearpage\\tex2wordsavedclearpage",
                "  \\let\\cleardoublepage\\tex2wordsavedcleardoublepage",
                "}",
            ],
        );
        for (env, display) in &feat.theorem_kinds {
            if env != "proof" {
                lines.push(format!("\\newtheorem{{{env}}}{{{display}}}"));
            }
        }
        lines.join("\n")
    }

    fn frontmatter(&mut self, meta: &DocumentMeta, top_table: Option<&Table>) -> R<String> {
        let mut out: Vec<String> = Vec::new();
        if let Some(title) = truthy(&meta.title) {
            let head = match nonempty(&meta.running_head) {
                Some(rh) => format!("[{}]", latex_escape(rh)),
                None => String::new(),
            };
            out.push(format!("\\title{head}{{{}}}", self.inlines(title)?));
        } else if let Some(rh) = nonempty(&meta.running_head) {
            out.push(format!("\\markright{{{}}}", latex_escape(rh)));
        }
        for author in &meta.authors {
            out.push(format!("\\author{{{}}}", self.inlines(author)?));
        }
        for affil in &meta.affiliations {
            out.push(format!("\\affiliation{{{}}}", self.inlines(affil)?));
        }
        if let Some(date) = truthy(&meta.date) {
            out.push(format!("\\date{{{}}}", self.inlines(date)?));
        }
        if truthy(&meta.title).is_some() {
            out.push("\\maketitle".into());
        }
        if let Some(table) = top_table {
            out.push(self.table(table)?);
        }
        if let Some(a) = truthy(&meta.abstract_) {
            out.push("\\begin{abstract}".into());
            out.push(self.blocks(a)?);
            out.push("\\end{abstract}".into());
        }
        if let Some(k) = truthy(&meta.keywords) {
            out.push(format!("\\keywords{{{}}}", self.inlines(k)?));
        }
        Ok(out.join("\n"))
    }

    // -- blocks -------------------------------------------------------------------

    fn blocks(&mut self, blocks: &[Block]) -> R<String> {
        let mut parts = Vec::with_capacity(blocks.len());
        for b in blocks {
            parts.push(self.block(b)?);
        }
        Ok(parts.join("\n\n"))
    }

    fn block(&mut self, block: &Block) -> R<String> {
        Ok(match block {
            Block::ColumnChange(change) => {
                self.columns = change.columns;
                match change.columns {
                    1 => "\\onecolumn".into(),
                    2 => "\\twocolumn".into(),
                    columns => {
                        return Err(LatexError(format!(
                            "unsupported body column count {columns}"
                        )))
                    }
                }
            }
            Block::PageBreak(page) => match page.kind.as_str() {
                "newpage" | "clearpage" => format!("\\{}", page.kind),
                "floatpage" => "\\clearpage".into(),
                _ => {
                    return Err(LatexError(format!(
                        "unsupported page-break kind {:?}",
                        page.kind
                    )))
                }
            },
            Block::ClassPage(page) => {
                if !page.has_supported_profile() {
                    return Err(LatexError(format!(
                        "unsupported class-page source/profile {:?}/{:?}",
                        page.source_command, page.profile
                    )));
                }
                if !page.has_supported_blocks() {
                    return Err(LatexError(
                        "class-page contains a body structure unsupported by its audited profile"
                            .into(),
                    ));
                }
                if page.cover_roles().is_some() {
                    return self.cover_page(page);
                }
                if page.is_backmatter() {
                    return self.backmatter_page(page);
                }
                if page.is_committee() {
                    return self.committee_page(page);
                }
                let copyright = page.source_command == "copyrightpage";
                let mut lines = vec!["\\begingroup".to_string()];
                if page.page_break_before {
                    lines.push("\\clearpage".into());
                }
                lines.push("\\thispagestyle{empty}".into());
                if !page.title.is_empty() {
                    let title = self.inlines(&page.title)?;
                    if copyright {
                        lines.push(format!(
                            "\\vspace*{{40bp}}\\par\n{{\\centering\\sffamily\\fontsize{{22bp}}{{26bp}}\\selectfont {title}\\par}}\n\\vspace{{36bp}}"
                        ));
                    } else {
                        // Use the current native title, without invoking the
                        // source class command or its cached declaration.
                        let command = if self.book { "chapter" } else { "section" };
                        lines.push(format!(
                            "\\begingroup\n\\let\\clearpage\\relax\n\\let\\cleardoublepage\\relax\n\\{command}*{{{title}}}\n\\endgroup\n\\addcontentsline{{toc}}{{{command}}}{{{title}}}"
                        ));
                    }
                }
                let signature_start = page.signature_start();
                for (index, block) in page.blocks.iter().enumerate() {
                    if matches!(block, Block::PageBreak(_)) {
                        lines.push(self.block(block)?);
                        continue;
                    }
                    let signature = index >= signature_start;
                    let (size, baseline, before) = if signature {
                        if copyright {
                            (
                                "12",
                                "23.4",
                                if index == signature_start { "33" } else { "6" },
                            )
                        } else {
                            ("13", "18", "79")
                        }
                    } else {
                        (
                            if copyright { "14" } else { "12" },
                            if copyright { "26" } else { "21" },
                            if index == 0 {
                                if copyright {
                                    "13"
                                } else {
                                    "12"
                                }
                            } else {
                                "0"
                            },
                        )
                    };
                    let left = if signature {
                        if copyright {
                            "\\leftskip=43bp \\parindent=0pt \\noindent"
                        } else {
                            "\\leftskip=5.4cm \\parindent=0pt \\noindent"
                        }
                    } else {
                        ""
                    };
                    let body = if signature {
                        let Block::Paragraph(paragraph) = block else {
                            unreachable!()
                        };
                        self.class_signature(paragraph, copyright, index != signature_start)?
                    } else {
                        self.block(block)?
                    };
                    lines.push(format!(
                        "\\par\\vspace{{{before}bp}}\n\\begingroup\\fontsize{{{size}bp}}{{{baseline}bp}}\\selectfont {left}\n{body}\\par\n\\endgroup"
                    ));
                }
                lines.push("\\endgroup".into());
                if page.page_break_after {
                    lines.push("\\clearpage".into());
                }
                lines.join("\n")
            }
            Block::AbstractSection(section) => {
                if !matches!(
                    section.source_environment.as_str(),
                    "abstract" | "abstract*"
                ) {
                    return Err(LatexError(format!(
                        "unsupported abstract-section source environment {:?}",
                        section.source_environment
                    )));
                }
                let page = if section.page_break_before {
                    "\\clearpage\n"
                } else {
                    ""
                };
                let title = match &section.title {
                    Some(title) => format!(
                        "\\begin{{center}}\n\\textbf{{{}}}\n\\end{{center}}\n\n",
                        self.inlines(title)?
                    ),
                    None => String::new(),
                };
                format!(
                    "\\begin{{tex2wordabstractsection}}\n{page}\\begin{{{env}}}\n{title}{}\n\\end{{{env}}}\n\\end{{tex2wordabstractsection}}",
                    self.blocks(&section.blocks)?,
                    env = section.source_environment,
                )
            }
            Block::Heading(h) => {
                let source_chapter = match h.source_command.as_deref() {
                    Some("chapter") if h.level == 1 && !h.part => true,
                    Some(command) => {
                        return Err(LatexError(format!(
                            "unsupported source-heading command or structure {command:?}"
                        )))
                    }
                    None if h.page_break_before => {
                        return Err(LatexError(
                            "heading pagination requires a supported source chapter identity"
                                .into(),
                        ))
                    }
                    None => false,
                };
                let cmd = if source_chapter {
                    "chapter"
                } else if h.part {
                    "part"
                } else {
                    heading_cmd(h.level, self.book)
                };
                let star = if h.numbered { "" } else { "*" };
                let label = match nonempty(&h.label) {
                    Some(l) => format!("\\label{{{l}}}"),
                    None => String::new(),
                };
                let mut prefix = "";
                if h.appendix && !self.appendix_emitted {
                    prefix = "\\appendix\n";
                    self.appendix_emitted = true;
                }
                let counter_override = if h.chapter_profile.is_some() && h.numbered {
                    let visible = h.chapter_label.as_deref().unwrap_or(if h.appendix {
                        "Appendix A"
                    } else {
                        "Chapter 1"
                    });
                    let number = if h.appendix {
                        let suffix = visible.strip_prefix("Appendix ")
                            .filter(|letter| letter.len() == 1 && letter.as_bytes()[0].is_ascii_uppercase())
                            .ok_or_else(|| LatexError(format!("native appendix label {visible:?} cannot be represented as an appendix counter")))?;
                        i64::from(suffix.as_bytes()[0] - b'A' + 1)
                    } else {
                        visible.strip_prefix("Chapter ")
                            .filter(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
                            .and_then(|digits| digits.parse::<i64>().ok())
                            .filter(|number| *number > 0 && *number < 1_000_000)
                            .ok_or_else(|| LatexError(format!("native chapter label {visible:?} cannot be represented as a chapter counter")))?
                    };
                    if number != 1 {
                        format!("\\setcounter{{chapter}}{{{}}}\n", number - 1)
                    } else {
                        String::new()
                    }
                } else {
                    String::new()
                };
                let heading = format!(
                    "{prefix}{counter_override}\\{cmd}{star}{{{}}}{label}",
                    self.inlines(&h.inlines)?
                );
                if source_chapter {
                    let page = if h.page_break_before {
                        "\\clearpage\n"
                    } else {
                        ""
                    };
                    // Save/restore instead of grouping: chapter's afterheading
                    // paragraph state must remain active for the following body.
                    format!("{page}\\tex2wordchapterstart\n{heading}\n\\tex2wordchapterfinish")
                } else {
                    heading
                }
            }
            Block::Paragraph(p) => {
                let prefix = match p.indent {
                    Some(true) => "\\indent ",
                    Some(false) => "\\noindent ",
                    None => "",
                };
                let body = format!("{prefix}{}", self.inlines(&p.inlines)?);
                let env = match p.align.as_deref().unwrap_or("") {
                    "center" => "center",
                    "left" => "flushleft",
                    "right" => "flushright",
                    _ => return Ok(body),
                };
                format!("\\begin{{{env}}}\n{body}\n\\end{{{env}}}")
            }
            Block::MathBlock(mb) => math_block(mb),
            Block::EquationGroup(group) => {
                let label = group
                    .label
                    .as_deref()
                    .map(|label| format!("\\label{{{label}}}\n"))
                    .unwrap_or_default();
                format!(
                    "\\begin{{subequations}}\n{label}{}\n\\end{{subequations}}",
                    self.blocks(&group.blocks)?
                )
            }
            Block::LayoutRegion(region) => {
                if self.columns == 2 {
                    let mut has_note = false;
                    walk::for_each_node(&region.blocks, |node| {
                        if matches!(
                            node,
                            walk::NodeRef::Inline(Inline::Footnote(_) | Inline::Endnote(_))
                        ) {
                            has_note = true;
                        }
                    });
                    if has_note {
                        return Err(LatexError(
                            "LaTeX export cannot preserve notes inside a two-column widetext region: cuted strip may discard them".into(),
                        ));
                    }
                }
                let content = self.blocks(&region.blocks)?;
                if self.columns == 2 {
                    format!("\\begin{{strip}}\n{content}\n\\end{{strip}}")
                } else {
                    format!("{{\n{content}\n}}")
                }
            }
            Block::ItemList(l) => self.list(l)?,
            Block::Table(t) => self.table(t)?,
            Block::Figure(f) => {
                if f.source.is_empty() {
                    self.figure(f)?
                } else {
                    fn skip_source_trivia(mut source: &str) -> &str {
                        loop {
                            source = source.trim_start();
                            let Some(comment) = source.strip_prefix('%') else {
                                return source;
                            };
                            source = comment
                                .split_once('\n')
                                .map_or("", |(_, remaining)| remaining);
                        }
                    }
                    let source_environment = skip_source_trivia(&f.source)
                        .strip_prefix("\\begin")
                        .map(skip_source_trivia)
                        .and_then(|source| source.strip_prefix('{'))
                        .and_then(|source| source.split_once('}'))
                        .map(|(environment, _)| environment.trim());
                    if let Some(environment @ ("marginfigure" | "marginfigure*")) =
                        source_environment
                    {
                        return Err(LatexError(format!(
                            "LaTeX export cannot replay unsupported source environment {environment}: the generated article/report preamble does not define it"
                        )));
                    }
                    f.source.clone()
                }
            }
            Block::CodeBlock(c) => format!("\\begin{{verbatim}}\n{}\n\\end{{verbatim}}", c.text),
            Block::Quote(q) => {
                let head = match truthy(&q.title) {
                    Some(t) => format!("\\textbf{{{}}}\n\n", self.inlines(t)?),
                    None => String::new(),
                };
                format!(
                    "\\begin{{quote}}\n{head}{}\n\\end{{quote}}",
                    self.blocks(&q.blocks)?
                )
            }
            Block::Theorem(t) => {
                let env = theorem_env(&t.kind);
                let title = match truthy(&t.title) {
                    Some(ti) => format!("[{}]", self.inlines(ti)?),
                    None => String::new(),
                };
                let label = match nonempty(&t.label) {
                    Some(l) => format!("\\label{{{l}}}\n"),
                    None => String::new(),
                };
                format!(
                    "\\begin{{{env}}}{title}\n{label}{}\n\\end{{{env}}}",
                    self.blocks(&t.blocks)?
                )
            }
            Block::Algorithm(a) => self.algorithm(a)?,
            Block::Bibliography(b) => bibliography(b),
            Block::TableOfContents(t) => {
                let command = match t.kind.as_str() {
                    "contents" => "\\tableofcontents",
                    "figures" => "\\listoffigures",
                    "tables" => "\\listoftables",
                    other => return Err(key_error(other)),
                };
                match t.page_break_before {
                    None => command.into(),
                    Some(page) => {
                        let page = if page { "\\clearpage\n" } else { "" };
                        format!("{page}\\tex2wordchapterstart\n{command}\n\\tex2wordchapterfinish")
                    }
                }
            }
            Block::Index(_) => "\\printindex".into(),
            Block::RawPassthrough(r) => r.latex.clone(),
        })
    }

    fn list(&mut self, block: &ItemList) -> R<String> {
        let env = if block.description {
            "description"
        } else if block.ordered {
            "enumerate"
        } else {
            "itemize"
        };
        let mut rows = Vec::new();
        for item in &block.items {
            let term = match truthy(&item.term) {
                Some(t) => format!("[{}]", self.inlines(t)?),
                None => String::new(),
            };
            let row = format!("\\item{term} {}", self.blocks(&item.blocks)?);
            rows.push(pystr::rstrip(&row).to_string());
        }
        Ok(format!(
            "\\begin{{{env}}}\n{}\n\\end{{{env}}}",
            rows.join("\n")
        ))
    }

    fn table(&mut self, block: &Table) -> R<String> {
        let alignment = match block.align.as_deref() {
            None | Some("center") => "\\centering",
            Some("left") => "\\raggedright",
            Some("right") => "\\raggedleft",
            Some(other) => {
                return Err(LatexError(format!("unsupported table alignment {other:?}")))
            }
        };
        let top_placement = match block.float_placement.as_deref() {
            None => false,
            Some("t") => true,
            Some(other) => {
                return Err(LatexError(format!(
                    "unsupported table float placement {other:?}"
                )))
            }
        };
        let mut colspec = String::new();
        for (i, a) in block.colspec.iter().enumerate() {
            match block
                .colwidths
                .get(i)
                .copied()
                .flatten()
                .filter(|w| *w != 0.0)
            {
                Some(w) => colspec.push_str(&format!("p{{{:.1}pt}}", w * 72.27 / 914400.0)),
                None => colspec.push_str(align_letter(a)?),
            }
        }
        if colspec.is_empty() {
            let ncols = block
                .rows
                .iter()
                .map(|r| r.cells.iter().map(|c| c.colspan).sum::<i64>())
                .max()
                .unwrap_or(1);
            colspec = "l".repeat(ncols.max(0) as usize);
        }
        let mut lines = vec![format!("\\begin{{tabular}}{{{colspec}}}")];
        if block.booktabs {
            lines.push("\\toprule".into());
        }
        for row in &block.rows {
            let mut cells = Vec::new();
            let mut column = 0_usize;
            for c in &row.cells {
                let inherited_align = block
                    .colspec
                    .get(column)
                    .map(String::as_str)
                    .unwrap_or("left");
                let width = (c.colspan == 1)
                    .then(|| block.colwidths.get(column).copied().flatten())
                    .flatten()
                    .filter(|width| *width > 0.0);
                cells.push(self.cell(c, inherited_align, width)?);
                column += c.colspan.max(1) as usize;
            }
            lines.push(cells.join(" & ") + " \\\\");
            let rule = partial_rule_latex(row);
            if !rule.is_empty() {
                lines.push(rule);
            }
            if block.booktabs && row.is_header {
                lines.push("\\midrule".into());
            }
        }
        if block.booktabs {
            lines.push("\\bottomrule".into());
        }
        lines.push("\\end{tabular}".into());
        let table = lines.join("\n");
        if block.caption.is_none() && block.label.is_none() && !top_placement {
            return Ok(if block.align.is_some() {
                format!("{{{alignment}\n{table}\n\\par}}")
            } else {
                table
            });
        }
        let star = if block.caption_numbered { "" } else { "*" };
        let cap = format!(
            "\\caption{star}{{{}}}",
            self.inlines(block.caption.as_deref().unwrap_or(&[]))?
        );
        let label = match nonempty(&block.label) {
            Some(l) => format!("\\label{{{l}}}"),
            None => String::new(),
        };
        if top_placement {
            Ok(format!(
                "\\begin{{table}}[t]\n{alignment}\n{cap}{label}\n{table}\n\\end{{table}}"
            ))
        } else {
            Ok(format!(
                "\\begin{{table}}\n{alignment}\n{table}\n{cap}{label}\n\\end{{table}}"
            ))
        }
    }

    fn cover_page(&mut self, page: &ClassPage) -> R<String> {
        let mut lines = vec!["\\begingroup".to_string()];
        if page.page_break_before {
            lines.push("\\clearpage".into());
        }
        lines.push("\\thispagestyle{empty}\\parindent=0pt\\parskip=0pt".into());
        for (index, role) in std::iter::once("title")
            .chain(page.cover_roles().unwrap().iter().copied())
            .enumerate()
        {
            let (inlines, align) = if index == 0 {
                (page.title.as_slice(), Some("center"))
            } else {
                let Block::Paragraph(paragraph) = &page.blocks[index - 1] else {
                    unreachable!()
                };
                (paragraph.inlines.as_slice(), paragraph.align.as_deref())
            };
            if index > 0 && inlines.is_empty() {
                continue;
            }
            let (size, line, before, after, bold) = page.cover_layout(role).unwrap();
            let alignment = match align {
                Some("center") => "\\centering",
                Some("left") => "\\raggedright",
                Some("right") => "\\raggedleft",
                Some("justify") | None => "",
                Some(other) => {
                    return Err(LatexError(format!(
                        "unsupported cover paragraph alignment {other:?}"
                    )))
                }
            };
            let weight = if bold { "\\bfseries" } else { "\\mdseries" };
            let text = self.inlines(inlines)?;
            lines.push(format!(
                "\\par\\vspace*{{{:.2}bp}}\n{{{alignment}{weight}\\fontsize{{{:.2}bp}}{{{:.2}bp}}\\selectfont \\noindent {text}\\par}}\n\\vspace{{{:.2}bp}}",
                before as f64 / 20.0, size as f64 / 2.0, line as f64 / 20.0, after as f64 / 20.0
            ));
        }
        lines.push("\\endgroup".into());
        if page.page_break_after {
            lines.push("\\clearpage".into());
        }
        Ok(lines.join("\n"))
    }

    fn backmatter_page(&mut self, page: &ClassPage) -> R<String> {
        let mut lines = vec!["\\begingroup".to_string()];
        if page.page_break_before {
            lines.push("\\clearpage".into());
        }
        // Expand current native content without replaying the original class
        // environment, which would restore deleted headings and page breaks.
        if !page.title.is_empty() {
            let title = self.backmatter_inlines(&page.title)?;
            let command = if self.book { "chapter" } else { "section" };
            lines.push(format!("\\par\\vspace*{{27bp}}\n{{\\centering\\sffamily\\mdseries\\fontsize{{16bp}}{{20.8bp}}\\selectfont {title}\\par}}\n\\addcontentsline{{toc}}{{{command}}}{{{title}}}\n\\vspace{{27bp}}"));
        }
        lines.push("\\fontsize{12bp}{20bp}\\selectfont\\setlength{\\parindent}{24bp}\\setlength{\\parskip}{0pt}".into());
        for block in &page.blocks {
            if let Block::Paragraph(paragraph) = block {
                let alignment = match paragraph.align.as_deref() {
                    Some("center") => "\\centering",
                    Some("left") => "\\raggedright",
                    Some("right") => "\\raggedleft",
                    Some("justify") | None => "",
                    Some(other) => {
                        return Err(LatexError(format!(
                            "unsupported backmatter paragraph alignment {other:?}"
                        )))
                    }
                };
                let indent = if paragraph.indent == Some(false) {
                    "\\noindent"
                } else {
                    "\\indent"
                };
                lines.push(format!(
                    "{{{alignment}\\setlength{{\\parindent}}{{24bp}}{indent} {}\\par}}",
                    self.backmatter_inlines(&paragraph.inlines)?
                ));
            } else {
                lines.push(self.block(block)?);
            }
        }
        lines.push("\\endgroup".into());
        if page.page_break_after {
            lines.push("\\clearpage".into());
        }
        Ok(lines.join("\n"))
    }

    fn backmatter_inlines(&mut self, inlines: &[Inline]) -> R<String> {
        let mut out = String::new();
        for inline in inlines {
            out.push_str(&match inline {
                // Emit only the gap still present in editable native text.
                // Replaying the class heading would restore deleted spacing.
                Inline::Text(text) => {
                    latex_escape(&text.value).replace('\u{2003}', r"\hspace{1em}")
                }
                Inline::FontSize(font) => format!(
                    "{{\\fontsize{{{}bp}}{{\\baselineskip}}\\selectfont {}}}",
                    font.half_points as f64 / 2.0,
                    self.backmatter_inlines(&font.inlines)?
                ),
                Inline::Emphasis(emphasis) => {
                    let (command, content) =
                        self.emphasis_content(emphasis, Self::backmatter_inlines)?;
                    format!("\\{command}{{{content}}}")
                }
                Inline::Colored(color) => {
                    let mut inner = self.backmatter_inlines(&color.inlines)?;
                    if let Some(foreground) = &color.fg {
                        inner = format!("\\textcolor[HTML]{{{foreground}}}{{{inner}}}");
                    }
                    if let Some(background) = &color.bg {
                        inner = format!("\\colorbox[HTML]{{{background}}}{{{inner}}}");
                    }
                    inner
                }
                _ => self.inline(inline)?,
            });
        }
        Ok(out)
    }

    fn committee_page(&mut self, page: &ClassPage) -> R<String> {
        let mut lines = vec!["\\begingroup".into()];
        if page.page_break_before {
            lines.push("\\clearpage".into());
        }
        lines.push("\\thispagestyle{empty}".into());
        if !page.title.is_empty() {
            lines.push(format!("\\par\\vspace*{{27bp}}\n{{\\centering\\sffamily\\mdseries\\fontsize{{16bp}}{{20bp}}\\selectfont {}\\par}}\n\\vspace{{49bp}}", self.inlines(&page.title)?));
        }
        for block in &page.blocks {
            match block {
                Block::Heading(heading) => {
                    lines.push(format!("\\par\\vspace{{26bp}}\n{{\\centering\\sffamily\\mdseries\\fontsize{{14bp}}{{20bp}}\\selectfont {}{}\\par}}\n\\vspace{{9.5bp}}",
                        self.inlines(&heading.inlines)?, heading.label.as_ref().map(|label| format!("\\label{{{label}}}")).unwrap_or_default()));
                }
                Block::Table(table) => lines.push(self.committee_table(table)?),
                _ => lines.push(self.block(block)?),
            }
        }
        lines.push("\\endgroup".into());
        if page.page_break_after {
            lines.push("\\clearpage".into());
        }
        Ok(lines.join("\n"))
    }

    fn committee_table(&mut self, table: &Table) -> R<String> {
        let columns = table
            .rows
            .iter()
            .map(|row| row.cells.iter().map(|cell| cell.colspan).sum::<i64>())
            .max()
            .unwrap_or(1)
            .max(1) as usize;
        let mut colspec = String::new();
        if !table.booktabs {
            colspec.push('|');
        }
        for index in 0..columns {
            if let Some(width) = table
                .colwidths
                .get(index)
                .copied()
                .flatten()
                .filter(|width| *width > 0.0)
            {
                colspec.push_str(&format!("p{{{:.3}bp}}", width / 12700.0));
            } else {
                colspec.push_str(align_letter(
                    table
                        .colspec
                        .get(index)
                        .map(String::as_str)
                        .unwrap_or("left"),
                )?);
            }
            if !table.booktabs {
                colspec.push('|');
            }
        }
        let mut lines = vec![format!(
            "\\begin{{center}}\n\\begin{{tabular}}{{{colspec}}}"
        )];
        if !table.booktabs {
            lines.push("\\hline".into());
        }
        for row in &table.rows {
            if row.rule_above {
                lines.push("\\hline".into());
            }
            let mut column = 0;
            let mut cells = Vec::new();
            for cell in &row.cells {
                let mut content = self.blocks(&cell.blocks)?;
                let widths = table
                    .colwidths
                    .get(column..column + cell.colspan.max(1) as usize);
                if let Some(widths) = widths.filter(|widths| {
                    widths
                        .iter()
                        .all(|width| width.is_some_and(|width| width > 0.0))
                }) {
                    let width = widths.iter().flatten().sum::<f64>() / 12700.0;
                    let alignment = match cell.align.as_str() {
                        "left" => "\\raggedright",
                        "center" => "\\centering",
                        "right" => "\\raggedleft",
                        other => {
                            return Err(LatexError(format!(
                                "unsupported committee cell alignment {other:?}"
                            )))
                        }
                    };
                    content = format!("\\parbox[t]{{{width:.3}bp}}{{{alignment} {content}\\par}}");
                }
                if let Some(shade) = nonempty(&cell.shade) {
                    content = format!("\\cellcolor[HTML]{{{shade}}}{content}");
                }
                if cell.rowspan > 1 {
                    content = format!(
                        "\\multirow{}{{{}}}{{*}}{{{content}}}",
                        multirow_position(cell)?,
                        cell.rowspan
                    );
                }
                if cell.colspan > 1 {
                    content = format!(
                        "\\multicolumn{{{}}}{{{}}}{{{content}}}",
                        cell.colspan,
                        align_letter(&cell.align)?
                    );
                }
                cells.push(content);
                column += cell.colspan.max(1) as usize;
            }
            lines.push(cells.join(" & ") + " \\\\");
            let partial = partial_rule_latex(row);
            if !partial.is_empty() {
                lines.push(partial);
            }
            if !table.booktabs || row.rule_below {
                lines.push("\\hline".into());
            }
        }
        lines.push("\\end{tabular}\n\\end{center}".into());
        Ok(lines.join("\n"))
    }

    fn cell(&mut self, cell: &TableCell, inherited_align: &str, width: Option<f64>) -> R<String> {
        // Native cell alignment is stored on its paragraph. A center/flush
        // environment cannot be used in the restricted horizontal mode of an
        // l/c/r column (or in multirow's natural-width box).
        let (mut content, alignment) = match cell.blocks.as_slice() {
            [Block::Paragraph(paragraph)] => {
                let alignment = paragraph.align.as_deref().unwrap_or(&cell.align);
                let content = self.inlines(&paragraph.inlines)?;
                if let Some(width) = width {
                    let declaration = match alignment {
                        "left" => "\\raggedright",
                        "center" => "\\centering",
                        "right" => "\\raggedleft",
                        _ => {
                            return Err(LatexError(format!(
                                "unsupported table cell alignment {alignment:?}"
                            )))
                        }
                    };
                    (
                        format!(
                            "\\parbox[t]{{{:.3}pt}}{{{declaration} {content}\\par}}",
                            width * 72.27 / 914400.0
                        ),
                        alignment,
                    )
                } else {
                    (content, alignment)
                }
            }
            _ => (self.blocks(&cell.blocks)?, cell.align.as_str()),
        };
        if let Some(shade) = nonempty(&cell.shade) {
            content = format!("\\cellcolor[HTML]{{{shade}}}{content}");
        }
        if cell.rowspan > 1 {
            content = format!(
                "\\multirow{}{{{}}}{{*}}{{{content}}}",
                multirow_position(cell)?,
                cell.rowspan
            );
        }
        if cell.colspan > 1 || (width.is_none() && alignment != inherited_align) {
            let a = align_letter(alignment)?;
            content = format!("\\multicolumn{{{}}}{{{a}}}{{{content}}}", cell.colspan);
        }
        Ok(content)
    }

    fn figure(&mut self, block: &Figure) -> R<String> {
        let environment = if block.spanning { "figure*" } else { "figure" };
        let mut lines = vec![
            format!("\\begin{{{environment}}}"),
            "\\centering".to_string(),
        ];
        if let Some(img) = &block.image {
            lines.push(format!("\\includegraphics{{{}}}", img.path));
        }
        for sub in &block.subfigures {
            lines.push("\\begin{subfigure}{0.45\\linewidth}".into());
            if let Some(img) = &sub.image {
                lines.push(format!("\\includegraphics{{{}}}", img.path));
            }
            if let Some(c) = truthy(&sub.caption) {
                lines.push(format!("\\caption{{{}}}", self.inlines(c)?));
            }
            if let Some(l) = nonempty(&sub.label) {
                lines.push(format!("\\label{{{l}}}"));
            }
            lines.push("\\end{subfigure}".into());
        }
        if block.image.is_none() && !block.blocks.is_empty() {
            lines.push(
                self.blocks(&block.blocks)?
                    .trim_end_matches('\n')
                    .to_string(),
            );
        }
        if let Some(c) = truthy(&block.caption) {
            let star = if block.caption_numbered { "" } else { "*" };
            lines.push(format!("\\caption{star}{{{}}}", self.inlines(c)?));
        }
        if let Some(l) = nonempty(&block.label) {
            lines.push(format!("\\label{{{l}}}"));
        }
        lines.push(format!("\\end{{{environment}}}"));
        Ok(lines.join("\n"))
    }

    fn algorithm(&mut self, block: &Algorithm) -> R<String> {
        let mut lines = vec!["\\begin{algorithm}".to_string()];
        if let Some(c) = truthy(&block.caption) {
            lines.push(format!("\\caption{{{}}}", self.inlines(c)?));
        }
        if let Some(l) = nonempty(&block.label) {
            lines.push(format!("\\label{{{l}}}"));
        }
        lines.push("\\begin{algorithmic}[1]".into());
        for aline in &block.lines {
            let indent = "  ".repeat(aline.indent.max(0) as usize);
            lines.push(format!("{indent}\\State {}", self.inlines(&aline.inlines)?));
        }
        lines.push("\\end{algorithmic}".into());
        lines.push("\\end{algorithm}".into());
        Ok(lines.join("\n"))
    }

    /// A signature tab is a native horizontal boundary, not TeX whitespace.
    /// Measure the current edited labels and fill to each audited stop, using
    /// actual rules for the underlined tab spans. Never recreate cached labels.
    fn class_signature(&mut self, paragraph: &Paragraph, copyright: bool, date: bool) -> R<String> {
        let stops: &[(i64, bool)] = if !copyright {
            &[(520, false), (2647, true), (3107, false), (4951, true)]
        } else if date {
            &[
                (720, false),
                (1300, false),
                (2980, true),
                (3980, false),
                (4700, false),
                (5280, false),
                (6960, true),
            ]
        } else {
            &[
                (1300, false),
                (2980, true),
                (3980, false),
                (5280, false),
                (6960, true),
            ]
        };
        let tokens = self.class_signature_tokens(&paragraph.inlines, false)?;
        if tokens.is_empty() {
            return Ok(String::new());
        }
        let tabs: Vec<_> = tokens
            .iter()
            .filter_map(|token| match token {
                ClassSignatureToken::Tab(underline) => Some(*underline),
                _ => None,
            })
            .collect();
        if tabs.len() != stops.len()
            || tabs
                .iter()
                .zip(stops)
                .any(|(actual, (_, expected))| actual != expected)
        {
            return Err(LatexError(
                "class-page signature has an unsupported native tab count or underline structure"
                    .into(),
            ));
        }
        let mut out = String::new();
        let mut segment = String::new();
        let mut previous = 0;
        let mut index = 0;
        for token in tokens {
            match token {
                ClassSignatureToken::Text(text) => segment.push_str(&text),
                ClassSignatureToken::Tab(_) => {
                    let (position, underline) = stops[index];
                    let width = (position - previous) as f64 / 20.0;
                    let fill = if underline {
                        "\\rule[-0.3ex]{\\dimen0}{0.4pt}"
                    } else {
                        "\\hspace*{\\dimen0}"
                    };
                    out.push_str(&format!(
                        "{{\\setbox0=\\hbox{{{segment}}}\\dimen0={width}bp\\advance\\dimen0 by -\\wd0\\box0\\ifdim\\dimen0>0pt {fill}\\fi}}"
                    ));
                    segment.clear();
                    previous = position;
                    index += 1;
                }
            }
        }
        out.push_str(&segment);
        let environment = match paragraph.align.as_deref() {
            Some("center") => Some("center"),
            Some("left") => Some("flushleft"),
            Some("right") => Some("flushright"),
            _ => None,
        };
        Ok(match environment {
            Some(environment) => format!("\\begin{{{environment}}}\n{out}\n\\end{{{environment}}}"),
            None => out,
        })
    }

    fn class_signature_tokens(
        &mut self,
        inlines: &[Inline],
        underline: bool,
    ) -> R<Vec<ClassSignatureToken>> {
        let mut out = Vec::new();
        for inline in inlines {
            if let Inline::Text(text) = inline {
                for (index, piece) in text.value.split('\t').enumerate() {
                    if index > 0 {
                        out.push(ClassSignatureToken::Tab(underline));
                    }
                    if !piece.is_empty() {
                        out.push(ClassSignatureToken::Text(latex_escape(piece)));
                    }
                }
                continue;
            }
            let (mut nested, prefix, suffix) = match inline {
                Inline::Emphasis(emphasis) => {
                    let (command, content) =
                        self.emphasis_content(emphasis, |writer, inlines| {
                            writer.class_signature_tokens(
                                inlines,
                                underline || emphasis.kind == "underline",
                            )
                        })?;
                    (content, format!("\\{command}{{"), "}".to_string())
                }
                Inline::FontSize(font) => (
                    self.class_signature_tokens(&font.inlines, underline)?,
                    format!(
                        "{{\\fontsize{{{}bp}}{{\\baselineskip}}\\selectfont ",
                        font.half_points as f64 / 2.0
                    ),
                    "}".to_string(),
                ),
                Inline::Colored(color) => {
                    let prefix = if let Some(background) = &color.bg {
                        format!("\\colorbox[HTML]{{{background}}}{{")
                    } else if let Some(foreground) = &color.fg {
                        format!("\\textcolor[HTML]{{{foreground}}}{{")
                    } else {
                        String::new()
                    };
                    let suffix = if prefix.is_empty() {
                        String::new()
                    } else {
                        "}".to_string()
                    };
                    (
                        self.class_signature_tokens(&color.inlines, underline)?,
                        prefix,
                        suffix,
                    )
                }
                _ => {
                    return Err(LatexError(
                        "class-page signature contains unsupported native inline content".into(),
                    ))
                }
            };
            for token in &mut nested {
                if let ClassSignatureToken::Text(text) = token {
                    *text = format!("{prefix}{text}{suffix}");
                }
            }
            out.extend(nested);
        }
        Ok(out)
    }

    // -- inline -------------------------------------------------------------------

    fn inlines(&mut self, inlines: &[Inline]) -> R<String> {
        let mut out = String::new();
        for n in inlines {
            out.push_str(&self.inline(n)?);
        }
        Ok(out)
    }

    fn inline(&mut self, node: &Inline) -> R<String> {
        Ok(match node {
            Inline::Text(t) => latex_escape(&t.value),
            Inline::Emphasis(e) => {
                let (command, content) = self.emphasis_content(e, Self::inlines)?;
                format!("\\{command}{{{content}}}")
            }
            Inline::Math(m) => format!("${}$", m.latex),
            Inline::Ref(r) => ref_latex(r),
            Inline::Cite(c) => cite_latex(c),
            Inline::Link(l) => {
                let text = self.inlines(&l.inlines)?;
                match nonempty(&l.anchor) {
                    Some(a) => format!("\\hyperref[{a}]{{{text}}}"),
                    None => format!("\\href{{{}}}{{{text}}}", l.url),
                }
            }
            Inline::LineBreak(_) => "\\\\".into(),
            Inline::Footnote(f) if !f.blocks.is_empty() => {
                let body = self.blocks(&f.blocks)?;
                format!("\\footnote{{{}}}", pystr::strip(&body))
            }
            Inline::Footnote(f) => format!("\\footnote{{{}}}", self.inlines(&f.inlines)?),
            Inline::Endnote(e) => format!("\\endnote{{{}}}", self.inlines(&e.inlines)?),
            Inline::IndexEntry(i) => format!("\\index{{{}}}", i.term),
            Inline::Colored(c) => {
                let inner = self.inlines(&c.inlines)?;
                if let Some(bg) = &c.bg {
                    format!("\\colorbox[HTML]{{{bg}}}{{{inner}}}")
                } else if let Some(fg) = &c.fg {
                    format!("\\textcolor[HTML]{{{fg}}}{{{inner}}}")
                } else {
                    inner
                }
            }
            Inline::FontSize(f) => {
                let inner = self.inlines(&f.inlines)?;
                match hp_size_cmd(f.half_points) {
                    Some(cmd) => format!("{{\\{cmd} {inner}}}"),
                    None => inner,
                }
            }
            Inline::Image(i) => format!("\\includegraphics{{{}}}", i.path),
            Inline::RawInline(r) => r.latex.clone(),
            Inline::Comment(c) => {
                let note = pystr::split_ws(&c.text).join(" ");
                let who = if c.author.is_empty() {
                    String::new()
                } else {
                    format!("[{}] ", c.author)
                };
                format!("\n% comment: {who}{note}\n")
            }
        })
    }
}

fn math_block(block: &MathBlock) -> String {
    let mut latex = pystr::strip(&block.latex).to_string();
    if let Some(l) = nonempty(&block.label) {
        latex = format!("{latex}\n\\label{{{l}}}");
    }
    let env = &block.env;
    if env == "displaymath" || env == "math" {
        return format!("\\[\n{latex}\n\\]");
    }
    let name = if block.numbered {
        env.clone()
    } else {
        format!("{env}*")
    };
    format!("\\begin{{{name}}}\n{latex}\n\\end{{{name}}}")
}

fn bibliography(block: &Bibliography) -> String {
    let mut lines = vec![format!(
        "\\begin{{thebibliography}}{{{}}}",
        block.entries.len()
    )];
    for item in &block.entries {
        let note = item
            .csl_fields
            .get("note")
            .map(Value::py_str)
            .unwrap_or_default();
        lines.push(format!("\\bibitem{{{}}} {note}", item.id));
    }
    lines.push("\\end{thebibliography}".into());
    lines.join("\n")
}

fn ref_latex(node: &Ref) -> String {
    match (node.style.as_str(), node.ref_kind.as_str()) {
        ("abbrev", _) => format!("\\cref{{{}}}", node.key),
        ("full", _) => format!("\\Cref{{{}}}", node.key),
        (_, "equation") if !node.equation_bare => format!("\\eqref{{{}}}", node.key),
        (_, "page") => format!("\\pageref{{{}}}", node.key),
        _ => format!("\\ref{{{}}}", node.key),
    }
}

fn cite_latex(node: &Cite) -> String {
    let opts = match (nonempty(&node.prefix), nonempty(&node.suffix)) {
        (Some(p), s) => format!("[{p}][{}]", s.unwrap_or("")),
        (None, Some(s)) => format!("[{s}]"),
        (None, None) => String::new(),
    };
    format!(
        "\\{}{opts}{{{}}}",
        cite_cmd(&node.mode),
        node.keys.join(",")
    )
}

// --------------------------------------------------------------------------- //
// Feature detection for the preamble
// --------------------------------------------------------------------------- //

#[derive(Default)]
struct Features {
    backmatter_colors: bool,
    backmatter_strike: bool,
    backmatter_highlight: bool,
    abstract_section: bool,
    layout_region: bool,
    math: bool,
    mathtools: bool,
    graphics: bool,
    tikz: bool,
    subfig: bool,
    booktabs: bool,
    multirow: bool,
    algorithm: bool,
    links: bool,
    refs: bool,
    cleveref: bool,
    cites: bool,
    index: bool,
    /// env name -> display name, sorted like Python's `sorted(items())`
    theorem_kinds: BTreeMap<String, String>,
}

fn scan(blocks: &[Block], feat: &mut Features) {
    for block in blocks {
        match block {
            Block::ClassPage(page) => {
                if page.is_backmatter() {
                    walk::for_each_node(std::slice::from_ref(block), |node| match node {
                        walk::NodeRef::Inline(Inline::Colored(_)) => feat.backmatter_colors = true,
                        walk::NodeRef::Inline(Inline::Emphasis(value))
                            if value.kind == "strike" =>
                        {
                            feat.backmatter_strike = true
                        }
                        walk::NodeRef::Inline(Inline::Emphasis(value))
                            if value.kind == "highlight" =>
                        {
                            feat.backmatter_highlight = true
                        }
                        _ => {}
                    });
                }
                scan_inlines(&page.title, feat);
                scan(&page.blocks, feat);
            }
            Block::AbstractSection(section) => {
                feat.abstract_section = true;
                if let Some(title) = &section.title {
                    scan_inlines(title, feat);
                }
                scan(&section.blocks, feat);
            }
            Block::MathBlock(math) => scan_math(&math.latex, feat),
            Block::EquationGroup(group) => {
                feat.math = true;
                scan(&group.blocks, feat);
            }
            Block::LayoutRegion(region) => {
                feat.layout_region = true;
                scan(&region.blocks, feat);
            }
            Block::Figure(f) => {
                feat.graphics = true;
                feat.tikz |= f.source.contains("\\begin{tikzpicture}");
                scan(&f.blocks, feat);
                if let Some(caption) = &f.caption {
                    scan_inlines(caption, feat);
                }
                for subfigure in &f.subfigures {
                    if let Some(caption) = &subfigure.caption {
                        scan_inlines(caption, feat);
                    }
                }
                if !f.subfigures.is_empty() {
                    feat.subfig = true;
                }
            }
            Block::Table(t) => {
                feat.booktabs = feat.booktabs || t.booktabs;
                if t.rows.iter().any(|r| r.cells.iter().any(|c| c.rowspan > 1)) {
                    feat.multirow = true;
                }
                if let Some(caption) = &t.caption {
                    scan_inlines(caption, feat);
                }
                for cell in t.rows.iter().flat_map(|row| &row.cells) {
                    scan(&cell.blocks, feat);
                }
            }
            Block::Algorithm(algorithm) => {
                feat.algorithm = true;
                for line in &algorithm.lines {
                    scan_inlines(&line.inlines, feat);
                }
                if let Some(caption) = &algorithm.caption {
                    scan_inlines(caption, feat);
                }
            }
            Block::Theorem(t) => {
                feat.theorem_kinds
                    .insert(theorem_env(&t.kind), t.kind.clone());
                if let Some(title) = &t.title {
                    scan_inlines(title, feat);
                }
                scan(&t.blocks, feat);
            }
            Block::Quote(q) => {
                if let Some(title) = &q.title {
                    scan_inlines(title, feat);
                }
                scan(&q.blocks, feat);
            }
            Block::ItemList(l) => {
                for item in &l.items {
                    if let Some(term) = &item.term {
                        scan_inlines(term, feat);
                    }
                    scan(&item.blocks, feat);
                }
            }
            Block::Index(_) => feat.index = true,
            Block::Paragraph(p) => scan_inlines(&p.inlines, feat),
            Block::Heading(h) => scan_inlines(&h.inlines, feat),
            _ => {}
        }
    }
}

fn scan_inlines(inlines: &[Inline], feat: &mut Features) {
    for node in inlines {
        match node {
            Inline::Math(math) => scan_math(&math.latex, feat),
            Inline::Link(link) => {
                feat.links = true;
                scan_inlines(&link.inlines, feat);
            }
            Inline::Ref(r) => {
                feat.refs = true;
                if r.style == "abbrev" || r.style == "full" {
                    feat.cleveref = true;
                }
            }
            Inline::Cite(_) => feat.cites = true,
            Inline::Image(_) => feat.graphics = true,
            Inline::IndexEntry(_) => feat.index = true,
            Inline::Emphasis(e) => scan_inlines(&e.inlines, feat),
            Inline::Footnote(f) => {
                scan_inlines(&f.inlines, feat);
                scan(&f.blocks, feat);
            }
            Inline::Endnote(e) => scan_inlines(&e.inlines, feat),
            Inline::Colored(c) => scan_inlines(&c.inlines, feat),
            Inline::FontSize(f) => scan_inlines(&f.inlines, feat),
            _ => {}
        }
    }
}

fn scan_math(latex: &str, feat: &mut Features) {
    feat.math = true;
    feat.mathtools |= latex.match_indices("\\prescript").any(|(index, command)| {
        !latex[index + command.len()..].starts_with(|c: char| c.is_ascii_alphabetic())
    });
}

/// Serialize an IR document to LaTeX.
pub fn write_latex(doc: &Document) -> R<String> {
    LatexWriter::new().write(doc)
}

/// Serialize inline content for a larger source fragment. Full document
/// serialization still discovers and emits the required packages.
pub fn write_inline_fragment(inlines: &[Inline]) -> R<String> {
    LatexWriter::new().inlines(inlines)
}
