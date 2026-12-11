use tex2word_frontend::parser::parse_document;
use tex2word_ir::{Block, Inline};

fn abstract_text(source: &str) -> Vec<String> {
    let (document, _) = parse_document(source, ".", None).unwrap();
    let mut blocks: Vec<_> = document
        .meta
        .abstract_
        .as_deref()
        .unwrap_or_default()
        .iter()
        .collect();
    blocks.extend(
        document
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::AbstractSection(section) => Some(section.blocks.iter()),
                _ => None,
            })
            .flatten(),
    );
    blocks
        .into_iter()
        .filter_map(|block| {
            if let Block::Paragraph(p) = block {
                Some(
                    p.inlines
                        .iter()
                        .filter_map(|inline| {
                            if let Inline::Text(text) = inline {
                                Some(text.value.as_str())
                            } else {
                                None
                            }
                        })
                        .collect::<String>(),
                )
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn starred_translation_does_not_replace_the_first_abstract() {
    let text = abstract_text(
        r"\documentclass{thuthesis}
\begin{document}
\begin{abstract}中文摘要应完整保留。\end{abstract}
\begin{abstract*}English abstract must also remain.\end{abstract*}
\end{document}",
    );
    assert_eq!(
        text,
        ["中文摘要应完整保留。", "English abstract must also remain."]
    );
}

#[test]
fn consecutive_abstract_commands_keep_both_contents_in_source_order() {
    let text = abstract_text(
        r"\documentclass{sn-jnl}
\begin{document}
\abstract{First language.}\abstract{Second language.}
\end{document}",
    );
    assert_eq!(text, ["First language.", "Second language."]);
}

#[test]
fn single_abstract_keeps_its_paragraphs() {
    let text = abstract_text(
        r"\documentclass{article}
\begin{document}\begin{abstract}First paragraph.

Second paragraph.\end{abstract}\end{document}",
    );
    assert_eq!(text, ["First paragraph.", "Second paragraph."]);
}
