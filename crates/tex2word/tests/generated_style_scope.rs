//! Generated styles belong to the native structures that actually use them.
use tex2word::{convert_source, ConvertOptions};
use tex2word_backend::{DocumentWriter, DocxPackage, WriterOptions};
use tex2word_ir::{AbstractSection, Block, ConversionReport, Document, Inline, Paragraph};
use tex2word_ooxml::{
    parse::fromstring,
    qn,
    xml::{el, serialize, sub, Element},
    zip::{self, Archive},
};

const BODY: &str = r"\documentclass{article}\begin{document}Body.\end{document}";
const CAPTION: &str = r"\documentclass{article}\begin{document}
\begin{table}\begin{tabular}{l}Cell.\end{tabular}
\caption{Plain \emph{emphasized}.}\end{table}\end{document}";

fn part(docx: &[u8], name: &str) -> Vec<u8> {
    Archive::new(docx).unwrap().read(name).unwrap()
}

fn style<'a>(root: &'a Element, id: &str) -> &'a Element {
    root.children
        .iter()
        .find(|node| node.get(&qn("w:styleId")) == Some(id))
        .unwrap()
}

fn italic(node: &Element) -> bool {
    node.find(&qn("w:i"))
        .is_some_and(|value| !matches!(value.get(&qn("w:val")), Some("0" | "false" | "off")))
}

#[test]
fn unused_native_styles_do_not_change_the_bundled_template_or_output() {
    let bundled = tex2word_backend::templates::load_styles_xml();
    let styles = fromstring(&bundled).unwrap();
    assert!(
        !styles
            .children
            .iter()
            .any(|node| { node.get(&qn("w:styleId")) == Some("ArticleAbstractHeading") }),
        "an unused generated Abstract style must not live in the shared template"
    );
    assert!(italic(style(&styles, "Caption").find(&qn("w:rPr")).unwrap()),
        "keep the shared template's existing Caption definition; source defaults are scoped to actual captions");
    for source in [
        BODY,
        r"\documentclass{article}\begin{document}Caption ArticleAbstractHeading TOC examples.\end{document}",
    ] {
        let converted = convert_source(source, ".", &ConvertOptions::default()).unwrap();
        assert_eq!(
            part(&converted.docx, "word/styles.xml"),
            bundled,
            "ordinary text, including style names, must retain the untouched bundled styles bytes"
        );
    }
}

#[test]
fn actual_generated_captions_are_upright_and_keep_explicit_emphasis() {
    let converted = convert_source(CAPTION, ".", &ConvertOptions::default()).unwrap();
    let styles = fromstring(&part(&converted.docx, "word/styles.xml")).unwrap();
    assert!(
        !italic(style(&styles, "Caption").find(&qn("w:rPr")).unwrap()),
        "ordinary source captions use upright native Caption styling"
    );
    let document = fromstring(&part(&converted.docx, "word/document.xml")).unwrap();
    let caption = document
        .iter(Some(&qn("w:p")))
        .into_iter()
        .find(|paragraph| {
            paragraph
                .find_path(&[&qn("w:pPr"), &qn("w:pStyle")])
                .and_then(|node| node.get(&qn("w:val")))
                == Some("Caption")
        })
        .unwrap();
    assert!(
        caption.iter(Some(&qn("w:r"))).iter().any(|run| {
            run.iter(Some(&qn("w:t")))
                .iter()
                .any(|text| text.text.as_deref() == Some("emphasized"))
                && run.find(&qn("w:rPr")).is_some_and(italic)
        }),
        "caption emphasis must remain an editable italic run"
    );
}

