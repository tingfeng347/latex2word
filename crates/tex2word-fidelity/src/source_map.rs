//! Narrow, explicit source-to-PDF mapping for the native-positioned MVP.
//!
//! This scanner deliberately handles only one-line plain-text paragraphs and
//! one-line, unnumbered display-math environments, plus explicit page breaks.
//! It reads the original TeX file written for the PDF compile, not parser
//! offsets from preprocessed IR.

use std::collections::HashSet;
use std::path::Path;

use tex2word_ooxml::{native_controls, parse::fromstring, qn, zip::Archive, Element};

use crate::pdfkit::{PdfLayout, PdfPage};
use crate::positioned::{PositionedBlock, PositionedPage, RectPt};
use crate::synctex::{query_source, SyncTexBox};
use crate::FidelityError;

#[derive(Debug, Clone, PartialEq)]
pub struct SourceMapping {
    pub source_line: usize,
    pub kind: &'static str,
    pub page_index: usize,
    pub rect: RectPt,
}

#[derive(Debug, Clone)]
pub struct SourceMapResult {
    pub pages: Vec<PositionedPage>,
    pub mappings: Vec<SourceMapping>,
    pub unmapped_objects: usize,
    pub unsupported_source_segments: usize,
}

#[derive(Debug, Clone, PartialEq)]
enum SourceObject {
    Text { source_line: usize, text: String },
    DisplayMath { source_line: usize, index: usize },
}

#[derive(Debug, Clone)]
struct SemanticParagraph {
    text: String,
    math: Option<tex2word_ooxml::xml::Element>,
}

/// Build a native document from source objects that can be matched without
/// relying on transformed parser offsets.
pub fn map_supported_source(
    source: &str,
    tex_path: &Path,
    pdf_path: &Path,
    editable_docx: &[u8],
    layout: &PdfLayout,
) -> Result<SourceMapResult, FidelityError> {
    if layout.pages.is_empty() {
        return Err(FidelityError("PDF layout contains no pages".into()));
    }
    let objects = scan_simple_source(source);
    if objects.is_empty() {
        return Err(FidelityError(
                "no supported source objects found; positioned mode currently accepts one-line plain text, unnumbered display math, and explicit page breaks"
                .into(),
        ));
    }
    let paragraphs = read_paragraphs(editable_docx)?;
    let display_math: Vec<_> = paragraphs
        .iter()
        .filter_map(|paragraph| paragraph.math.as_ref().map(|node| (paragraph, node)))
        .collect();
    let mut pages: Vec<_> = layout
        .pages
        .iter()
        .map(|page| PositionedPage {
            width: page.width_pt,
            height: page.height_pt,
            blocks: Vec::new(),
        })
        .collect();
    let mut mappings = Vec::new();
    let mut used_paragraphs = HashSet::new();
    let mut unmapped_objects = 0;

    for object in &objects {
        match object {
            SourceObject::Text { source_line, text } => {
                let matching: Vec<_> = paragraphs
                    .iter()
                    .enumerate()
                    .filter(|(index, paragraph)| {
                        !used_paragraphs.contains(index)
                            && normalize_space(&paragraph.text) == normalize_space(text)
                    })
                    .collect();
                let [(index, _paragraph)] = matching.as_slice() else {
                    unmapped_objects += 1;
                    continue;
                };
                let boxes = query_source(tex_path, pdf_path, *source_line, 1)?;
                let mapped = select_box(&boxes, &layout.pages, false)?;
                let pdf_page = layout
                    .pages
                    .iter()
                    .find(|page| page.index == mapped.page_index)
                    .ok_or_else(|| {
                        FidelityError(format!(
                            "SyncTeX refers to missing PDF page {}",
                            mapped.page_index + 1
                        ))
                    })?;
                let (font_name, font_size_pt, indent_pt) =
                    text_metrics(pdf_page, text, mapped.rect.x_pt);
                let page = page_for_box(&layout.pages, &mut pages, mapped.page_index)?;
                page.blocks.push(
                    PositionedBlock::text(as_rect(mapped), text.clone()).with_text_metrics(
                        font_name,
                        font_size_pt,
                        indent_pt,
                    ),
                );
                used_paragraphs.insert(*index);
                mappings.push(to_mapping(*source_line, "text", mapped));
            }
            SourceObject::DisplayMath { source_line, index } => {
                let Some((paragraph, math)) = display_math.get(*index) else {
                    unmapped_objects += 1;
                    continue;
                };
                let paragraph_index = paragraphs
                    .iter()
                    .position(|candidate| std::ptr::eq(candidate, *paragraph));
                if let Some(index) = paragraph_index {
                    if !used_paragraphs.insert(index) {
                        unmapped_objects += 1;
                        continue;
                    }
                }
                let boxes = query_source(tex_path, pdf_path, *source_line, 1)?;
                let mapped = select_box(&boxes, &layout.pages, true)?;
                let page = page_for_box(&layout.pages, &mut pages, mapped.page_index)?;
                page.blocks
                    .push(PositionedBlock::math(as_rect(mapped), (*math).clone()));
                mappings.push(to_mapping(*source_line, "display_math", mapped));
            }
        }
    }

    unmapped_objects += paragraphs
        .iter()
        .enumerate()
        .filter(|(index, paragraph)| {
            !used_paragraphs.contains(index)
                && (!paragraph.text.trim().is_empty() || paragraph.math.is_some())
        })
        .count();

    if pages.iter().all(|page| page.blocks.is_empty()) {
        return Err(FidelityError(
            "supported source objects could not be matched to editable DOCX content".into(),
        ));
    }
    Ok(SourceMapResult {
        pages,
        mappings,
        unmapped_objects,
        unsupported_source_segments: scan_unsupported_count(source),
    })
}

