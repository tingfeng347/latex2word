use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::{el, qn, serialize, sub, text_el, Element};
use tex2word_ooxml::zip::{self, Archive};

use crate::pdfkit::{PdfLayout, PdfPage};
use crate::FidelityError;
use std::collections::HashSet;

const CT_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const IMAGE_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";

pub fn with_page_images(docx: &[u8], layout: &PdfLayout) -> Result<Vec<u8>, FidelityError> {
    if layout.pages.is_empty() {
        return Err(FidelityError("PDF layout contains no pages".into()));
    }
    let archive = Archive::new(docx).map_err(FidelityError)?;
    let mut parts = Vec::new();
    for info in &archive.infos {
        if info.name == "word/document.xml"
            || info.name == "word/_rels/document.xml.rels"
            || info.name == "[Content_Types].xml"
        {
            continue;
        }
        parts.push((
            info.name.clone(),
            archive.read_info(info).map_err(FidelityError)?,
        ));
    }

    let document = archive.read("word/document.xml").map_err(FidelityError)?;
    let rels = archive
        .read("word/_rels/document.xml.rels")
        .map_err(FidelityError)?;
    let content_types = archive.read("[Content_Types].xml").map_err(FidelityError)?;
    let mut document_root = fromstring(&document).map_err(|e| FidelityError(e.to_string()))?;
    let mut rels_root = fromstring(&rels).map_err(|e| FidelityError(e.to_string()))?;
    let mut content_root = fromstring(&content_types).map_err(|e| FidelityError(e.to_string()))?;
    let mut used_media: HashSet<String> = archive.names().into_iter().map(str::to_owned).collect();
    let mut next_docpr_id = document_root
        .iter(Some(&qn("wp:docPr")))
        .into_iter()
        .filter_map(|element| element.get("id").and_then(|id| id.parse::<usize>().ok()))
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let mut next_relationship_id = 1usize;
    let body_tag = qn("w:body");
    let body = document_root
        .find_mut(&body_tag)
        .ok_or_else(|| FidelityError("DOCX is missing w:body".into()))?;
    let old_body = std::mem::take(&mut body.children);
    let final_sect = old_body
        .iter()
        .find(|child| child.is(&qn("w:sectPr")))
        .cloned();
    let editable_children: Vec<Element> = old_body
        .into_iter()
        .filter(|child| !child.is(&qn("w:sectPr")))
        .collect();

    let mut media = Vec::new();
    for (i, page) in layout.pages.iter().enumerate() {
        let image_data = std::fs::read(&page.image_path).map_err(|e| {
            FidelityError(format!("cannot read page raster {}: {e}", page.image_path))
        })?;
        let relationship_id = loop {
            let candidate = format!("rIdFidelity{next_relationship_id}");
            next_relationship_id = next_relationship_id.saturating_add(1);
            if !rels_root
                .elements()
                .any(|element| element.get("Id") == Some(candidate.as_str()))
            {
                break candidate;
            }
        };
        let mut suffix = 0usize;
        let image_name = loop {
            let candidate = if suffix == 0 {
                format!("fidelity-page-{:04}.png", i + 1)
            } else {
                format!("fidelity-page-{:04}-{suffix}.png", i + 1)
            };
            suffix = suffix.saturating_add(1);
            if used_media.insert(format!("word/media/{candidate}")) {
                break candidate;
            }
        };
        let image_part = format!("word/media/{image_name}");
        media.push((image_part, image_data));
        add_image_relationship(&mut rels_root, &relationship_id, &image_name);
        body.append(page_paragraph(page, &relationship_id, next_docpr_id)?);
        next_docpr_id = next_docpr_id.saturating_add(1);
    }
    body.append(editable_appendix_heading());
    body.children.extend(editable_children);
    if let Some(sect) = final_sect {
        body.append(sect);
    }
    add_png_content_type(&mut content_root);

    parts.push((
        "word/document.xml".into(),
        serialize(&document_root).map_err(|e| FidelityError(e.to_string()))?,
    ));
    parts.push((
        "word/_rels/document.xml.rels".into(),
        serialize(&rels_root).map_err(|e| FidelityError(e.to_string()))?,
    ));
    parts.push((
        "[Content_Types].xml".into(),
        serialize(&content_root).map_err(|e| FidelityError(e.to_string()))?,
    ));
    parts.extend(media);
    parts.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(zip::write(&parts))
}

fn editable_appendix_heading() -> Element {
    let mut paragraph = el("w:p", &[]);
    let ppr = sub(&mut paragraph, "w:pPr", &[]);
    sub(ppr, "w:pStyle", &[("w:val", "Heading1")]);
    let mut run = el("w:r", &[]);
    run.append(text_el("w:t", "Editable source (reflowed)", &[]));
    paragraph.append(run);
    paragraph
}

fn add_image_relationship(root: &mut Element, id: &str, name: &str) {
    let mut relationship = Element::new(&format!("{{{REL_NS}}}Relationship"));
    relationship.set("Id", id);
    relationship.set("Type", IMAGE_REL);
    relationship.set("Target", format!("media/{name}"));
    root.append(relationship);
}

fn add_png_content_type(root: &mut Element) {
    let default_tag = format!("{{{CT_NS}}}Default");
    if root
        .children
        .iter()
        .any(|element| element.is(&default_tag) && element.get("Extension") == Some("png"))
    {
        return;
    }
    let mut default = Element::new(&default_tag);
    default.set("Extension", "png");
    default.set("ContentType", "image/png");
    root.append(default);
}