#[test]
fn actual_caption_preserves_the_reference_documents_complete_style_definition() {
    let reference = convert_source(BODY, ".", &ConvertOptions::default()).unwrap();
    let mut styles = fromstring(&part(&reference.docx, "word/styles.xml")).unwrap();
    let caption = styles
        .children
        .iter_mut()
        .find(|node| node.get(&qn("w:styleId")) == Some("Caption"))
        .unwrap();
    caption.set(&qn("w:customStyle"), "1");
    let properties = caption.find_mut(&qn("w:rPr")).unwrap();
    properties
        .children
        .retain(|node| !node.is(&qn("w:i")) && !node.is(&qn("w:color")));
    let mut italic = Element::new(&qn("w:i"));
    italic.set(&qn("w:val"), "1");
    properties.append(italic);
    let mut color = Element::new(&qn("w:color"));
    color.set(&qn("w:val"), "6D246B");
    properties.append(color);
    let styles_xml = serialize(&styles).unwrap();
    // Compare the serialized reference definition, rather than the XML
    // builder's transient namespace-serialization bookkeeping.
    let expected = style(&fromstring(&styles_xml).unwrap(), "Caption").clone();
    let archive = Archive::new(&reference.docx).unwrap();
    let parts: Vec<_> = archive
        .names()
        .into_iter()
        .map(|name| {
            let value = if name == "word/styles.xml" {
                styles_xml.clone()
            } else {
                archive.read(name).unwrap()
            };
            (name.to_string(), value)
        })
        .collect();
    let directory =
        std::env::temp_dir().join(format!("t2w-reference-caption-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("reference.docx");
    std::fs::write(&path, zip::write(&parts)).unwrap();
    let converted = convert_source(
        CAPTION,
        ".",
        &ConvertOptions {
            reference_doc: Some(path.to_str().unwrap().into()),
            ..Default::default()
        },
    )
    .unwrap();
    let actual = fromstring(&part(&converted.docx, "word/styles.xml")).unwrap();
    assert_eq!(
        style(&actual, "Caption"),
        &expected,
        "the reference owns all Caption properties, including explicit italic and color"
    );
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn native_article_abstract_adds_its_heading_style_without_a_manifest_or_pipeline() {
    let document = Document {
        blocks: vec![Block::AbstractSection(AbstractSection {
            source_environment: "abstract".into(),
            title: Some(vec![Inline::text("Abstract")]),
            blocks: vec![Block::Paragraph(Paragraph {
                inlines: vec![Inline::text("Native body.")],
                ..Default::default()
            })],
            ..Default::default()
        })],
        ..Default::default()
    };
    let mut report = ConversionReport::default();
    let mut writer = DocumentWriter::new(&mut report, WriterOptions::default());
    let xml = writer.build(&document).unwrap();
    let package = DocxPackage {
        document_xml: xml,
        styles_xml: tex2word_backend::templates::load_styles_xml(),
        numbering_xml: writer.numbering_xml(),
        ..Default::default()
    };
    let docx = package.to_bytes();
    let styles = fromstring(&part(&docx, "word/styles.xml")).unwrap();
    let heading = style(&styles, "ArticleAbstractHeading");
    assert_eq!(
        heading
            .find(&qn("w:basedOn"))
            .and_then(|node| node.get(&qn("w:val"))),
        Some("Heading1")
    );
    assert_eq!(
        heading
            .find_path(&[&qn("w:pPr"), &qn("w:outlineLvl")])
            .and_then(|node| node.get(&qn("w:val"))),
        Some("9")
    );
    assert!(
        heading.find(&qn("w:rPr")).is_none(),
        "inherit the actual Heading1 typography"
    );
    assert!(
        heading
            .find_path(&[&qn("w:pPr"), &qn("w:spacing")])
            .is_none(),
        "inherit Heading1 spacing"
    );
    let recovered = tex2word_frontend::docx_reader::read_docx(&docx, None).unwrap();
    assert!(matches!(
        recovered.blocks.first(),
        Some(Block::AbstractSection(_))
    ));
}

#[test]
fn article_abstract_cancels_numbering_inherited_from_reference_heading1() {
    let reference = convert_source(BODY, ".", &ConvertOptions::default()).unwrap();
    let mut styles = fromstring(&part(&reference.docx, "word/styles.xml")).unwrap();
    let heading = styles
        .children
        .iter_mut()
        .find(|node| node.get(&qn("w:styleId")) == Some("Heading1"))
        .unwrap();
    let properties = heading.find_mut(&qn("w:pPr")).unwrap();
    let mut numbering = el("w:numPr", &[]);
    sub(&mut numbering, "w:ilvl", &[("w:val", "0")]);
    sub(&mut numbering, "w:numId", &[("w:val", "3")]);
    let index = properties
        .children
        .iter()
        .position(|node| node.is(&qn("w:spacing")))
        .unwrap();
    properties.insert(index, numbering);
    let styles_xml = serialize(&styles).unwrap();
    let expected_heading = style(&fromstring(&styles_xml).unwrap(), "Heading1").clone();
    let archive = Archive::new(&reference.docx).unwrap();
    let parts: Vec<_> = archive
        .names()
        .into_iter()
        .map(|name| {
            let value = if name == "word/styles.xml" {
                styles_xml.clone()
            } else {
                archive.read(name).unwrap()
            };
            (name.to_string(), value)
        })
        .collect();
    let directory = std::env::temp_dir().join(format!(
        "t2w-reference-abstract-numbering-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("reference.docx");
    std::fs::write(&path, zip::write(&parts)).unwrap();
    let converted = convert_source(
        r"
        \documentclass[twocolumn]{article}
        \begin{document}
        \begin{abstract}Native summary.\end{abstract}
        \section{Introduction}Body.
        \end{document}
    ",
        ".",
        &ConvertOptions {
            reference_doc: Some(path.to_str().unwrap().into()),
            ..Default::default()
        },
    )
    .unwrap();
    std::fs::remove_dir_all(directory).unwrap();
    let styles = fromstring(&part(&converted.docx, "word/styles.xml")).unwrap();
    assert_eq!(
        style(&styles, "Heading1"),
        &expected_heading,
        "the reference still owns the numbered Heading1 definition"
    );
    let numbering = fromstring(&part(&converted.docx, "word/numbering.xml")).unwrap();
    assert!(
        numbering
            .children
            .iter()
            .any(|node| { node.is(&qn("w:num")) && node.get(&qn("w:numId")) == Some("3") }),
        "the reference Heading1 numbering must resolve to a valid numbering instance"
    );
    let document = fromstring(&part(&converted.docx, "word/document.xml")).unwrap();
    let abstract_paragraph = document
        .iter(Some(&qn("w:p")))
        .into_iter()
        .find(|paragraph| {
            paragraph
                .find_path(&[&qn("w:pPr"), &qn("w:pStyle")])
                .and_then(|node| node.get(&qn("w:val")))
                == Some("ArticleAbstractHeading")
        })
        .expect("exercise the real two-column abstract heading path");
    assert!(
        matches!(
            abstract_paragraph
                .find_path(&[&qn("w:pPr"), &qn("w:numPr"), &qn("w:numId")])
                .and_then(|node| node.get(&qn("w:val"))),
            None | Some("0")
        ),
        "direct paragraph formatting must not reintroduce abstract numbering"
    );
    let abstract_heading = style(&styles, "ArticleAbstractHeading");
    assert_eq!(
        abstract_heading
            .find(&qn("w:basedOn"))
            .and_then(|node| node.get(&qn("w:val"))),
        Some("Heading1")
    );
    assert_eq!(
        abstract_heading
            .find_path(&[&qn("w:pPr"), &qn("w:numPr"), &qn("w:numId")])
            .and_then(|node| node.get(&qn("w:val"))),
        Some("0"),
        "the generated unnumbered abstract must cancel reference Heading1 numbering"
    );
}
