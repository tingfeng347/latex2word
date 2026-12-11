use tex2word_backend::{DocumentWriter, WriterOptions};
use tex2word_ir::{Block, ConversionReport, Document, Figure};
use tex2word_ooxml::{
    parse::fromstring,
    xml::{qn, Element},
};

fn native(gap: u32) -> Element {
    let source = format!(
        concat!(
            "\\begin{{figure}}\\centering\n",
            "\\begin{{tikzpicture}}\\fill[red] (0,0) rectangle (1,1);\\end{{tikzpicture}}\n",
            "\\par\\vspace{{{}mm}}\n",
            "\\begin{{tikzpicture}}\\fill[blue] (0,0) rectangle (1,1);\\end{{tikzpicture}}\n",
            "\\caption{{Two pictures}}\\label{{fig:two}}\\end{{figure}}\n"
        ),
        gap
    );
    let mut report = ConversionReport::default();
    let document = Document {
        blocks: vec![Block::Figure(Figure {
            source,
            ..Figure::default()
        })],
        ..Document::default()
    };
    let bytes = DocumentWriter::new(&mut report, WriterOptions::default())
        .build(&document)
        .unwrap();
    assert!(report.warnings().is_empty(), "{:?}", report.warnings());
    fromstring(&bytes).unwrap()
}

#[test]
fn actual_tex_inter_picture_glue_changes_one_native_group_height() {
    if tex2word_backend::tikz::which("latex").is_none()
        || tex2word_backend::tikz::which("dvisvgm").is_none()
    {
        assert!(
            std::env::var_os("T2W_REQUIRE_TIKZ").is_none(),
            "native TikZ tools required"
        );
        return;
    }
    let zero = native(0);
    let five = native(5);
    let height = |root: &Element| {
        let extents = root.iter(Some(&qn("wp:extent")));
        assert_eq!(
            extents.len(),
            1,
            "one source figure must retain its shared layout"
        );
        extents[0].get("cy").unwrap().parse::<i64>().unwrap()
    };
    // TeX evaluates 5mm, rather than a fixed Word paragraph gap.
    assert!(
        (height(&five) - height(&zero) - 180_000).abs() < 200,
        "{} -> {}",
        height(&zero),
        height(&five)
    );
    assert_eq!(
        zero.iter(Some(
            "{http://schemas.microsoft.com/office/word/2010/wordprocessingShape}wsp"
        ))
        .len(),
        2
    );
}

#[test]
fn composed_program_executes_local_definitions_once_in_source_order() {
    if tex2word_backend::tikz::which("latex").is_none()
        || tex2word_backend::tikz::which("dvisvgm").is_none()
    {
        return;
    }
    let source = concat!(
        "\\begin{figure}\\centering\n",
        "\\newcommand{\\labeltext}{FIRST}\n",
        "\\begin{tikzpicture}\\node{\\labeltext};\\end{tikzpicture}\n",
        "\\renewcommand{\\labeltext}{SECOND}\\par\\vspace{2mm}\n",
        "\\begin{tikzpicture}\\node{\\labeltext};\\end{tikzpicture}\n",
        "\\caption{Metadata}\\label{fig:metadata}\\end{figure} \n"
    );
    let figure = tex2word_backend::tikz::render_native_figure(source, "", ".", 3_000_000).unwrap();
    let labels = figure
        .drawing
        .iter(Some(&qn("w:t")))
        .into_iter()
        .filter_map(|node| node.text.as_deref())
        .collect::<Vec<_>>()
        .join("");
    assert!(
        labels.contains("FIRST") && labels.contains("SECOND"),
        "{labels}"
    );
    assert!(!labels.contains("Metadata"));
    let narrow = tex2word_backend::tikz::render_native_figure(source, "", ".", 2_000_000).unwrap();
    assert!((figure.width_emu - narrow.width_emu - 1_000_000).abs() < 200);
}
