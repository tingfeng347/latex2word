use std::process::Command;
use tex2word::{fidelity::convert_source_positioned, ConvertOptions};
use tex2word_ooxml::{parse::fromstring, qn, zip::Archive};

#[test]
fn maps_one_line_text_and_display_math_to_native_page_anchors() {
    if !positioned_tools_available() {
        eprintln!("skipping positioned integration test: TeX engine or SyncTeX is not installed");
        return;
    }
    let source = r#"\documentclass{article}
\usepackage[margin=1in]{geometry}
\usepackage{amsmath}
\begin{document}
A sample paragraph for geometry.
\begin{equation*}
x^2+1=2
\end{equation*}
\end{document}
"#;
    let (result, report) =
        convert_source_positioned(source, ".", &ConvertOptions::default()).unwrap();

    assert_eq!(report.page_count, 1);
    assert_eq!(report.mappings.len(), 2);
    assert_eq!(report.unmapped_objects, 0);
    assert_eq!(report.unsupported_source_segments, 0);
    let report_json = tex2word_ir::json::parse(&report.to_json()).unwrap();
    assert_close(
        report_json.get("page_width_pt").unwrap().as_f64().unwrap(),
        612.0,
        0.5,
    );
    assert_close(
        report_json.get("page_height_pt").unwrap().as_f64().unwrap(),
        792.0,
        0.5,
    );
    assert_eq!(report.mappings[0].kind, "text");
    assert_eq!(report.mappings[0].source_line, 5);
    assert_eq!(report.mappings[1].kind, "display_math");
    assert_eq!(report.mappings[1].source_line, 7);

    // TeX's `article` class uses US Letter paper by default. With one-inch
    // geometry margins, SyncTeX should place the first line at x=72pt and
    // convert its baseline box to a top-left PDF coordinate near y=74.8pt.
    let page = &report.mappings[0];
    assert_close(report.page_width_pt, 612.0, 0.5);
    assert_close(report.page_height_pt, 792.0, 0.5);
    assert_close(page.rect.x, 72.0, 1.0);
    assert_close(page.rect.y, 74.8, 1.5);
    assert_close(page.rect.width, 468.0, 1.0);
    assert!(report.mappings[1].rect.y > page.rect.y);
    assert!(report.mappings[1].rect.x > page.rect.x);
    assert!(report.mappings[1].rect.x + report.mappings[1].rect.width < 612.0);
    assert_close(
        report.mappings[1].rect.x + report.mappings[1].rect.width / 2.0,
        306.0,
        2.0,
    );
    assert!(tex2word_validate::validate_docx(&result.docx)
        .unwrap()
        .is_empty());

    let archive = Archive::new(&result.docx).unwrap();
    let xml = archive.read("word/document.xml").unwrap();
    let document = fromstring(&xml).unwrap();
    let frames = document.iter(Some(&qn("w:framePr")));
    assert_eq!(frames.len(), 2);
    for (frame, mapping) in frames.iter().zip(&report.mappings) {
        assert_eq!(
            frame.get(&qn("w:x")).unwrap().parse::<i64>().unwrap(),
            (mapping.rect.x * 20.0).round() as i64
        );
        assert_eq!(
            frame.get(&qn("w:y")).unwrap().parse::<i64>().unwrap(),
            (mapping.rect.y * 20.0).round() as i64
        );
        assert_eq!(
            frame.get(&qn("w:w")).unwrap().parse::<i64>().unwrap(),
            (mapping.rect.width * 20.0).round() as i64
        );
        assert_eq!(
            frame.get(&qn("w:h")).unwrap().parse::<i64>().unwrap(),
            (mapping.rect.height * 20.0).round() as i64
        );
    }
    assert_eq!(document.iter(Some(&qn("m:oMath"))).len(), 1);
    assert_eq!(document.iter(Some(&qn("w:drawing"))).len(), 0);
    assert!(document
        .itertext()
        .contains("A sample paragraph for geometry."));
    let formula_text = document
        .iter(Some(&qn("m:t")))
        .into_iter()
        .map(|node| node.itertext())
        .collect::<String>();
    assert!(formula_text.contains('x'));
    assert!(formula_text.contains('2'));
}

