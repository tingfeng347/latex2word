use tex2word::{convert_source, ConvertOptions};
use tex2word_ooxml::parse::fromstring;
use tex2word_ooxml::xml::{qn, serialize, Element};
use tex2word_ooxml::zip::{self, Archive};

const SOURCE: &str = r"\documentclass{article}
\begin{document}
\tableofcontents
\section{Included}
\section*{Acknowledgements}
\end{document}";

fn style<'a>(styles: &'a Element, id: &str) -> &'a Element {
    styles
        .children
        .iter()
        .find(|s| s.is(&qn("w:style")) && s.get(&qn("w:styleId")) == Some(id))
        .unwrap_or_else(|| panic!("missing style {id}"))
}

#[test]
fn starred_heading_remains_a_heading_without_becoming_a_toc_source() {
    let result = convert_source(
        SOURCE,
        ".",
        &ConvertOptions {
            embed_manifest: false,
            ..ConvertOptions::default()
        },
    )
    .unwrap();
    let archive = Archive::new(&result.docx).unwrap();
    let document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let styles = fromstring(&archive.read("word/styles.xml").unwrap()).unwrap();
    let links = document.iter(Some(&qn("w:hyperlink")));
    assert_eq!(
        links.len(),
        1,
        "only the numbered heading belongs in the TOC"
    );
    assert!(links[0]
        .iter(Some(&qn("w:t")))
        .iter()
        .any(|t| t.text.as_deref() == Some("1 Included")));
    let paragraphs = document.iter(Some(&qn("w:p")));
    let starred = paragraphs
        .iter()
        .find(|p| {
            p.iter(Some(&qn("w:t")))
                .iter()
                .any(|t| t.text.as_deref() == Some("Acknowledgements"))
        })
        .unwrap();
    let id = starred
        .find_path(&[&qn("w:pPr"), &qn("w:pStyle")])
        .unwrap()
        .get(&qn("w:val"))
        .unwrap();
    assert_ne!(id, "Heading1");
    let unnumbered = style(&styles, id);
    assert_eq!(
        unnumbered.find(&qn("w:basedOn")).unwrap().get(&qn("w:val")),
        Some("Heading1")
    );
    assert_eq!(
        unnumbered
            .find_path(&[&qn("w:pPr"), &qn("w:outlineLvl")])
            .unwrap()
            .get(&qn("w:val")),
        Some("0"),
        "retain the navigation level"
    );
    let code = document
        .iter(Some(&qn("w:instrText")))
        .into_iter()
        .find_map(|e| e.text.as_deref().filter(|s| s.starts_with("TOC ")))
        .unwrap();
    assert!(
        code.contains("\\t \"heading 1,1,heading 2,2,heading 3,3,"),
        "{code}"
    );
    assert!(code.contains("标题 1,1,标题 2,2,标题 3,3\""), "{code}");
    assert!(!code.contains("\\o") && !code.contains("\\u"), "{code}");
    for level in 1..=3 {
        let toc = style(&styles, &format!("TOC{level}"));
        let tab = toc
            .find_path(&[&qn("w:pPr"), &qn("w:tabs"), &qn("w:tab")])
            .unwrap();
        assert_eq!(tab.get(&qn("w:val")), Some("right"));
        assert_eq!(tab.get(&qn("w:leader")), Some("dot"));
        assert_eq!(tab.get(&qn("w:pos")), Some("9360"));
    }
    let latex = tex2word::roundtrip::to_latex(&result.docx, true)
        .unwrap()
        .unwrap();
    assert!(latex.contains("\\section*{Acknowledgements}"), "{latex}");
}

