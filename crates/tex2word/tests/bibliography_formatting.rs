use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::{parse::fromstring, qn, zip::Archive, Element};

static NEXT_PROJECT: AtomicUsize = AtomicUsize::new(0);

struct Project(PathBuf);

impl Project {
    fn new(bbl: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "t2w-bibliography-formatting-{}-{}",
            std::process::id(),
            NEXT_PROJECT.fetch_add(1, Ordering::Relaxed),
        ));
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("main.bbl"), bbl).unwrap();
        Self(path)
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(element: &Element) -> String {
    element
        .iter(Some(&qn("w:t")))
        .iter()
        .filter_map(|node| node.text.as_deref())
        .collect()
}

fn paragraph_style(element: &Element) -> Option<&str> {
    element
        .find_path(&[&qn("w:pPr"), &qn("w:pStyle")])
        .and_then(|style| style.get(&qn("w:val")))
}

#[test]
fn authoritative_bbl_keeps_emphasis_and_the_source_bibliography_size() {
    let project = Project::new(
        r"\begin{thebibliography}{1}
\bibitem{manual}Donald~E. Knuth.
\newblock \emph{The {\TeX}book}.
\newblock Addison-Wesley, 1984.
\end{thebibliography}",
    );
    let source = r"\documentclass[10pt]{article}\begin{document}
Body \cite{manual}. {\small\bibliographystyle{plain}\bibliography{refs}} After.
\end{document}";
    let converted = convert_source(
        source,
        project.0.to_str().unwrap(),
        &ConvertOptions::default(),
    )
    .unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let root = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let paragraph = root
        .iter(Some(&qn("w:p")))
        .into_iter()
        .find(|paragraph| paragraph_style(paragraph) == Some("Bibliography"))
        .unwrap();
    assert!(
        text(paragraph).contains("Donald E. Knuth. The TEXbook. Addison-Wesley, 1984."),
        "{}",
        text(paragraph)
    );
    let runs = paragraph.findall(&qn("w:r"));
    for run in runs.iter().filter(|run| !text(run).is_empty()) {
        assert_eq!(
            run.find_path(&[&qn("w:rPr"), &qn("w:sz")])
                .and_then(|size| size.get(&qn("w:val"))),
            Some("18"),
            "{}",
            text(run)
        );
    }
    let italic = runs
        .iter()
        .filter(|run| run.find_path(&[&qn("w:rPr"), &qn("w:i")]).is_some())
        .map(|run| text(run))
        .collect::<String>();
    assert_eq!(italic, "The TEXbook");
    for paragraph in root.iter(Some(&qn("w:p"))) {
        if text(paragraph).contains("After.") || text(paragraph) == "References" {
            assert!(
                paragraph
                    .iter(Some(&qn("w:sz")))
                    .iter()
                    .all(|size| size.get(&qn("w:val")) != Some("18")),
                "bibliography size leaked"
            );
        }
    }
    assert!(tex2word_validate::validate_docx(&converted.docx)
        .unwrap()
        .is_empty());
    assert!(
        converted.report.warnings().is_empty(),
        "{:?}",
        converted.report.entries
    );

    // Exercise the actual DOCX reader, independently of the stored manifest.
    let recovered = tex2word_frontend::docx_reader::read_docx(&converted.docx, None).unwrap();
    let bibliography = recovered
        .blocks
        .iter()
        .find_map(|block| match block {
            tex2word_ir::Block::Bibliography(bibliography) => Some(bibliography),
            _ => None,
        })
        .unwrap();
    assert_eq!(bibliography.font_size_half_points, Some(18));
    assert_eq!(
        tex2word_bib::render::format_reference(&bibliography.entries[0]),
        "Donald E. Knuth. The TEXbook. Addison-Wesley, 1984."
    );
    let mut report = tex2word_ir::ConversionReport::default();
    let rebuilt = tex2word_backend::DocumentWriter::new(&mut report, Default::default())
        .build(&recovered)
        .unwrap();
    let rebuilt = fromstring(&rebuilt).unwrap();
    let bibliography = rebuilt
        .iter(Some(&qn("w:p")))
        .into_iter()
        .find(|paragraph| paragraph_style(paragraph) == Some("Bibliography"))
        .unwrap();
    let italic = bibliography
        .findall(&qn("w:r"))
        .iter()
        .filter(|run| run.find_path(&[&qn("w:rPr"), &qn("w:i")]).is_some())
        .map(|run| text(run))
        .collect::<String>();
    assert_eq!(italic, "The TEXbook");
    assert!(report.warnings().is_empty(), "{:?}", report.entries);
}