#[test]
fn maps_text_and_math_across_explicitly_broken_pages() {
    if !positioned_tools_available() {
        eprintln!("skipping positioned integration test: TeX engine or SyncTeX is not installed");
        return;
    }
    let source = r#"\documentclass{article}
\usepackage[margin=1in]{geometry}
\usepackage{amsmath}
\begin{document}
First page paragraph.
\begin{equation*}
x^2+1=2
\end{equation*}
\newpage
Second page paragraph.
\begin{equation*}
y^2+3=4
\end{equation*}
\end{document}
"#;
    let (result, report) =
        convert_source_positioned(source, ".", &ConvertOptions::default()).unwrap();

    assert_eq!(report.page_count, 2);
    assert_eq!(report.pages.len(), 2);
    assert_eq!(report.pages[0].page_index, 0);
    assert_eq!(report.pages[1].page_index, 1);
    assert_eq!(report.mappings.len(), 4);
    assert!(report.mappings[..2]
        .iter()
        .all(|mapping| mapping.page_index == 0));
    assert!(report.mappings[2..]
        .iter()
        .all(|mapping| mapping.page_index == 1));
    assert_eq!(report.unmapped_objects, 0);
    assert_eq!(report.unsupported_source_segments, 0);
    assert!(tex2word_validate::validate_docx(&result.docx)
        .unwrap()
        .is_empty());

    let archive = Archive::new(&result.docx).unwrap();
    let xml = archive.read("word/document.xml").unwrap();
    let document = fromstring(&xml).unwrap();
    let sections = document.iter(Some(&qn("w:sectPr")));
    assert_eq!(sections.len(), 2);
    assert_eq!(
        sections[0].find(&qn("w:type")).unwrap().get(&qn("w:val")),
        Some("nextPage")
    );
    for (section, geometry) in sections.iter().zip(&report.pages) {
        let size = section.find(&qn("w:pgSz")).unwrap();
        assert_eq!(
            size.get(&qn("w:w")).unwrap().parse::<i64>().unwrap(),
            (geometry.width_pt * 20.0).round() as i64
        );
        assert_eq!(
            size.get(&qn("w:h")).unwrap().parse::<i64>().unwrap(),
            (geometry.height_pt * 20.0).round() as i64
        );
    }

    let frames = document.iter(Some(&qn("w:framePr")));
    assert_eq!(frames.len(), report.mappings.len());
    for (frame, mapping) in frames.iter().zip(&report.mappings) {
        assert_eq!(
            frame.get(&qn("w:x")).unwrap().parse::<i64>().unwrap(),
            (mapping.rect.x * 20.0).round() as i64
        );
        assert_eq!(
            frame.get(&qn("w:y")).unwrap().parse::<i64>().unwrap(),
            (mapping.rect.y * 20.0).round() as i64
        );
    }
    assert_eq!(document.iter(Some(&qn("m:oMath"))).len(), 2);
    assert!(document.itertext().contains("First page paragraph."));
    assert!(document.itertext().contains("Second page paragraph."));

    let report_json = tex2word_ir::json::parse(&report.to_json()).unwrap();
    let report_pages = report_json.get("pages").unwrap().as_array().unwrap();
    assert_eq!(report_pages.len(), 2);
    assert_eq!(report_pages[1].get("page_index").unwrap().as_i64(), Some(1));
}

fn positioned_tools_available() -> bool {
    let has_engine = ["xelatex", "lualatex", "pdflatex"]
        .iter()
        .any(|engine| Command::new(engine).arg("--version").output().is_ok());
    has_engine && Command::new("synctex").arg("--version").output().is_ok()
}

fn assert_close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {actual} to be within {tolerance} of {expected}"
    );
}