#[test]
fn reference_document_heading_names_drive_the_native_toc_mapping() {
    let seed = convert_source(SOURCE, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&seed.docx).unwrap();
    let mut styles = fromstring(&archive.read("word/styles.xml").unwrap()).unwrap();
    for level in 1..=3 {
        let id = format!("Heading{level}");
        let heading = styles
            .children
            .iter_mut()
            .find(|s| s.get(&qn("w:styleId")) == Some(id.as_str()))
            .unwrap();
        heading
            .find_mut(&qn("w:name"))
            .unwrap()
            .set(&qn("w:val"), format!("Research heading {level}"));
    }
    let changed = serialize(&styles).unwrap();
    let parts = archive
        .names()
        .into_iter()
        .map(|name| {
            (
                name.to_string(),
                if name == "word/styles.xml" {
                    changed.clone()
                } else {
                    archive.read(name).unwrap()
                },
            )
        })
        .collect::<Vec<_>>();
    let dir = std::env::temp_dir().join(format!("t2w-toc-reference-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let reference = dir.join("reference.docx");
    std::fs::write(&reference, zip::write(&parts)).unwrap();
    let result = convert_source(
        SOURCE,
        ".",
        &ConvertOptions {
            reference_doc: Some(reference.to_str().unwrap().into()),
            ..ConvertOptions::default()
        },
    )
    .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let archive = Archive::new(&result.docx).unwrap();
    let document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let code = document
        .iter(Some(&qn("w:instrText")))
        .into_iter()
        .find_map(|e| e.text.as_deref().filter(|s| s.starts_with("TOC ")))
        .unwrap();
    assert_eq!(
        code,
        "TOC \\t \"Research heading 1,1,Research heading 2,2,Research heading 3,3\" \\h \\z"
    );
    assert_eq!(document.iter(Some(&qn("w:hyperlink"))).len(), 1);
}

#[test]
fn adding_a_toc_preserves_existing_heading_and_reference_fields() {
    let source = r"\documentclass{article}\begin{document}
Before: \ref{sec:one} and \ref{sec:two}.
\section{One}\label{sec:one}
\subsection{Two}\label{sec:two}
After: \ref{sec:one} and \ref{sec:two}.
\end{document}";
    let with_toc = source.replace("Before:", "\\tableofcontents Before:");
    let read = |input: &str| {
        let result = convert_source(input, ".", &ConvertOptions::default()).unwrap();
        let archive = Archive::new(&result.docx).unwrap();
        fromstring(&archive.read("word/document.xml").unwrap()).unwrap()
    };
    let relevant = |document: &Element| {
        let toc_targets: std::collections::HashSet<_> = document
            .iter(Some(&qn("w:hyperlink")))
            .into_iter()
            .filter_map(|link| link.get(&qn("w:anchor")))
            .collect();
        let toc_ids: std::collections::HashSet<_> = document
            .iter(Some(&qn("w:bookmarkStart")))
            .into_iter()
            .filter(|bookmark| {
                bookmark
                    .get(&qn("w:name"))
                    .is_some_and(|name| toc_targets.contains(name))
            })
            .filter_map(|bookmark| bookmark.get(&qn("w:id")))
            .collect();
        document
            .iter(Some(&qn("w:p")))
            .into_iter()
            .filter(|p| {
                p.find_path(&[&qn("w:pPr"), &qn("w:pStyle")])
                    .and_then(|s| s.get(&qn("w:val")))
                    .is_some_and(|s| s.starts_with("Heading"))
                    || p.iter(Some(&qn("w:instrText")))
                        .iter()
                        .any(|e| e.text.as_deref().is_some_and(|s| s.starts_with("REF ")))
            })
            .map(|p| {
                let mut p = p.clone();
                // Compare the existing source content after removing only
                // newly added, independently owned TOC bookmark wrappers.
                p.children.retain(|child| {
                    !(child.is(&qn("w:bookmarkStart")) || child.is(&qn("w:bookmarkEnd")))
                        || !child
                            .get(&qn("w:id"))
                            .is_some_and(|id| toc_ids.contains(id))
                });
                serialize(&p).unwrap()
            })
            .collect::<Vec<_>>()
    };
    let baseline = relevant(&read(source));
    assert_eq!(baseline.len(), 4);
    assert_eq!(baseline, relevant(&read(&with_toc)));
}

#[test]
fn toc_bookmark_replacement_never_owns_source_reference_targets() {
    use std::collections::HashSet;

    let source = r"\documentclass{article}\begin{document}
Before: \ref{sec:first} and \ref{sec:second}.
\tableofcontents
\section{First}\label{sec:first}
\subsection{Second}\label{sec:second}
After: \ref{sec:first}.\footnote{Also see \ref{sec:second}.}
\end{document}";
    let result = convert_source(source, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&result.docx).unwrap();
    let mut document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let mut source_targets = HashSet::new();
    for part in ["word/document.xml", "word/footnotes.xml"] {
        let root = fromstring(&archive.read(part).unwrap()).unwrap();
        for code in root.iter(Some(&qn("w:instrText"))) {
            let mut tokens = code.text.as_deref().unwrap_or("").split_whitespace();
            if tokens.next() == Some("REF") {
                source_targets.insert(tokens.next().unwrap().to_string());
            }
        }
    }
    assert_eq!(
        source_targets,
        HashSet::from(["sec_first".to_string(), "sec_second".to_string()])
    );
    let toc_targets: HashSet<String> = document
        .iter(Some(&qn("w:hyperlink")))
        .into_iter()
        .map(|link| link.get(&qn("w:anchor")).unwrap().to_string())
        .collect();
    assert_eq!(toc_targets.len(), 2);
    assert!(toc_targets.is_disjoint(&source_targets),
        "a native TOC update can reclaim its old targets; source REF bookmarks must have separate ownership");

    // Replacing a native TOC retires its old link/page-reference targets.
    // Exercise that boundary without relying on a particular application's
    // newly allocated _Toc names or page-number caches.
    let retired_ids: HashSet<String> = document
        .iter(Some(&qn("w:bookmarkStart")))
        .into_iter()
        .filter(|b| {
            b.get(&qn("w:name"))
                .is_some_and(|name| toc_targets.contains(name))
        })
        .map(|b| b.get(&qn("w:id")).unwrap().to_string())
        .collect();
    fn retire_toc_bookmarks(node: &mut Element, ids: &HashSet<String>) {
        node.children.retain(|child| {
            !(child.is(&qn("w:bookmarkStart")) || child.is(&qn("w:bookmarkEnd")))
                || !child.get(&qn("w:id")).is_some_and(|id| ids.contains(id))
        });
        for child in &mut node.children {
            retire_toc_bookmarks(child, ids);
        }
    }
    retire_toc_bookmarks(&mut document, &retired_ids);
    let remaining: HashSet<String> = document
        .iter(Some(&qn("w:bookmarkStart")))
        .into_iter()
        .filter_map(|bookmark| bookmark.get(&qn("w:name")).map(str::to_owned))
        .collect();
    assert!(
        source_targets.is_subset(&remaining),
        "source REF targets must survive TOC replacement"
    );
}

fn foreign_document_with_toc() -> Vec<u8> {
    let result = convert_source(
        r"\documentclass{article}\begin{document}
Before: \ref{sec:first}.
\tableofcontents
\section{First}\label{sec:first}
\section{Unlabelled}
After: \ref{sec:first}.
\end{document}",
        ".",
        &ConvertOptions::default(),
    )
    .unwrap();
    let archive = Archive::new(&result.docx).unwrap();
    assert!(archive.names().contains(&"word/tex2word/manifest.json"));
    let parts: Vec<_> = archive
        .names()
        .into_iter()
        .filter(|name| *name != "word/tex2word/manifest.json")
        .map(|name| (name.to_string(), archive.read(name).unwrap()))
        .collect();
    zip::write(&parts)
}

#[test]
fn foreign_reader_preserves_source_labels_and_ignores_managed_toc_aliases() {
    let docx = foreign_document_with_toc();
    let document = tex2word_frontend::docx_reader::read_docx(&docx, None).unwrap();
    let labels: Vec<_> = document
        .blocks
        .iter()
        .filter_map(|block| match block {
            tex2word_ir::Block::Heading(heading) => Some(heading.label.as_deref()),
            _ => None,
        })
        .collect();
    assert_eq!(labels, vec![Some("sec:first"), None]);
}

#[test]
fn foreign_latex_preserves_source_labels_and_references() {
    let latex = tex2word::roundtrip::to_latex(&foreign_document_with_toc(), true)
        .unwrap()
        .unwrap();
    assert!(
        latex.contains("\\section{First}\\label{sec:first}"),
        "{latex}"
    );
    assert!(latex.contains("\\section{Unlabelled}"), "{latex}");
    assert_eq!(latex.matches("\\ref{sec:first}").count(), 2, "{latex}");
    assert!(!latex.contains("\\label{_TocTex2Word"), "{latex}");
    assert_eq!(latex.matches("\\label{").count(), 1, "{latex}");
}

#[test]
fn localized_toc_aliases_do_not_change_foreign_reader_or_latex_semantics() {
    use tex2word_ir::ToJson;

    let bilingual = foreign_document_with_toc();
    let archive = Archive::new(&bilingual).unwrap();
    let document = String::from_utf8(archive.read("word/document.xml").unwrap()).unwrap();
    let english = document.replace(",标题 1,1,标题 2,2,标题 3,3", "");
    assert_ne!(document, english, "exercise the actual emitted aliases");
    let parts: Vec<_> = archive
        .names()
        .into_iter()
        .map(|name| {
            (
                name.to_string(),
                if name == "word/document.xml" {
                    english.as_bytes().to_vec()
                } else {
                    archive.read(name).unwrap()
                },
            )
        })
        .collect();
    let english = zip::write(&parts);
    let read = |docx: &[u8]| {
        tex2word_frontend::docx_reader::read_docx(docx, None)
            .unwrap()
            .to_json()
    };
    assert_eq!(read(&bilingual), read(&english));
    assert_eq!(
        tex2word::roundtrip::to_latex(&bilingual, true).unwrap(),
        tex2word::roundtrip::to_latex(&english, true).unwrap()
    );
}
