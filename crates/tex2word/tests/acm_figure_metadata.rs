//! Exposed ACM teaser semantics must survive the actual DOCX writer.

use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::{parse::fromstring, xml::qn, zip::Archive};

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
