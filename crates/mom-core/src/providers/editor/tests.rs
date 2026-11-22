use std::collections::BTreeMap;
use std::fs;

use serde_json::{json, Value};

use super::{
    model_editor, model_section, provider_editor, provider_section, rename_model, update_model,
    update_provider, FieldOp, ModelFields, ModelSection, ModelSummary, ProviderFields,
    ProviderSection, ProviderSummary,
};
use crate::document::JsoncDoc;
use crate::error::ErrorCode;
use crate::providers::ModelRef;

const OPENCODE_SCHEMA: &str = crate::document::OPENCODE_SCHEMA;

fn home() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn source() -> String {
    r#"{
  "providers": {
    "custom_llm": {
      "package": "@pkg/base",
      "settings": {
        "apiKey": "sk-original",
        "baseURL": "https://original.api.com",
        "vendorExtra": { "customOption": "preserved" }
      },
      "headers": { "X-Static": "static-value" },
      "models": {
        "nested/model": {
          "name": "Nested Model",
          "family": "nested",
          "disabled": true,
          "cost": { "input": 1.5, "output": 2.5, "cache": { "read": 0.25 } },
          "limit": { "context": 1000, "input": 100, "output": 200 },
          "capabilities": { "tools": true, "input": ["text"], "output": ["text"] },
          "settings": { "temperature": 0 },
          "headers": { "X-Model": "model-static" },
          "variants": [
            { "id": "fast", "settings": { "reasoning": false }, "body": { "n": 0 } },
            { "id": "slow" }
          ]
        }
      }
    }
  }
}
"#
    .to_owned()
}

fn write_source(path: &std::path::Path) {
    fs::write(path, source()).unwrap();
}

fn raw(path: &std::path::Path) -> Value {
    Value::Object(JsoncDoc::read(path, OPENCODE_SCHEMA).unwrap().raw().clone())
}

fn provider_json(path: &std::path::Path) -> Value {
    raw(path)
        .get("providers")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get("custom_llm"))
        .cloned()
        .unwrap()
}

fn model_json(path: &std::path::Path) -> Value {
    provider_json(path)
        .get("models")
        .and_then(Value::as_object)
        .and_then(|models| models.get("nested/model"))
        .cloned()
        .unwrap()
}

fn model_ref() -> ModelRef {
    ModelRef::parse("custom_llm/nested/model").unwrap()
}

fn tmp_home() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn seeded() -> String {
    r#"{
  "providers": {
    "custom_llm": {
      "package": "@pkg/base",
      "settings": {
        "apiKey": "sk-canary-provider",
        "baseURL": "https://canary-base.api.com",
        "vendorExtra": { "customOption": "canary-vendor" }
      },
      "headers": { "X-Static": "canary-static" },
      "models": {
        "nested/model": {
          "name": "Nested Model",
          "disabled": true,
          "settings": { "temperature": 0 },
          "headers": { "X-Model": "canary-model-header" },
          "variants": [
            { "id": "fast", "settings": { "reasoning": false }, "body": { "n": 0 } },
            { "id": "slow" }
          ]
        }
      }
    }
  }
}
"#
    .to_owned()
}

fn document(path: &std::path::Path) -> Value {
    Value::Object(JsoncDoc::read(path, OPENCODE_SCHEMA).unwrap().raw().clone())
}

fn provider(path: &std::path::Path) -> Value {
    document(path)
        .get("providers")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get("custom_llm"))
        .cloned()
        .unwrap()
}

fn nested_model(path: &std::path::Path) -> Value {
    provider(path)
        .get("models")
        .and_then(Value::as_object)
        .and_then(|models| models.get("nested/model"))
        .cloned()
        .unwrap()
}

fn seed() -> (tempfile::TempDir, std::path::PathBuf) {
    let home = tmp_home();
    let path = home.path().join("opencode.jsonc");
    fs::write(&path, seeded()).unwrap();
    (home, path)
}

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

#[test]
fn provider_update_applies_preserve_replace_and_clear_without_touching_other_fields() {
    let tmp = home();
    let path = tmp.path().join("opencode.jsonc");
    write_source(&path);
    let revision = provider_editor(&path, "custom_llm").unwrap().revision;

    let fields = ProviderFields {
        package: FieldOp::Replace {
            value: "@pkg/replaced".into(),
        },
        api_key: FieldOp::Preserve,
        base_url: FieldOp::Clear,
        headers: FieldOp::Preserve,
    };
    update_provider(&path, "custom_llm", &revision, fields).unwrap();

    let provider = provider_json(&path);
    assert_eq!(
        provider.get("package").and_then(Value::as_str),
        Some("@pkg/replaced")
    );
    let settings = provider.get("settings").and_then(Value::as_object).unwrap();
    // Preserve keeps the existing secret byte-for-byte.
    assert_eq!(
        settings.get("apiKey").and_then(Value::as_str),
        Some("sk-original")
    );
    // Clear removes only the targeted key.
    assert!(!settings.contains_key("baseURL"));
    // Sibling settings keys survive.
    assert_eq!(
        settings
            .get("vendorExtra")
            .and_then(Value::as_object)
            .and_then(|extra| extra.get("customOption"))
            .and_then(Value::as_str),
        Some("preserved")
    );
    assert_eq!(
        provider
            .get("headers")
            .and_then(Value::as_object)
            .and_then(|headers| headers.get("X-Static"))
            .and_then(Value::as_str),
        Some("static-value")
    );
}

#[test]
fn model_update_preserves_zero_and_false_and_nested_null_while_flags_and_variant_ids_survive() {
    let tmp = home();
    let path = tmp.path().join("opencode.jsonc");
    write_source(&path);
    let reference = model_ref();
    let editor = model_editor(&path, &reference).unwrap();
    let revision = editor.revision;

    let mut headers = BTreeMap::new();
    headers.insert("X-Replaced".to_owned(), "replaced".to_owned());
    let fields = ModelFields {
        headers: FieldOp::Replace { value: headers },
        disabled: FieldOp::Replace { value: false },
        settings: FieldOp::Replace {
            value: BTreeMap::from([("temperature".to_owned(), json!(0))]),
        },
        ..ModelFields::default()
    };
    update_model(&path, &reference, &revision, fields).unwrap();

    let model = model_json(&path);
    // Explicit false stays false rather than being dropped as "absent".
    assert_eq!(model.get("disabled"), Some(&json!(false)));
    // Nested zero stays numeric zero, not null and not removed.
    assert_eq!(
        model
            .get("settings")
            .and_then(Value::as_object)
            .and_then(|settings| settings.get("temperature")),
        Some(&json!(0))
    );
    assert_eq!(
        model
            .get("headers")
            .and_then(Value::as_object)
            .and_then(|headers| headers.get("X-Replaced"))
            .and_then(Value::as_str),
        Some("replaced")
    );
    // Preserved siblings keep nested zero/false/null distinctions.
    assert_eq!(
        model
            .get("variants")
            .and_then(Value::as_array)
            .and_then(|variants| variants.first())
            .and_then(|variant| variant.get("settings"))
            .and_then(Value::as_object)
            .and_then(|settings| settings.get("reasoning")),
        Some(&json!(false))
    );
    assert_eq!(
        model
            .get("variants")
            .and_then(Value::as_array)
            .and_then(|variants| variants.first())
            .and_then(|variant| variant.get("body"))
            .and_then(Value::as_object)
            .and_then(|body| body.get("n")),
        Some(&json!(0))
    );
    assert!(model
        .get("variants")
        .and_then(Value::as_array)
        .and_then(|variants| variants.first())
        .and_then(|variant| variant.get("body"))
        .and_then(Value::as_object)
        .is_some_and(|body| !body.contains_key("absent")));

    // allowlisted projections expose flags and variant ids, never credentials.
    let summary = model_editor(&path, &reference).unwrap().summary;
    assert_eq!(summary.id, "nested/model");
    assert_eq!(summary.disabled, Some(false));
    assert!(summary.has_settings);
    assert!(summary.has_headers);
    assert_eq!(
        summary
            .variants
            .iter()
            .map(|variant| variant.id.as_str())
            .collect::<Vec<_>>(),
        vec!["fast", "slow"]
    );
    let serialized = serde_json::to_value(&summary).unwrap();
    assert!(!serialized.to_string().contains("sk-original"));
    assert!(!serialized.to_string().contains("original.api.com"));
    assert!(!serialized.to_string().contains("X-Model"));
}

