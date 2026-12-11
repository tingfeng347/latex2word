use tex2word_ir::{crossref::inline_text, json, FromJson, Inline, RawInline, ToJson, Value};

#[test]
fn legacy_raw_inline_json_does_not_grow_a_null_fallback() {
    let legacy =
        json::parse(r#"{"@type":"RawInline","latex":"\\char92 ","reason":"unproven"}"#).unwrap();
    let raw = RawInline::from_json(&legacy).unwrap();
    assert_eq!(raw.to_json(), legacy);
    assert_eq!(inline_text(&[Inline::RawInline(raw)]), "");
}

#[test]
fn explicit_display_fallback_roundtrips_and_projects_without_erasing_latex() {
    let value = json::parse(
        r#"{"@type":"RawInline","latex":"\\char92 ","reason":"unproven","display_fallback":"\\"}"#,
    )
    .unwrap();
    let raw = RawInline::from_json(&value).unwrap();
    assert_eq!(raw.to_json(), value);
    assert_eq!(raw.latex, r"\char92 ");
    assert_eq!(raw.reason, "unproven");
    assert_eq!(
        raw.to_json().get("display_fallback"),
        Some(&Value::Str("\\".into()))
    );
    assert_eq!(
        inline_text(&[Inline::RawInline(raw), Inline::text("increment")]),
        r"\increment"
    );
}