fn page_paragraph(page: &PdfPage, rid: &str, id: usize) -> Result<Element, FidelityError> {
    let cx = points_to_emu(page.width_pt)?;
    let cy = points_to_emu(page.height_pt)?;
    let mut p = el("w:p", &[]);
    let ppr = sub(&mut p, "w:pPr", &[]);
    sub(ppr, "w:spacing", &[("w:before", "0"), ("w:after", "0")]);
    p.append(page_anchor(rid, id, cx, cy));

    let ppr = p.find_mut(&qn("w:pPr")).expect("paragraph properties");
    let sect = sub(ppr, "w:sectPr", &[]);
    sub(sect, "w:type", &[("w:val", "nextPage")]);
    let twips_w = (page.width_pt * 20.0).round() as i64;
    let twips_h = (page.height_pt * 20.0).round() as i64;
    if page.width_pt > page.height_pt {
        sub(
            sect,
            "w:pgSz",
            &[
                ("w:w", &twips_w.to_string()),
                ("w:h", &twips_h.to_string()),
                ("w:orient", "landscape"),
            ],
        );
    } else {
        sub(
            sect,
            "w:pgSz",
            &[("w:w", &twips_w.to_string()), ("w:h", &twips_h.to_string())],
        );
    }
    sub(
        sect,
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
    Ok(p)
}

fn points_to_emu(points: f64) -> Result<i64, FidelityError> {
    if !points.is_finite() || points <= 0.0 || points * 12700.0 > i64::MAX as f64 {
        return Err(FidelityError(format!(
            "invalid PDF page dimension {points}"
        )));
    }
    Ok((points * 12700.0).round() as i64)
}

fn page_anchor(rid: &str, id: usize, cx: i64, cy: i64) -> Element {
    let mut drawing = Element::new(&qn("w:drawing"));
    let mut anchor = Element::new(&qn("wp:anchor"));
    for (key, value) in [
        ("distT", "0"),
        ("distB", "0"),
        ("distL", "0"),
        ("distR", "0"),
        ("simplePos", "0"),
        ("relativeHeight", "0"),
        ("behindDoc", "1"),
        ("locked", "1"),
        ("layoutInCell", "1"),
        ("allowOverlap", "1"),
    ] {
        anchor.set(key, value);
    }
    let simple = sub(&mut anchor, "wp:simplePos", &[]);
    simple.set("x", "0");
    simple.set("y", "0");
    let h = sub(&mut anchor, "wp:positionH", &[]);
    h.set("relativeFrom", "page");
    h.append(text_el("wp:posOffset", "0", &[]));
    let v = sub(&mut anchor, "wp:positionV", &[]);
    v.set("relativeFrom", "page");
    v.append(text_el("wp:posOffset", "0", &[]));
    sub(
        &mut anchor,
        "wp:extent",
        &[("cx", &cx.to_string()), ("cy", &cy.to_string())],
    );
    sub(
        &mut anchor,
        "wp:effectExtent",
        &[("l", "0"), ("t", "0"), ("r", "0"), ("b", "0")],
    );
    sub(&mut anchor, "wp:wrapNone", &[]);
    let docpr = sub(&mut anchor, "wp:docPr", &[]);
    docpr.set("id", id.to_string());
    docpr.set("name", format!("LaTeX PDF page {id}"));
    let graphic = sub(&mut anchor, "a:graphic", &[]);
    let graphic_data = sub(
        graphic,
        "a:graphicData",
        &[(
            "uri",
            "http://schemas.openxmlformats.org/drawingml/2006/picture",
        )],
    );
    let pic = sub(graphic_data, "pic:pic", &[]);
    let nv = sub(pic, "pic:nvPicPr", &[]);
    sub(
        nv,
        "pic:cNvPr",
        &[("id", "0"), ("name", &format!("page-{id:04}.png"))],
    );
    sub(nv, "pic:cNvPicPr", &[]);
    let fill = sub(pic, "pic:blipFill", &[]);
    sub(fill, "a:blip", &[("r:embed", rid)]);
    let stretch = sub(fill, "a:stretch", &[]);
    sub(stretch, "a:fillRect", &[]);
    let shape = sub(pic, "pic:spPr", &[]);
    let xfrm = sub(shape, "a:xfrm", &[]);
    sub(xfrm, "a:off", &[("x", "0"), ("y", "0")]);
    sub(
        xfrm,
        "a:ext",
        &[("cx", &cx.to_string()), ("cy", &cy.to_string())],
    );
    let geom = sub(shape, "a:prstGeom", &[("prst", "rect")]);
    sub(geom, "a:avLst", &[]);
    drawing.append(anchor);
    drawing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_pdf_points_to_emu() {
        assert_eq!(points_to_emu(72.0).unwrap(), 914400);
        assert!(points_to_emu(f64::NAN).is_err());
    }

    #[test]
    fn emits_page_anchor_at_page_origin() {
        let xml = serialize(&page_anchor("rIdFidelity1", 1, 914400, 914400)).unwrap();
        assert!(String::from_utf8(xml)
            .unwrap()
            .contains("relativeFrom=\"page\""));
    }
}
