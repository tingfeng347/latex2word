//! Resolve page requests at the next rendered paragraph, respecting column and cell ownership.

use super::{get_ppr, SOURCE_HEADING_LAYOUT_SDT_PREFIX};
use tex2word_ir::ConversionReport;
use tex2word_ooxml::native_controls::{
    ABSTRACT_SECTION_SDT_PREFIX, CLASS_PAGE_SDT_PREFIX, FIG_SPANNING_SDT_TAG,
    PAGE_BREAK_SDT_PREFIX, TRAILING_CLEARPAGE_SDT_TAG,
};
use tex2word_ooxml::xml::{el, qn, sub, Element};

pub(super) fn page_break_marker(kinds: &str) -> Element {
    let mut sdt = el("w:sdt", &[]);
    let properties = sub(&mut sdt, "w:sdtPr", &[]);
    sub(
        properties,
        "w:tag",
        &[("w:val", &format!("{PAGE_BREAK_SDT_PREFIX}{kinds}"))],
    );
    sub(&mut sdt, "w:sdtContent", &[]);
    sdt
}

/// TeX suppresses the positive part of a section heading's before-skip at the
/// top of a page. Word applies a paragraph style's before spacing even when
/// pageBreakBefore starts a new page, so carry the top-of-page decision on
/// the native heading paragraph itself.
pub(super) fn suppress_page_heading_before_spacing(
    paragraph: &mut Element,
    source_section_owned: bool,
) {
    let style = paragraph
        .find(&qn("w:pPr"))
        .and_then(|properties| properties.find(&qn("w:pStyle")))
        .and_then(|style| style.get(&qn("w:val")));
    let numbered = matches!(
        style,
        Some("Heading1" | "Heading2" | "Heading3" | "Heading4" | "Heading5")
    );
    let local_starred_section = source_section_owned
        && matches!(
            style,
            Some("UnnumberedHeading1" | "UnnumberedHeading2" | "UnnumberedHeading3")
        );
    if !numbered && !local_starred_section {
        return;
    }

    let properties = get_ppr(paragraph);
    if let Some(spacing) = properties.find_mut(&qn("w:spacing")) {
        spacing.set(&qn("w:before"), "0");
        return;
    }
    let index = properties
        .children
        .iter()
        .position(|property| {
            ["w:ind", "w:jc", "w:outlineLvl", "w:sectPr", "w:pPrChange"]
                .iter()
                .any(|name| property.is(&qn(name)))
        })
        .unwrap_or(properties.children.len());
    properties.insert(index, el("w:spacing", &[("w:before", "0")]));
}

pub(super) fn empty_metadata_control(tag: &str) -> Element {
    let mut sdt = el("w:sdt", &[]);
    let properties = sub(&mut sdt, "w:sdtPr", &[]);
    sub(properties, "w:tag", &[("w:val", tag)]);
    sub(&mut sdt, "w:sdtContent", &[]);
    sdt
}

pub(super) fn set_first_section_start(element: &mut Element, start: &str) -> bool {
    if element.is(&qn("w:sectPr")) {
        if let Some(kind) = element.find_mut(&qn("w:type")) {
            kind.set(&qn("w:val"), start);
        } else {
            let index = element
                .children
                .iter()
                .position(|child| {
                    !child.is(&qn("w:headerReference")) && !child.is(&qn("w:footerReference"))
                })
                .unwrap_or(element.children.len());
            element.insert(index, el("w:type", &[("w:val", start)]));
        }
        return true;
    }
    element
        .children
        .iter_mut()
        .any(|child| set_first_section_start(child, start))
}