#[test]
fn provider_and_model_summaries_allowlist_credentials_into_flags_only() {
    let tmp = home();
    let path = tmp.path().join("opencode.jsonc");
    write_source(&path);

    let provider: ProviderSummary = provider_editor(&path, "custom_llm").unwrap().summary;
    assert_eq!(provider.name, "custom_llm");
    // The summary reports package presence only: configured values may themselves be secrets.
    assert!(provider.package.is_none());
    assert!(provider.has_package);
    assert!(provider.has_api_key);
    assert!(provider.has_base_url);
    assert!(provider.has_headers);
    assert!(provider.models.contains_key("nested/model"));

    let provider_json = serde_json::to_value(&provider).unwrap();
    let serialized = provider_json.to_string();
    for secret in [
        "sk-original",
        "original.api.com",
        "X-Static",
        "static-value",
        "vendorExtra",
        "preserved",
    ] {
        assert!(
            !serialized.contains(secret),
            "provider summary leaked {secret}"
        );
    }

    let model: ModelSummary = model_editor(&path, &model_ref()).unwrap().summary;
    assert_eq!(model.family.as_deref(), Some("nested"));
    assert_eq!(
        model.limit.as_ref().and_then(|limit| limit.context),
        Some(1000)
    );
    assert_eq!(model.cost.as_ref().and_then(|cost| cost.input), Some(1.5));
}

#[test]
fn stale_revision_and_malformed_payloads_are_rejected_without_writing() {
    let tmp = home();
    let path = tmp.path().join("opencode.jsonc");
    write_source(&path);
    let before = fs::read_to_string(&path).unwrap();
    let reference = model_ref();

    let stale = update_provider(
        &path,
        "custom_llm",
        "stale-revision",
        ProviderFields {
            package: FieldOp::Clear,
            ..ProviderFields::default()
        },
    )
    .map(|_| ())
    .unwrap_err();
    assert_eq!(stale.code, ErrorCode::ConfigurationFailed);
    assert_eq!(fs::read_to_string(&path).unwrap(), before);

    let stale_model = update_model(
        &path,
        &reference,
        "stale-revision",
        ModelFields {
            disabled: FieldOp::Clear,
            ..ModelFields::default()
        },
    )
    .map(|_| ())
    .unwrap_err();
    assert_eq!(stale_model.code, ErrorCode::ConfigurationFailed);
    assert_eq!(fs::read_to_string(&path).unwrap(), before);

    // A preserved-only update is a no-op that still succeeds against the current revision.
    let revision = provider_editor(&path, "custom_llm").unwrap().revision;
    update_provider(&path, "custom_llm", &revision, ProviderFields::default()).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn malformed_source_json_is_rejected_before_any_editor_projection() {
    let tmp = home();
    let path = tmp.path().join("opencode.jsonc");
    fs::write(&path, "{ \"providers\": { \"custom_llm\": ").unwrap();

    // Malformed source is a validation failure, never a silent partial projection.
    let error = provider_editor(&path, "custom_llm")
        .map(|_| ())
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::ValidationFailed);
    let model_error = model_editor(&path, &model_ref()).map(|_| ()).unwrap_err();
    assert_eq!(model_error.code, ErrorCode::ValidationFailed);

    let missing = tmp.path().join("missing.jsonc");
    assert_eq!(
        provider_editor(&missing, "custom_llm")
            .map(|_| ())
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
}

/// Both the editor read and the mutation responses are projected summaries plus an opaque
/// revision: no raw provider/model object, credential, or header value may ever serialize.
#[test]
fn editor_and_mutation_responses_never_carry_raw_provider_or_model_bodies() {
    let tmp = home();
    let path = tmp.path().join("opencode.jsonc");
    write_source(&path);
    let reference = model_ref();

    let secrets = [
        "sk-original",
        "original.api.com",
        "X-Static",
        "static-value",
        "X-Model",
        "model-static",
        "vendorExtra",
        "customOption",
    ];

    let provider_editor_response = provider_editor(&path, "custom_llm").unwrap();
    let model_editor_response = model_editor(&path, &reference).unwrap();

    for (label, serialized) in [
        (
            "provider editor",
            serde_json::to_value(&provider_editor_response).unwrap(),
        ),
        (
            "model editor",
            serde_json::to_value(&model_editor_response).unwrap(),
        ),
    ] {
        let encoded = serialized.to_string();
        for secret in secrets {
            assert!(!encoded.contains(secret), "{label} leaked {secret}");
        }
        // The revision is an opaque digest, never the source content.
        let revision = serialized
            .get("revision")
            .and_then(Value::as_str)
            .unwrap_or_default();
        assert_eq!(
            revision.len(),
            64,
            "{label} revision is a sha256 hex digest"
        );
        assert!(revision.chars().all(|c| c.is_ascii_hexdigit()));
        // Only the allowlisted top-level keys are present.
        let keys = serialized
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(keys, vec!["revision", "summary"], "{label} shape");
    }

    let provider_revision = provider_editor_response.revision.clone();
    let fields = ProviderFields {
        package: FieldOp::Replace {
            value: "@pkg/after".into(),
        },
        api_key: FieldOp::Preserve,
        ..ProviderFields::default()
    };
    let provider_response =
        update_provider(&path, "custom_llm", &provider_revision, fields).unwrap();
    let provider_encoded = serde_json::to_value(&provider_response)
        .unwrap()
        .to_string();
    for secret in secrets {
        assert!(
            !provider_encoded.contains(secret),
            "provider mutation response leaked {secret}"
        );
    }
    // A committed mutation returns the freshly recomputed revision.
    assert_ne!(provider_response.revision, provider_revision);

    let model_revision = model_editor(&path, &reference).unwrap().revision;
    let model_response = update_model(
        &path,
        &reference,
        &model_revision,
        ModelFields {
            family: FieldOp::Clear,
            ..ModelFields::default()
        },
    )
    .unwrap();
    let model_encoded = serde_json::to_value(&model_response).unwrap().to_string();
    for secret in secrets {
        assert!(
            !model_encoded.contains(secret),
            "model mutation response leaked {secret}"
        );
    }
    assert_ne!(model_response.revision, model_revision);
}

#[test]
fn provider_update_roundtrips_source_and_preserves_canaries_and_nested_models() {
    let (_home, path) = seed();
    let editor = provider_editor(&path, "custom_llm").unwrap();

    update_provider(
        &path,
        "custom_llm",
        &editor.revision,
        ProviderFields {
            package: FieldOp::Replace {
                value: "@pkg/updated".into(),
            },
            ..ProviderFields::default()
        },
    )
    .unwrap();

    let provider = provider(&path);
    assert_eq!(
        provider.get("package").and_then(Value::as_str),
        Some("@pkg/updated")
    );
    let settings = provider.get("settings").and_then(Value::as_object).unwrap();
    assert_eq!(
        settings.get("apiKey").and_then(Value::as_str),
        Some("sk-canary-provider"),
        "Preserve keeps the provider secret verbatim"
    );
    assert_eq!(
        settings.get("baseURL").and_then(Value::as_str),
        Some("https://canary-base.api.com")
    );
    assert_eq!(
        settings
            .get("vendorExtra")
            .and_then(Value::as_object)
            .and_then(|extra| extra.get("customOption"))
            .and_then(Value::as_str),
        Some("canary-vendor")
    );
    assert_eq!(
        provider
            .get("headers")
            .and_then(Value::as_object)
            .and_then(|headers| headers.get("X-Static"))
            .and_then(Value::as_str),
        Some("canary-static")
    );

    // Nested models are not rewritten by a provider-level patch.
    let model = nested_model(&path);
    assert_eq!(
        model.get("name").and_then(Value::as_str),
        Some("Nested Model")
    );
    assert_eq!(model.get("disabled"), Some(&json!(true)));
    assert_eq!(
        model
            .get("headers")
            .and_then(Value::as_object)
            .and_then(|headers| headers.get("X-Model"))
            .and_then(Value::as_str),
        Some("canary-model-header")
    );
    let variants = model.get("variants").and_then(Value::as_array).unwrap();
    assert_eq!(
        variants
            .iter()
            .map(|variant| variant.get("id").and_then(Value::as_str).unwrap())
            .collect::<Vec<_>>(),
        vec!["fast", "slow"]
    );
}

#[test]
fn provider_update_clears_named_keys_and_replaces_headers_with_an_empty_map() {
    let (_home, path) = seed();
    let revision = provider_editor(&path, "custom_llm").unwrap().revision;

    update_provider(
        &path,
        "custom_llm",
        &revision,
        ProviderFields {
            api_key: FieldOp::Clear,
            base_url: FieldOp::Clear,
            headers: FieldOp::Replace {
                value: BTreeMap::new(),
            },
            ..ProviderFields::default()
        },
    )
    .unwrap();

    let provider = provider(&path);
    assert_eq!(
        provider.get("package").and_then(Value::as_str),
        Some("@pkg/base"),
        "Preserve leaves the untouched package alone"
    );
    let settings = provider.get("settings").and_then(Value::as_object).unwrap();
    assert!(!settings.contains_key("apiKey"));
    assert!(!settings.contains_key("baseURL"));
    assert_eq!(
        settings
            .get("vendorExtra")
            .and_then(Value::as_object)
            .and_then(|extra| extra.get("customOption"))
            .and_then(Value::as_str),
        Some("canary-vendor"),
        "Clear removes only the named keys"
    );
    // Empty replacement object is distinct from Clear: present but empty, not removed.
    assert_eq!(
        provider.get("headers"),
        Some(&json!({})),
        "empty header replacement stays as an empty object"
    );
    // Nested models survive an explicit key clear.
    assert_eq!(
        nested_model(&path).get("name").and_then(Value::as_str),
        Some("Nested Model")
    );
}

#[test]
fn stale_provider_and_model_revisions_leave_bytes_untouched() {
    let (_home, path) = seed();
    let before = fs::read_to_string(&path).unwrap();
    let reference = ModelRef::parse("custom_llm/nested/model").unwrap();

    let provider_error = update_provider(
        &path,
        "custom_llm",
        "stale-provider-revision",
        ProviderFields {
            package: FieldOp::Clear,
            ..ProviderFields::default()
        },
    )
    .map(|_| ())
    .unwrap_err();
    assert_eq!(provider_error.code, ErrorCode::ConfigurationFailed);
    assert_eq!(fs::read_to_string(&path).unwrap(), before);

    let model_error = update_model(
        &path,
        &reference,
        "stale-model-revision",
        ModelFields {
            disabled: FieldOp::Clear,
            ..ModelFields::default()
        },
    )
    .map(|_| ())
    .unwrap_err();
    assert_eq!(model_error.code, ErrorCode::ConfigurationFailed);
    assert_eq!(fs::read_to_string(&path).unwrap(), before);

    // A concurrent edit invalidates a previously captured revision.
    let captured = provider_editor(&path, "custom_llm").unwrap().revision;
    fs::write(&path, seeded().replace("@pkg/base", "@pkg/concurrent")).unwrap();
    let edited = fs::read_to_string(&path).unwrap();
    let raced = update_provider(
        &path,
        "custom_llm",
        &captured,
        ProviderFields {
            package: FieldOp::Replace {
                value: "@pkg/lost".into(),
            },
            ..ProviderFields::default()
        },
    )
    .map(|_| ())
    .unwrap_err();
    assert_eq!(raced.code, ErrorCode::ConfigurationFailed);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        edited,
        "a stale revision must not overwrite the concurrent edit"
    );
}

