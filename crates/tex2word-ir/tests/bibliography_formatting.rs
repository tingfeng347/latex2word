use tex2word_ir::json::{FromJson, ToJson};
use tex2word_ir::{Bibliography, CSLItem, Emphasis, Inline};

#[test]
fn optional_bibliography_formatting_keeps_legacy_json_unchanged() {
    let item = CSLItem::default();
    assert!(!item.to_json().py_str().contains("formatted_inlines"));
    let bibliography = Bibliography::default();
    assert!(!bibliography
        .to_json()
        .py_str()
        .contains("font_size_half_points"));
    let parsed = Bibliography::from_json(&bibliography.to_json()).unwrap();
    assert_eq!(parsed, bibliography);
}

#[test]
fn bibliography_formatting_survives_ir_json_roundtrip() {
    let bibliography = Bibliography {
        entries: vec![CSLItem {
            formatted_inlines: Some(vec![Inline::Emphasis(Emphasis {
                inlines: vec![Inline::text("A native title")],
                kind: "italic".into(),
            })]),
            ..Default::default()
        }],
        font_size_half_points: Some(18),
        ..Default::default()
    };
    assert_eq!(
        Bibliography::from_json(&bibliography.to_json()).unwrap(),
        bibliography
    );
}
