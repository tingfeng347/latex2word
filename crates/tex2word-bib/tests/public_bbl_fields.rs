use tex2word_bib::bbl::parse_bbl;
use tex2word_ir::{ToJson, Value};

#[test]
fn public_bbl_parser_does_not_expose_temporary_frontend_markup() {
    let entries = parse_bbl(r"\bibitem{manual} A. Author, \emph{A title}.");
    let item = entries.get("manual").unwrap();
    assert_eq!(
        item.csl_fields.get("note").and_then(Value::as_str),
        Some("A. Author, A title.")
    );
    assert_eq!(
        item.csl_fields.get("_order").and_then(Value::as_i64),
        Some(1)
    );
    assert_eq!(
        item.csl_fields.len(),
        2,
        "public CSL data gained a frontend transport field: {:?}",
        item.to_json()
    );
}
