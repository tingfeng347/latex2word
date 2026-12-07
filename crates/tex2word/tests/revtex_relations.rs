use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::zip::Archive;

#[test]
fn revtex_inline_relations_remain_editable_omml() {
    let source = r"\documentclass{revtex4-2}\begin{document}
$x\alt y$ and $x\agt y$.\end{document}";
    let result = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    assert_eq!(result.report.math_raw, 0, "{:?}", result.report.entries);
    assert_eq!(result.report.math_omml, 2);
    assert_eq!(result.report.math_image, 0);
    let archive = Archive::new(&result.docx).unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap().to_vec()).unwrap();
    assert_eq!(xml.matches("<m:oMath>").count(), 2);
    assert!(xml.contains("≲") && xml.contains("≳"));
    assert!(!xml.contains(r"\alt") && !xml.contains(r"\agt"));
}

#[test]
fn exposed_revtex_equation_patterns_do_not_fall_back_to_raw_text() {
    // These patterns come from an already exposed holdout. This is a
    // regression test, not a new blind evaluation.
    let source = r"\documentclass{revtex4-2}\begin{document}
\begin{eqnarray}
\chi_+(p)\alt{\bf [}2|{\bf p}|(|{\bf p}|+p_z){\bf ]}^{-1/2}
\left(
\begin{array}{c}
|{\bf p}|+p_z\\
px+ip_y
\end{array}\right)\;,
\\
\left\{%
 \openone234567890abc123\alpha\beta\gamma\delta1234556\alpha\beta
 \frac{1\sum^{a}_{b}}{A^2}%
\right\}%
\label{eq:one}.
\end{eqnarray}
\begin{subequations}\begin{eqnarray}
E&=&mc,\\E&=&mc^2,\\E&\agt&mc^3.
\end{eqnarray}\end{subequations}
\end{document}";
    let result = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    assert_eq!(result.report.math_raw, 0, "{:?}", result.report.entries);
    assert!(result.report.math_omml >= 2);
    assert_eq!(result.report.math_image, 0);
    let archive = Archive::new(&result.docx).unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap().to_vec()).unwrap();
    assert!(xml.contains("≲") && xml.contains("≳"));
    assert!(xml.contains(r#"<m:scr m:val="double-struck""#));
    let text = tex2word_ooxml::parse::parse_str(&xml).unwrap().itertext();
    assert!(text.contains("234567890abc123"));
    assert!(xml.contains("<m:f>") && xml.contains("<m:nary>"));
}