fn scan_simple_source(source: &str) -> Vec<SourceObject> {
    let mut objects = Vec::new();
    let mut in_document = false;
    let mut paragraph_lines: Vec<(usize, String)> = Vec::new();
    let mut active_math: Option<(String, Vec<(usize, String)>)> = None;
    let mut math_index = 0;

    let flush_text = |objects: &mut Vec<SourceObject>, lines: &mut Vec<(usize, String)>| {
        if lines.len() == 1 {
            let (source_line, text) = lines.pop().unwrap();
            objects.push(SourceObject::Text { source_line, text });
        } else {
            lines.clear();
        }
    };

    for (line_index, source_line) in source.lines().enumerate() {
        let line_number = line_index + 1;
        let trimmed = source_line.trim();
        if !in_document {
            if trimmed == r"\begin{document}" {
                in_document = true;
            }
            continue;
        }
        if let Some((environment, math_lines)) = active_math.as_mut() {
            if trimmed == format!(r"\end{{{environment}}}") {
                let lines = std::mem::take(math_lines);
                active_math = None;
                if lines.len() == 1 {
                    objects.push(SourceObject::DisplayMath {
                        source_line: lines[0].0,
                        index: math_index,
                    });
                }
                math_index += 1;
                continue;
            }
            if !trimmed.is_empty() && !trimmed.starts_with('%') {
                math_lines.push((line_number, trimmed.to_string()));
            }
            continue;
        }
        if trimmed == r"\end{document}" {
            flush_text(&mut objects, &mut paragraph_lines);
            break;
        }
        if trimmed.is_empty() || trimmed.starts_with('%') {
            flush_text(&mut objects, &mut paragraph_lines);
            continue;
        }
        if let Some(environment) = display_math_environment(trimmed) {
            flush_text(&mut objects, &mut paragraph_lines);
            active_math = Some((environment.to_string(), Vec::new()));
            continue;
        }
        if is_supported_page_break(trimmed) {
            flush_text(&mut objects, &mut paragraph_lines);
            continue;
        }
        if trimmed.contains('\\') || trimmed.contains('$') || trimmed.contains('%') {
            flush_text(&mut objects, &mut paragraph_lines);
            continue;
        }
        paragraph_lines.push((line_number, trimmed.to_string()));
    }
    flush_text(&mut objects, &mut paragraph_lines);
    objects
}

fn display_math_environment(line: &str) -> Option<&str> {
    ["equation*", "displaymath"]
        .into_iter()
        .find(|environment| line == format!(r"\begin{{{environment}}}"))
}

fn is_supported_page_break(line: &str) -> bool {
    matches!(line, r"\newpage" | r"\clearpage")
}

fn scan_unsupported_count(source: &str) -> usize {
    let mut in_document = false;
    let mut math = false;
    let mut unsupported = 0;
    for line in source.lines() {
        let trimmed = line.trim();
        if !in_document {
            in_document = trimmed == r"\begin{document}";
            continue;
        }
        if trimmed == r"\end{document}" {
            break;
        }
        if display_math_environment(trimmed).is_some() {
            math = true;
            continue;
        }
        if is_supported_page_break(trimmed) {
            continue;
        }
        if math {
            if trimmed == r"\end{equation*}" || trimmed == r"\end{displaymath}" {
                math = false;
            }
            continue;
        }
        if !trimmed.is_empty()
            && !trimmed.starts_with('%')
            && (trimmed.contains('\\') || trimmed.contains('$') || trimmed.contains('%'))
        {
            unsupported += 1;
        }
    }
    unsupported
}

