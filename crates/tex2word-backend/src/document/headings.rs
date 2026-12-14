//! Chapter labels, bookmarks, and native heading spacing.

use super::{
    bookmark_for, get_ppr, styled_paragraph, DocumentWriter, SOURCE_HEADING_LAYOUT_SDT_PREFIX,
};
use crate::fields;
use crate::package::{HEADING_APPENDIX_NUM_ID, HEADING_NUM_ID, PART_NUM_ID};
use tex2word_ir::{Heading, Inline};
use tex2word_ooxml::native_controls::{CHAPTER_LABEL_SDT_TAG, SOURCE_HEADING_SDT_PREFIX};
use tex2word_ooxml::xml::{el, qn, sub, Element};

impl DocumentWriter<'_> {
    pub(super) fn heading(&mut self, block: &Heading, body: &mut Element) {
        let style = heading_style(block.level);
        if style == "Heading1" {
            self.section_epoch += 1;
        }
        let has_profile_label = block
            .chapter_label
            .as_deref()
            .is_some_and(|label| !label.is_empty());
        let chapter_state_is_valid = if block.numbered {
            has_profile_label
        } else {
            !has_profile_label
        };
        let known_chapter_profile = matches!(
            block.chapter_profile.as_deref(),
            Some("latex-base-book-report-v1" | "latex-base-book-report-v2")
        );
        let legacy_chapter_layout =
            block.chapter_profile.as_deref() == Some("latex-base-book-report-v1");
        let native_chapter = block.source_command.as_deref() == Some("chapter")
            && block.level == 1
            && !block.part
            && known_chapter_profile
            && matches!(block.chapter_class_size, Some(10..=12))
            && chapter_state_is_valid
            && (!block.appendix || block.numbered);
        if known_chapter_profile && !native_chapter {
            self.report.warn(
                "chapter-heading-style",
                "unsupported built-in chapter font-size option; retaining generic heading style",
            );
        }
        // Keep an outline/Heading-derived style for navigation, while a TOC
        // driven by the exact numbered styles excludes LaTeX starred headings.
        let unnumbered_style = format!("Unnumbered{style}");
        let mut p = styled_paragraph(if !block.numbered && (1..=3).contains(&block.level) {
            &unnumbered_style
        } else {
            style
        });
        if block.part && block.numbered {
            let numpr = sub(get_ppr(&mut p), "w:numPr", &[]);
            sub(numpr, "w:ilvl", &[("w:val", "0")]);
            sub(numpr, "w:numId", &[("w:val", &PART_NUM_ID.to_string())]);
        } else if block.numbered && (1..=4).contains(&block.level) && !native_chapter {
            let numpr = sub(get_ppr(&mut p), "w:numPr", &[]);
            sub(
                numpr,
                "w:ilvl",
                &[("w:val", &(block.level - 1).to_string())],
            );
            let num_id = if block.appendix {
                HEADING_APPENDIX_NUM_ID
            } else {
                HEADING_NUM_ID
            };
            sub(numpr, "w:numId", &[("w:val", &num_id.to_string())]);
        }
        let start = block
            .label
            .as_deref()
            .filter(|l| !l.is_empty())
            .map(|l| fields::bookmark_start(&bookmark_for(l)));
        if let Some(s) = &start {
            p.append(s.clone());
        }
        self.inlines(&block.inlines, &mut p);
        let mut local_heading_spacing = false;
        if let Some(layout) = &block.source_layout {
            if let (Some(before), Some(after)) = (layout.before_twips, layout.after_twips) {
                if (0..=31680).contains(&before) && (0..=31680).contains(&after) {
                    let properties = get_ppr(&mut p);
                    if properties.find(&qn("w:spacing")).is_none() {
                        sub(properties, "w:spacing", &[]);
                    }
                    let spacing = properties.find_mut(&qn("w:spacing")).unwrap();
                    spacing.set(&qn("w:before"), before.to_string());
                    spacing.set(&qn("w:after"), after.to_string());
                    local_heading_spacing = true;
                }
            }
        }
        if native_chapter {
            let before_twips = if has_profile_label || legacy_chapter_layout {
                0
            } else {
                1520
            };
            chapter_paragraph_defaults(&mut p, 50, 600, before_twips, 800, false);
        }
        if let Some(s) = &start {
            p.append(fields::bookmark_end_for(s));
        }
        let source_chapter =
            block.source_command.as_deref() == Some("chapter") && block.level == 1 && !block.part;
        if source_chapter {
            if block.page_break_before && !(native_chapter && has_profile_label) {
                let properties = get_ppr(&mut p);
                let index = properties
                    .children
                    .iter()
                    .position(|property| {
                        !["w:pStyle", "w:keepNext", "w:keepLines"]
                            .iter()
                            .any(|name| property.is(&qn(name)))
                    })
                    .unwrap_or(properties.children.len());
                properties.insert(index, el("w:pageBreakBefore", &[]));
            }
            let mut sdt = el("w:sdt", &[]);
            let properties = sub(&mut sdt, "w:sdtPr", &[]);
            let suffix = if block.page_break_before {
                ":page-break-before"
            } else {
                ""
            };
            let style_identity = if native_chapter {
                let state = if block.appendix {
                    "appendix"
                } else if block.numbered {
                    "numbered"
                } else {
                    "starred"
                };
                format!(
                    ":{}:{}:{state}",
                    block.chapter_profile.as_deref().unwrap(),
                    block.chapter_class_size.unwrap()
                )
            } else {
                String::new()
            };
            sub(
                properties,
                "w:tag",
                &[(
                    "w:val",
                    &format!("{SOURCE_HEADING_SDT_PREFIX}chapter{style_identity}{suffix}"),
                )],
            );
            let content = sub(&mut sdt, "w:sdtContent", &[]);
            if native_chapter {
                if let Some(label) = block.chapter_label.as_deref() {
                    let mut label_paragraph = styled_paragraph("Normal");
                    let label_line_twips = if block.chapter_class_size == Some(12) {
                        600
                    } else {
                        500
                    };
                    let label_size = if block.chapter_class_size == Some(12) {
                        50
                    } else {
                        40
                    };
                    self.inlines(&[Inline::text(label)], &mut label_paragraph);
                    let before_twips = if legacy_chapter_layout { 1000 } else { 1520 };
                    chapter_paragraph_defaults(
                        &mut label_paragraph,
                        label_size,
                        label_line_twips,
                        before_twips,
                        400,
                        true,
                    );
                    if block.page_break_before {
                        let properties = get_ppr(&mut label_paragraph);
                        let index = properties
                            .children
                            .iter()
                            .position(|property| {
                                !["w:pStyle", "w:keepNext", "w:keepLines"]
                                    .iter()
                                    .any(|name| property.is(&qn(name)))
                            })
                            .unwrap_or(properties.children.len());
                        properties.insert(index, el("w:pageBreakBefore", &[]));
                    }
                    let mut label_sdt = el("w:sdt", &[]);
                    let label_properties = sub(&mut label_sdt, "w:sdtPr", &[]);
                    sub(
                        label_properties,
                        "w:tag",
                        &[("w:val", CHAPTER_LABEL_SDT_TAG)],
                    );
                    sub(&mut label_sdt, "w:sdtContent", &[]).append(label_paragraph);
                    content.append(label_sdt);
                }
            }
            content.append(p);
            body.append(sdt);
        } else {
            if block.source_command.is_some() || block.page_break_before {
                self.report.warn("source-heading", "unsupported source heading identity; native chapter pagination was not guessed");
            }
            if local_heading_spacing {
                let mut sdt = el("w:sdt", &[]);
                let properties = sub(&mut sdt, "w:sdtPr", &[]);
                let owner = &block.source_layout.as_ref().unwrap().owner_id;
                sub(
                    properties,
                    "w:tag",
                    &[(
                        "w:val",
                        &format!("{SOURCE_HEADING_LAYOUT_SDT_PREFIX}{owner}"),
                    )],
                );
                sub(&mut sdt, "w:sdtContent", &[]).append(p);
                body.append(sdt);
            } else {
                body.append(p);
            }
        }
    }
}