#[test]
fn model_update_preserves_metadata_canaries_and_distinguishes_nested_zero_false_null() {
    let (_home, path) = seed();
    let reference = ModelRef::parse("custom_llm/nested/model").unwrap();
    let revision = model_editor(&path, &reference).unwrap().revision;

    update_model(
        &path,
        &reference,
        &revision,
        ModelFields {
            family: FieldOp::Replace {
                value: "replaced-family".into(),
            },
            ..ModelFields::default()
        },
    )
    .unwrap();

    let model = nested_model(&path);
    assert_eq!(
        model.get("family").and_then(Value::as_str),
        Some("replaced-family")
    );
    // Metadata and credential canaries survive a sibling replacement.
    assert_eq!(
        model.get("name").and_then(Value::as_str),
        Some("Nested Model")
    );
    assert_eq!(model.get("disabled"), Some(&json!(true)));
    assert_eq!(
        model
            .get("headers")
            .and_then(Value::as_object)
            .and_then(|headers| headers.get("X-Model"))
            .and_then(Value::as_str),
        Some("canary-model-header")
    );
    assert_eq!(
        model
            .get("settings")
            .and_then(Value::as_object)
            .and_then(|settings| settings.get("temperature")),
        Some(&json!(0)),
        "nested zero is preserved, not dropped as falsy"
    );

    // Null, false, and zero stay three distinct values across clear and replace.
    let revision = model_editor(&path, &reference).unwrap().revision;
    update_model(
        &path,
        &reference,
        &revision,
        ModelFields {
            cost: FieldOp::Replace {
                value: serde_json::from_value(json!({
                    "input": 0,
                    "output": 0,
                    "cache": { "read": 0 }
                }))
                .unwrap(),
            },
            settings: FieldOp::Replace {
                value: BTreeMap::from([("nullable".to_owned(), Value::Null)]),
            },
            disabled: FieldOp::Replace { value: false },
            limit: FieldOp::Clear,
            variants: FieldOp::Preserve,
            ..ModelFields::default()
        },
    )
    .unwrap();

    let model = nested_model(&path);
    assert_eq!(
        model
            .get("cost")
            .and_then(Value::as_object)
            .and_then(|cost| cost.get("input")),
        Some(&json!(0.0)),
        "nested zero stays numeric zero (f64 cost)"
    );
    assert_eq!(
        model
            .get("settings")
            .and_then(Value::as_object)
            .and_then(|settings| settings.get("nullable")),
        Some(&Value::Null),
        "nested null stays an explicit null, not removed"
    );
    assert_eq!(
        model.get("disabled"),
        Some(&json!(false)),
        "false stays false, not removed"
    );
    assert!(!model.as_object().unwrap().contains_key("limit"));
    // Prerequisite: variants were Preserve, so ids and their nested values survive.
    let variants = model.get("variants").and_then(Value::as_array).unwrap();
    assert_eq!(
        variants
            .iter()
            .map(|variant| variant.get("id").and_then(Value::as_str).unwrap())
            .collect::<Vec<_>>(),
        vec!["fast", "slow"]
    );
    assert_eq!(
        variants[0]
            .get("settings")
            .and_then(Value::as_object)
            .and_then(|settings| settings.get("reasoning")),
        Some(&json!(false))
    );
    assert_eq!(
        variants[0]
            .get("body")
            .and_then(Value::as_object)
            .and_then(|body| body.get("n")),
        Some(&json!(0))
    );
}

