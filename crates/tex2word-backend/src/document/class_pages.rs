//! Audited class pages, including cover, backmatter and signature formatting.

use super::{
    append_text_runs, get_ppr, page_break_marker, run, set_align, styled_paragraph,
    suppress_first_line_indent, DocumentWriter, RunStyle,
};
use tex2word_ir::{Block, ClassPage, Inline};
use tex2word_ooxml::native_controls::{
    class_signature_tabs, first_class_paragraph, CLASS_PAGE_AFTER_KIND,
    CLASS_PAGE_PARAGRAPH_SDT_PREFIX, CLASS_PAGE_SDT_PREFIX, CLASS_PAGE_TITLE_SDT_TAG,
};
use tex2word_ooxml::xml::{el, qn, sub, Element};

impl DocumentWriter<'_> {
    pub(super) fn class_page(&mut self, page: &ClassPage, body: &mut Element) {
        if page.is_backmatter() {
            self.backmatter_page(page, body);
            return;
        }
        if page.cover_roles().is_some() {
            self.cover_page(page, body);
            return;
        }
        if page.is_committee() {
            self.committee_page(page, body);
            return;
        }
        let copyright = page.source_command == "copyrightpage";
        let mut sdt = el("w:sdt", &[]);
        let properties = sub(&mut sdt, "w:sdtPr", &[]);
        sub(
            properties,
            "w:tag",
            &[(
                "w:val",
                &format!(
                    "{CLASS_PAGE_SDT_PREFIX}{}:{}",
                    page.source_command, page.profile
                ),
            )],
        );
        let content = sub(&mut sdt, "w:sdtContent", &[]);
        let mut title = el("w:sdt", &[]);
        sub(
            sub(&mut title, "w:sdtPr", &[]),
            "w:tag",
            &[("w:val", CLASS_PAGE_TITLE_SDT_TAG)],
        );
        let mut paragraph = styled_paragraph(if copyright {
            "UnnumberedHeading1"
        } else {
            "Heading1"
        });
        if !copyright {
            // This source chapter enters the TOC, but owns no chapter number.
            sub(
                sub(get_ppr(&mut paragraph), "w:numPr", &[]),
                "w:numId",
                &[("w:val", "0")],
            );
        } else {
            sub(
                get_ppr(&mut paragraph),
                "w:spacing",
                &[("w:before", "800"), ("w:after", "720")],
            );
        }
        set_align(&mut paragraph, "center");
        suppress_first_line_indent(&mut paragraph);
        let title_style = RunStyle {
            size: copyright.then_some(44),
            ..Default::default()
        };
        for inline in &page.title {
            self.emit(inline, &mut paragraph, &title_style);
        }
        sub(&mut title, "w:sdtContent", &[]).append(paragraph);
        content.append(title);
        let signature_start = page.signature_start();
        for (index, block) in page.blocks.iter().enumerate() {
            let Block::Paragraph(source) = block else {
                self.block(block, content, "Normal");
                continue;
            };
            let signature = index >= signature_start;
            let role = if !signature {
                "body"
            } else if index == signature_start {
                "signature"
            } else {
                "date"
            };
            let mut wrapper = el("w:sdt", &[]);
            sub(
                sub(&mut wrapper, "w:sdtPr", &[]),
                "w:tag",
                &[("w:val", &format!("{CLASS_PAGE_PARAGRAPH_SDT_PREFIX}{role}"))],
            );
            let mut paragraph = styled_paragraph("Normal");
            let (line, before) = if signature {
                if copyright {
                    (468, if index == signature_start { 660 } else { 120 })
                } else {
                    (360, 1580)
                }
            } else {
                (
                    if copyright { 520 } else { 420 },
                    if index == 0 {
                        if copyright {
                            260
                        } else {
                            240
                        }
                    } else {
                        0
                    },
                )
            };
            sub(
                get_ppr(&mut paragraph),
                "w:spacing",
                &[
                    ("w:before", &before.to_string()),
                    ("w:after", "0"),
                    ("w:line", &line.to_string()),
                    ("w:lineRule", "exact"),
                ],
            );
            if signature {
                sub(
                    get_ppr(&mut paragraph),
                    "w:ind",
                    &[
                        ("w:left", if copyright { "860" } else { "3061" }),
                        ("w:firstLine", "0"),
                    ],
                );
                let tabs = sub(get_ppr(&mut paragraph), "w:tabs", &[]);
                for (position, _) in class_signature_tabs(copyright, role == "date") {
                    sub(
                        tabs,
                        "w:tab",
                        &[
                            ("w:val", "left"),
                            ("w:pos", &position.to_string()),
                            ("w:leader", "none"),
                        ],
                    );
                }
            } else {
                let first_line = if source.indent == Some(false) {
                    "0"
                } else if copyright {
                    "560"
                } else {
                    "480"
                };
                sub(
                    get_ppr(&mut paragraph),
                    "w:ind",
                    &[("w:firstLine", first_line)],
                );
            }
            if let Some(align) = source.align.as_deref().or(self.body_alignment.as_deref()) {
                if align == "left" {
                    sub(get_ppr(&mut paragraph), "w:jc", &[("w:val", "start")]);
                } else {
                    set_align(&mut paragraph, align);
                }
            }
            let style = RunStyle {
                size: Some(if copyright { 28 } else { 24 }),
                ..Default::default()
            };
            for inline in &source.inlines {
                if signature {
                    self.class_signature_inline(inline, &mut paragraph, &style);
                } else {
                    self.emit(inline, &mut paragraph, &style);
                }
            }
            sub(&mut wrapper, "w:sdtContent", &[]).append(paragraph);
            content.append(wrapper);
        }
        if page.page_break_before {
            if let Some(paragraph) = first_class_paragraph(content) {
                sub(get_ppr(paragraph), "w:pageBreakBefore", &[]);
            }
        }
        body.append(sdt);
        if page.page_break_after {
            body.append(page_break_marker(CLASS_PAGE_AFTER_KIND));
        }
    }

    fn backmatter_page(&mut self, page: &ClassPage, body: &mut Element) {
        let mut sdt = el("w:sdt", &[]);
        sub(
            sub(&mut sdt, "w:sdtPr", &[]),
            "w:tag",
            &[(
                "w:val",
                &format!(
                    "{CLASS_PAGE_SDT_PREFIX}{}:{}",
                    page.source_command, page.profile
                ),
            )],
        );
        let content = sub(&mut sdt, "w:sdtContent", &[]);
        let mut title = el("w:sdt", &[]);
        sub(
            sub(&mut title, "w:sdtPr", &[]),
            "w:tag",
            &[("w:val", CLASS_PAGE_TITLE_SDT_TAG)],
        );
        // These mainmatter=false chapters enter the TOC without numbering.
        let mut paragraph = styled_paragraph("Heading1");
        sub(
            sub(get_ppr(&mut paragraph), "w:numPr", &[]),
            "w:numId",
            &[("w:val", "0")],
        );
        sub(
            get_ppr(&mut paragraph),
            "w:spacing",
            &[
                ("w:before", "540"),
                ("w:after", "540"),
                ("w:line", "416"),
                ("w:lineRule", "exact"),
            ],
        );
        set_align(&mut paragraph, "center");
        suppress_first_line_indent(&mut paragraph);
        for inline in &page.title {
            self.emit(
                inline,
                &mut paragraph,
                &RunStyle {
                    size: Some(32),
                    ..Default::default()
                },
            );
        }
        committee_sans_defaults(&mut paragraph, 32);
        sub(&mut title, "w:sdtContent", &[]).append(paragraph);
        content.append(title);
        for block in &page.blocks {
            let Block::Paragraph(source) = block else {
                self.block(block, content, "Normal");
                continue;
            };
            let mut wrapper = el("w:sdt", &[]);
            sub(
                sub(&mut wrapper, "w:sdtPr", &[]),
                "w:tag",
                &[(
                    "w:val",
                    &format!("{CLASS_PAGE_PARAGRAPH_SDT_PREFIX}backmatter-body"),
                )],
            );
            let mut paragraph = styled_paragraph("Normal");
            sub(
                get_ppr(&mut paragraph),
                "w:spacing",
                &[
                    ("w:before", "0"),
                    ("w:after", "0"),
                    ("w:line", "400"),
                    ("w:lineRule", "exact"),
                ],
            );
            sub(
                get_ppr(&mut paragraph),
                "w:ind",
                &[(
                    "w:firstLine",
                    if source.indent == Some(false) {
                        "0"
                    } else {
                        "480"
                    },
                )],
            );
            if let Some(align) = source.align.as_deref().or(self.body_alignment.as_deref()) {
                set_align(&mut paragraph, align);
            }
            for inline in &source.inlines {
                self.emit(
                    inline,
                    &mut paragraph,
                    &RunStyle {
                        size: Some(24),
                        ..Default::default()
                    },
                );
            }
            sub(&mut wrapper, "w:sdtContent", &[]).append(paragraph);
            content.append(wrapper);
        }
        if page.page_break_before {
            if let Some(paragraph) = first_class_paragraph(content) {
                sub(get_ppr(paragraph), "w:pageBreakBefore", &[]);
            }
        }
        body.append(sdt);
        if page.page_break_after {
            body.append(page_break_marker(CLASS_PAGE_AFTER_KIND));
        }
    }

    fn cover_page(&mut self, page: &ClassPage, body: &mut Element) {
        let mut sdt = el("w:sdt", &[]);
        sub(
            sub(&mut sdt, "w:sdtPr", &[]),
            "w:tag",
            &[(
                "w:val",
                &format!(
                    "{CLASS_PAGE_SDT_PREFIX}{}:{}",
                    page.source_command, page.profile
                ),
            )],
        );
        let content = sub(&mut sdt, "w:sdtContent", &[]);
        let roles = page.cover_roles().expect("validated cover profile");
        for (index, role) in std::iter::once("title")
            .chain(roles.iter().copied())
            .enumerate()
        {
            let (inlines, align) = if index == 0 {
                (page.title.as_slice(), Some("center"))
            } else {
                let Block::Paragraph(paragraph) = &page.blocks[index - 1] else {
                    unreachable!("validated cover slots")
                };
                (paragraph.inlines.as_slice(), paragraph.align.as_deref())
            };
            let mut wrapper = el("w:sdt", &[]);
            let tag = if index == 0 {
                CLASS_PAGE_TITLE_SDT_TAG.to_string()
            } else {
                format!("{CLASS_PAGE_PARAGRAPH_SDT_PREFIX}{role}")
            };
            sub(
                sub(&mut wrapper, "w:sdtPr", &[]),
                "w:tag",
                &[("w:val", &tag)],
            );
            let target = sub(&mut wrapper, "w:sdtContent", &[]);
            // Empty optional slots retain identity without consuming a line.
            // The title paragraph always anchors the native page boundary.
            if index == 0 || !inlines.is_empty() {
                let (size, line, before, after, bold) = page.cover_layout(role).unwrap();
                let mut paragraph = styled_paragraph("Normal");
                sub(
                    get_ppr(&mut paragraph),
                    "w:spacing",
                    &[
                        ("w:before", &before.to_string()),
                        ("w:after", &after.to_string()),
                        ("w:line", &line.to_string()),
                        ("w:lineRule", "exact"),
                    ],
                );
                suppress_first_line_indent(&mut paragraph);
                if let Some(align) = align {
                    set_align(&mut paragraph, align);
                }
                if index == 0 && page.page_break_before {
                    sub(get_ppr(&mut paragraph), "w:pageBreakBefore", &[]);
                }
                let style = RunStyle {
                    size: Some(size),
                    bold,
                    ..Default::default()
                };
                for inline in inlines {
                    self.emit(inline, &mut paragraph, &style);
                }
                target.append(paragraph);
            }
            content.append(wrapper);
        }
        body.append(sdt);
        if page.page_break_after {
            body.append(page_break_marker(CLASS_PAGE_AFTER_KIND));
        }
    }

    fn committee_page(&mut self, page: &ClassPage, body: &mut Element) {
        let mut sdt = el("w:sdt", &[]);
        sub(
            sub(&mut sdt, "w:sdtPr", &[]),
            "w:tag",
            &[(
                "w:val",
                &format!(
                    "{CLASS_PAGE_SDT_PREFIX}{}:{}",
                    page.source_command, page.profile
                ),
            )],
        );
        let content = sub(&mut sdt, "w:sdtContent", &[]);
        let mut title = el("w:sdt", &[]);
        sub(
            sub(&mut title, "w:sdtPr", &[]),
            "w:tag",
            &[("w:val", CLASS_PAGE_TITLE_SDT_TAG)],
        );
        let mut paragraph = styled_paragraph("UnnumberedHeading1");
        committee_heading_properties(&mut paragraph, true);
        for inline in &page.title {
            self.emit(
                inline,
                &mut paragraph,
                &RunStyle {
                    size: Some(32),
                    ..Default::default()
                },
            );
        }
        committee_sans_defaults(&mut paragraph, 32);
        sub(&mut title, "w:sdtContent", &[]).append(paragraph);
        content.append(title);
        for block in &page.blocks {
            if matches!(block, Block::PageBreak(_)) {
                self.block(block, content, "Normal");
                continue;
            }
            let role = match block {
                Block::Heading(_) => "committee-section",
                Block::Table(_) => "committee-table",
                _ => "committee-body",
            };
            let mut wrapper = el("w:sdt", &[]);
            sub(
                sub(&mut wrapper, "w:sdtPr", &[]),
                "w:tag",
                &[("w:val", &format!("{CLASS_PAGE_PARAGRAPH_SDT_PREFIX}{role}"))],
            );
            let target = sub(&mut wrapper, "w:sdtContent", &[]);
            self.block(block, target, "Normal");
            if let Block::Heading(_) = block {
                if let Some(paragraph) = target.find_mut(&qn("w:p")) {
                    committee_heading_properties(paragraph, false);
                    committee_sans_defaults(paragraph, 28);
                }
            }
            if let Block::Table(table) = block {
                if let Some(native) = target.find_mut(&qn("w:tbl")) {
                    let properties = native
                        .find_mut(&qn("w:tblPr"))
                        .expect("native table properties");
                    let alignment_position = properties
                        .children
                        .iter()
                        .position(|property| property.is(&qn("w:tblBorders")))
                        .unwrap_or(properties.children.len());
                    properties.insert(alignment_position, el("w:jc", &[("w:val", "center")]));
                    if !table.colwidths.is_empty()
                        && table
                            .colwidths
                            .iter()
                            .all(|width| width.is_some_and(|width| width > 0.0))
                    {
                        let total: i64 = table
                            .colwidths
                            .iter()
                            .flatten()
                            .map(|width| (width / 635.0) as i64)
                            .sum();
                        let width = properties
                            .find_mut(&qn("w:tblW"))
                            .expect("native table width");
                        width.set(&qn("w:w"), total.to_string());
                        width.set(&qn("w:type"), "dxa");
                        let layout_position = properties
                            .children
                            .iter()
                            .position(|property| property.is(&qn("w:tblCellMar")))
                            .unwrap_or(properties.children.len());
                        properties
                            .insert(layout_position, el("w:tblLayout", &[("w:type", "fixed")]));
                    }
                }
            }
            content.append(wrapper);
        }
        if page.page_break_before {
            if let Some(paragraph) = first_class_paragraph(content) {
                sub(get_ppr(paragraph), "w:pageBreakBefore", &[]);
            }
        }
        body.append(sdt);
        if page.page_break_after {
            body.append(page_break_marker(CLASS_PAGE_AFTER_KIND));
        }
    }

    fn class_signature_inline(
        &mut self,
        inline: &Inline,
        paragraph: &mut Element,
        style: &RunStyle,
    ) {
        match inline {
            Inline::Text(text) => {
                for (index, piece) in text.value.split('\t').enumerate() {
                    if index > 0 {
                        let mut tab = run("", style);
                        tab.children.retain(|child| !child.is(&qn("w:t")));
                        sub(&mut tab, "w:tab", &[]);
                        paragraph.append(tab);
                    }
                    if !piece.is_empty() {
                        append_text_runs(paragraph, piece, style);
                    }
                }
            }
            Inline::Emphasis(emphasis) => {
                let style = style.with_flag(&emphasis.kind);
                for inline in &emphasis.inlines {
                    self.class_signature_inline(inline, paragraph, &style);
                }
            }
            Inline::FontSize(font) => {
                let style = RunStyle {
                    size: Some(font.half_points),
                    ..style.clone()
                };
                for inline in &font.inlines {
                    self.class_signature_inline(inline, paragraph, &style);
                }
            }
            Inline::Colored(colored) => {
                let style = RunStyle {
                    color: colored.fg.clone().or_else(|| style.color.clone()),
                    shade: colored.bg.clone().or_else(|| style.shade.clone()),
                    ..style.clone()
                };
                for inline in &colored.inlines {
                    self.class_signature_inline(inline, paragraph, &style);
                }
            }
            _ => self.emit(inline, paragraph, style),
        }
    }
}

