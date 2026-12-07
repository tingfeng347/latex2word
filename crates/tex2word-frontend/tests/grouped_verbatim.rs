use tex2word_frontend::parser::parse_document;
use tex2word_ir::Block;

#[test]
fn whitespace_after_a_block_inside_a_font_group_does_not_emit_a_blank_paragraph() {
    let source = r#"\begin{document}{\footnotesize
\begin{verbatim}
You are an agent.
Respond in JSON.
\end{verbatim}
}\end{document}"#;
    let (document, _) = parse_document(source, ".", None).unwrap();

    assert_eq!(document.blocks.len(), 1, "{document:?}");
    let Block::CodeBlock(code) = &document.blocks[0] else {
        panic!("the literal environment must remain one native code block: {document:?}");
    };
    assert_eq!(code.text, "You are an agent.\nRespond in JSON.");
}