#[cfg(unix)]
#[test]
fn same_content_symlink_retarget_invalidates_a_captured_editor_revision() {
    use std::os::unix::fs::symlink;

    let home = tmp_home();
    let first = home.path().join("first.jsonc");
    let second = home.path().join("second.jsonc");
    let alias = home.path().join("opencode.jsonc");
    // Identical bytes: only the underlying identity differs after retarget.
    fs::write(&first, seeded()).unwrap();
    fs::write(&second, seeded()).unwrap();
    symlink(&first, &alias).unwrap();

    let reference = ModelRef::parse("custom_llm/nested/model").unwrap();
    let provider_revision = provider_editor(&alias, "custom_llm").unwrap().revision;
    let model_revision = model_editor(&alias, &reference).unwrap().revision;

    // Same content, different inode: the captured revision is now stale.
    fs::remove_file(&alias).unwrap();
    symlink(&second, &alias).unwrap();
    let first_before = fs::read_to_string(&first).unwrap();
    let second_before = fs::read_to_string(&second).unwrap();

    for (label, error) in [
        (
            "provider",
            update_provider(
                &alias,
                "custom_llm",
                &provider_revision,
                ProviderFields {
                    package: FieldOp::Clear,
                    ..ProviderFields::default()
                },
            )
            .map(|_| ())
            .unwrap_err(),
        ),
        (
            "model",
            update_model(
                &alias,
                &reference,
                &model_revision,
                ModelFields {
                    disabled: FieldOp::Clear,
                    ..ModelFields::default()
                },
            )
            .map(|_| ())
            .unwrap_err(),
        ),
    ] {
        assert_eq!(
            error.code,
            ErrorCode::ConfigurationFailed,
            "{label} must reject a retargeted source"
        );
    }

    assert_eq!(fs::read_to_string(&first).unwrap(), first_before);
    assert_eq!(fs::read_to_string(&second).unwrap(), second_before);

    // A revision read after the retarget is current and publishes through the new link.
    let fresh = provider_editor(&alias, "custom_llm").unwrap().revision;
    update_provider(
        &alias,
        "custom_llm",
        &fresh,
        ProviderFields {
            package: FieldOp::Replace {
                value: "@pkg/retargeted".into(),
            },
            ..ProviderFields::default()
        },
    )
    .unwrap();
    assert_eq!(fs::read_to_string(&first).unwrap(), first_before);
    assert!(fs::read_to_string(&second)
        .unwrap()
        .contains("@pkg/retargeted"));
}

#[test]
fn sections_return_only_the_requested_value_and_require_a_current_revision() {
    let (_home, path) = seed();
    let reference = ModelRef::parse("custom_llm/nested/model").unwrap();
    let provider_revision = provider_editor(&path, "custom_llm").unwrap().revision;
    let model_revision = model_editor(&path, &reference).unwrap().revision;
    let before = fs::read_to_string(&path).unwrap();

    // Each section returns exactly its own raw value and nothing else.
    for (section, expected) in [
        (ProviderSection::ApiKey, json!("sk-canary-provider")),
        (
            ProviderSection::BaseUrl,
            json!("https://canary-base.api.com"),
        ),
        (
            ProviderSection::Headers,
            json!({ "X-Static": "canary-static" }),
        ),
    ] {
        let value = provider_section(&path, "custom_llm", &provider_revision, section)
            .unwrap()
            .expect("seeded section exists");
        assert_eq!(value, expected);
    }

    for (section, expected) in [
        (ModelSection::Settings, json!({ "temperature": 0 })),
        (
            ModelSection::Headers,
            json!({ "X-Model": "canary-model-header" }),
        ),
        (
            ModelSection::Variants,
            json!([
                { "id": "fast", "settings": { "reasoning": false }, "body": { "n": 0 } },
                { "id": "slow" }
            ]),
        ),
    ] {
        let value = model_section(&path, &reference, &model_revision, section)
            .unwrap()
            .expect("seeded section exists");
        assert_eq!(value, expected);
    }

    // Reading sections never mutates the source.
    assert_eq!(fs::read_to_string(&path).unwrap(), before);

    // The unchanged editor summaries still expose no canary from any section.
    for encoded in [
        serde_json::to_value(provider_editor(&path, "custom_llm").unwrap())
            .unwrap()
            .to_string(),
        serde_json::to_value(model_editor(&path, &reference).unwrap())
            .unwrap()
            .to_string(),
    ] {
        for canary in [
            "sk-canary-provider",
            "canary-base.api.com",
            "canary-static",
            "X-Static",
            "canary-model-header",
            "X-Model",
            "canary-vendor",
        ] {
            assert!(
                !encoded.contains(canary),
                "summary must not carry section value {canary}"
            );
        }
    }

    // Every section rejects a stale revision before any value is produced.
    for section in [
        ProviderSection::ApiKey,
        ProviderSection::BaseUrl,
        ProviderSection::Headers,
    ] {
        let error = provider_section(&path, "custom_llm", "stale", section)
            .map(|_| ())
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::ConfigurationFailed);
    }
    for section in [
        ModelSection::Settings,
        ModelSection::Headers,
        ModelSection::Variants,
    ] {
        let error = model_section(&path, &reference, "stale", section)
            .map(|_| ())
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::ConfigurationFailed);
    }

    // An absent optional section is None, not an empty stand-in.
    let sparse = tmp_home();
    let sparse_path = sparse.path().join("opencode.jsonc");
    fs::write(
        &sparse_path,
        r#"{ "providers": { "custom_llm": { "package": "@pkg/base", "models": { "nested/model": { "name": "M" } } } } }"#,
    )
    .unwrap();
    let sparse_ref = ModelRef::parse("custom_llm/nested/model").unwrap();
    let sparse_provider_revision = provider_editor(&sparse_path, "custom_llm")
        .unwrap()
        .revision;
    let sparse_model_revision = model_editor(&sparse_path, &sparse_ref).unwrap().revision;
    for section in [
        ProviderSection::ApiKey,
        ProviderSection::BaseUrl,
        ProviderSection::Headers,
    ] {
        assert_eq!(
            provider_section(
                &sparse_path,
                "custom_llm",
                &sparse_provider_revision,
                section
            )
            .unwrap(),
            None
        );
    }
    for section in [
        ModelSection::Settings,
        ModelSection::Headers,
        ModelSection::Variants,
    ] {
        assert_eq!(
            model_section(&sparse_path, &sparse_ref, &sparse_model_revision, section).unwrap(),
            None
        );
    }
}

#[test]
fn package_section_is_summary_hidden_and_readable_only_at_a_current_revision() {
    let tmp = tmp_home();
    let path = tmp.path().join("opencode.jsonc");
    // The configured package can itself be a secret, so it is treated like any other credential.
    fs::write(
        &path,
        r#"{ "providers": { "custom_llm": { "package": "sk-canary-package", "settings": { "apiKey": "sk-original" }, "models": { "nested/model": { "name": "M" } } } } }"#,
    )
    .unwrap();

    let editor = provider_editor(&path, "custom_llm").unwrap();
    assert!(editor.summary.package.is_none());
    assert!(editor.summary.has_package);

    // Neither the summary nor the whole editor response may carry the package value.
    for encoded in [
        serde_json::to_value(&editor.summary).unwrap().to_string(),
        serde_json::to_value(&editor).unwrap().to_string(),
    ] {
        assert!(
            !encoded.contains("sk-canary-package"),
            "summary must not carry the package value"
        );
    }

    // The value is available only through an explicit section read at the current revision.
    assert_eq!(
        provider_section(
            &path,
            "custom_llm",
            &editor.revision,
            ProviderSection::Package
        )
        .unwrap(),
        Some(json!("sk-canary-package"))
    );

    // A stale revision is rejected before any value is produced.
    let error = provider_section(&path, "custom_llm", "stale", ProviderSection::Package)
        .map(|_| ())
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::ConfigurationFailed);
}