/// The audited committee overrides chapter/section geometry locally. The
/// UnnumberedHeading styles retain source-resolved CJK sans fonts; explicit
/// Latin sans and non-bold runs avoid inheriting an unrelated template face.
fn committee_heading_properties(paragraph: &mut Element, title: bool) {
    let properties = get_ppr(paragraph);
    properties
        .children
        .retain(|child| !child.is(&qn("w:spacing")) && !child.is(&qn("w:numPr")));
    sub(
        properties,
        "w:spacing",
        &[
            ("w:before", if title { "540" } else { "520" }),
            ("w:after", if title { "980" } else { "190" }),
            ("w:line", "400"),
            ("w:lineRule", "exact"),
        ],
    );
    set_align(paragraph, "center");
    suppress_first_line_indent(paragraph);
}

fn committee_sans_defaults(element: &mut Element, half_points: i64) {
    if element.is(&qn("w:r")) {
        if element.find(&qn("w:rPr")).is_none() {
            element.insert(0, el("w:rPr", &[]));
        }
        let properties = element.find_mut(&qn("w:rPr")).unwrap();
        if properties.find(&qn("w:rFonts")).is_none() {
            properties.insert(
                0,
                el("w:rFonts", &[("w:ascii", "Arial"), ("w:hAnsi", "Arial")]),
            );
        }
        if properties.find(&qn("w:b")).is_none() {
            sub(properties, "w:b", &[("w:val", "0")]);
        }
        if properties.find(&qn("w:sz")).is_none() {
            sub(properties, "w:sz", &[("w:val", &half_points.to_string())]);
            sub(properties, "w:szCs", &[("w:val", &half_points.to_string())]);
        }
    }
    for child in &mut element.children {
        committee_sans_defaults(child, half_points);
    }
}
