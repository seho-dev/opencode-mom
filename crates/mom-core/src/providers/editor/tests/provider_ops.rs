use super::*;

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
