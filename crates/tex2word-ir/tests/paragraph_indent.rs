use tex2word_ir::{json, FromJson, Paragraph, ToJson, Value};

#[test]
fn legacy_paragraph_json_keeps_source_default_indentation() {
    let value = json::parse(r#"{"@type":"Paragraph","inlines":[],"align":null}"#).unwrap();
    let paragraph = Paragraph::from_json(&value).unwrap();
    assert_eq!(paragraph.to_json(), value);
}

#[test]
fn absent_indentation_does_not_add_null_to_legacy_manifests() {
    let value =
        json::parse(r#"{"@type":"Paragraph","inlines":[],"align":null,"indent":null}"#).unwrap();
    let paragraph = Paragraph::from_json(&value).unwrap();
    assert_eq!(paragraph.indent, None);
    assert_eq!(paragraph.to_json().get("indent"), None);
}

#[test]
fn explicit_paragraph_indentation_survives_json_roundtrip() {
    for indent in [false, true] {
        let value = json::parse(&format!(
            r#"{{"@type":"Paragraph","inlines":[],"align":null,"indent":{indent}}}"#
        ))
        .unwrap();
        let paragraph = Paragraph::from_json(&value).unwrap();
        assert_eq!(
            paragraph.to_json().get("indent"),
            Some(&Value::Bool(indent))
        );
    }
}