fn read_paragraphs(docx: &[u8]) -> Result<Vec<SemanticParagraph>, FidelityError> {
    let archive = Archive::new(docx).map_err(FidelityError)?;
    let xml = archive.read("word/document.xml").map_err(FidelityError)?;
    let root = fromstring(&xml).map_err(|error| FidelityError(error.to_string()))?;
    let body = root
        .find(&qn("w:body"))
        .ok_or_else(|| FidelityError("DOCX is missing w:body".into()))?;
    let mut paragraphs = Vec::new();
    collect_semantic_paragraphs(body, &mut paragraphs);
    Ok(paragraphs)
}

fn collect_semantic_paragraphs(container: &Element, paragraphs: &mut Vec<SemanticParagraph>) {
    for node in &container.children {
        if !node.is(&qn("w:p")) {
            // Native pagination and source chapters, contents, and abstracts use tagged SDTs.
            // Expose their actual title/body paragraphs, while unrelated
            // controls and table paragraphs remain outside the positioned MVP.
            // Source tag validation matches the manifestless DOCX reader.
            let transparent = node.is(&qn("w:sdt"))
                && node
                    .find(&qn("w:sdtPr"))
                    .and_then(|properties| properties.find(&qn("w:tag")))
                    .and_then(|tag| tag.get(&qn("w:val")))
                    .is_some_and(|tag| {
                        if let Some(kinds) =
                            tag.strip_prefix(native_controls::PAGE_BREAK_SDT_PREFIX)
                        {
                            kinds
                                .split(',')
                                .all(|kind| matches!(kind, "newpage" | "clearpage"))
                        } else if let Some(source) =
                            tag.strip_prefix(native_controls::ABSTRACT_SECTION_SDT_PREFIX)
                        {
                            let source =
                                source.strip_suffix(":page-break-before").unwrap_or(source);
                            matches!(source, "abstract" | "abstract*")
                        } else if let Some(source) =
                            tag.strip_prefix(native_controls::SOURCE_HEADING_SDT_PREFIX)
                        {
                            let source =
                                source.strip_suffix(":page-break-before").unwrap_or(source);
                            source == "chapter"
                        } else if let Some(source) =
                            tag.strip_prefix(native_controls::SOURCE_TOC_SDT_PREFIX)
                        {
                            matches!(source, "contents" | "contents:page-break-before")
                        } else {
                            tag == native_controls::ABSTRACT_SECTION_TITLE_SDT_TAG
                        }
                    });
            if transparent {
                if let Some(content) = node.find(&qn("w:sdtContent")) {
                    collect_semantic_paragraphs(content, paragraphs);
                }
            }
            continue;
        }
        let text = node
            .iter(Some(&qn("w:t")))
            .into_iter()
            .map(|element| element.itertext())
            .collect::<String>();
        let math = node
            .iter(Some(&qn("m:oMathPara")))
            .into_iter()
            .next()
            .cloned()
            .or_else(|| node.iter(Some(&qn("m:oMath"))).into_iter().next().cloned());
        paragraphs.push(SemanticParagraph { text, math });
    }
}

