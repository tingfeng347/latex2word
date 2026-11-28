#![cfg(target_os = "macos")]

use tex2word::{fidelity::convert_source_fidelity, ConvertOptions};
use tex2word_ooxml::{parse::fromstring, qn, zip::Archive};

#[test]
fn compiles_pdf_and_embeds_fixed_page_preview_with_editable_math_appendix() {
    let source = r#"\documentclass{article}
\usepackage{amsmath}
\begin{document}
A sample paragraph for geometry.
\begin{equation}
x^2+1=2
\end{equation}
\end{document}
"#;
    let (result, report) =
        convert_source_fidelity(source, ".", &ConvertOptions::default()).unwrap();

    assert_eq!(report.page_count, 1);
    assert!(report.glyph_count > 0);
    assert_eq!(report.raster_dpi, 300);
    assert_eq!(report.source_mapping, "not-yet-mapped-to-TeX-spans");
    let report_json = tex2word_ir::json::parse(&report.to_json()).unwrap();
    assert_eq!(
        report_json.get("glyph_count").and_then(|v| v.as_i64()),
        Some(report.glyph_count as i64)
    );
    assert!(report_json
        .get("pages")
        .and_then(|pages| pages.as_array())
        .is_some_and(|pages| !pages[0]
            .get("glyphs")
            .and_then(|glyphs| glyphs.as_array())
            .unwrap()
            .is_empty()));
    assert!(tex2word_validate::validate_docx(&result.docx)
        .unwrap()
        .is_empty());

    let archive = Archive::new(&result.docx).unwrap();
    assert!(archive
        .names()
        .contains(&"word/media/fidelity-page-0001.png"));
    let document = archive.read("word/document.xml").unwrap();
    let document = fromstring(&document).unwrap();
    let anchors = document.iter(Some(&qn("wp:anchor")));
    let equations = document.iter(Some(&qn("m:oMath"))).len();
    assert_eq!(anchors.len(), 1);
    assert_eq!(equations, 1);

    // PDF points must map to the same page dimensions in both Word's page
    // section (twips) and the fixed-position page image (EMU).
    let page = &report.layout.pages[0];
    let page_size = document
        .iter(Some(&qn("w:pgSz")))
        .into_iter()
        .next()
        .expect("the PDF page section size is present");
    assert_eq!(
        page_size.get(&qn("w:w")).unwrap().parse::<i64>().unwrap(),
        (page.width_pt * 20.0).round() as i64
    );
    assert_eq!(
        page_size.get(&qn("w:h")).unwrap().parse::<i64>().unwrap(),
        (page.height_pt * 20.0).round() as i64
    );

    let anchor = anchors[0];
    assert_eq!(anchor.get("behindDoc"), Some("1"));
    let horizontal = anchor.find(&qn("wp:positionH")).unwrap();
    let vertical = anchor.find(&qn("wp:positionV")).unwrap();
    assert_eq!(horizontal.get("relativeFrom"), Some("page"));
    assert_eq!(vertical.get("relativeFrom"), Some("page"));
    assert_eq!(
        horizontal.find(&qn("wp:posOffset")).unwrap().itertext(),
        "0"
    );
    assert_eq!(vertical.find(&qn("wp:posOffset")).unwrap().itertext(), "0");
    let extent = anchor.find(&qn("wp:extent")).unwrap();
    assert_eq!(
        extent.get("cx").unwrap().parse::<i64>().unwrap(),
        (page.width_pt * 12_700.0).round() as i64
    );
    assert_eq!(
        extent.get("cy").unwrap().parse::<i64>().unwrap(),
        (page.height_pt * 12_700.0).round() as i64
    );

    // Verify the embedded image raster uses the requested PDFKit DPI.
    let png = archive.read("word/media/fidelity-page-0001.png").unwrap();
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    let width_px = u32::from_be_bytes(png[16..20].try_into().unwrap());
    let height_px = u32::from_be_bytes(png[20..24].try_into().unwrap());
    assert_eq!(
        width_px,
        (page.width_pt * f64::from(report.raster_dpi) / 72.0).ceil() as u32
    );
    assert_eq!(
        height_px,
        (page.height_pt * f64::from(report.raster_dpi) / 72.0).ceil() as u32
    );
}