#[test]
fn directly_constructed_invalid_model_ref_fails_without_reading_or_writing() {
    let (_home, path) = seed();
    let before = fs::read_to_string(&path).unwrap();

    // `ModelRef` fields are public, so an invalid struct can bypass parse()/new().
    let invalid = [
        ModelRef {
            provider_id: String::new(),
            model_id: "nested/model".to_owned(),
        },
        ModelRef {
            provider_id: "custom_llm".to_owned(),
            model_id: String::new(),
        },
        ModelRef {
            provider_id: "custom/provider".to_owned(),
            model_id: "nested/model".to_owned(),
        },
        ModelRef {
            provider_id: "custom_llm".to_owned(),
            model_id: "nested model".to_owned(),
        },
        ModelRef {
            provider_id: "custom_llm".to_owned(),
            model_id: "nested#variant".to_owned(),
        },
    ];

    for reference in &invalid {
        // Validation precedes the source read: a missing file still reports the ref error.
        let missing = path.with_file_name("absent.jsonc");
        let missing_error =
            model_section(&missing, reference, "any-revision", ModelSection::Settings)
                .map(|_| ())
                .unwrap_err();
        assert_eq!(
            missing_error.code,
            ErrorCode::ValidationFailed,
            "section validation must run before the source read"
        );

        for error in [
            model_editor(&path, reference).map(|_| ()).unwrap_err(),
            update_model(
                &path,
                reference,
                &model_editor(&path, &ModelRef::parse("custom_llm/nested/model").unwrap())
                    .unwrap()
                    .revision,
                ModelFields {
                    family: FieldOp::Clear,
                    ..ModelFields::default()
                },
            )
            .map(|_| ())
            .unwrap_err(),
            model_section(&path, reference, "any-revision", ModelSection::Variants)
                .map(|_| ())
                .unwrap_err(),
        ] {
            assert_eq!(error.code, ErrorCode::ValidationFailed);
        }
    }

    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        before,
        "no invalid ref may write"
    );
}

#[test]
fn headers_and_settings_distinguish_empty_object_null_and_clear() {
    let (_home, path) = seed();

    // Empty object replacement stays a present empty object, not a removal.
    let revision = provider_editor(&path, "custom_llm").unwrap().revision;
    update_provider(
        &path,
        "custom_llm",
        &revision,
        ProviderFields {
            headers: FieldOp::Replace {
                value: BTreeMap::new(),
            },
            ..ProviderFields::default()
        },
    )
    .unwrap();
    assert_eq!(provider(&path).get("headers"), Some(&json!({})));

    let reference = ModelRef::parse("custom_llm/nested/model").unwrap();
    let revision = model_editor(&path, &reference).unwrap().revision;
    update_model(
        &path,
        &reference,
        &revision,
        ModelFields {
            settings: FieldOp::Replace {
                value: BTreeMap::new(),
            },
            headers: FieldOp::Replace {
                value: BTreeMap::new(),
            },
            ..ModelFields::default()
        },
    )
    .unwrap();
    let model = nested_model(&path);
    assert_eq!(model.get("settings"), Some(&json!({})));
    assert_eq!(model.get("headers"), Some(&json!({})));

    // Clear removes the key entirely.
    let revision = model_editor(&path, &reference).unwrap().revision;
    update_model(
        &path,
        &reference,
        &revision,
        ModelFields {
            settings: FieldOp::Clear,
            headers: FieldOp::Clear,
            ..ModelFields::default()
        },
    )
    .unwrap();
    let model = nested_model(&path);
    assert_eq!(model.get("settings"), None);
    assert_eq!(model.get("headers"), None);

    let revision = provider_editor(&path, "custom_llm").unwrap().revision;
    update_provider(
        &path,
        "custom_llm",
        &revision,
        ProviderFields {
            headers: FieldOp::Clear,
            ..ProviderFields::default()
        },
    )
    .unwrap();
    assert_eq!(provider(&path).get("headers"), None);

    // Explicit null in a typed object field is accepted and written as null.
    let revision = model_editor(&path, &reference).unwrap().revision;
    update_model(
        &path,
        &reference,
        &revision,
        ModelFields {
            settings: FieldOp::Replace {
                value: BTreeMap::from([("nullable".to_owned(), Value::Null)]),
            },
            ..ModelFields::default()
        },
    )
    .unwrap();
    assert_eq!(
        nested_model(&path)
            .get("settings")
            .and_then(Value::as_object)
            .and_then(|settings| settings.get("nullable")),
        Some(&Value::Null),
        "nested settings null is accepted, not rejected or dropped"
    );
}

#[test]
fn malformed_cost_and_variant_replacements_are_rejected_without_writing() {
    let (_home, path) = seed();
    let reference = ModelRef::parse("custom_llm/nested/model").unwrap();
    let before = fs::read_to_string(&path).unwrap();

    for (label, payload) in [
        ("string cost", json!({"input": "1.5"})),
        ("missing id", json!([{ "settings": { "a": 1 } }])),
        ("numeric id", json!([{ "id": 1 }])),
    ] {
        let revision = model_editor(&path, &reference).unwrap().revision;
        let result = if label == "string cost" {
            serde_json::from_value::<ModelFields>(
                json!({ "cost": { "op": "replace", "value": payload } }),
            )
            .map(|fields| update_model(&path, &reference, &revision, fields).map(|_| ()))
        } else {
            serde_json::from_value::<ModelFields>(
                json!({ "variants": { "op": "replace", "value": payload } }),
            )
            .map(|fields| update_model(&path, &reference, &revision, fields).map(|_| ()))
        };
        assert!(
            result.is_err(),
            "{label} must be rejected at deserialization or validation"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), before, "{label} wrote");
    }

    // Negative cost is not validated today: it round-trips rather than being rejected.
    let revision = model_editor(&path, &reference).unwrap().revision;
    update_model(
        &path,
        &reference,
        &revision,
        ModelFields {
            cost: FieldOp::Replace {
                value: serde_json::from_value(json!({ "input": -1 })).unwrap(),
            },
            ..ModelFields::default()
        },
    )
    .unwrap();
    assert_eq!(
        nested_model(&path)
            .get("cost")
            .and_then(Value::as_object)
            .and_then(|cost| cost.get("input")),
        Some(&json!(-1.0)),
        "no positivity validation exists; negative cost round-trips"
    );
}

#[test]
fn clearing_package_is_allowed_because_update_does_not_require_one() {
    let (_home, path) = seed();
    let revision = provider_editor(&path, "custom_llm").unwrap().revision;

    update_provider(
        &path,
        "custom_llm",
        &revision,
        ProviderFields {
            package: FieldOp::Clear,
            ..ProviderFields::default()
        },
    )
    .unwrap();

    // update_provider only validates ids; the package-required rule lives in create_provider.
    assert_eq!(provider(&path).get("package"), None);
    assert_eq!(
        provider_editor(&path, "custom_llm")
            .unwrap()
            .summary
            .package,
        None
    );
}

#[test]
fn model_name_follows_the_normalized_id_only_when_name_is_not_preserved() {
    let (_home, path) = seed();
    let reference = ModelRef::parse("custom_llm/nested/model").unwrap();

    // Preserve keeps the original display name untouched.
    let revision = model_editor(&path, &reference).unwrap().revision;
    update_model(
        &path,
        &reference,
        &revision,
        ModelFields {
            family: FieldOp::Replace {
                value: "kept".into(),
            },
            ..ModelFields::default()
        },
    )
    .unwrap();
    assert_eq!(
        nested_model(&path).get("name").and_then(Value::as_str),
        Some("Nested Model"),
        "Preserve must not normalize the name"
    );

    // Replace with an arbitrary value is still overridden by the normalized model id.
    let revision = model_editor(&path, &reference).unwrap().revision;
    update_model(
        &path,
        &reference,
        &revision,
        ModelFields {
            name: FieldOp::Replace {
                value: "Typed Name".into(),
            },
            ..ModelFields::default()
        },
    )
    .unwrap();
    assert_eq!(
        nested_model(&path).get("name").and_then(Value::as_str),
        Some("nested/model"),
        "name must follow the normalized model id"
    );

    // Clear also normalizes rather than removing the key.
    let revision = model_editor(&path, &reference).unwrap().revision;
    update_model(
        &path,
        &reference,
        &revision,
        ModelFields {
            name: FieldOp::Clear,
            ..ModelFields::default()
        },
    )
    .unwrap();
    assert_eq!(
        nested_model(&path).get("name").and_then(Value::as_str),
        Some("nested/model"),
        "Clear must normalize, not delete"
    );
}