fn set_first_section_vertical_alignment(element: &mut Element, alignment: &str) -> bool {
    if element.is(&qn("w:sectPr")) {
        if let Some(value) = element.find_mut(&qn("w:vAlign")) {
            value.set(&qn("w:val"), alignment);
        } else {
            let index = element
                .children
                .iter()
                .position(|child| {
                    [
                        "w:noEndnote",
                        "w:titlePg",
                        "w:textDirection",
                        "w:bidi",
                        "w:rtlGutter",
                        "w:docGrid",
                        "w:printerSettings",
                    ]
                    .iter()
                    .any(|name| child.is(&qn(name)))
                })
                .unwrap_or(element.children.len());
            element.insert(index, el("w:vAlign", &[("w:val", alignment)]));
        }
        return true;
    }
    element
        .children
        .iter_mut()
        .any(|child| set_first_section_vertical_alignment(child, alignment))
}

pub(super) fn has_rendered_content(element: &Element) -> bool {
    if [
        "w:pPr",
        "w:rPr",
        "w:instrText",
        "w:delText",
        "w:del",
        "w:moveFrom",
    ]
    .iter()
    .any(|name| element.is(&qn(name)))
    {
        return false;
    }
    if element.is(&qn("w:r"))
        && element
            .find(&qn("w:rPr"))
            .and_then(|properties| properties.find(&qn("w:vanish")))
            .is_some_and(|hidden| !matches!(hidden.get(&qn("w:val")), Some("0" | "false" | "off")))
    {
        return false;
    }
    if element.is(&qn("w:t")) {
        return element
            .text
            .as_deref()
            .is_some_and(|text| !text.trim().is_empty());
    }
    if [
        "w:drawing",
        "w:pict",
        "w:object",
        "w:sym",
        "w:br",
        "w:footnoteReference",
        "w:endnoteReference",
        "m:oMath",
        "m:oMathPara",
    ]
    .iter()
    .any(|name| element.is(&qn(name)))
    {
        return true;
    }
    element.children.iter().any(has_rendered_content)
}

pub(super) fn first_content_paragraph(element: &mut Element) -> Option<&mut Element> {
    first_content_paragraph_with_geometry_owner(element, false, false)
        .map(|(paragraph, _, _)| paragraph)
}

fn is_class_page(element: &Element) -> bool {
    element.is(&qn("w:sdt"))
        && element
            .find(&qn("w:sdtPr"))
            .and_then(|properties| properties.find(&qn("w:tag")))
            .and_then(|tag| tag.get(&qn("w:val")))
            .is_some_and(|tag| tag.starts_with(CLASS_PAGE_SDT_PREFIX))
}

/// Preserve audited class-page geometry and the identity of source-bound
/// displayed sections while locating the native page-control paragraph.
pub(super) fn first_content_paragraph_with_geometry_owner(
    element: &mut Element,
    class_owned: bool,
    source_section_owned: bool,
) -> Option<(&mut Element, bool, bool)> {
    let class_owned = class_owned || is_class_page(element);
    let source_section_owned = source_section_owned
        || (element.is(&qn("w:sdt"))
            && element
                .find(&qn("w:sdtPr"))
                .and_then(|properties| properties.find(&qn("w:tag")))
                .and_then(|tag| tag.get(&qn("w:val")))
                .is_some_and(|tag| tag.starts_with(SOURCE_HEADING_LAYOUT_SDT_PREFIX)));
    if element.is(&qn("w:p")) {
        return has_rendered_content(element).then_some((
            element,
            class_owned,
            source_section_owned,
        ));
    }
    for child in &mut element.children {
        if let Some(target) =
            first_content_paragraph_with_geometry_owner(child, class_owned, source_section_owned)
        {
            return Some(target);
        }
    }
    None
}

fn page_break_kinds(element: &Element) -> Option<Vec<String>> {
    element.is(&qn("w:sdt")).then_some(())?;
    let content = element.find(&qn("w:sdtContent"))?;
    if !content.children.is_empty() {
        return None;
    }
    let tag = element
        .find(&qn("w:sdtPr"))?
        .find(&qn("w:tag"))?
        .get(&qn("w:val"))?;
    Some(
        tag.strip_prefix(PAGE_BREAK_SDT_PREFIX)?
            .split(',')
            .map(str::to_string)
            .collect(),
    )
}