fn heading_style(level: i64) -> &'static str {
    match level {
        0 => "Title",
        1 => "Heading1",
        2 => "Heading2",
        3 => "Heading3",
        4 => "Heading4",
        _ => "Heading5",
    }
}

/// Apply class-owned chapter defaults at paragraph scope, leaving authored
/// inline formatting untouched for native round-trip recovery.
fn chapter_paragraph_defaults(
    paragraph: &mut Element,
    half_points: i64,
    line_twips: i64,
    before_twips: i64,
    after_twips: i64,
    keep_next: bool,
) {
    let properties = get_ppr(paragraph);
    if keep_next {
        sub(properties, "w:keepNext", &[]);
    }
    sub(
        properties,
        "w:spacing",
        &[
            ("w:before", &before_twips.to_string()),
            ("w:after", &after_twips.to_string()),
            ("w:line", &line_twips.to_string()),
            ("w:lineRule", "exact"),
        ],
    );
    sub(properties, "w:jc", &[("w:val", "left")]);
    chapter_run_defaults(paragraph, half_points);
}

fn chapter_run_defaults(element: &mut Element, half_points: i64) {
    if element.is(&qn("w:r")) {
        let properties = if let Some(properties) = element.find_mut(&qn("w:rPr")) {
            properties
        } else {
            element.insert(0, el("w:rPr", &[]));
            element.find_mut(&qn("w:rPr")).unwrap()
        };
        if properties.find(&qn("w:b")).is_none() {
            sub(properties, "w:b", &[]);
        }
        if properties.find(&qn("w:sz")).is_none() {
            sub(properties, "w:sz", &[("w:val", &half_points.to_string())]);
        }
        let size = properties
            .find(&qn("w:sz"))
            .and_then(|size| size.get(&qn("w:val")))
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(half_points);
        if properties.find(&qn("w:szCs")).is_none() {
            sub(properties, "w:szCs", &[("w:val", &size.to_string())]);
        }
        return;
    }
    for child in &mut element.children {
        chapter_run_defaults(child, half_points);
    }
}
