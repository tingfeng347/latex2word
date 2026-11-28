//! Native, page-positioned DOCX content.
//!
//! Each block is emitted as a separate w:framePr paragraph anchored to the
//! page. This mode intentionally contains no full-page background image:
//! callers must provide only semantic content whose PDF geometry they have
//! mapped, otherwise text would be duplicated or overlap.

use std::fmt;

use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::{el, qn, serialize, sub, text_el, Element};
use tex2word_ooxml::zip::{self, Archive};

use crate::FidelityError;

const TWIPS_PER_POINT: f64 = 20.0;

/// A top-left-origin rectangle in PDF points (1/72 inch).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectPt {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Inline semantic content placed in a PDF-derived rectangle.
#[derive(Debug, Clone, PartialEq)]
pub enum InlineContent {
    Text(String),
    /// An existing native Office Math node (m:oMath or m:oMathPara).
    Omml(Element),
}

/// One fixed-position paragraph. Text and math can be combined in order.
#[derive(Debug, Clone, PartialEq)]
pub struct PositionedBlock {
    pub bounds: RectPt,
    pub content: Vec<InlineContent>,
    /// Optional font used for plain-text content, sampled from the PDF.
    pub font_name: Option<String>,
    /// Optional font size for plain-text content, in points.
    pub font_size_pt: Option<f64>,
    /// Optional first-line paragraph indent, in PDF points.
    pub first_line_indent_pt: Option<f64>,
}

/// Page geometry and positioned semantic blocks, all expressed in PDF points.
#[derive(Debug, Clone, PartialEq)]
pub struct PositionedPage {
    pub width: f64,
    pub height: f64,
    pub blocks: Vec<PositionedBlock>,
}

impl PositionedBlock {
    pub fn text(bounds: RectPt, text: impl Into<String>) -> Self {
        Self {
            bounds,
            content: vec![InlineContent::Text(text.into())],
            font_name: None,
            font_size_pt: None,
            first_line_indent_pt: None,
        }
    }

    pub fn math(bounds: RectPt, omml: Element) -> Self {
        Self {
            bounds,
            content: vec![InlineContent::Omml(omml)],
            font_name: None,
            font_size_pt: None,
            first_line_indent_pt: None,
        }
    }

    pub fn with_text_metrics(
        mut self,
        font_name: Option<String>,
        font_size_pt: Option<f64>,
        first_line_indent_pt: Option<f64>,
    ) -> Self {
        self.font_name = font_name;
        self.font_size_pt = font_size_pt;
        self.first_line_indent_pt = first_line_indent_pt;
        self
    }
}

/// Replace the document body with independently positioned native paragraphs.
///
/// This is a geometry prototype, not a general-purpose source mapper: the
/// caller is responsible for matching source text/formulas to PDF rectangles.
/// Original package parts (styles, numbering, relationships, etc.) remain in
/// place. Each PDF page becomes a Word section with matching geometry so frame
/// coordinates use that page's top-left origin.
pub fn apply(docx: &[u8], pages: &[PositionedPage]) -> Result<Vec<u8>, FidelityError> {
    if pages.is_empty() {
        return Err(FidelityError("positioned document has no pages".into()));
    }
    for page in pages {
        validate_page(page)?;
    }
    let archive = Archive::new(docx).map_err(FidelityError)?;
    let mut members = Vec::new();
    for info in &archive.infos {
        let data = archive.read_info(info).map_err(FidelityError)?;
        if info.name == "word/document.xml" {
            let mut root = fromstring(&data).map_err(xml_error)?;
            replace_body(&mut root, pages)?;
            members.push((info.name.clone(), serialize(&root).map_err(xml_error)?));
        } else {
            members.push((info.name.clone(), data));
        }
    }
    if !members.iter().any(|(name, _)| name == "word/document.xml") {
        return Err(FidelityError("DOCX is missing word/document.xml".into()));
    }
    members.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(zip::write(&members))
}