#[test]
fn provider_id_validation_precedes_any_read_in_all_provider_entry_points() {
    let (_home, path) = seed();
    let before = fs::read_to_string(&path).unwrap();
    let revision = provider_editor(&path, "custom_llm").unwrap().revision;
    let missing = path.with_file_name("absent.jsonc");

    for invalid in ["", "bad/id", "with space", "hash#id"] {
        // Unreadable path still reports the id error, so validation runs first.
        assert_eq!(
            provider_section(&missing, invalid, "any-revision", ProviderSection::Headers)
                .map(|_| ())
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed
        );
        for error in [
            provider_editor(&path, invalid).map(|_| ()).unwrap_err(),
            update_provider(
                &path,
                invalid,
                &revision,
                ProviderFields {
                    headers: FieldOp::Clear,
                    ..ProviderFields::default()
                },
            )
            .map(|_| ())
            .unwrap_err(),
            provider_section(&path, invalid, &revision, ProviderSection::ApiKey)
                .map(|_| ())
                .unwrap_err(),
        ] {
            assert_eq!(error.code, ErrorCode::ValidationFailed);
        }
    }

    assert_eq!(fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn canonical_rewrites_keep_secrets_metadata_and_revision_stable_when_nothing_changes() {
    let (_home, path) = seed();
    let reference = ModelRef::parse("custom_llm/nested/model").unwrap();
    let before = fs::read_to_string(&path).unwrap();
    let provider_revision = provider_editor(&path, "custom_llm").unwrap().revision;
    let model_revision = model_editor(&path, &reference).unwrap().revision;

    // All-Preserve updates are no-ops that still return a fresh in-memory revision.
    let provider = update_provider(
        &path,
        "custom_llm",
        &provider_revision,
        ProviderFields::default(),
    )
    .unwrap();
    assert_eq!(provider.summary.name, "custom_llm");
    assert!(provider.summary.has_api_key);
    let model = update_model(&path, &reference, &model_revision, ModelFields::default()).unwrap();
    assert_eq!(model.summary.name.as_deref(), Some("Nested Model"));

    assert_eq!(fs::read_to_string(&path).unwrap(), before);

    // Revisions are stable while path, content, and identity are unchanged.
    assert_eq!(
        provider_editor(&path, "custom_llm").unwrap().revision,
        provider_editor(&path, "custom_llm").unwrap().revision
    );
    assert_eq!(
        model_editor(&path, &reference).unwrap().revision,
        model_editor(&path, &reference).unwrap().revision
    );
    // Both editors hash the same file, so their revisions coincide: the revision is a
    // source fingerprint, not a per-summary token.
    assert_eq!(
        provider_editor(&path, "custom_llm").unwrap().revision,
        model_editor(&path, &reference).unwrap().revision
    );

    // Secret and metadata canaries survive the canonical no-op rewrite.
    let provider_json = fs::read_to_string(&path).unwrap();
    assert!(provider_json.contains("sk-canary-provider"));
    assert!(provider_json.contains("canary-base.api.com"));
    assert!(provider_json.contains("canary-static"));
    assert!(provider_json.contains("canary-vendor"));
    assert!(provider_json.contains("canary-model-header"));
}

/// `publish_with` runs `after_publish` exactly once, only after a successful
/// `replace_checked`, and returns the committed in-memory summary.
#[test]
fn publish_with_after_publish_runs_once_after_a_successful_replace() {
    let (_home, path) = seed();
    let snapshot = super::source(&path).unwrap();
    let mut document = JsoncDoc::parse(&snapshot.content).unwrap();
    document
        .patch(
            &["providers", "custom_llm", "package"],
            Some(json!("@pkg/republished")),
        )
        .unwrap();

    let calls = std::cell::Cell::new(0);
    let editor = super::publish_with(&path, snapshot, &document, "summary-token", || {
        calls.set(calls.get() + 1);
    })
    .unwrap();

    assert_eq!(calls.get(), 1, "after_publish runs exactly once");
    assert_eq!(editor.summary, "summary-token");
    assert_eq!(
        provider(&path).get("package").and_then(Value::as_str),
        Some("@pkg/republished")
    );
    // The returned revision describes the committed file, not the pre-write snapshot.
    assert_eq!(editor.revision, super::source(&path).unwrap().revision());
}

/// A no-op (`content == snapshot.content`) publish returns the unchanged revision without
/// rewriting the file, and never runs the hook: nothing was published.
#[test]
fn publish_with_noop_content_keeps_revision_and_skips_the_hook() {
    let (_home, path) = seed();
    let before = fs::read_to_string(&path).unwrap();
    let snapshot = super::source(&path).unwrap();
    let document = JsoncDoc::parse(&snapshot.content).unwrap();
    let expected_revision = snapshot.revision();

    let calls = std::cell::Cell::new(0);
    let editor = super::publish_with(&path, snapshot, &document, 7u8, || {
        calls.set(calls.get() + 1);
    })
    .unwrap();

    assert_eq!(
        calls.get(),
        0,
        "a no-op publish must not run the after-publish hook"
    );
    assert_eq!(editor.summary, 7);
    assert_eq!(editor.revision, expected_revision);
    assert_eq!(fs::read_to_string(&path).unwrap(), before);
}

/// An external writer between publish and re-read is reported as `Applied` and is never
/// overwritten or retried.
#[test]
fn publish_with_external_write_after_publish_reports_applied_and_is_not_retried() {
    let (_home, path) = seed();
    let snapshot = super::source(&path).unwrap();
    let mut document = JsoncDoc::parse(&snapshot.content).unwrap();
    document
        .patch(
            &["providers", "custom_llm", "package"],
            Some(json!("@pkg/from-us")),
        )
        .unwrap();

    let external = seeded().replace("@pkg/base", "@pkg/from-them");
    let calls = std::cell::Cell::new(0);
    let error = super::publish_with(&path, snapshot, &document, (), || {
        calls.set(calls.get() + 1);
        // Simulate a competing writer landing between publish and re-read.
        assert_eq!(fs::read_to_string(&path).unwrap(), document.content());
        fs::write(&path, &external).unwrap();
    })
    .map(|_| ())
    .unwrap_err();

    assert_eq!(calls.get(), 1, "no retry after the external write");
    assert_eq!(error.code, ErrorCode::ConfigurationFailed);
    assert!(
        matches!(
            error.outcome,
            Some(crate::error::MutationOutcome {
                disposition: crate::error::MutationDisposition::Applied
            })
        ),
        "a committed-then-unverifiable publish reports Applied"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), external);
    assert_ne!(external, document.content());
}

/// Failures before `replace_checked` never invoke the hook.
#[test]
fn publish_with_stale_snapshot_skips_the_hook_entirely() {
    let (_home, path) = seed();
    let snapshot = super::source(&path).unwrap();
    let document = JsoncDoc::parse(&snapshot.content).unwrap();

    // Mutate the file so the captured snapshot's revision no longer matches.
    fs::write(&path, seeded().replace("@pkg/base", "@pkg/moved-on")).unwrap();
    let calls = std::cell::Cell::new(0);
    let error = super::publish_with(&path, snapshot, &document, (), || {
        calls.set(calls.get() + 1);
    })
    .map(|_| ())
    .unwrap_err();

    assert_eq!(calls.get(), 0, "no publish attempted, no hook");
    assert_eq!(error.code, ErrorCode::ConfigurationFailed);
}

#[test]
fn publish_with_source_removed_by_hook_stays_absent_without_recreation_or_retry() {
    let (_home, path) = seed();
    let snapshot = super::source(&path).unwrap();
    let mut document = JsoncDoc::parse(&snapshot.content).unwrap();
    document
        .patch(
            &["providers", "custom_llm", "package"],
            Some(json!("@pkg/from-us")),
        )
        .unwrap();

    let calls = std::cell::Cell::new(0);
    let error = super::publish_with(&path, snapshot, &document, (), || {
        calls.set(calls.get() + 1);
        fs::remove_file(&path).unwrap();
    })
    .map(|_| ())
    .unwrap_err();

    assert_eq!(calls.get(), 1);
    assert_eq!(error.code, ErrorCode::NotFound);
    assert!(matches!(
        error.outcome,
        Some(crate::error::MutationOutcome {
            disposition: crate::error::MutationDisposition::Applied
        })
    ));
    assert!(!path.exists(), "no recreation after a removed source");
    assert_eq!(calls.get(), 1, "no retry after the readback failure");
}

#[test]
fn create_provider_bootstraps_an_absent_file_and_keeps_unrelated_jsonc_intact() {
    let home = tmp_home();
    let path = home.path().join("opencode.jsonc");
    let mut fields = ProviderFields {
        package: FieldOp::Replace {
            value: "@pkg/created".into(),
        },
        ..ProviderFields::default()
    };
    let mut api_key = BTreeMap::new();
    api_key.insert("x".to_owned(), "y".to_owned());
    fields.headers = FieldOp::Replace { value: api_key };

    let editor = super::create_provider(&path, "custom_new", fields).unwrap();
    assert_eq!(editor.summary.name, "custom_new");
    assert!(editor.summary.package.is_none());
    assert!(editor.summary.has_package);

    let created = fs::read_to_string(&path).unwrap();
    assert!(created.contains("@pkg/created"));
    assert!(
        document(&path).get("$schema").is_some(),
        "bootstrap writes the schema header"
    );
    // The returned revision matches the created file.
    assert_eq!(editor.revision, super::source(&path).unwrap().revision());

    // An existing file keeps its unrelated secrets, comments, and trailing content.
    let existing = tmp_home();
    let existing_path = existing.path().join("opencode.jsonc");
    let original = r#"{
  // keep this comment
  "providers": {
    "custom_existing": {
      "package": "@pkg/existing",
      "settings": { "apiKey": "sk-unrelated-secret" }
    }
  },
  "other": { "keep": true }
}
"#;
    fs::write(&existing_path, original).unwrap();
    super::create_provider(
        &existing_path,
        "custom_new",
        ProviderFields {
            package: FieldOp::Replace {
                value: "@pkg/second".into(),
            },
            ..ProviderFields::default()
        },
    )
    .unwrap();
    let updated = fs::read_to_string(&existing_path).unwrap();
    assert!(updated.contains("// keep this comment"));
    assert!(updated.contains("sk-unrelated-secret"));
    assert!(updated.contains("\"keep\": true"));
    assert!(updated.contains("@pkg/second"));
}