#[test]
fn inline_thebibliography_retains_size_and_emphasis_without_inventing_spaces() {
    let source = r"\documentclass[10pt]{article}\begin{document}
Body \cite{manual}. {\small\begin{thebibliography}{1}
\bibitem{manual}A \emph{native title}.
\end{thebibliography}} After.
\end{document}";
    let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let root = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let paragraph = root
        .iter(Some(&qn("w:p")))
        .into_iter()
        .find(|paragraph| paragraph_style(paragraph) == Some("Bibliography"))
        .unwrap();
    assert!(
        text(paragraph).ends_with("A native title."),
        "{}",
        text(paragraph)
    );
    let italic = paragraph
        .findall(&qn("w:r"))
        .iter()
        .filter(|run| run.find_path(&[&qn("w:rPr"), &qn("w:i")]).is_some())
        .map(|run| text(run))
        .collect::<String>();
    assert_eq!(italic, "native title");
    for run in paragraph
        .findall(&qn("w:r"))
        .iter()
        .filter(|run| !text(run).is_empty())
    {
        assert_eq!(
            run.find_path(&[&qn("w:rPr"), &qn("w:sz")])
                .and_then(|size| size.get(&qn("w:val"))),
            Some("18")
        );
    }
    assert!(
        converted.report.warnings().is_empty(),
        "{:?}",
        converted.report.entries
    );
}

#[test]
fn unsafe_bbl_formatting_keeps_authoritative_text_and_has_no_footnote_side_effect() {
    let bbl = r"\begin{thebibliography}{1}
\bibitem{manual}A \emph{title} with \footnote{extra detail}.
\end{thebibliography}";
    let project = Project::new(bbl);
    let source = r"\documentclass{article}\begin{document}
See \cite{manual}. \bibliography{refs}\end{document}";
    let converted =
        convert_source(source, project.0.to_str().unwrap(), &Default::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let root = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let paragraph = root
        .iter(Some(&qn("w:p")))
        .into_iter()
        .find(|paragraph| paragraph_style(paragraph) == Some("Bibliography"))
        .unwrap();
    let items = tex2word_bib::bbl::parse_bbl(bbl);
    let reference = tex2word_bib::render::format_reference(items.get("manual").unwrap());
    assert!(text(paragraph).ends_with(&reference), "{}", text(paragraph));
    assert!(root.iter(Some(&qn("w:footnoteReference"))).is_empty());
    assert!(paragraph.iter(Some(&qn("w:i"))).is_empty());
    assert!(converted.report.warnings().iter().any(|entry| entry
        .message
        .contains("native inline formatting could not be preserved safely")));
    assert!(
        !String::from_utf8(archive.read("word/document.xml").unwrap())
            .unwrap()
            .contains("_formatted_latex")
    );
}

#[test]
fn all_bibliography_print_commands_capture_the_local_size() {
    let project = Project::new(r"\bibitem{manual}A \emph{native title}.");
    for command in [
        r"\bibliography{refs}",
        r"\putbib[refs]",
        r"\addbibresource{refs.bib}\printbibliography",
    ] {
        let source = format!(
            r"\documentclass[10pt]{{article}}\begin{{document}}
See \cite{{manual}}. {{\small {command}}} After.\end{{document}}"
        );
        let converted =
            convert_source(&source, project.0.to_str().unwrap(), &Default::default()).unwrap();
        let archive = Archive::new(&converted.docx).unwrap();
        let root = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
        let paragraph = root
            .iter(Some(&qn("w:p")))
            .into_iter()
            .find(|paragraph| paragraph_style(paragraph) == Some("Bibliography"))
            .unwrap();
        assert!(
            paragraph
                .findall(&qn("w:r"))
                .iter()
                .filter(|run| !text(run).is_empty())
                .all(|run| run
                    .find_path(&[&qn("w:rPr"), &qn("w:sz")])
                    .and_then(|size| size.get(&qn("w:val")))
                    == Some("18")),
            "{command}"
        );
        assert!(
            converted.report.warnings().is_empty(),
            "{command}: {:?}",
            converted.report.entries
        );
    }
}