fn validate_page(page: &PositionedPage) -> Result<(), FidelityError> {
    for value in [page.width, page.height] {
        if !value.is_finite() || value <= 0.0 || value * TWIPS_PER_POINT > i64::MAX as f64 {
            return Err(FidelityError(format!("invalid PDF page dimension {value}")));
        }
    }
    for block in &page.blocks {
        let b = block.bounds;
        for value in [b.x, b.y, b.width, b.height] {
            if !value.is_finite() {
                return Err(FidelityError(
                    "positioned block has a non-finite bound".into(),
                ));
            }
        }
        if b.x < 0.0
            || b.y < 0.0
            || b.width <= 0.0
            || b.height <= 0.0
            || b.x + b.width > page.width + 0.05
            || b.y + b.height > page.height + 0.05
        {
            return Err(FidelityError(format!(
                "positioned block {:?} is outside the PDF page",
                b
            )));
        }
        if block.content.is_empty() {
            return Err(FidelityError("positioned block has no content".into()));
        }
        if block
            .font_size_pt
            .is_some_and(|size| !size.is_finite() || size <= 0.0)
            || block
                .first_line_indent_pt
                .is_some_and(|indent| !indent.is_finite() || indent < 0.0)
        {
            return Err(FidelityError(
                "positioned text metrics contain an invalid value".into(),
            ));
        }
        for item in &block.content {
            if let InlineContent::Omml(node) = item {
                if !node.is(&qn("m:oMath")) && !node.is(&qn("m:oMathPara")) {
                    return Err(FidelityError(format!(
                        "expected m:oMath or m:oMathPara, got {}",
                        node.tag()
                    )));
                }
            }
        }
    }
    Ok(())
}

fn replace_body(root: &mut Element, pages: &[PositionedPage]) -> Result<(), FidelityError> {
    let body = root
        .find_mut(&qn("w:body"))
        .ok_or_else(|| FidelityError("DOCX is missing w:body".into()))?;
    let final_section = body
        .children
        .iter()
        .find(|child| child.is(&qn("w:sectPr")))
        .cloned()
        .unwrap_or_else(|| el("w:sectPr", &[]));
    body.children.clear();
    for (page_index, page) in pages.iter().enumerate() {
        for block in &page.blocks {
            body.append(positioned_paragraph(block)?);
            // Word groups consecutive frame paragraphs. A normal paragraph
            // after each frame gives every block its own independent anchor.
            body.append(el("w:p", &[]));
        }
        let is_last = page_index + 1 == pages.len();
        let section = page_section(
            final_section.clone(),
            page,
            (!is_last).then_some("nextPage"),
        );
        if is_last {
            body.append(section);
        } else {
            body.append(section_break_paragraph(section));
        }
    }
    Ok(())
}

fn section_break_paragraph(section: Element) -> Element {
    let mut paragraph = el("w:p", &[]);
    sub(&mut paragraph, "w:pPr", &[]).append(section);
    paragraph
}

fn positioned_paragraph(block: &PositionedBlock) -> Result<Element, FidelityError> {
    let b = block.bounds;
    let x = points_to_twips(b.x)?;
    let y = points_to_twips(b.y)?;
    let width = points_to_twips(b.width)?;
    let height = points_to_twips(b.height)?;
    let mut paragraph = el("w:p", &[]);
    let ppr = sub(&mut paragraph, "w:pPr", &[]);
    sub(
        ppr,
        "w:framePr",
        &[
            ("w:w", &width.to_string()),
            ("w:h", &height.to_string()),
            ("w:hRule", "exact"),
            ("w:wrap", "none"),
            ("w:hAnchor", "page"),
            ("w:vAnchor", "page"),
            ("w:x", &x.to_string()),
            ("w:y", &y.to_string()),
        ],
    );
    let line_twips = points_to_twips(b.height)?.max(1);
    sub(
        ppr,
        "w:spacing",
        &[
            ("w:before", "0"),
            ("w:after", "0"),
            ("w:line", &line_twips.to_string()),
            ("w:lineRule", "exact"),
        ],
    );
    if let Some(indent_pt) = block.first_line_indent_pt {
        let indent = points_to_twips(indent_pt)?;
        sub(ppr, "w:ind", &[("w:firstLine", &indent.to_string())]);
    }
    for item in &block.content {
        match item {
            InlineContent::Text(text) => append_text(
                &mut paragraph,
                text,
                block.font_name.as_deref(),
                block.font_size_pt,
            )?,
            InlineContent::Omml(node) => paragraph.append(node.clone()),
        }
    }
    Ok(paragraph)
}

