//! Class covers must remain current editable content, without a source cache.
use std::path::PathBuf;
use tex2word_backend::{DocumentWriter, DocxPackage, WriterOptions};
use tex2word_frontend::{docx_reader::read_docx, parser::parse_document};
use tex2word_ir::{Block, ClassPage, ConversionReport, Document};
use tex2word_ooxml::{
    parse::fromstring,
    xml::{qn, serialize, Element},
};

fn original() -> Document {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/holdout-v5/projects/thuthesis-example");
    parse_document(
        r"\documentclass[degree=master]{thuthesis}
\thusetup{output=electronic,title={NativeTitle},title*={EnglishTitle},
degree-category={CustomDegree},degree-category*={CustomDegreeEN},
department={CustomDepartment},discipline={CustomDiscipline},discipline*={DisciplineEN},
author={NativeAuthor},author*={EnglishAuthor},supervisor={NativeSupervisor},
supervisor*={EnglishSupervisor},date={2041-02-03},include-spine=false}
\begin{document}Before.\maketitle After.\end{document}",
        directory.to_str().unwrap(),
        None,
    )
    .unwrap()
    .0
}

fn covers(document: &Document) -> Vec<&ClassPage> {
    document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::ClassPage(page) if page.cover_roles().is_some() => Some(page),
            _ => None,
        })
        .collect()
}

fn native(document: &Document) -> Vec<u8> {
    DocumentWriter::new(&mut ConversionReport::default(), WriterOptions::default())
        .build(document)
        .unwrap()
}

fn package(xml: Vec<u8>, original: Option<&Document>) -> Vec<u8> {
    DocxPackage {
        document_xml: xml,
        styles_xml: tex2word_backend::templates::load_styles_xml(),
        manifest: original.map(tex2word::roundtrip::build_manifest),
        ..Default::default()
    }
    .to_bytes()
}

fn tag(node: &Element) -> Option<&str> {
    node.find(&qn("w:sdtPr"))?
        .find(&qn("w:tag"))?
        .get(&qn("w:val"))
}

fn first_cover(tree: &mut Element) -> &mut Element {
    tree.find_mut(&qn("w:body"))
        .unwrap()
        .children
        .iter_mut()
        .find(|node| {
            tag(node).is_some_and(|tag| tag.ends_with("thuthesis-graduate-cover-zh-academic-v1"))
        })
        .unwrap()
        .find_mut(&qn("w:sdtContent"))
        .unwrap()
}

#[test]
fn covers_are_native_owned_pages_and_roundtrip_without_a_manifest() {
    let original = original();
    assert_eq!(covers(&original).len(), 2);
    let xml = native(&original);
    for manifest in [None, Some(&original)] {
        let bytes = package(xml.clone(), manifest);
        let recovered = read_docx(&bytes, None).unwrap();
        assert_eq!(covers(&recovered).len(), 2);
        for (before, after) in covers(&original).into_iter().zip(covers(&recovered)) {
            assert_eq!(
                after, before,
                "native ownership must include empty optional slots"
            );
        }
        let latex = tex2word::roundtrip::to_latex(&bytes, true)
            .unwrap()
            .unwrap();
        for value in [
            "Before.",
            "NativeTitle",
            "EnglishTitle",
            "NativeAuthor",
            "EnglishSupervisor",
            "After.",
        ] {
            assert!(latex.contains(value), "missing {value}: {latex}");
        }
        assert!(!latex.contains(r"\maketitle"));
    }
}

#[test]
fn edited_and_cleared_native_cover_text_never_revives_from_the_manifest() {
    let original = original();
    let xml = String::from_utf8(native(&original)).unwrap();
    for manifest in [None, Some(&original)] {
        let edited = xml
            .replace("NativeTitle", "EditedTitle")
            .replace("NativeAuthor", "")
            .replace("EnglishSupervisor", "EditedSupervisor");
        let bytes = package(edited.into_bytes(), manifest);
        let current = read_docx(&bytes, None).unwrap();
        let regenerated = String::from_utf8(native(&current)).unwrap();
        let latex = tex2word::roundtrip::to_latex(&bytes, true)
            .unwrap()
            .unwrap();
        for output in [&regenerated, &latex] {
            assert!(output.contains("EditedTitle") && output.contains("EditedSupervisor"));
            assert!(!output.contains("NativeTitle") && !output.contains("NativeAuthor"));
        }
        assert_eq!(covers(&current)[0].blocks.len(), 8);
    }
}

