use tex2word::{convert_source, ConvertOptions};
use tex2word_frontend::parser::parse_document;
use tex2word_ir::{crossref::inline_text, AbstractSection, Block};
use tex2word_ooxml::{parse::fromstring, qn, zip::Archive};

const SOURCE: &str = r#"\documentclass[twocolumn]{article}
\title{Article abstract layout}
\author{A. Author}
\date{}
\begin{document}
\maketitle
\begin{abstract}
This summary belongs to the body column.
\end{abstract}
\section{Introduction}
Body text.
\end{document}
"#;

fn article_abstract(blocks: &[Block]) -> Option<&AbstractSection> {
    blocks.iter().find_map(|block| match block {
        Block::AbstractSection(section) => Some(section),
        _ => None,
    })
}

#[test]
fn stock_article_abstract_is_a_body_section_with_an_editable_title() {
    let parsed = parse_document(SOURCE, ".", None).unwrap().0;
    assert!(parsed.meta.abstract_.is_none(), "{:#?}", parsed);
    let summary = article_abstract(&parsed.blocks).expect("native abstract section");
    assert_eq!(summary.source_environment, "abstract");
    assert_eq!(inline_text(summary.title.as_deref().unwrap()), "Abstract");
    assert_eq!(
        parsed
            .blocks
            .iter()
            .position(|block| matches!(block, Block::AbstractSection(_))),
        Some(0),
        "the abstract follows the title and precedes the first body heading: {:#?}",
        parsed.blocks,
    );

    let converted = convert_source(SOURCE, ".", &ConvertOptions::default()).unwrap();
    let archive = Archive::new(&converted.docx).unwrap();
    let root = fromstring(&archive.read("word/document.xml").unwrap()).unwrap();
    let abstract_sdt = root
        .iter(Some(&qn("w:sdt")))
        .into_iter()
        .find(|sdt| {
            sdt.find(&qn("w:sdtPr"))
                .and_then(|properties| properties.find(&qn("w:tag")))
                .and_then(|tag| tag.get(&qn("w:val")))
                == Some("tex2word:abstract-section:1:abstract")
        })
        .expect("editable abstract content control");
    let text: String = abstract_sdt
        .iter(Some(&qn("w:t")))
        .iter()
        .filter_map(|node| node.text.as_deref())
        .collect();
    assert!(text.contains("Abstract"), "{text}");
    assert!(
        text.contains("This summary belongs to the body column."),
        "{text}"
    );
    assert!(
        abstract_sdt
            .iter(Some(&qn("w:pStyle")))
            .iter()
            .any(|style| { style.get(&qn("w:val")) == Some("ArticleAbstractHeading") }),
        "the abstract title needs article-sized native paragraph styling",
    );
    let styles = fromstring(&archive.read("word/styles.xml").unwrap()).unwrap();
    let abstract_style = styles
        .children
        .iter()
        .find(|style| style.get(&qn("w:styleId")) == Some("ArticleAbstractHeading"))
        .unwrap();
    assert_eq!(
        abstract_style
            .find(&qn("w:basedOn"))
            .and_then(|style| style.get(&qn("w:val"))),
        Some("Heading1"),
        "stock two-column article uses section* for its abstract heading"
    );
    assert!(
        abstract_style.find(&qn("w:rPr")).is_none(),
        "the abstract must inherit section typography rather than fixing it at 12 pt"
    );
    assert_eq!(
        abstract_style
            .find_path(&[&qn("w:pPr"), &qn("w:outlineLvl")])
            .and_then(|outline| outline.get(&qn("w:val"))),
        Some("9"),
        "section* must not acquire a TOC outline entry"
    );
}
