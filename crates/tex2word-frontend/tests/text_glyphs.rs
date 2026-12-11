use tex2word_frontend::parser::parse_document;
use tex2word_ir::{crossref::inline_text, Block};

fn paragraphs(body: &str) -> Vec<String> {
    let source = format!(
        r"\documentclass{{article}}\usepackage{{url}}\begin{{document}}{body}\end{{document}}"
    );
    let (document, _) = parse_document(&source, ".", None).unwrap();
    document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Paragraph(paragraph) => Some(inline_text(&paragraph.inlines)),
            _ => None,
        })
        .collect()
}

#[test]
fn normal_text_uses_the_printed_tex_quote_glyphs() {
    assert_eq!(
        paragraphs(r"The document's directory.\par\textbf{Author's note}."),
        ["The document’s directory.", "Author’s note."],
    );
}

#[test]
fn standard_tex_logos_keep_their_actual_uppercase_letters() {
    assert_eq!(
        paragraphs(r"The {\TeX}book and {\LaTeX}; \LaTeXe. Literal TeX and LaTeX."),
        ["The TEXbook and LATEX; LATEX2ε. Literal TeX and LaTeX."],
    );
}

#[test]
fn literal_code_and_explicit_quote_macros_keep_their_characters() {
    assert_eq!(
        paragraphs(
            r"\texttt{file's name} \verb|file's name| \path{file's/name}. \textquotesingle\textasciigrave"
        ),
        ["file's name file's name file's/name. '`"],
    );
}

#[test]
fn typewriter_declarations_and_resets_keep_quote_conversion_scoped() {
    assert_eq!(
        paragraphs(
            r"{\ttfamily code's \textbf{bold's}\par next's,{\normalfont prose's},code's} prose's."
        ),
        ["code's bold's", "next's,prose’s,code's prose’s."],
    );
}