#[test]
fn deleting_a_native_cover_run_size_cannot_restore_the_old_profile_size() {
    let original = original();
    let mut tree = fromstring(&native(&original)).unwrap();
    let content = first_cover(&mut tree);
    let title = content.children[0]
        .find_mut(&qn("w:sdtContent"))
        .unwrap()
        .find_mut(&qn("w:p"))
        .unwrap();
    let run = title.find_mut(&qn("w:r")).unwrap();
    let properties = run.find_mut(&qn("w:rPr")).unwrap();
    let before = properties.children.len();
    properties
        .children
        .retain(|child| !child.is(&qn("w:sz")) && !child.is(&qn("w:szCs")));
    assert!(properties.children.len() < before);
    for manifest in [None, Some(&original)] {
        let bytes = package(serialize(&tree).unwrap(), manifest);
        assert!(
            read_docx(&bytes, None).is_err(),
            "inherited Normal sizing cannot be silently replaced by the cover profile"
        );
        if manifest.is_some() {
            assert!(tex2word::roundtrip::to_latex(&bytes, true).is_err());
        }
    }
}

#[test]
fn generated_symbol_font_on_cover_text_is_readable_but_foreign_font_edits_are_rejected() {
    let mut original = original();
    let page = original
        .blocks
        .iter_mut()
        .find_map(|block| match block {
            Block::ClassPage(page) if page.cover_roles().is_some() => Some(page),
            _ => None,
        })
        .unwrap();
    page.title = vec![tex2word_ir::Inline::text("Native★Title")];
    let xml = native(&original);
    assert!(String::from_utf8_lossy(&xml).contains("Segoe UI Symbol"));
    for manifest in [None, Some(&original)] {
        let bytes = package(xml.clone(), manifest);
        let recovered = read_docx(&bytes, None).unwrap();
        let title: String = covers(&recovered)[0]
            .title
            .iter()
            .map(|inline| match inline {
                tex2word_ir::Inline::Text(text) => text.value.as_str(),
                other => panic!("unexpected symbol styling: {other:?}"),
            })
            .collect();
        assert_eq!(title, "Native★Title");
        assert!(tex2word::roundtrip::to_latex(&bytes, true)
            .unwrap()
            .unwrap()
            .contains("Native★Title"));
        let edited = String::from_utf8(xml.clone())
            .unwrap()
            .replace("Segoe UI Symbol", "Arial");
        assert!(read_docx(&package(edited.into_bytes(), manifest), None).is_err());
    }
}

#[test]
fn missing_reordered_duplicate_or_invalid_cover_controls_fail_without_cache_recovery() {
    let original = original();
    let xml = native(&original);
    for invalid in [
        "missing",
        "reordered",
        "duplicate",
        "spacing",
        "indent",
        "unknown",
    ] {
        let mut tree = fromstring(&xml).unwrap();
        if invalid == "unknown" {
            let text = String::from_utf8(serialize(&tree).unwrap())
                .unwrap()
                .replace(
                    "thuthesis-graduate-cover-zh-academic-v1",
                    "unknown-cover-profile",
                );
            tree = fromstring(text.as_bytes()).unwrap();
        } else {
            let content = first_cover(&mut tree);
            match invalid {
                "missing" => {
                    content.children.remove(2);
                }
                "reordered" => content.children.swap(2, 3),
                "duplicate" => content.children.push(content.children[2].clone()),
                "spacing" | "indent" => {
                    let paragraph = content.children[0]
                        .find_mut(&qn("w:sdtContent"))
                        .unwrap()
                        .find_mut(&qn("w:p"))
                        .unwrap();
                    let properties = paragraph.find_mut(&qn("w:pPr")).unwrap();
                    if invalid == "spacing" {
                        properties
                            .find_mut(&qn("w:spacing"))
                            .unwrap()
                            .set(&qn("w:before"), "1");
                    } else {
                        properties
                            .find_mut(&qn("w:ind"))
                            .unwrap()
                            .set(&qn("w:firstLine"), "1");
                    }
                }
                _ => unreachable!(),
            }
        }
        for manifest in [None, Some(&original)] {
            let bytes = package(serialize(&tree).unwrap(), manifest);
            assert!(read_docx(&bytes, None).is_err(), "{invalid}");
            let result = tex2word::roundtrip::to_latex(&bytes, true);
            if manifest.is_some() {
                assert!(result.is_err(), "{invalid}: old source recovered");
            } else {
                assert!(
                    result.unwrap().is_none(),
                    "{invalid}: unreadable foreign content was exported"
                );
            }
        }
    }
}

