use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::Element;
use tex2word_ooxml::zip::Archive;

fn w(name: &str) -> String {
    format!("{{http://schemas.openxmlformats.org/wordprocessingml/2006/main}}{name}")
}

fn styles(docx: &[u8]) -> Vec<u8> {
    Archive::new(docx).unwrap().read("word/styles.xml").unwrap()
}

fn style<'a>(root: &'a Element, id: &str) -> &'a Element {
    root.children
        .iter()
        .find(|node| node.get(&w("styleId")) == Some(id))
        .unwrap()
}

fn style_property<'a>(root: &'a Element, id: &str, property: &str) -> Option<&'a str> {
    style(root, id)
        .find_path(&[&w("rPr"), &w(property)])
        .and_then(|element| element.get(&w("val")))
}

#[test]
fn local_style_font_size_and_title_are_used_in_the_docx() {
    let dir = std::env::temp_dir().join(format!("t2w-typography-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("paperstyle.sty"),
        r"\renewcommand{\rmdefault}{ptm}
\renewcommand{\normalsize}{\@setfontsize\normalsize\@xpt\@xipt}
\renewcommand{\LARGE}{\@setfontsize\LARGE\@xviipt{20}}
\renewcommand{\@maketitle}{{\LARGE\bf\@title}\par\@author}",
    )
    .unwrap();
    let source = r"\documentclass{article}\usepackage{paperstyle}\title{A paper}\author{An author}\begin{document}\maketitle Body.\end{document}";
    let converted =
        convert_source(source, dir.to_str().unwrap(), &ConvertOptions::default()).unwrap();
    let problems = tex2word_validate::validate_docx(&converted.docx).unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    let root = fromstring(&styles(&converted.docx)).unwrap();
    let rpr = root
        .find_path(&[&w("docDefaults"), &w("rPrDefault"), &w("rPr")])
        .unwrap();
    assert_eq!(
        rpr.find(&w("rFonts")).unwrap().get(&w("ascii")),
        Some("Times New Roman")
    );
    assert_eq!(rpr.find(&w("sz")).unwrap().get(&w("val")), Some("20"));
    let spacing = root
        .find_path(&[
            &w("docDefaults"),
            &w("pPrDefault"),
            &w("pPr"),
            &w("spacing"),
        ])
        .unwrap();
    assert_eq!(spacing.get(&w("line")), Some("220"));
    assert_eq!(spacing.get(&w("lineRule")), Some("atLeast"));
    assert_eq!(
        style(&root, "Title")
            .find_path(&[&w("rPr"), &w("sz")])
            .unwrap()
            .get(&w("val")),
        Some("34")
    );
    assert_eq!(
        style(&root, "Subtitle")
            .find_path(&[&w("rPr"), &w("sz")])
            .unwrap()
            .get(&w("val")),
        Some("20")
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn direct_numeric_sizes_and_times_package_are_used() {
    let source = r"\documentclass{article}\usepackage{times}\renewcommand{\normalsize}{\@setfontsize\normalsize{10}{12}}\begin{document}Body.\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let root = fromstring(&styles(&converted.docx)).unwrap();
    let rpr = root
        .find_path(&[&w("docDefaults"), &w("rPrDefault"), &w("rPr")])
        .unwrap();
    assert_eq!(
        rpr.find(&w("rFonts")).unwrap().get(&w("ascii")),
        Some("Times New Roman")
    );
    assert_eq!(rpr.find(&w("sz")).unwrap().get(&w("val")), Some("20"));
}

#[test]
fn supplied_paper_style_uses_its_explicit_title_and_body_sizes() {
    let source = r"\documentclass{article}\usepackage[final]{styles/neurips_2024}\title{A paper}\begin{document}\maketitle Body.\paragraph{Paragraph heading}Text.\subparagraph{Subparagraph heading}Text.\end{document}";
    let directory = format!("{}/../../examples/detikzify", env!("CARGO_MANIFEST_DIR"));
    let converted = convert_source(source, &directory, &ConvertOptions::default()).unwrap();
    let root = fromstring(&styles(&converted.docx)).unwrap();
    let rpr = root
        .find_path(&[&w("docDefaults"), &w("rPrDefault"), &w("rPr")])
        .unwrap();
    assert_eq!(
        rpr.find(&w("rFonts")).unwrap().get(&w("ascii")),
        Some("Times New Roman")
    );
    assert_eq!(rpr.find(&w("sz")).unwrap().get(&w("val")), Some("20"));
    assert_eq!(
        style(&root, "Title")
            .find_path(&[&w("rPr"), &w("sz")])
            .unwrap()
            .get(&w("val")),
        Some("34")
    );
    for (id, size) in [
        ("Heading1", "24"),
        ("Heading2", "20"),
        ("Heading3", "20"),
        ("Heading4", "20"),
        ("FootnoteText", "18"),
    ] {
        assert_eq!(style_property(&root, id, "sz"), Some(size), "{id}");
    }
    // Article paragraph/subparagraph both use Heading4 in the frontend;
    // no source role in this paper selects Heading5.
    let defaults = fromstring(&tex2word_backend::templates::load_styles_xml()).unwrap();
    assert_eq!(style(&root, "Heading5"), style(&defaults, "Heading5"));
    let zip = Archive::new(&converted.docx).unwrap();
    let document = fromstring(&zip.read("word/document.xml").unwrap()).unwrap();
    for heading in ["Paragraph heading", "Subparagraph heading"] {
        assert!(
            document.iter(Some(&w("p"))).iter().any(|p| {
                p.find_path(&[&w("pPr"), &w("pStyle")])
                    .and_then(|n| n.get(&w("val")))
                    == Some("Heading4")
                    && p.iter(Some(&w("t")))
                        .iter()
                        .filter_map(|n| n.text.as_deref())
                        .collect::<String>()
                        .contains(heading)
            }),
            "{heading} must reference the same actual Heading4 style"
        );
    }
    assert_eq!(style_property(&root, "Heading4", "i"), Some("0"));
    let spacing = style(&root, "FootnoteText")
        .find_path(&[&w("pPr"), &w("spacing")])
        .unwrap();
    assert_eq!(spacing.get(&w("line")), Some("200"));
    assert_eq!(spacing.get(&w("lineRule")), Some("atLeast"));
}

#[test]
fn explicit_startsection_formats_preserve_sizes_and_font_resets() {
    let source = r"\documentclass{article}
\renewcommand{\normalsize}{\@setfontsize\normalsize{10}{11}}
\renewcommand{\section}{\@startsection{section}{1}{0pt}{-1ex}{1ex}{\normalfont\fontsize{13}{15}\selectfont\bfseries}}
\renewcommand{\subsection}{\@startsection{subsection}{2}{0pt}{-1ex}{1ex}{\normalsize\mdseries\itshape}}
\renewcommand{\paragraph}{\@startsection{paragraph}{4}{0pt}{1ex}{-1em}{\normalsize\bf\upshape}}
\begin{document}\section{One}\subsection{Two}\paragraph{Four}Body.\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let root = fromstring(&styles(&converted.docx)).unwrap();
    for (id, size, bold, italic) in [
        ("Heading1", "26", "1", "0"),
        ("Heading2", "20", "0", "1"),
        ("Heading4", "20", "1", "0"),
    ] {
        assert_eq!(style_property(&root, id, "sz"), Some(size), "{id}");
        assert_eq!(style_property(&root, id, "b"), Some(bold), "{id}");
        assert_eq!(style_property(&root, id, "i"), Some(italic), "{id}");
    }
    let defaults = fromstring(&tex2word_backend::templates::load_styles_xml()).unwrap();
    assert_eq!(style(&root, "Heading3"), style(&defaults, "Heading3"));
    assert_eq!(
        style(&root, "FootnoteText"),
        style(&defaults, "FootnoteText")
    );
}

#[test]
fn dynamic_startsection_format_keeps_the_template_style() {
    let source = r"\documentclass{article}
\renewcommand{\normalsize}{\@setfontsize\normalsize{10}{11}}
\renewcommand{\section}{\@startsection{section}{1}{0pt}{-1ex}{1ex}{\ifcase\value{section}\normalsize\else\large\fi\bfseries}}
\begin{document}Body.\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let root = fromstring(&styles(&converted.docx)).unwrap();
    let defaults = fromstring(&tex2word_backend::templates::load_styles_xml()).unwrap();
    assert_eq!(style(&root, "Heading1"), style(&defaults, "Heading1"));
}

#[test]
fn absent_explicit_normal_size_keeps_existing_styles_bytes() {
    let source = r"\documentclass{article}\begin{document}Body.\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    assert_eq!(
        styles(&converted.docx),
        tex2word_backend::templates::load_styles_xml()
    );
}

#[test]
fn reference_doc_styles_win_over_source_typography() {
    let source = r"\documentclass{article}\begin{document}Body.\end{document}";
    let reference = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let path = std::env::temp_dir().join(format!(
        "t2w-typography-reference-{}.docx",
        std::process::id()
    ));
    std::fs::write(&path, &reference.docx).unwrap();
    let options = ConvertOptions {
        reference_doc: Some(path.to_string_lossy().into_owned()),
        ..ConvertOptions::default()
    };
    let styled = r"\documentclass{article}\usepackage{times}
\renewcommand{\normalsize}{\@setfontsize\normalsize{10}{11}}
\renewcommand{\footnotesize}{\@setfontsize\footnotesize{9}{10}}
\renewcommand{\section}{\@startsection{section}{1}{0pt}{-1ex}{1ex}{\normalsize\mdseries\itshape}}
\begin{document}Body.\end{document}";
    let converted = convert_source(styled, ".", &options).unwrap();
    let actual = fromstring(&styles(&converted.docx)).unwrap();
    let expected = fromstring(&styles(&reference.docx)).unwrap();
    for path in [
        vec![w("docDefaults"), w("rPrDefault"), w("rPr"), w("rFonts")],
        vec![w("docDefaults"), w("rPrDefault"), w("rPr"), w("sz")],
    ] {
        let path: Vec<_> = path.iter().map(String::as_str).collect();
        assert_eq!(actual.find_path(&path), expected.find_path(&path));
    }
    for id in ["Heading1", "FootnoteText"] {
        assert_eq!(style(&actual, id), style(&expected, id));
    }
    let _ = std::fs::remove_file(path);
}