fn select_box(
    boxes: &[SyncTexBox],
    pages: &[PdfPage],
    formula: bool,
) -> Result<SyncTexBox, FidelityError> {
    let candidates: Vec<_> = boxes
        .iter()
        .copied()
        .filter(|bbox| {
            let r = bbox.rect;
            pages
                .iter()
                .find(|page| page.index == bbox.page_index)
                .is_some_and(|page| {
                    r.x_pt >= 0.0
                        && r.y_pt >= 0.0
                        && r.width_pt > 0.0
                        && r.height_pt > 0.0
                        && r.x_pt + r.width_pt <= page.width_pt + 0.1
                        && r.y_pt + r.height_pt <= page.height_pt + 0.1
                })
        })
        .collect();
    if candidates
        .iter()
        .map(|bbox| bbox.page_index)
        .collect::<HashSet<_>>()
        .len()
        > 1
    {
        return Err(FidelityError(
            "a supported source object crosses PDF page boundaries".into(),
        ));
    }
    let selected = if formula {
        candidates.into_iter().min_by(|a, b| {
            area(a)
                .partial_cmp(&area(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    } else {
        candidates.into_iter().max_by(|a, b| {
            area(a)
                .partial_cmp(&area(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    };
    selected.ok_or_else(|| {
        FidelityError("SyncTeX boxes do not map inside the extracted PDF CropBox".into())
    })
}

fn page_for_box<'a>(
    pdf_pages: &[PdfPage],
    positioned_pages: &'a mut [PositionedPage],
    page_index: usize,
) -> Result<&'a mut PositionedPage, FidelityError> {
    let position = pdf_pages
        .iter()
        .position(|page| page.index == page_index)
        .ok_or_else(|| {
            FidelityError(format!(
                "SyncTeX refers to PDF page {}, but the extracted layout has no such page",
                page_index + 1
            ))
        })?;
    positioned_pages.get_mut(position).ok_or_else(|| {
        FidelityError(format!(
            "positioned page {} is missing from the extracted layout",
            page_index + 1
        ))
    })
}

fn area(bbox: &SyncTexBox) -> f64 {
    bbox.rect.width_pt * bbox.rect.height_pt
}

fn as_rect(bbox: SyncTexBox) -> RectPt {
    RectPt {
        x: bbox.rect.x_pt,
        y: bbox.rect.y_pt,
        width: bbox.rect.width_pt,
        height: bbox.rect.height_pt,
    }
}

fn to_mapping(source_line: usize, kind: &'static str, bbox: SyncTexBox) -> SourceMapping {
    SourceMapping {
        source_line,
        kind,
        page_index: bbox.page_index,
        rect: as_rect(bbox),
    }
}

fn normalize_space(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn text_metrics(
    page: &PdfPage,
    text: &str,
    box_x: f64,
) -> (Option<String>, Option<f64>, Option<f64>) {
    let combined = page
        .glyphs
        .iter()
        .map(|glyph| glyph.text.as_str())
        .collect::<String>();
    let Some(byte_start) = combined.find(text) else {
        return (None, None, None);
    };
    let byte_end = byte_start + text.len();
    let mut offset = 0;
    let mut first = None;
    for glyph in &page.glyphs {
        let start = offset;
        offset += glyph.text.len();
        if start < byte_end && offset > byte_start && !glyph.text.trim().is_empty() {
            first = Some(glyph);
            break;
        }
    }
    let Some(first) = first else {
        return (None, None, None);
    };
    let indent = first.x_pt - box_x;
    (
        first.font.clone(),
        first.font_size_pt,
        (indent > 0.5).then_some(indent),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_single_line_plain_paragraph_and_equation_without_transformed_offsets() {
        let source = r"\documentclass{article}
\begin{document}
A sample paragraph for geometry.
\begin{equation*}
x^2+1=2
\end{equation*}
\end{document}
";
        assert_eq!(
            scan_simple_source(source),
            vec![
                SourceObject::Text {
                    source_line: 3,
                    text: "A sample paragraph for geometry.".into(),
                },
                SourceObject::DisplayMath {
                    source_line: 5,
                    index: 0,
                },
            ]
        );
    }

    #[test]
    fn skips_multiline_paragraphs_and_unsupported_inline_math() {
        let source = r"\begin{document}
First source line
second source line

Value $x$.
\end{document}";
        assert!(scan_simple_source(source).is_empty());
        assert_eq!(scan_unsupported_count(source), 1);
    }

    #[test]
    fn recognizes_explicit_page_breaks_without_counting_them_as_unsupported() {
        let source = r"\begin{document}
First page text
\newpage
Second page text
\end{document}";
        assert_eq!(
            scan_simple_source(source),
            vec![
                SourceObject::Text {
                    source_line: 2,
                    text: "First page text".into(),
                },
                SourceObject::Text {
                    source_line: 4,
                    text: "Second page text".into(),
                },
            ]
        );
        assert_eq!(scan_unsupported_count(source), 0);
    }

    #[test]
    fn collects_real_paragraphs_inside_page_break_markers_only() {
        let body = fromstring(
            br#"<w:body xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">
                <w:p><w:r><w:t>Alpha.</w:t></w:r></w:p>
                <w:sdt><w:sdtPr><w:tag w:val="tex2word:page-break:newpage,clearpage"/></w:sdtPr><w:sdtContent>
                    <w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>Beta.</w:t></w:r></w:p>
                    <w:sdt><w:sdtPr><w:tag w:val="tex2word:page-break:newpage"/></w:sdtPr><w:sdtContent>
                        <w:p><m:oMathPara><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></m:oMathPara></w:p>
                    </w:sdtContent></w:sdt>
                    <w:sdt><w:sdtPr><w:tag w:val="unrelated"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>Nested unrelated.</w:t></w:r></w:p></w:sdtContent></w:sdt>
                    <w:tbl><w:tr><w:tc><w:p><w:r><w:t>Nested table.</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
                </w:sdtContent></w:sdt>
                <w:sdt><w:sdtPr><w:tag w:val="tex2word:page-break:newpage"/></w:sdtPr><w:sdtContent/></w:sdt>
                <w:sdt><w:sdtPr><w:tag w:val="unrelated"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>Unrelated.</w:t></w:r></w:p></w:sdtContent></w:sdt>
                <w:sdt><w:sdtPr><w:tag w:val="tex2word:page-break:newpage,unknown"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>Invalid.</w:t></w:r></w:p></w:sdtContent></w:sdt>
                <w:sdt><w:sdtPr><w:tag w:val="tex2word:page-break:"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>Empty kind.</w:t></w:r></w:p></w:sdtContent></w:sdt>
                <w:tbl><w:tr><w:tc><w:p><w:r><w:t>Table.</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            </w:body>"#,
        )
        .unwrap();
        let mut paragraphs = Vec::new();
        collect_semantic_paragraphs(&body, &mut paragraphs);
        assert_eq!(
            paragraphs
                .iter()
                .map(|paragraph| paragraph.text.as_str())
                .collect::<Vec<_>>(),
            ["Alpha.", "Beta.", ""]
        );
        assert!(paragraphs[0].math.is_none());
        assert!(paragraphs[1].math.is_none());
        assert_eq!(paragraphs[2].math.as_ref().unwrap().itertext(), "x");
    }

    #[test]
    fn collects_abstract_titles_and_body_only_for_supported_native_tags() {
        let sdt = |tag: &str, content: &str| {
            format!(
                r#"<w:sdt><w:sdtPr><w:tag w:val="{tag}"/></w:sdtPr><w:sdtContent>{content}</w:sdtContent></w:sdt>"#
            )
        };
        let paragraph = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
        let mut children = String::new();
        for (index, tag) in [
            "tex2word:abstract-section:1:abstract",
            "tex2word:abstract-section:1:abstract*",
            "tex2word:abstract-section:1:abstract:page-break-before",
            "tex2word:abstract-section:1:abstract*:page-break-before",
        ]
        .iter()
        .enumerate()
        {
            let title = sdt(
                "tex2word:abstract-section-title:1",
                &paragraph(&format!("Title {index}")),
            );
            let body = paragraph(&format!("Body {index}"));
            let math = "<w:p><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></w:p>";
            let abstract_ = sdt(tag, &format!("{title}{body}{math}"));
            children.push_str(&sdt("tex2word:page-break:newpage", &abstract_));
        }
        for tag in [
            "tex2word:abstract-section:0:abstract",
            "tex2word:abstract-section:1:",
            "tex2word:abstract-section:1:foreign",
            "tex2word:abstract-section:1:abstract:unknown",
            "tex2word:abstract-section:1:abstract:page-break-before:page-break-before",
            "tex2word:abstract-section-title:1:unknown",
            "unrelated",
        ] {
            children.push_str(&sdt(tag, &paragraph("Unsupported tag must stay opaque")));
        }
        children.push_str("<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Table remains out of scope</w:t></w:r></w:p></w:tc></w:tr></w:tbl>");
        let body = fromstring(format!(r#"<w:body xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">{children}</w:body>"#).as_bytes()).unwrap();
        let mut paragraphs = Vec::new();
        collect_semantic_paragraphs(&body, &mut paragraphs);
        assert_eq!(paragraphs.len(), 12);
        for index in 0..4 {
            assert_eq!(paragraphs[index * 3].text, format!("Title {index}"));
            assert_eq!(paragraphs[index * 3 + 1].text, format!("Body {index}"));
            assert_eq!(
                paragraphs[index * 3 + 2].math.as_ref().unwrap().itertext(),
                "x"
            );
        }
    }

    #[test]
    fn collects_source_chapters_only_for_exact_supported_native_tags() {
        let sdt = |tag: &str, text: &str| {
            format!(
                r#"<w:sdt><w:sdtPr><w:tag w:val="{tag}"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:sdtContent></w:sdt>"#
            )
        };
        let mut children = String::new();
        children.push_str(&sdt("tex2word:heading:1:chapter", "Same-page chapter"));
        children.push_str(&format!(
            r#"<w:sdt><w:sdtPr><w:tag w:val="tex2word:page-break:clearpage"/></w:sdtPr><w:sdtContent>{}</w:sdtContent></w:sdt>"#,
            sdt("tex2word:heading:1:chapter:page-break-before", "Paged chapter"),
        ));
        for tag in [
            "tex2word:heading:0:chapter",
            "tex2word:heading:2:chapter",
            "tex2word:heading:1:",
            "tex2word:heading:1:section",
            "tex2word:heading:1:chapter*",
            "tex2word:heading:1:chapter:unknown",
            "tex2word:heading:1:chapter:page-break-before:page-break-before",
            "unrelated",
        ] {
            children.push_str(&sdt(tag, "Unsupported source tag stays opaque"));
        }
        let body = fromstring(format!(
            r#"<w:body xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{children}</w:body>"#
        ).as_bytes()).unwrap();
        let mut paragraphs = Vec::new();
        collect_semantic_paragraphs(&body, &mut paragraphs);
        assert_eq!(
            paragraphs
                .iter()
                .map(|paragraph| paragraph.text.as_str())
                .collect::<Vec<_>>(),
            ["Same-page chapter", "Paged chapter"]
        );
    }

    #[test]
    fn collects_owned_contents_only_for_exact_supported_native_tags() {
        let sdt = |tag: &str, text: &str| {
            format!(
                r#"<w:sdt><w:sdtPr><w:tag w:val="{tag}"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:sdtContent></w:sdt>"#
            )
        };
        let mut children = String::new();
        children.push_str(&sdt("tex2word:toc:1:contents", "Same-page contents"));
        children.push_str(&sdt(
            "tex2word:toc:1:contents:page-break-before",
            "Paged contents",
        ));
        for tag in [
            "tex2word:toc:0:contents",
            "tex2word:toc:2:contents",
            "tex2word:toc:1:",
            "tex2word:toc:1:figures",
            "tex2word:toc:1:tables",
            "tex2word:toc:1:contents:unknown",
            "tex2word:toc:1:contents:page-break-before:page-break-before",
        ] {
            children.push_str(&sdt(tag, "Unsupported TOC tag stays opaque"));
        }
        let body = fromstring(format!(
            r#"<w:body xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{children}</w:body>"#
        ).as_bytes()).unwrap();
        let mut paragraphs = Vec::new();
        collect_semantic_paragraphs(&body, &mut paragraphs);
        assert_eq!(
            paragraphs
                .iter()
                .map(|paragraph| paragraph.text.as_str())
                .collect::<Vec<_>>(),
            ["Same-page contents", "Paged contents"]
        );
    }

    #[test]
    fn selects_sync_tex_boxes_from_any_extracted_page() {
        let pages = [
            PdfPage {
                index: 0,
                width_pt: 100.0,
                height_pt: 100.0,
                image_path: String::new(),
                glyphs: Vec::new(),
            },
            PdfPage {
                index: 1,
                width_pt: 200.0,
                height_pt: 300.0,
                image_path: String::new(),
                glyphs: Vec::new(),
            },
        ];
        let boxes = [
            SyncTexBox {
                page_index: 1,
                rect: crate::synctex::SyncTexRect {
                    x_pt: 20.0,
                    y_pt: 30.0,
                    width_pt: 80.0,
                    height_pt: 20.0,
                },
            },
            SyncTexBox {
                page_index: 1,
                rect: crate::synctex::SyncTexRect {
                    x_pt: 40.0,
                    y_pt: 50.0,
                    width_pt: 10.0,
                    height_pt: 10.0,
                },
            },
        ];
        assert_eq!(select_box(&boxes, &pages, false).unwrap(), boxes[0]);
        assert_eq!(select_box(&boxes, &pages, true).unwrap(), boxes[1]);
        let first_page_box = SyncTexBox {
            page_index: 0,
            rect: crate::synctex::SyncTexRect {
                x_pt: 10.0,
                y_pt: 10.0,
                width_pt: 50.0,
                height_pt: 12.0,
            },
        };
        assert!(select_box(&[first_page_box, boxes[0]], &pages, false)
            .unwrap_err()
            .0
            .contains("crosses PDF page boundaries"));
    }
}
