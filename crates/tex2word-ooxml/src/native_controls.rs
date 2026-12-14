//! Native controls shared by the DOCX writer, reader and PDF source mapper.
//! Keep the tag versions stable so older documents remain readable without a manifest.

use crate::xml::{qn, Element};

/// `w:sdt` tags marking regions for faithful round-trip recovery.
pub const BIB_SDT_TAG: &str = "tex2word:bibliography";
pub const FIG_SDT_TAG: &str = "tex2word:figure";
/// Versioned owner for native figures whose source declaration spans columns.
pub const FIG_SPANNING_SDT_TAG: &str = "tex2word:figure:1:spanning";
/// Editable owner for the narrowly supported root-flow `table[t]` case.
pub const TOP_TABLE_SDT_PREFIX: &str = "tex2word:table:1:top:";
/// Only this controlled layout request is supported by the reader/writer.
pub const WIDETEXT_SDT_TAG: &str = "tex2word:layout:widetext:1";
/// Native paragraph pagination plus source-command metadata for round trips.
pub const PAGE_BREAK_SDT_PREFIX: &str = "tex2word:page-break:";
/// Metadata carried by the final table caption, without an empty block after it.
pub const TRAILING_CLEARPAGE_SDT_TAG: &str = "tex2word:page-break-after:clearpage";
pub const ABSTRACT_SECTION_SDT_PREFIX: &str = "tex2word:abstract-section:1:";
pub const ABSTRACT_SECTION_TITLE_SDT_TAG: &str = "tex2word:abstract-section-title:1";
pub const CLASS_PAGE_SDT_PREFIX: &str = "tex2word:class-page:1:";
pub const CLASS_PAGE_TITLE_SDT_TAG: &str = "tex2word:class-page-title:1";
pub const CLASS_PAGE_PARAGRAPH_SDT_PREFIX: &str = "tex2word:class-page-paragraph:1:";
pub const CLASS_PAGE_AFTER_KIND: &str = "class-page-after";
pub const SOURCE_HEADING_SDT_PREFIX: &str = "tex2word:heading:1:";
pub const CHAPTER_LABEL_SDT_TAG: &str = "tex2word:chapter-label:1";
pub const SOURCE_TOC_SDT_PREFIX: &str = "tex2word:toc:1:";

pub const NATIVE_FIGURE_PREFIX: &str = "tex2word:native-figure:1:";

/// Find the first paragraph, including inside nested controls.
pub fn first_class_paragraph(element: &mut Element) -> Option<&mut Element> {
    if element.is(&qn("w:p")) {
        return Some(element);
    }
    element.children.iter_mut().find_map(first_class_paragraph)
}

/// Absolute tab positions in twips and whether each signature tab is underlined.
pub fn class_signature_tabs(copyright: bool, date: bool) -> Vec<(i64, bool)> {
    let (left, positions): (i64, &[(i64, bool)]) = if !copyright {
        (
            3061,
            &[(520, false), (2647, true), (3107, false), (4951, true)],
        )
    } else if date {
        (
            860,
            &[
                (720, false),
                (1300, false),
                (2980, true),
                (3980, false),
                (4700, false),
                (5280, false),
                (6960, true),
            ],
        )
    } else {
        (
            860,
            &[
                (1300, false),
                (2980, true),
                (3980, false),
                (5280, false),
                (6960, true),
            ],
        )
    };
    positions
        .iter()
        .map(|(position, underline)| (left + position, *underline))
        .collect()
}