fn append_text(
    paragraph: &mut Element,
    text: &str,
    font_name: Option<&str>,
    font_size_pt: Option<f64>,
) -> Result<(), FidelityError> {
    let mut run = el("w:r", &[]);
    if font_name.is_some() || font_size_pt.is_some() {
        let rpr = sub(&mut run, "w:rPr", &[]);
        if let Some(font) = font_name {
            sub(
                rpr,
                "w:rFonts",
                &[
                    ("w:ascii", font),
                    ("w:hAnsi", font),
                    ("w:eastAsia", font),
                    ("w:cs", font),
                ],
            );
        }
        if let Some(size) = font_size_pt {
            let half_points = (size * 2.0).round();
            if !half_points.is_finite() || half_points <= 0.0 || half_points > i64::MAX as f64 {
                return Err(FidelityError(format!("invalid text font size {size}")));
            }
            sub(rpr, "w:sz", &[("w:val", &(half_points as i64).to_string())]);
        }
    }
    run.append(text_el("w:t", text, &[]));
    if text.chars().next().is_some_and(char::is_whitespace)
        || text.chars().next_back().is_some_and(char::is_whitespace)
    {
        run.children[0].set("{http://www.w3.org/XML/1998/namespace}space", "preserve");
    }
    paragraph.append(run);
    Ok(())
}

fn page_section(mut section: Element, page: &PositionedPage, next_page: Option<&str>) -> Element {
    let width = points_to_twips(page.width).expect("page validated");
    let height = points_to_twips(page.height).expect("page validated");
    section.children.retain(|child| {
        !child.is(&qn("w:pgSz"))
            && !child.is(&qn("w:pgMar"))
            && !(next_page.is_some() && child.is(&qn("w:type")))
    });
    let insert_at = section
        .children
        .iter()
        .position(|child| {
            [
                "w:paperSrc",
                "w:pgBorders",
                "w:lnNumType",
                "w:pgNumType",
                "w:cols",
                "w:titlePg",
                "w:textDirection",
                "w:bidi",
                "w:rtlGutter",
                "w:docGrid",
                "w:printerSettings",
                "w:sectPrChange",
            ]
            .iter()
            .any(|tag| child.is(&qn(tag)))
        })
        .unwrap_or(section.children.len());
    let mut page_size = el(
        "w:pgSz",
        &[("w:w", &width.to_string()), ("w:h", &height.to_string())],
    );
    if page.width > page.height {
        page_size.set("w:orient", "landscape");
    }
    let margins = el(
        "w:pgMar",
        &[
            ("w:top", "0"),
            ("w:right", "0"),
            ("w:bottom", "0"),
            ("w:left", "0"),
            ("w:header", "0"),
            ("w:footer", "0"),
            ("w:gutter", "0"),
        ],
    );
    let mut insertion_index = insert_at;
    if let Some(section_type) = next_page {
        section.insert(insertion_index, el("w:type", &[("w:val", section_type)]));
        insertion_index += 1;
    }
    section.insert(insertion_index, page_size);
    section.insert(insertion_index + 1, margins);
    section
}

fn points_to_twips(points: f64) -> Result<i64, FidelityError> {
    if !points.is_finite() || points < 0.0 || points * TWIPS_PER_POINT > i64::MAX as f64 {
        return Err(FidelityError(format!("invalid PDF coordinate {points}")));
    }
    Ok((points * TWIPS_PER_POINT).round() as i64)
}

