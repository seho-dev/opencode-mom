use super::*;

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
