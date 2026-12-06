use super::*;

#[test]
fn field_op_rejects_unknown_shapes_and_keeps_preserve_default() {
    // Omitted fields are Preserve by serde(default); an explicit unknown variant is rejected.
    let empty: ProviderFields = serde_json::from_value(json!({})).unwrap();
    assert!(matches!(empty.package, FieldOp::Preserve));
    assert!(matches!(empty.api_key, FieldOp::Preserve));
    assert!(matches!(empty.base_url, FieldOp::Preserve));
    assert!(matches!(empty.headers, FieldOp::Preserve));

    let unknown_op =
        serde_json::from_value::<ProviderFields>(json!({ "package": { "op": "merge" } }));
    assert!(
        unknown_op.is_err(),
        "unknown FieldOp variant must be rejected"
    );

    let unknown_field =
        serde_json::from_value::<ProviderFields>(json!({ "vendor": { "op": "preserve" } }));
    assert!(
        unknown_field.is_err(),
        "deny_unknown_fields must reject unknown fields"
    );

    let missing_value =
        serde_json::from_value::<ProviderFields>(json!({ "package": { "op": "replace" } }));
    assert!(missing_value.is_err(), "replace requires value");

    // null is not a Preserve/Replace shape; it deserializes as a typed replacement only
    // when the target type admits it, so the required shapes reject it.
    let null_op = serde_json::from_value::<ProviderFields>(json!({ "package": null }));
    assert!(null_op.is_err());

    let malformed = serde_json::from_str::<ProviderFields>(r#"{ "package": { "op": "replace", } "#);
    assert!(malformed.is_err());
}

