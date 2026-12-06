use super::*;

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

