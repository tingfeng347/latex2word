//! Acceptance tests for TikZ-heavy papers.
//!
//! `fixtures/tikz_paper` is a small synthetic paper (MIT, written for this
//! repository) that reproduces what broke on arXiv:2610.32813: TikZ figures
//! kept in `\input` files, two pictures stacked in one `figure*`, captions
//! built with `\protect\input`, nested `\input` paths relative to the main
//! file, a heading with two `\label`s, `\path`, natbib `[numbers]` with
//! `plainnat`, and `\nobalance`/`\typeout`/`\onecolumn` end matter.
//!
//! TikZ rendering needs a TeX engine and `pdftoppm`. Without them the test
//! checks the graceful path instead; set `T2W_REQUIRE_TIKZ=1` (as CI's TikZ
//! job does) to fail when they are missing.
//!
//! `arxiv_2610_32813` runs the same checks on the real paper. Its source is
//! under arXiv's non-exclusive license, so it is not in the repository:
//! download and extract the e-print, then point `T2W_UAT_ARXIV_2610_32813`
//! at the directory holding `main.tex`.

mod common;

use common::{convert_dir, fixture_dir, package_parts, tikz_tools, warnings};
use std::path::Path;
use tex2word_ir::json;
use tex2word_ir::ToJson;
use tex2word_ooxml::{parse::fromstring, qn};

#[test]
fn tikz_paper_fixture() {
    let r = convert_dir(&fixture_dir("tikz_paper"));
    let ir = json::dumps(&r.document.to_json(), Default::default());
    let (media, widths, xml) = package_parts(&r.docx);

    // nothing degraded to raw LaTeX: \path, \typeout, \onecolumn, ...
    assert!(!ir.contains("RawInline"), "{ir}");
    assert!(!ir.contains("RawPassthrough"), "{ir}");
    // \protect\input in captions inlines the file's text, not \protectText
    assert!(
        ir.contains("Pipeline overview. Each stage is one crate"),
        "{ir}"
    );
    assert!(
        ir.contains("Quality and cost of the three variants"),
        "{ir}"
    );
    assert!(!ir.contains("protectEach") && !ir.contains("protectQuality"));
    // nested \input{generated/...} from generated/*.tex: the table arrives
    assert!(ir.contains("\"tab:results\""), "{ir}");
    // the figure keeps its own \label, not the \foreach variable \label
    assert!(ir.contains("\"fig:bars\""), "{ir}");
    // \path renders as monospace text
    assert!(xml.contains("generated/results_raw.json"));
    // natbib [numbers] beats plainnat's author-year default
    assert!(xml.contains("[1]"), "numeric citations expected");
    let root = fromstring(xml.as_bytes()).unwrap();
    // The queued spanning-float boundary and trailing one-column section each
    // need a native nextPage; the explicit clearpage still targets References.
    assert_eq!(root.iter(Some(&qn("w:pageBreakBefore"))).len(), 1, "{xml}");
    let is_next_page = |section: &tex2word_ooxml::Element| {
        section
            .find(&qn("w:type"))
            .and_then(|kind| kind.get(&qn("w:val")))
            == Some("nextPage")
    };
    let next_page_sections: Vec<_> = root
        .iter(Some(&qn("w:sectPr")))
        .into_iter()
        .filter(|section| is_next_page(section))
        .collect();
    assert_eq!(next_page_sections.len(), 2, "{xml}");
    let paragraph_next_page_sections = root
        .iter(Some(&qn("w:pPr")))
        .iter()
        .filter_map(|properties| properties.find(&qn("w:sectPr")))
        .filter(|section| {
            section
                .find(&qn("w:type"))
                .and_then(|kind| kind.get(&qn("w:val")))
                == Some("nextPage")
        })
        .count();
    assert_eq!(paragraph_next_page_sections, 1, "{xml}");
    let body_next_page_sections = root
        .find(&qn("w:body"))
        .unwrap()
        .findall(&qn("w:sectPr"))
        .into_iter()
        .filter(|section| is_next_page(section))
        .count();
    assert_eq!(body_next_page_sections, 1, "{xml}");
    let recovered = tex2word_frontend::docx_reader::read_docx(&r.docx, None).unwrap();
    assert_eq!(recovered.blocks.iter().filter(|block| matches!(block, tex2word_ir::Block::PageBreak(page) if page.kind == "clearpage")).count(), 2);
    assert!(recovered.blocks.iter().any(
        |block| matches!(block, tex2word_ir::Block::ColumnChange(change) if change.columns == 1)
    ));
    assert_eq!(
        root.iter(Some(&qn("w:br")))
            .into_iter()
            .filter(|node| node.get(&qn("w:type")) == Some("page"))
            .count(),
        0
    );

    let rendered = tikz_tools();
    let w = warnings(&r);
    let (placements, w): (Vec<_>, Vec<_>) = w
        .into_iter()
        .partition(|message| message.starts_with("float-placement: "));
    let placement_warning = |environment: &str| {
        let handling = if environment == "table" {
            "a root-flow table[t] request is retained and scheduled only as the first table in a titled two-column document with an abstract and non-section-relative table numbering; other float queue placement is not evaluated"
        } else if environment.ends_with('*') {
            "document-body spanning floats are deferred in source order only when a later root-flow clearpage exists; otherwise they retain source order; exact [t]/[b] placement and nested float scheduling are not evaluated"
        } else {
            "placement degraded to source-order body content; TeX float position selection and queue scheduling are not evaluated"
        };
        format!("float-placement: {environment}[t]: {handling}")
    };
    assert_eq!(
        placements,
        [
            placement_warning("figure*"),
            placement_warning("table"),
            placement_warning("figure*")
        ]
    );
    // Both source clearpage commands retain native pagination and disclose the
    // bounded root-flow spanning-float queue policy.
    let (clearpage, other_warnings): (Vec<_>, Vec<_>) = w
        .iter()
        .map(String::as_str)
        .partition(|message| message.starts_with("clearpage: "));
    let clearpage_warning = "clearpage: native page break retained; root-flow spanning figures and tables are queued for explicit clearpage, while other TeX float scheduling is not evaluated";
    assert_eq!(clearpage, [clearpage_warning, clearpage_warning], "{w:#?}");
    if rendered {
        // every reference resolves (incl. the second \label of a heading)
        // and both figures render: the two stacked pictures retain their
        // shared paragraph/vspace layout in one drawing; none wider than
        // the text width selected by the fixture's explicit geometry.
        assert!(other_warnings.is_empty(), "{w:#?}");
        assert!(
            media.is_empty(),
            "supported TikZ figures should remain native editable DrawingML: {media:?}"
        );
        assert!(
            xml.contains("<wps:wsp>") && xml.contains("<w:txbxContent>"),
            "TikZ figures should contain editable DrawingML shapes and text"
        );
        let unique_ids = |name: &str| {
            let mut ids = root
                .iter(Some(&qn(name)))
                .iter()
                .filter_map(|element| element.get(&qn("id")).map(str::to_owned))
                .collect::<Vec<_>>();
            let count = ids.len();
            ids.sort();
            ids.dedup();
            assert_eq!(ids.len(), count, "duplicate {name} IDs in document.xml");
        };
        unique_ids("wp:docPr");
        let mut shape_ids = root
            .iter(Some(
                "{http://schemas.microsoft.com/office/word/2010/wordprocessingShape}cNvPr",
            ))
            .iter()
            .filter_map(|element| element.get(&qn("id")).map(str::to_owned))
            .collect::<Vec<_>>();
        let shape_id_count = shape_ids.len();
        shape_ids.sort();
        shape_ids.dedup();
        assert_eq!(shape_ids.len(), shape_id_count, "duplicate WPS shape IDs");
        assert_eq!(widths.len(), 2);
        let section = root.iter(Some(&qn("w:sectPr")))[0];
        let size = section.find(&qn("w:pgSz")).unwrap();
        let margins = section.find(&qn("w:pgMar")).unwrap();
        let twips = |element: &tex2word_ooxml::Element, name: &str| {
            element.get(&qn(name)).unwrap().parse::<i64>().unwrap()
        };
        assert_eq!(twips(margins, "w:left"), 1080);
        assert_eq!(twips(margins, "w:right"), 1080);
        let text_width =
            (twips(size, "w:w") - twips(margins, "w:left") - twips(margins, "w:right")) * 635;
        assert!(
            widths.iter().all(|&cx| cx > 0 && cx <= text_width),
            "{widths:?}"
        );
    } else {
        // Apart from the explicit float/clearpage notes, only TikZ may degrade.
        assert!(media.is_empty(), "{media:?}");
        assert!(
            other_warnings.iter().all(|m| m.starts_with("figure: ")),
            "unexpected warnings: {w:#?}"
        );
        assert!(
            other_warnings
                .iter()
                .any(|m| m.contains("TikZ figure not rendered")),
            "{w:#?}"
        );
    }
}