fn is_spanning_figure(element: &Element) -> bool {
    element.is(&qn("w:sdt"))
        && element
            .find(&qn("w:sdtPr"))
            .and_then(|properties| properties.find(&qn("w:tag")))
            .and_then(|tag| tag.get(&qn("w:val")))
            == Some(FIG_SPANNING_SDT_TAG)
}

fn retain_trailing_page_breaks(element: &mut Element, pending: &[String]) {
    if !pending.is_empty() {
        let index = element
            .children
            .iter()
            .position(|child| child.is(&qn("w:sectPr")))
            .unwrap_or(element.children.len());
        // An empty block SDT after a full page can cost a blank page in WPS.
        // A final caption can carry this request without consuming a line.
        if element.is(&qn("w:body"))
            && pending == ["clearpage"]
            && index >= 2
            && element.children[index - 2].is(&qn("w:tbl"))
            && element.children[index - 1].is(&qn("w:p"))
            && element.children[index - 1]
                .find(&qn("w:pPr"))
                .and_then(|pr| pr.find(&qn("w:pStyle")))
                .and_then(|style| style.get(&qn("w:val")))
                == Some("Caption")
        {
            let mut marker = empty_metadata_control(TRAILING_CLEARPAGE_SDT_TAG);
            let caption = element.children.remove(index - 1);
            marker
                .find_mut(&qn("w:sdtContent"))
                .unwrap()
                .append(caption);
            element.insert(index - 1, marker);
        } else {
            element.insert(index, page_break_marker(&pending.join(",")));
        }
    }
}

/// Merge adjacent requests already resolved inside a transparent wrapper.
/// Nesting two metadata wrappers around one control would make the reader
/// mistake the inner request for a user-deleted native control.
fn merge_first_page_break_marker(element: &mut Element, pending: &[String]) -> bool {
    if element.is(&qn("w:sdt")) {
        if let Some(tag) = element
            .find_mut(&qn("w:sdtPr"))
            .and_then(|pr| pr.find_mut(&qn("w:tag")))
        {
            // An abstract owns its reading-order boundary. A request before
            // it may share the native control, but must not be merged into
            // a source request inside its body.
            if tag.get(&qn("w:val")).is_some_and(|tag| {
                tag.starts_with(ABSTRACT_SECTION_SDT_PREFIX)
                    || tag.starts_with(CLASS_PAGE_SDT_PREFIX)
            }) {
                return false;
            }
            if let Some(kinds) = tag
                .get(&qn("w:val"))
                .and_then(|tag| tag.strip_prefix(PAGE_BREAK_SDT_PREFIX))
            {
                let combined = format!("{PAGE_BREAK_SDT_PREFIX}{},{}", pending.join(","), kinds);
                tag.set(&qn("w:val"), &combined);
                return true;
            }
        }
    }
    for child in &mut element.children {
        if first_content_paragraph(child).is_some() {
            return merge_first_page_break_marker(child, pending);
        }
    }
    false
}

/// Apply a source request to the next real paragraph instead of creating an
/// empty break paragraph whose mark would consume a line at the new page top.
pub(super) fn resolve_page_break_markers(element: &mut Element, report: &mut ConversionReport) {
    let pending = resolve_page_break_flow(element, report, false, false);
    // An empty trailing request does not force an extra TeX page.
    retain_trailing_page_breaks(element, &pending);
}

fn resolve_table_cell_breaks(
    element: &mut Element,
    report: &mut ConversionReport,
    in_class_page: bool,
) {
    if element.is(&qn("w:tc")) {
        let pending = resolve_page_break_flow(element, report, true, in_class_page);
        if !pending.is_empty() {
            report.warn("page-break", "trailing page request in a table cell retained as metadata; no outer-flow pagination was guessed");
            retain_trailing_page_breaks(element, &pending);
        }
    } else {
        for child in &mut element.children {
            resolve_table_cell_breaks(child, report, in_class_page);
        }
    }
}

