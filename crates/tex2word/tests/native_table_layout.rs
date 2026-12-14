//! Native table geometry at the LaTeX -> DOCX boundary, without a renderer.
use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::{parse::fromstring, qn, xml::Element, zip::Archive};

fn render(preamble: &str, source: &str) -> Element {
    let source = format!(r"\documentclass{preamble}\begin{{document}}{source}\end{{document}}");
    let result = convert_source(&source, ".", &ConvertOptions::default()).unwrap();
    let docx = Archive::new(&result.docx).unwrap();
    fromstring(&docx.read("word/document.xml").unwrap()).unwrap()
}

fn width(elem: &Element) -> i64 {
    elem.get(&qn("w:w")).unwrap().parse().unwrap()
}

fn grid(table: &Element) -> Vec<i64> {
    let total = table.find_path(&[&qn("w:tblPr"), &qn("w:tblW")]).unwrap();
    assert_eq!(total.get(&qn("w:type")), Some("dxa"));
    let columns: Vec<_> = table
        .find(&qn("w:tblGrid"))
        .unwrap()
        .children
        .iter()
        .map(width)
        .collect();
    assert_eq!(width(total), columns.iter().sum::<i64>());
    for row in table.findall(&qn("w:tr")) {
        let cells: Vec<_> = row
            .findall(&qn("w:tc"))
            .into_iter()
            .map(|cell| width(cell.find_path(&[&qn("w:tcPr"), &qn("w:tcW")]).unwrap()))
            .collect();
        assert_eq!(cells, columns);
    }
    columns
}

#[test]
fn compact_float_keeps_its_natural_width_and_native_values() {
    let doc = render(
        r"{article}\usepackage{booktabs}",
        r"\begin{table}\centering
    \begin{tabular}{lrr}\toprule
    Description & N & Rate \\ \midrule
    Repeated observations with missing labels & 12 & $0.843$ \\
    Observations with verified labels & 351 & 0.968 \\ \bottomrule
    \end{tabular}\end{table}",
    );
    let tables = doc.iter(Some(&qn("w:tbl")));
    assert_eq!(tables.len(), 1);
    let widths = grid(tables[0]);
    assert!(widths[0] > 9360 / 3 && widths[1] < widths[2]);
    assert!(widths.iter().sum::<i64>() < 9360);
    assert_eq!(doc.iter(Some(&qn("m:oMath"))).len(), 1);
    assert_eq!(doc.iter(Some(&qn("w:tblHeader"))).len(), 1);
    assert!(doc.iter(Some(&qn("w:drawing"))).is_empty());
}

#[test]
fn only_wrappable_prose_yields_space_in_a_narrow_section() {
    let rows = r"\centering\begin{tabular}{rlr}
    ID & Description & Score \\
    123456 & A longer description with several opportunities to wrap & 0.12345 \\
    1 & Short & 0.123 \\ \end{tabular}";
    let doc = render(
        "[twocolumn]{article}",
        &format!(r"\begin{{table}}{rows}\end{{table}}\begin{{table*}}{rows}\end{{table*}}"),
    );
    let tables = doc.iter(Some(&qn("w:tbl")));
    let narrow = grid(tables[0]);
    let wide = grid(tables[1]);
    assert_eq!(narrow.iter().sum::<i64>(), (9360 - 720) / 2);
    assert!(wide.iter().sum::<i64>() < 9360);
    assert!(narrow[1] < wide[1]);
    for i in [0, 2] {
        assert_eq!(narrow[i], wide[i]);
        assert!(narrow[i] >= 216 + 6 * 110);
    }
}

#[test]
fn author_constraints_and_ambiguous_geometry_keep_existing_layout() {
    for (preamble, source) in [
        (
            "{article}",
            r"\begin{table}\centering\begin{tabular}{p{2cm}r}Long description & 123 \\ Other & 45\end{tabular}\end{table}",
        ),
        (
            "{article}",
            r"\begin{table}\centering\begin{tabular}{lr}\multicolumn{2}{c}{Results}\\ Other & 45\end{tabular}\end{table}",
        ),
        (
            r"{article}\usepackage{longtable}",
            r"\begin{longtable}{lr}Label & Count \\ \endhead Long description & 123 \\ Other & 45\end{longtable}",
        ),
        (
            r"{article}\usepackage{tabularx}",
            r"\begin{table}\centering\begin{tabularx}{\linewidth}{Xr}Long description & 123 \\ Other & 45\end{tabularx}\end{table}",
        ),
        (
            "{article}",
            r"\begin{table}\centering\begin{tabular}{lr}\begin{tabular}{lr}Nested & 12 \\ Other & 45\end{tabular} & 123 \\ Other & 45\end{tabular}\end{table}",
        ),
        (
            "[twocolumn]{article}",
            r"\begin{table}\centering\begin{tabular}{lr}LongUnbreakableIdentifierThatCannotFitInASingleColumn & 1234567890 \\ Other & 45\end{tabular}\end{table}",
        ),
    ] {
        let doc = render(preamble, source);
        let tables = doc.iter(Some(&qn("w:tbl")));
        assert!(!tables.is_empty(), "{source}");
        for table in tables {
            let total = table.find_path(&[&qn("w:tblPr"), &qn("w:tblW")]).unwrap();
            assert_eq!(total.get(&qn("w:type")), Some("auto"), "{source}");
        }
    }
}

#[test]
fn adjacent_floats_cannot_import_as_one_grid() {
    let doc = render(
        "{article}",
        r"\begin{table}\centering\begin{tabular}{lrr}
    Description & N & Rate \\ Repeated observations with missing labels & 12 & 0.843 \\ Observations with verified labels & 351 & 0.968
    \end{tabular}\end{table}
    \begin{table}\centering\begin{tabular}{lrr}
    Group & Count & Ratio \\ North & 12 & 0.843 \\ South & 351 & 0.968
    \end{tabular}\end{table}",
    );
    let children = &doc.find(&qn("w:body")).unwrap().children;
    assert!(children[0].is(&qn("w:tbl")) && children[2].is(&qn("w:tbl")));
    assert!(children[1].is(&qn("w:p")) && children[1].itertext().is_empty());
    let first = grid(&children[0]);
    let second = grid(&children[2]);
    assert!(first.iter().sum::<i64>() > 2 * second.iter().sum::<i64>());
    assert_eq!(first[2], second[2]);
}