#[test]
fn create_provider_requires_a_package_and_rejects_duplicates_and_invalid_ids_without_writing() {
    let home = tmp_home();
    let path = home.path().join("opencode.jsonc");

    // Absent package, blank package, and Preserve are all rejected before any write.
    for (label, package) in [
        ("omitted", FieldOp::Preserve),
        ("blank", FieldOp::Replace { value: "  ".into() }),
    ] {
        let error = super::create_provider(
            &path,
            "custom_new",
            ProviderFields {
                package,
                ..ProviderFields::default()
            },
        )
        .map(|_| ())
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::ValidationFailed, "{label}");
        assert!(!path.exists(), "{label} must not create the file");
    }

    // Invalid provider ids are rejected before the bootstrap write too.
    for invalid in ["", "bad/id", "with space", "hash#id"] {
        let error = super::create_provider(
            &path,
            invalid,
            ProviderFields {
                package: FieldOp::Replace {
                    value: "@pkg/x".into(),
                },
                ..ProviderFields::default()
            },
        )
        .map(|_| ())
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::ValidationFailed);
        assert!(!path.exists());
    }

    // A duplicate provider name is rejected against the existing file and leaves it untouched.
    fs::write(&path, seeded()).unwrap();
    let before = fs::read_to_string(&path).unwrap();
    let error = super::create_provider(
        &path,
        "custom_llm",
        ProviderFields {
            package: FieldOp::Replace {
                value: "@pkg/dup".into(),
            },
            ..ProviderFields::default()
        },
    )
    .map(|_| ())
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::ValidationFailed);
    assert_eq!(fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn create_model_normalizes_name_and_applies_omitted_clear_and_nested_replacements() {
    let (_home, path) = seed();
    let reference = ModelRef::parse("custom_llm/fresh/model").unwrap();

    let editor = super::create_model(
        &path,
        &reference,
        ModelFields {
            disabled: FieldOp::Replace { value: false },
            settings: FieldOp::Replace {
                value: BTreeMap::from([
                    ("zero".to_owned(), json!(0)),
                    ("flag".to_owned(), json!(false)),
                    ("none".to_owned(), Value::Null),
                ]),
            },
            cost: FieldOp::Replace {
                value: serde_json::from_value(json!({ "input": 0 })).unwrap(),
            },
            headers: FieldOp::Clear,
            variants: FieldOp::Clear,
            ..ModelFields::default()
        },
    )
    .unwrap();

    assert_eq!(editor.summary.id, "fresh/model");
    // The created model's name is always the normalized model id.
    assert_eq!(editor.summary.name.as_deref(), Some("fresh/model"));

    let model = document(&path)
        .get("providers")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get("custom_llm"))
        .and_then(|provider| provider.get("models"))
        .and_then(Value::as_object)
        .and_then(|models| models.get("fresh/model"))
        .cloned()
        .unwrap();
    assert_eq!(
        model.get("name").and_then(Value::as_str),
        Some("fresh/model")
    );
    assert_eq!(model.get("disabled"), Some(&json!(false)));
    assert_eq!(
        model
            .get("settings")
            .and_then(Value::as_object)
            .and_then(|settings| settings.get("zero")),
        Some(&json!(0))
    );
    assert_eq!(
        model
            .get("settings")
            .and_then(Value::as_object)
            .and_then(|settings| settings.get("flag")),
        Some(&json!(false))
    );
    assert_eq!(
        model
            .get("settings")
            .and_then(Value::as_object)
            .and_then(|settings| settings.get("none")),
        Some(&Value::Null)
    );
    // Clear on an omitted-on-create section leaves the key absent.
    assert!(!model.as_object().unwrap().contains_key("headers"));
    assert!(!model.as_object().unwrap().contains_key("variants"));
    // Unrelated provider content survives.
    assert_eq!(
        provider(&path).get("package").and_then(Value::as_str),
        Some("@pkg/base")
    );
}

