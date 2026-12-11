use tex2word::{convert_source, roundtrip, ConvertOptions};
use tex2word_ir::{walk, Block, Document, Inline};
use tex2word_ooxml::{
    parse::fromstring,
    qn,
    xml::Element,
    zip::{self, Archive},
};

const SOURCE: &str = r"\documentclass{article}\begin{document}
Before \begin{em}outer \emph{additional} \textit{fixed} end.\end{em} After.
\begin{em}\begin{itemize}\item list \emph{plain}.\end{itemize}\end{em}
\end{document}";

fn shape(inlines: &[Inline], inherited: bool, output: &mut Vec<(String, bool)>) {
    for inline in inlines {
        let italic = match inline {
            Inline::Emphasis(span) if span.kind == "italic" => true,
            Inline::Emphasis(span) if span.kind == "upright" => false,
            _ => inherited,
        };
        if let Inline::Text(text) = inline {
            output.extend(
                text.value
                    .split_whitespace()
                    .map(|word| (word.to_string(), italic)),
            );
        } else if let Some(children) = inline.inlines() {
            shape(children, italic, output);
        }
    }
}

fn assert_shapes(document: &Document, plain: &str) {
    let mut words = Vec::new();
    walk::for_each_node(&document.blocks, |node| {
        if let walk::NodeRef::Block(Block::Paragraph(paragraph)) = node {
            shape(&paragraph.inlines, false, &mut words);
        }
    });
    for (word, italic) in [
        ("Before", false),
        ("outer", true),
        (plain, false),
        ("fixed", true),
        ("After.", false),
        ("list", true),
        ("plain", false),
    ] {
        assert!(
            words
                .iter()
                .any(|(text, value)| text == word && *value == italic),
            "missing {word} with italic={italic}: {words:?}"
        );
    }
}

fn run<'a>(document: &'a Element, text: &str) -> &'a Element {
    document
        .iter(Some(&qn("w:r")))
        .into_iter()
        .find(|run| {
            run.iter(Some(&qn("w:t"))).iter().any(|node| {
                node.text
                    .as_deref()
                    .is_some_and(|value| value.split_whitespace().any(|word| word == text))
            })
        })
        .unwrap()
}

#[test]
fn editable_runs_encode_outer_italic_nested_upright_and_fixed_italic() {
    let converted = convert_source(SOURCE, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let document = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    for word in ["outer", "fixed", "list"] {
        let italic = run(&document, word)
            .find_path(&[&qn("w:rPr"), &qn("w:i")])
            .unwrap();
        assert_ne!(italic.get(&qn("w:val")), Some("0"));
    }
    for word in ["additional", "plain"] {
        assert_eq!(
            run(&document, word)
                .find_path(&[&qn("w:rPr"), &qn("w:i")])
                .unwrap()
                .get(&qn("w:val")),
            Some("0")
        );
    }
    assert_shapes(&converted.document, "additional");
    let read = tex2word_frontend::docx_reader::read_docx(&converted.docx, None).unwrap();
    assert_shapes(&read, "additional");
}

#[test]
fn manifest_and_native_docx_roundtrips_preserve_emphasis_shapes() {
    let converted = convert_source(SOURCE, ".", &ConvertOptions::default()).unwrap();
    let read = tex2word_frontend::docx_reader::read_docx(&converted.docx, None).unwrap();
    for latex in [
        roundtrip::to_latex(&converted.docx, true).unwrap().unwrap(),
        tex2word_latex::write_latex(&read).unwrap(),
    ] {
        let parsed = tex2word_frontend::parser::parse_document(&latex, ".", None)
            .unwrap()
            .0;
        assert_shapes(&parsed, "additional");
    }
}

#[test]
fn text_edit_in_an_upright_run_survives_reconciled_roundtrip() {
    let converted = convert_source(SOURCE, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let members = archive
        .names()
        .into_iter()
        .map(|name| {
            let data = archive.read(name).unwrap();
            let data = if name == "word/document.xml" {
                String::from_utf8(data)
                    .unwrap()
                    .replace("additional", "edited")
                    .into_bytes()
            } else {
                data
            };
            (name.to_string(), data)
        })
        .collect::<Vec<_>>();
    let latex = roundtrip::to_latex(&zip::write(&members), true)
        .unwrap()
        .unwrap();
    let parsed = tex2word_frontend::parser::parse_document(&latex, ".", None)
        .unwrap()
        .0;
    assert_shapes(&parsed, "edited");
}
