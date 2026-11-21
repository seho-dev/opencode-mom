use super::*;
use crate::opencode::token_usage::tests::{connection, healthy_response, respond, FakeApi};

#[test]
fn variant_projection_exposes_only_ids_and_never_variant_payloads() {
    let home = std::env::temp_dir().join(format!("mom-models-{}", uuid::Uuid::new_v4()));
    let paths = ConfigPaths::for_home(&home);
    std::fs::create_dir_all(paths.opencode_file().parent().unwrap()).unwrap();
    // Each variant carries a distinct canary in settings, headers, and body plus an options block.
    std::fs::write(
        paths.opencode_file(),
        br#"{"providers":{"custom":{"models":{"withvariants":{"id":"withvariants","name":"Variants","variants":[
{"id":"alpha","settings":{"secret":"canary-settings-alpha"},"headers":{"Authorization":"canary-header-alpha"},"body":{"token":"canary-body-alpha"},"options":{"apiKey":"canary-options-alpha"}},
{"id":"beta","settings":{"secret":"canary-settings-beta"},"headers":{"X-Api-Key":"canary-header-beta"},"body":{"token":"canary-body-beta"},"options":{"apiKey":"canary-options-beta"}}
]},"nosinglechars":{"id":"nosinglechars","name":"No Variants"},"emptyvariants":{"id":"emptyvariants","name":"Empty","variants":[]}}}}}"#,
    )
    .unwrap();

    let api = FakeApi::new(|target, stream| {
        if target == "/api/info" {
            healthy_response(stream);
        } else {
            assert!(target.starts_with("/api/model"));
            respond(
                stream,
                200,
                "",
                br#"{"location":{"directory":"/fixture"},"data":[]}"#,
            );
        }
    });
    let connection = connection(&api);

    let catalog = super::list_models(
        &paths,
        None,
        &connection,
        Instant::now() + Duration::from_secs(1),
    )
    .unwrap();
    assert_eq!(catalog.len(), 3);

    let by_ref = |model_ref: &str| {
        catalog
            .iter()
            .find(|entry| entry.model_ref == model_ref)
            .unwrap_or_else(|| panic!("missing {model_ref}"))
    };

    let variants = by_ref("custom/withvariants")
        .variants
        .as_ref()
        .expect("variants present");
    assert_eq!(
        variants,
        &serde_json::json!([{ "id": "alpha" }, { "id": "beta" }]),
        "only ids survive projection, in source order"
    );

    // Absent variants stay absent rather than becoming an empty array.
    assert!(by_ref("custom/nosinglechars").variants.is_none());
    // An explicitly empty variant list is preserved as an empty array.
    assert_eq!(
        by_ref("custom/emptyvariants").variants.as_ref(),
        Some(&serde_json::json!([]))
    );

    // No canary from any variant section may reach the serialized catalog.
    let serialized = serde_json::to_string(&catalog).unwrap();
    for canary in [
        "canary-settings-alpha",
        "canary-header-alpha",
        "canary-body-alpha",
        "canary-options-alpha",
        "canary-settings-beta",
        "canary-header-beta",
        "canary-body-beta",
        "canary-options-beta",
        "Authorization",
        "X-Api-Key",
        "apiKey",
        "settings",
        "headers",
        "body",
        "options",
    ] {
        assert!(
            !serialized.contains(canary),
            "catalog leaked variant payload fragment {canary}"
        );
    }
    assert!(serialized.contains("\"alpha\"") && serialized.contains("\"beta\""));

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn model_route_uses_provider_model_identity_and_preserves_disabled_config_metadata() {
    let home = std::env::temp_dir().join(format!("mom-models-{}", uuid::Uuid::new_v4()));
    let paths = ConfigPaths::for_home(&home);
    std::fs::create_dir_all(paths.opencode_file().parent().unwrap()).unwrap();
    std::fs::write(paths.opencode_file(), br#"{"providers":{"custom":{"models":{"disabled":{"id":"disabled","name":"Configured disabled","disabled":true,"limit":{"context":123}}}}}}"#).unwrap();
    let api = FakeApi::new(|target, stream| {
        if target == "/api/info" {
            healthy_response(stream);
        } else {
            assert!(target.starts_with("/api/model"));
            respond(stream, 200, "", br#"{"location":{"directory":"/fixture"},"data":[{"id":"unrelated","providerID":"api","modelID":"enabled","enabled":true},{"id":"other","providerID":"api","modelID":"disabled","enabled":false}]}"#);
        }
    });
    let connection = connection(&api);
    let catalog = list_models(
        &paths,
        None,
        &connection,
        Instant::now() + Duration::from_secs(1),
    )
    .unwrap();
    assert_eq!(
        catalog
            .iter()
            .map(|model| model.model_ref.as_str())
            .collect::<Vec<_>>(),
        ["api/enabled", "custom/disabled"]
    );
    assert_eq!(catalog[1].name, "Configured disabled");
    assert_eq!(catalog[1].limit.as_ref().unwrap()["context"], 123);
    assert_eq!(
        list_models(
            &paths,
            Some("custom"),
            &connection,
            Instant::now() + Duration::from_secs(1)
        )
        .unwrap()
        .len(),
        1
    );
    std::fs::remove_dir_all(home).unwrap();
}
