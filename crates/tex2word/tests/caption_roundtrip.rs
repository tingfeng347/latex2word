use tex2word::{convert_source, ConvertOptions};
use tex2word_ir::{Block, Inline};
use tex2word_ooxml::{
    parse::fromstring,
    xml::{el, qn, serialize, Element},
    zip::{self, Archive},
};

fn caption(table: bool, body: &str, styled_prefix: bool) -> Vec<Inline> {
    let float = if table {
        format!(
            r"\begin{{table}}\begin{{tabular}}{{ll}}A & B \\\end{{tabular}}\caption{{{body}}}\end{{table}}"
        )
    } else {
        format!(r"\begin{{figure}}\caption{{{body}}}\end{{figure}}")
    };
    let converted = convert_source(
        &format!(r"\documentclass{{article}}\begin{{document}}{float}\end{{document}}"),
        ".",
        &ConvertOptions::default(),
    )
    .unwrap();
    let docx = if styled_prefix {
        fn style_prefix(node: &mut Element, prefix: &str) {
            if node.is(&qn("w:r"))
                && node
                    .find(&qn("w:t"))
                    .and_then(|text| text.text.as_deref())
                    .is_some_and(|text| text.starts_with(prefix))
            {
                let mut properties = el("w:rPr", &[]);
                properties.append(el("w:b", &[]));
                node.insert(0, properties);
            }
            for child in &mut node.children {
                style_prefix(child, prefix);
            }
        }
        let archive = Archive::new(&converted.docx).unwrap();
        let members: Vec<_> = archive
            .names()
            .iter()
            .map(|name| {
                let mut bytes = archive.read(name).unwrap();
                if *name == "word/document.xml" {
                    let mut root = fromstring(&bytes).unwrap();
                    style_prefix(&mut root, if table { "Table " } else { "Figure " });
                    bytes = serialize(&root).unwrap();
                }
                (name.to_string(), bytes)
            })
            .collect();
        zip::write(&members)
    } else {
        converted.docx
    };
    let document = tex2word_frontend::docx_reader::read_docx(&docx, None).unwrap();
    document
        .blocks
        .into_iter()
        .find_map(|block| match block {
            Block::Figure(figure) => figure.caption,
            Block::Table(table) => table.caption,
            _ => None,
        })
        .expect("caption must survive native DOCX reading")
}

#[test]
fn figure_and_table_captions_retain_math_styles_and_colons() {
    for table in [false, true] {
        for styled_prefix in [false, true] {
            let inlines = caption(table, r"Rate: $x+1$ and \textbf{bold}.", styled_prefix);
            let latex = tex2word_latex::write_inline_fragment(&inlines).unwrap();
            assert_eq!(latex, r"Rate: $x+1$ and \textbf{bold}.");
        }
    }
}

#[test]
fn formula_only_caption_is_not_discarded_as_empty_text() {
    for table in [false, true] {
        let inlines = caption(table, r"$\frac{x}{y}$", false);
        assert!(
            matches!(inlines.as_slice(), [Inline::Math(_)]),
            "{inlines:?}"
        );
    }
}
