use super::*;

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
            family: FieldOp::Replace {
                value: "new-family".to_owned(),
            },
            ..ModelFields::default()
        },
    )
    .unwrap();

    // Editor summary reflects the new ID and new name.
    assert_eq!(result.summary.id, "renamed/model");
    assert_eq!(result.summary.name.as_deref(), Some("renamed/model"));

    let doc = raw(&path);
    let models = doc
        .get("providers")
        .and_then(Value::as_object)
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
        "nested/model", // same ID
        &revision,
        ModelFields {
            family: FieldOp::Replace {
                value: "same-id-family".to_owned(),
            },
            ..ModelFields::default()
        },
    )
    .unwrap();

    assert_eq!(result.summary.id, "nested/model");
    assert_eq!(result.summary.name.as_deref(), Some("nested/model"));

    let m = model_json(&path);
    assert_eq!(m.get("name").and_then(Value::as_str), Some("nested/model"));
    assert_eq!(
        m.get("family").and_then(Value::as_str),
        Some("same-id-family")
    );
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
        "model-b", // collision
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
