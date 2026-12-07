use tex2word_ir::{json, FromJson, TableCell, ToJson, Value};

#[test]
fn legacy_table_cell_does_not_gain_a_null_vertical_alignment_field() {
    let value = json::parse(r#"{"@type":"TableCell","blocks":[],"colspan":1,"rowspan":1,"align":"left","shade":null,"border_bottom":false}"#).unwrap();
    let cell = TableCell::from_json(&value).unwrap();
    assert!(cell.vertical_align.is_none());
    assert_eq!(cell.to_json(), value);
}

#[test]
fn explicit_cell_vertical_alignment_survives_manifest_json_roundtrip() {
    for position in ["top", "center", "bottom"] {
        let cell = TableCell {
            rowspan: 2,
            vertical_align: Some(position.into()),
            ..Default::default()
        };
        let value = cell.to_json();
        assert_eq!(
            value.get("vertical_align"),
            Some(&Value::Str(position.into()))
        );
        assert_eq!(
            TableCell::from_json(&value)
                .unwrap()
                .vertical_align
                .as_deref(),
            Some(position)
        );
    }
}