/// SDTs are transparent to body flow, but table cells are separate flows.
/// Return unconsumed tail requests so the outer flow can target its next text.
fn resolve_page_break_flow(
    element: &mut Element,
    report: &mut ConversionReport,
    in_table: bool,
    in_class_page: bool,
) -> Vec<String> {
    let mut pending = Vec::new();
    let mut resolved = Vec::new();
    let mut after_floatpage_figures = false;
    for mut child in std::mem::take(&mut element.children) {
        if let Some(kinds) = page_break_kinds(&child) {
            pending.extend(kinds);
            continue;
        }
        if after_floatpage_figures {
            if is_spanning_figure(&child) {
                resolved.push(child);
                continue;
            }
            // End the spanning float region with a page-start boundary.
            // WPS then leaves the preceding two-column body unbalanced,
            // while the figure group begins on the following page. Putting
            // pageBreakBefore on the first figure makes WPS balance the
            // preceding columns first and can move body text into the other
            // column.
            if set_first_section_start(&mut child, "nextPage") {
                // TeX float-only pages distribute the queued float group
                // through the page's vertical glue. A dedicated Word
                // section can express the same page-level alignment while
                // keeping each drawing and caption editable.
                set_first_section_vertical_alignment(&mut child, "center");
                resolved.push(child);
            } else if let Some(paragraph) = first_content_paragraph(&mut child) {
                if paragraph.find(&qn("w:pPr")).is_none() {
                    paragraph.insert(0, el("w:pPr", &[]));
                }
                let properties = get_ppr(paragraph);
                if properties.find(&qn("w:pageBreakBefore")).is_none() {
                    properties.insert(0, el("w:pageBreakBefore", &[]));
                }
                resolved.push(child);
            } else {
                resolved.push(child);
            }
            after_floatpage_figures = false;
            continue;
        }
        let class_owned = in_class_page || is_class_page(&child);
        let trailing = if child.is(&qn("w:sdt")) {
            child
                .find_mut(&qn("w:sdtContent"))
                .map(|content| resolve_page_break_flow(content, report, in_table, class_owned))
                .unwrap_or_default()
        } else {
            if child.is(&qn("w:tbl")) {
                resolve_table_cell_breaks(&mut child, report, in_class_page);
            }
            Vec::new()
        };
        if pending.is_empty() {
            resolved.push(child);
            pending.extend(trailing);
            continue;
        }
        if pending.len() == 1 && pending[0] == "floatpage" && is_spanning_figure(&child) {
            // Keep an empty source marker before the float group. Its native
            // target is the section boundary after the group, not a break
            // before the first figure paragraph. The DOCX reader verifies
            // that section boundary before restoring the source request.
            resolved.push(page_break_marker("floatpage"));
            resolved.push(child);
            pending.clear();
            pending.extend(trailing);
            after_floatpage_figures = true;
            continue;
        }
        let table_target = child.is(&qn("w:tbl"));
        let Some((paragraph, class_owned, source_section_owned)) =
            first_content_paragraph_with_geometry_owner(&mut child, in_class_page, false)
        else {
            resolved.push(child);
            pending.extend(trailing);
            continue;
        };
        if paragraph.find(&qn("w:pPr")).is_none() {
            paragraph.insert(0, el("w:pPr", &[]));
        }
        let properties = get_ppr(paragraph);
        if let Some(control) = properties.find_mut(&qn("w:pageBreakBefore")) {
            control.set(&qn("w:val"), "1");
        } else {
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
        if !class_owned {
            suppress_page_heading_before_spacing(paragraph, source_section_owned);
        }
        if table_target || in_table {
            report.warn("page-break", "pageBreakBefore targets the first table-cell paragraph; target-renderer table pagination requires verification");
        }
        if merge_first_page_break_marker(&mut child, &pending) {
            resolved.push(child);
        } else {
            let mut wrapper = page_break_marker(&pending.join(","));
            wrapper.find_mut(&qn("w:sdtContent")).unwrap().append(child);
            resolved.push(wrapper);
        }
        pending.clear();
        pending.extend(trailing);
    }
    element.children = resolved;
    pending
}