#[test]
fn arxiv_2610_32813() {
    let Some(dir) = std::env::var_os("T2W_UAT_ARXIV_2610_32813") else {
        eprintln!("skipped: set T2W_UAT_ARXIV_2610_32813 to the extracted e-print");
        return;
    };
    let r = convert_dir(Path::new(&dir));
    assert_eq!(r.report.math_omml, 162);
    assert_eq!(r.report.math_raw, 0);
    let ir = json::dumps(&r.document.to_json(), Default::default());
    assert!(!ir.contains("RawInline"), "raw LaTeX left in the IR");
    let (media, _, _) = package_parts(&r.docx);
    let w = warnings(&r);
    let w: Vec<_> = w.into_iter().filter(|message| {
        if message.starts_with("float-placement: ") {
            assert!(message.ends_with("placement degraded to source-order body content; TeX float position selection and queue scheduling are not evaluated")
                || message.ends_with("document-body spanning floats are deferred in source order only when a later root-flow clearpage exists; otherwise they retain source order; exact [t]/[b] placement and nested float scheduling are not evaluated"));
            false
        } else { true }
    }).collect();
    if tikz_tools() {
        assert!(w.is_empty(), "{w:#?}");
        // 1 PNG + 1 PDF figure + 4 TikZ pictures (two stacked in Figure 4)
        assert_eq!(media.len(), 6, "{media:?}");
    } else {
        // the TikZ pictures and the PDF figure degrade, nothing else
        assert!(
            w.iter()
                .all(|m| m.starts_with("figure: ") || m.starts_with("includegraphics: ")),
            "{w:#?}"
        );
    }
}