#[test]
fn deleting_the_complete_cover_does_not_restore_it_from_a_manifest() {
    let original = original();
    let mut tree = fromstring(&native(&original)).unwrap();
    let body = tree.find_mut(&qn("w:body")).unwrap();
    // Remove its owned trailing break together with the page itself.
    let first = body
        .children
        .iter()
        .position(|node| {
            tag(node).is_some_and(|tag| tag.ends_with("thuthesis-graduate-cover-zh-academic-v1"))
        })
        .unwrap();
    body.children.remove(first);
    if body
        .children
        .get(first)
        .and_then(tag)
        .is_some_and(|tag| tag.contains("class-page-after"))
    {
        let marker = body.children.remove(first);
        let content = marker.find(&qn("w:sdtContent")).unwrap();
        // This marker owns a break on the following real content. Deleting
        // the cover must not delete that following page's editable content.
        for child in content.children.iter().cloned().rev() {
            body.children.insert(first, child);
        }
    }
    let bytes = package(serialize(&tree).unwrap(), Some(&original));
    let current = read_docx(&bytes, None).unwrap();
    assert_eq!(covers(&current).len(), 1);
    let blocks = tex2word::roundtrip::reconcile_blocks(&original.blocks, &current.blocks);
    let latex = tex2word_latex::write_latex(&Document { blocks, ..current }).unwrap();
    assert!(!latex.contains("NativeTitle"));
    assert!(latex.contains("EnglishTitle") && latex.contains("After."));
    assert!(
        tex2word::roundtrip::to_latex(&bytes, true).is_err(),
        "the established ownership policy must explicitly reject a changed page list"
    );
}

#[test]
fn structurally_incomplete_cover_ir_cannot_be_rendered_as_a_different_field() {
    let mut original = original();
    let page = original
        .blocks
        .iter_mut()
        .find_map(|block| match block {
            Block::ClassPage(page) if page.cover_roles().is_some() => Some(page),
            _ => None,
        })
        .unwrap();
    page.blocks.remove(2);
    assert!(
        DocumentWriter::new(&mut ConversionReport::default(), WriterOptions::default())
            .build(&original)
            .is_err()
    );
    assert!(tex2word_latex::write_latex(&original).is_err());
}

#[test]
#[ignore = "requires TEX2WORD_TEST_XELATEX and installed xeCJK/Fandol fonts"]
fn edited_native_covers_compile_in_the_actual_tex_engine() {
    let engine = std::env::var("TEX2WORD_TEST_XELATEX").expect("set TEX2WORD_TEST_XELATEX");
    let original = original();
    let xml = String::from_utf8(native(&original))
        .unwrap()
        .replace("NativeTitle", "EditedTitle")
        .replace("EnglishAuthor", "EditedEnglishAuthor");
    for (index, manifest) in [None, Some(&original)].into_iter().enumerate() {
        let bytes = package(xml.as_bytes().to_vec(), manifest);
        let mut current = read_docx(&bytes, None).unwrap();
        if manifest.is_some() {
            current.blocks =
                tex2word::roundtrip::reconcile_blocks(&original.blocks, &current.blocks);
        }
        current.meta.cjk_main_font = Some("FandolSong-Regular.otf".into());
        let latex = tex2word_latex::write_latex(&current).unwrap();
        assert!(latex.contains("EditedTitle") && latex.contains("EditedEnglishAuthor"));
        assert!(!latex.contains("NativeTitle") && !latex.contains(r"\maketitle"));
        let directory = std::env::temp_dir().join(format!(
            "tex2word-cover-compile-{}-{index}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("main.tex"), &latex).unwrap();
        let result = std::process::Command::new(&engine)
            .args([
                "-interaction=nonstopmode",
                "-halt-on-error",
                "-no-shell-escape",
                "main.tex",
            ])
            .current_dir(&directory)
            .output()
            .unwrap();
        println!(
            "COVER TEX manifest={} directory={}\n{}\n{}",
            manifest.is_some(),
            directory.display(),
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(result.status.success(), "{directory:?}");
        assert!(directory.join("main.pdf").metadata().unwrap().len() > 1000);
    }
}
