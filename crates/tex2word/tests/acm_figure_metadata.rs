//! Exposed ACM teaser semantics must survive the actual DOCX writer.

use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::{parse::fromstring, xml::qn, zip::Archive};

#[test]
fn sigconf_keeps_string_operands_and_plain_verbatim_editable() {
    let source = r"\documentclass[sigconf]{acmart}
\newcommand{\testmacro}{Expanded}
\begin{document}
\texttt{\string\testmacro, \string\%}. \testmacro.
\begin{verbatim}
\string\testmacro
\end{verbatim}
\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let document_xml = archive.read("word/document.xml").unwrap();
    let document = fromstring(&document_xml).unwrap();
    let visible: String = document
        .iter(Some(&qn("w:t")))
        .into_iter()
        .filter_map(|node| node.text.as_deref())
        .collect();
    assert!(visible.contains(r"\testmacro, \%"), "{visible}");
    assert!(visible.contains("Expanded"), "{visible}");
    assert_eq!(visible.matches(r"\string").count(), 1, "{visible}");
    assert!(document
        .iter(Some(&qn("w:pStyle")))
        .iter()
        .any(|node| node.get(&qn("w:val")) == Some("PlainVerbatim")));
    let xml = archive.read("word/styles.xml").unwrap();
    assert!(String::from_utf8_lossy(&xml).contains(r#"w:ascii="Times New Roman""#));
    let styles = fromstring(&xml).unwrap();
    let plain = styles
        .iter(Some(&qn("w:style")))
        .into_iter()
        .find(|node| node.get(&qn("w:styleId")) == Some("PlainVerbatim"))
        .unwrap();
    assert!(plain.iter(Some(&qn("w:shd"))).is_empty());
    assert!(!plain.iter(Some(&qn("w:noProof"))).is_empty());
}

#[test]
fn teaser_caption_is_visible_prose_and_description_is_native_image_metadata() {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v2/projects/acmart-sigconf");
    let source = r"\documentclass{acmart}\begin{document}
\begin{teaserfigure}
\includegraphics[width=\textwidth]{sample-franklin.png}
\caption{A roadster with $x^2$ wheels.}
\Description{A woman and a girl in an open car.}
\label{fig:teaser}\end{teaserfigure}
See Figure \ref{fig:teaser}.\end{document}";
    let converted =
        convert_source(source, base.to_str().unwrap(), &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let visible: String = document
        .iter(Some(&qn("w:t")))
        .into_iter()
        .filter_map(|node| node.text.as_deref())
        .collect();
    assert!(visible.contains("A roadster with"), "{visible}");
    assert!(!visible.contains(r"\caption"), "{visible}");
    assert!(!visible.contains(r"\Description"), "{visible}");
    assert!(
        !visible.contains("A woman and a girl"),
        "description belongs in metadata: {visible}"
    );
    assert!(
        !document.iter(Some(&qn("m:oMath"))).is_empty(),
        "caption formula remains editable OMML"
    );
    assert!(document
        .iter(Some(&qn("w:bookmarkStart")))
        .into_iter()
        .any(|node| node.get(&qn("w:name")) == Some("fig_teaser")));
    assert!(
        document
            .iter(Some(&qn("wp:docPr")))
            .into_iter()
            .any(|node| node.get("descr") == Some("A woman and a girl in an open car.")),
        "native drawing alt text must preserve Description content"
    );
}

#[test]
fn sigconf_groups_authors_and_places_teaser_before_column_abstract() {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v2/projects/acmart-sigconf");
    let source = r"\documentclass[sigconf]{acmart}
\author{Ada Leader}\email{ada@example.test}
\begin{document}
\title{An example}
\author{Ben Partner}\authornote{Shared contribution.}\email{ben@example.test}
\affiliation{\institution{Shared Lab}\city{Boston}\country{USA}}
\author{Cleo Author}\affiliation{\institution{Other Lab}\city{Paris}\country{France}}
\begin{abstract}Abstract text here.\end{abstract}
\begin{teaserfigure}\includegraphics[width=\textwidth]{sample-franklin.png}
\caption{Full width teaser.}\end{teaserfigure}
\maketitle\section{Introduction}Body text.\end{document}";
    let converted =
        convert_source(source, base.to_str().unwrap(), &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let body = document.find(&qn("w:body")).unwrap();
    let text = |element: &tex2word_ooxml::xml::Element| -> String {
        element
            .iter(Some(&qn("w:t")))
            .into_iter()
            .filter_map(|node| node.text.as_deref())
            .collect()
    };
    let table = body.find(&qn("w:tbl")).expect("editable author groups");
    let cells = table.iter(Some(&qn("w:tc")));
    assert_eq!(cells.len(), 2);
    let group = text(cells[0]);
    assert!(
        group.contains("Ada Leader")
            && group.contains("Ben Partner")
            && group.contains("Shared Lab")
    );
    assert!(text(cells[1]).contains("Other Lab"));
    let rendered = text(body);
    assert!(
        rendered.find("Full width teaser").unwrap() < rendered.find("Abstract text here").unwrap()
    );
    assert_eq!(rendered.matches("ada@example.test").count(), 1);
    assert!(
        rendered.find("Abstract text here.").unwrap()
            < rendered.find("Shared contribution.").unwrap()
    );
    assert!(document.iter(Some(&qn("w:footnoteReference"))).is_empty());
    let sections = document.iter(Some(&qn("w:sectPr")));
    assert_eq!(sections.len(), 2);
    assert_eq!(
        sections[1].find(&qn("w:cols")).unwrap().get(&qn("w:num")),
        Some("2")
    );
}