fn xml_error(error: impl fmt::Display) -> FidelityError {
    FidelityError(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_docx() -> Vec<u8> {
        let mut document = el("w:document", &[]);
        let body = sub(&mut document, "w:body", &[]);
        body.append(el("w:p", &[]));
        body.append(el("w:sectPr", &[]));
        zip::write(&[("word/document.xml".into(), serialize(&document).unwrap())])
    }

    #[test]
    fn emits_page_anchored_text_and_omml_without_page_image() {
        let omml = fromstring(b"<m:oMath xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\"><m:r><m:t>x</m:t></m:r></m:oMath>").unwrap();
        let page = PositionedPage {
            width: 612.0,
            height: 792.0,
            blocks: vec![
                PositionedBlock::text(
                    RectPt {
                        x: 72.0,
                        y: 100.0,
                        width: 100.0,
                        height: 14.0,
                    },
                    "Hello world",
                ),
                PositionedBlock::math(
                    RectPt {
                        x: 72.0,
                        y: 130.0,
                        width: 80.0,
                        height: 18.0,
                    },
                    omml,
                ),
            ],
        };
        let output = apply(&minimal_docx(), &[page]).unwrap();
        let archive = Archive::new(&output).unwrap();
        let xml = String::from_utf8(archive.read("word/document.xml").unwrap()).unwrap();
        assert_eq!(xml.matches("w:framePr").count(), 2);
        assert!(xml.contains("w:x=\"1440\""));
        assert!(xml.contains("w:y=\"2000\""));
        assert!(xml.contains("m:oMath"));
        assert!(xml.contains("Hello world"));
        assert!(!xml.contains("w:drawing"));
        assert!(xml.contains("w:pgSz"));
    }

    #[test]
    fn rejects_blocks_outside_the_page() {
        let page = PositionedPage {
            width: 100.0,
            height: 100.0,
            blocks: vec![PositionedBlock::text(
                RectPt {
                    x: 99.0,
                    y: 0.0,
                    width: 2.0,
                    height: 10.0,
                },
                "outside",
            )],
        };
        assert!(apply(&minimal_docx(), &[page]).is_err());
    }

    #[test]
    fn emits_one_next_page_section_per_positioned_pdf_page() {
        let pages = [
            PositionedPage {
                width: 612.0,
                height: 792.0,
                blocks: vec![PositionedBlock::text(
                    RectPt {
                        x: 72.0,
                        y: 100.0,
                        width: 120.0,
                        height: 14.0,
                    },
                    "first page",
                )],
            },
            PositionedPage {
                width: 595.276,
                height: 841.89,
                blocks: vec![PositionedBlock::text(
                    RectPt {
                        x: 36.0,
                        y: 90.0,
                        width: 180.0,
                        height: 16.0,
                    },
                    "second page",
                )],
            },
        ];
        let output = apply(&minimal_docx(), &pages).unwrap();
        let archive = Archive::new(&output).unwrap();
        let xml = archive.read("word/document.xml").unwrap();
        let document = fromstring(&xml).unwrap();
        let sections = document.iter(Some(&qn("w:sectPr")));
        assert_eq!(sections.len(), 2);
        let first_type = sections[0].find(&qn("w:type")).unwrap();
        assert_eq!(first_type.get(&qn("w:val")), Some("nextPage"));
        for (section, page) in sections.iter().zip(pages.iter()) {
            let page_size = section.find(&qn("w:pgSz")).unwrap();
            let expected_width = points_to_twips(page.width).unwrap().to_string();
            let expected_height = points_to_twips(page.height).unwrap().to_string();
            assert_eq!(page_size.get(&qn("w:w")), Some(expected_width.as_str()));
            assert_eq!(page_size.get(&qn("w:h")), Some(expected_height.as_str()));
        }
        assert_eq!(document.iter(Some(&qn("w:framePr"))).len(), 2);
        assert!(document.itertext().contains("first page"));
        assert!(document.itertext().contains("second page"));
    }

    #[test]
    fn rejects_an_empty_page_list() {
        assert!(apply(&minimal_docx(), &[]).is_err());
    }
}