#[test]
fn create_model_rejects_duplicates_unknown_providers_and_invalid_ids_without_writing() {
    let (_home, path) = seed();
    let before = fs::read_to_string(&path).unwrap();

    // Duplicate model id.
    assert_eq!(
        super::create_model(
            &path,
            &ModelRef::parse("custom_llm/nested/model").unwrap(),
            ModelFields::default(),
        )
        .map(|_| ())
        .unwrap_err()
        .code,
        ErrorCode::ValidationFailed
    );

    // Non-custom provider.
    assert_eq!(
        super::create_model(
            &path,
            &ModelRef::parse("unknown_provider/anything").unwrap(),
            ModelFields::default(),
        )
        .map(|_| ())
        .unwrap_err()
        .code,
        ErrorCode::ValidationFailed
    );

    // Invalid ids, including a directly constructed one that bypasses parse().
    for reference in [
        ModelRef {
            provider_id: "custom_llm".to_owned(),
            model_id: String::new(),
        },
        ModelRef {
            provider_id: "custom_llm".to_owned(),
            model_id: "with space".to_owned(),
        },
        ModelRef {
            provider_id: String::new(),
            model_id: "model".to_owned(),
        },
    ] {
        assert_eq!(
            super::create_model(&path, &reference, ModelFields::default())
                .map(|_| ())
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed
        );
    }

    assert_eq!(fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn masked_placeholders_are_rejected_at_any_depth_without_writing() {
    let (_home, path) = seed();
    let before = fs::read_to_string(&path).unwrap();
    let provider_revision = super::provider_editor(&path, "custom_llm")
        .unwrap()
        .revision;
    let reference = ModelRef::parse("custom_llm/nested/model").unwrap();
    let model_revision = model_editor(&path, &reference).unwrap().revision;

    // Exact mask strings mean the credential was never disclosed; nothing may be saved, at any depth.
    for mask in ["********", "••••••••"] {
        // Provider surface: top-level string fields only.
        for (label, fields) in [
            (
                "package",
                ProviderFields {
                    package: super::FieldOp::Replace {
                        value: mask.to_owned(),
                    },
                    ..ProviderFields::default()
                },
            ),
            (
                "api key",
                ProviderFields {
                    api_key: super::FieldOp::Replace {
                        value: mask.to_owned(),
                    },
                    ..ProviderFields::default()
                },
            ),
            (
                "headers value",
                ProviderFields {
                    headers: super::FieldOp::Replace {
                        value: BTreeMap::from([("Authorization".to_owned(), mask.to_owned())]),
                    },
                    ..ProviderFields::default()
                },
            ),
        ] {
            let error = super::update_provider(&path, "custom_llm", &provider_revision, fields)
                .map(|_| ())
                .unwrap_err();
            assert_eq!(
                error.code,
                ErrorCode::ValidationFailed,
                "provider {label} {mask}"
            );
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                before,
                "provider {label} {mask}"
            );
        }

        // Model surface: objects, arrays, and variants nest arbitrary user data.
        for (label, fields) in [
            (
                "nested settings value",
                ModelFields {
                    settings: super::FieldOp::Replace {
                        value: BTreeMap::from([("deeper".to_owned(), json!({ "token": mask }))]),
                    },
                    ..ModelFields::default()
                },
            ),
            (
                "array member",
                ModelFields {
                    settings: super::FieldOp::Replace {
                        value: BTreeMap::from([("list".to_owned(), json!(["ok", mask]))]),
                    },
                    ..ModelFields::default()
                },
            ),
            (
                "variant payload",
                ModelFields {
                    variants: super::FieldOp::Replace {
                        value: vec![
                            serde_json::from_value(
                                json!({ "id": "safe", "body": { "token": "fine" } }),
                            )
                            .unwrap(),
                            serde_json::from_value(
                                json!({ "id": "fast", "settings": { "token": mask } }),
                            )
                            .unwrap(),
                        ],
                    },
                    ..ModelFields::default()
                },
            ),
        ] {
            let error = super::update_model(&path, &reference, &model_revision, fields)
                .map(|_| ())
                .unwrap_err();
            assert_eq!(
                error.code,
                ErrorCode::ValidationFailed,
                "model {label} {mask}"
            );
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                before,
                "model {label} {mask}"
            );
        }

        // Creation rejects the same values and leaves an absent source absent.
        let fresh = _home.path().join("fresh.jsonc");
        let error = super::create_provider(
            &fresh,
            "custom_masked",
            ProviderFields {
                package: super::FieldOp::Replace {
                    value: mask.to_owned(),
                },
                ..ProviderFields::default()
            },
        )
        .map(|_| ())
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::ValidationFailed, "create {mask}");
        assert!(!fresh.exists(), "create {mask} must not write");
    }

    // Legitimate values that merely contain asterisks are not masks: exact match only, no substring rule.
    super::update_provider(
        &path,
        "custom_llm",
        &provider_revision,
        ProviderFields {
            package: super::FieldOp::Replace {
                value: "@pkg/star*name".to_owned(),
            },
            headers: super::FieldOp::Replace {
                value: BTreeMap::from([("X-Glob".to_owned(), "a*b".to_owned())]),
            },
            ..ProviderFields::default()
        },
    )
    .unwrap();
    // The provider write changed the file, so the model editor must re-read before its own update.
    let model_revision = model_editor(&path, &reference).unwrap().revision;
    super::update_model(
        &path,
        &reference,
        &model_revision,
        ModelFields {
            settings: super::FieldOp::Replace {
                value: BTreeMap::from([
                    ("glob".to_owned(), json!("src/**/*.ts")),
                    ("stars".to_owned(), json!("***")),
                    ("bold".to_owned(), json!("use **bold** text")),
                ]),
            },
            ..ModelFields::default()
        },
    )
    .unwrap();

    let provider = provider(&path);
    assert_eq!(
        provider.get("package").and_then(Value::as_str),
        Some("@pkg/star*name")
    );
    assert_eq!(
        provider
            .get("headers")
            .and_then(Value::as_object)
            .and_then(|headers| headers.get("X-Glob")),
        Some(&json!("a*b"))
    );
    let settings = nested_model(&path)
        .get("settings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap();
    assert_eq!(settings.get("glob"), Some(&json!("src/**/*.ts")));
    assert_eq!(settings.get("stars"), Some(&json!("***")));
    assert_eq!(settings.get("bold"), Some(&json!("use **bold** text")));
}

#[test]
fn rename_model_moves_key_forces_name_and_applies_fields() {
    let home = home();
    let path = home.path().join("opencode.jsonc");
    write_source(&path);
    let ref_ = model_ref();
    let revision = model_editor(&path, &ref_).unwrap().revision;

    let result = rename_model(
        &path,
        &ref_,
        "renamed/model",
        &revision,
        ModelFields {
            family: FieldOp::Replace { value: "new-family".to_owned() },
            ..ModelFields::default()
        },
    )
    .unwrap();

    // Editor summary reflects the new ID and new name.
    assert_eq!(result.summary.id, "renamed/model");
    assert_eq!(result.summary.name.as_deref(), Some("renamed/model"));

    let doc = raw(&path);
    let models = doc
        .get("providers").and_then(Value::as_object)
        .and_then(|p| p.get("custom_llm"))
        .and_then(|p| p.get("models"))
        .and_then(Value::as_object)
        .unwrap();

    // New key present, old key absent.
    assert!(models.contains_key("renamed/model"), "new key must exist");
    assert!(!models.contains_key("nested/model"), "old key must be gone");

    let m = models.get("renamed/model").unwrap();
    // name tracks the new key regardless of field op.
    assert_eq!(m.get("name").and_then(Value::as_str), Some("renamed/model"));
    // Applied field is present.
    assert_eq!(m.get("family").and_then(Value::as_str), Some("new-family"));
    // Unrelated fields are preserved (settings from source fixture).
    assert_eq!(m.get("disabled"), Some(&json!(true)));
}

#[test]
fn rename_model_noop_id_still_applies_fields_and_forces_name() {
    let home = home();
    let path = home.path().join("opencode.jsonc");
    write_source(&path);
    let ref_ = model_ref();
    let revision = model_editor(&path, &ref_).unwrap().revision;

    let result = rename_model(
        &path,
        &ref_,
        "nested/model",   // same ID
        &revision,
        ModelFields {
            family: FieldOp::Replace { value: "same-id-family".to_owned() },
            ..ModelFields::default()
        },
    )
    .unwrap();

    assert_eq!(result.summary.id, "nested/model");
    assert_eq!(result.summary.name.as_deref(), Some("nested/model"));

    let m = model_json(&path);
    assert_eq!(m.get("name").and_then(Value::as_str), Some("nested/model"));
    assert_eq!(m.get("family").and_then(Value::as_str), Some("same-id-family"));
}

#[test]
fn rename_model_rejects_collision_without_writing() {
    let home = home();
    let path = home.path().join("opencode.jsonc");
    // Seed a file with two models so we can collide.
    fs::write(
        &path,
        r#"{
  "providers": {
    "custom_llm": {
      "package": "@pkg/base",
      "models": {
        "model-a": { "name": "model-a" },
        "model-b": { "name": "model-b" }
      }
    }
  }
}"#,
    )
    .unwrap();
    let before = fs::read_to_string(&path).unwrap();
    let ref_ = ModelRef::parse("custom_llm/model-a").unwrap();
    let revision = model_editor(&path, &ref_).unwrap().revision;

    let result = rename_model(
        &path,
        &ref_,
        "model-b",   // collision
        &revision,
        ModelFields::default(),
    );

    let err = match result {
        Err(e) => e,
        Ok(_) => panic!("expected collision to be rejected"),
    };

    assert_eq!(err.code, ErrorCode::ValidationFailed);
    // File must be unchanged.
    assert_eq!(fs::read_to_string(&path).unwrap(), before);
}
