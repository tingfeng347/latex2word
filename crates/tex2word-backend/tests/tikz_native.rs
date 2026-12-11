use tex2word_backend::tikz;
use tex2word_ooxml::xml::serialize;

fn tools_available() -> bool {
    tikz::which("latex").is_some() && tikz::which("dvisvgm").is_some()
}

#[test]
fn tikz_paths_and_labels_are_native_drawingml() {
    if !tools_available() {
        eprintln!("skipping native TikZ integration test: latex and dvisvgm are required");
        return;
    }
    let source = concat!(
        r"\definecolor{stage}{RGB}{37,99,235}",
        r"\begin{tikzpicture}[node distance=8mm,font=\small,box/.style={draw=stage,rounded corners=1mm,minimum width=22mm,minimum height=7mm}]",
        r"\node[box] (src) {LaTeX source};",
        r"\node[box,right=of src] (ir) {IR};",
        r"\node[box,right=of ir] (docx) {Word document};",
        r"\draw[-{Stealth}] (src) -- (ir);",
        r"\draw[-{Stealth}] (ir) -- (docx);",
        r"\node[draw=black!30,dashed,fit=(src)(ir)(docx),inner sep=2mm] {};",
        r"\end{tikzpicture}"
    );
    let picture = tikz::extract_picture(source).expect("fixture has one TikZ picture");
    let figure = tikz::render_native_picture(&picture, source, "", ".")
        .unwrap_or_else(|reason| panic!("native conversion of supported fixture failed: {reason}"));
    let xml =
        String::from_utf8(serialize(&figure.drawing).expect("DrawingML is valid XML")).unwrap();
    assert!(xml.contains("wordprocessingGroup"));
    assert!(xml.contains("<wps:wsp>"));
    let non_visual = figure.drawing.iter(Some(
        "{http://schemas.microsoft.com/office/word/2010/wordprocessingShape}cNvPr",
    ));
    let ids = non_visual
        .iter()
        .map(|element| {
            element
                .attrs
                .iter()
                .find(|attribute| attribute.local == "id")
                .and_then(|attribute| attribute.value.parse::<u32>().ok())
                .expect("each WPS shape has a numeric non-visual ID")
        })
        .collect::<Vec<_>>();
    let names = non_visual
        .iter()
        .map(|element| {
            element
                .attrs
                .iter()
                .find(|attribute| attribute.local == "name")
                .map(|attribute| attribute.value.as_str())
                .expect("each WPS shape has a name")
        })
        .collect::<Vec<_>>();
    assert_eq!(non_visual.len(), figure.shape_count());
    assert!(ids.windows(2).all(|pair| pair[1] == pair[0] + 1));
    assert!(names.windows(2).all(|pair| pair[0] != pair[1]));
    assert!(
        xml.contains("<a:custGeom>"),
        "paths must be editable DrawingML custom geometry"
    );
    assert!(xml.contains("<wps:txbx>"));
    assert!(xml.contains("<w:txbxContent>"));
    assert!(xml.contains("LaTeX source"));
    assert!(xml.contains("IR"));
    assert!(xml.contains("Word document"), "{xml}");
    assert!(xml.matches("<wps:wsp>").count() >= 13);
    assert!(!xml.contains("data:image"));
    assert!(!xml.contains("<svg"));
    assert!(figure.width_emu > 0 && figure.height_emu > 0);
}

#[test]
fn unsupported_rotated_labels_report_a_fallback_reason() {
    if !tools_available() {
        eprintln!("skipping native TikZ fallback integration test: latex and dvisvgm are required");
        return;
    }
    let source = r"\begin{tikzpicture}\node[rotate=30] {rotated};\end{tikzpicture}";
    let picture = tikz::extract_picture(source).expect("fixture has one TikZ picture");
    let reason = tikz::render_native_picture(&picture, source, "", ".")
        .expect_err("rotated text must not be approximated silently");
    assert!(
        reason.contains("rotated or scaled SVG transforms"),
        "{reason}"
    );
}
