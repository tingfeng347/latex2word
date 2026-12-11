use tex2word_ir::{json, Block, Document, FromJson, Paragraph};
use tex2word_latex::write_latex;

fn export(indent: &str, align: &str) -> String {
    let value = json::parse(&format!(r#"{{"@type":"Paragraph","inlines":[{{"@type":"Text","value":"Body."}}],"align":{align},"indent":{indent}}}"#)).unwrap();
    let paragraph = Paragraph::from_json(&value).unwrap();
    let document = Document {
        blocks: vec![Block::Paragraph(paragraph)],
        ..Default::default()
    };
    write_latex(&document).unwrap()
}

#[test]
fn explicit_indentation_is_exported_without_changing_default() {
    assert!(export("false", "null").contains(r"\noindent Body."));
    assert!(export("true", "null").contains(r"\indent Body."));
    let default = export("null", "null");
    assert!(!default.contains(r"\noindent Body."));
    assert!(!default.contains(r"\indent Body."));
}

#[test]
fn aligned_paragraph_places_explicit_indent_inside_environment() {
    assert!(
        export("false", r#""center""#).contains("\\begin{center}\n\\noindent Body.\n\\end{center}")
    );
}
