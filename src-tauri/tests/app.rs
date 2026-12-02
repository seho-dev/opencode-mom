use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use mom_core::groups;
use opencode_mom_tauri::agents::{AgentCreate, AgentMutation, AgentStorage};
use opencode_mom_tauri::document::write_file;
use opencode_mom_tauri::error::ErrorCode;
use opencode_mom_tauri::models::{
    AgentModelBinding, AppConfig, AppSelectionState, GroupType, ModelDef, ModelGroup,
    OmoCategoryMapping, ProviderDef, ProviderSettings,
};
use opencode_mom_tauri::paths::ConfigPaths;
use opencode_mom_tauri::providers;
use time::OffsetDateTime;
use uuid::Uuid;

struct TestHome {
    root: PathBuf,
    paths: ConfigPaths,
}

impl Drop for TestHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn temp_home(name: &str) -> TestHome {
    let root = std::env::temp_dir().join(format!(
        "opencode-mom-test-{name}-{}-{}",
        std::process::id(),
        Uuid::new_v4().simple()
    ));
    fs::create_dir_all(&root).unwrap();
    let paths = ConfigPaths::for_home(&root);
    TestHome { root, paths }
}

fn provider(id: &str, models: &[&str]) -> ProviderDef {
    ProviderDef {
        name: id.to_owned(),
        package: Some("@opencode/ai/providers/openai-compatible".to_owned()),
        settings: None,
        headers: None,
        models: models
            .iter()
            .map(|model_id| ((*model_id).to_owned(), model_def(model_id)))
            .collect(),
    }
}

fn model_def(id: &str) -> ModelDef {
    serde_json::from_value(serde_json::json!({ "id": id })).unwrap()
}

fn binding(agent: &str, model: &str) -> AgentModelBinding {
    AgentModelBinding {
        agent_name: agent.to_owned(),
        model_ref: model.to_owned(),
        variant: None,
    }
}

fn group(group_type: GroupType, name: &str) -> ModelGroup {
    ModelGroup {
        id: Uuid::new_v4(),
        name: name.to_owned(),
        description: String::new(),
        group_type,
        open_code_agent_overrides: Vec::new(),
        slim_agent_overrides: None,
        omo_agent_overrides: None,
        omo_category_mappings: None,
        slim_agent_config: None,
        is_enabled: true,
        updated_at: OffsetDateTime::now_utc(),
    }
}

fn load_config(home: &TestHome) -> AppConfig {
    let content = fs::read_to_string(home.paths.config_file()).unwrap();
    serde_json::from_str(&content).unwrap()
}

fn write_opencode(home: &TestHome) {
    let path = home.paths.opencode_file();
    write_file(
        &path,
        br#"{
  "$schema": "https://opencode.ai/config.json",
  "agents": {
    "reviewer": { "model": "acme/old" }
  },
  "providers": {
    "acme": {
      "name": "Acme",
      "models": {
        "old": { "name": "Old" },
        "new": { "name": "New" },
        "fast": { "name": "Fast" },
        "slow": { "name": "Slow" }
      }
    }
  }
}
"#,
    )
    .unwrap();
}

#[test]
fn provider_crud_round_trip() {
    let home = temp_home("providers");
    let opencode = home.paths.opencode_file();

    let created =
        providers::create_provider(&opencode, provider("acme", &["fast", "slow"])).unwrap();
    assert_eq!(created.name, "acme");
    let listed = providers::list_providers(&opencode).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].models.len(), 2);

    // Duplicate create fails.
    let error = providers::create_provider(&opencode, provider("acme", &[])).unwrap_err();
    assert_eq!(error.code, ErrorCode::ValidationFailed);

    // Model CRUD.
    let mut model = model_def("turbo");
    model.name = Some("Turbo".to_owned());
    providers::create_model(&opencode, "acme", model).unwrap();
    let mut updated = model_def("turbo");
    updated.name = Some("Turbo v2".to_owned());
    providers::update_model(
        &opencode,
        &providers::ModelRef::new("acme", "turbo").unwrap(),
        updated,
    )
    .unwrap();
    let acme = providers::get_provider(&opencode, "acme").unwrap();
    // The model id is the source of truth for `name` after the provider refactor.
    assert_eq!(acme.models["turbo"].name.as_deref(), Some("turbo"));

    // Updating a model preserves arbitrary nested JSON nulls in settings while omitting absent optional blocks
    let mut model_with_null = model_def("turbo");
    model_with_null.settings = Some(
        [("keep_null".to_owned(), serde_json::Value::Null)]
            .into_iter()
            .collect(),
    );
    providers::update_model(
        &opencode,
        &providers::ModelRef::new("acme", "turbo").unwrap(),
        model_with_null,
    )
    .unwrap();
    let doc_updated = opencode_mom_tauri::document::JsoncDoc::read(
        &opencode,
        opencode_mom_tauri::document::OPENCODE_SCHEMA,
    )
    .unwrap();
    let turbo_raw = &doc_updated.raw()["providers"]["acme"]["models"]["turbo"];
    assert_eq!(turbo_raw["settings"]["keep_null"], serde_json::Value::Null);
    assert!(turbo_raw.get("cost").is_none());
    assert!(turbo_raw.get("limit").is_none());

    providers::delete_model(
        &opencode,
        &providers::ModelRef::new("acme", "turbo").unwrap(),
    )
    .unwrap();
    assert!(!providers::get_provider(&opencode, "acme")
        .unwrap()
        .models
        .contains_key("turbo"));

    // Delete with models is blocked.
    let error = providers::delete_provider(&opencode, "acme").unwrap_err();
    assert_eq!(error.code, ErrorCode::ValidationFailed);

    // apiKey round-trips across IPC as-is (no redaction).
    let mut secret = provider("secretco", &[]);
    secret.settings = Some(ProviderSettings {
        api_key: Some("super-secret".to_owned()),
        base_url: None,
    });
    providers::create_provider(&opencode, secret).unwrap();
    assert_eq!(
        providers::get_provider(&opencode, "secretco")
            .unwrap()
            .settings
            .unwrap()
            .api_key
            .as_deref(),
        Some("super-secret")
    );
    let mut rotated = providers::get_provider(&opencode, "secretco").unwrap();
    rotated.settings.as_mut().unwrap().api_key = Some("new-secret".to_owned());
    providers::update_provider(&opencode, rotated).unwrap();
    assert_eq!(
        providers::get_provider(&opencode, "secretco")
            .unwrap()
            .settings
            .unwrap()
            .api_key
            .as_deref(),
        Some("new-secret")
    );

    // Model create/update does not serialize absent optional fields as null,
    // preserves 0, false, and keeps nested JSON nulls in settings.
    let complex_model = serde_json::from_value::<ModelDef>(serde_json::json!({
        "id": "precise",
        "family": "family-x",
        "disabled": false,
        "capabilities": {
            "tools": false
        },
        "cost": {
            "input": 0.0,
            "output": 0.0
        },
        "limit": {
            "context": 0
        },
        "settings": {
            "arbitrary_null": null,
            "temperature": 0.0
        }
    }))
    .unwrap();
    providers::create_model(&opencode, "acme", complex_model).unwrap();

    let doc = opencode_mom_tauri::document::JsoncDoc::read(
        &opencode,
        opencode_mom_tauri::document::OPENCODE_SCHEMA,
    )
    .unwrap();
    let raw_model = &doc.raw()["providers"]["acme"]["models"]["precise"];

    // Absent optional blocks and fields are omitted, not serialized as null
    assert!(raw_model.get("headers").is_none());
    assert!(raw_model.get("variants").is_none());
    assert!(raw_model["capabilities"].get("input").is_none());
    assert!(raw_model["capabilities"].get("output").is_none());
    assert!(raw_model["cost"].get("cache").is_none());
    assert!(raw_model["limit"].get("output").is_none());

    // 0 and false are preserved
    assert_eq!(raw_model["disabled"], serde_json::Value::Bool(false));
    assert_eq!(
        raw_model["capabilities"]["tools"],
        serde_json::Value::Bool(false)
    );
    assert_eq!(
        raw_model["cost"]["input"],
        serde_json::Value::Number(serde_json::Number::from_f64(0.0).unwrap())
    );
    assert_eq!(
        raw_model["limit"]["context"],
        serde_json::Value::Number(serde_json::Number::from(0))
    );

    // Arbitrary nested null in settings remains untouched
    assert_eq!(
        raw_model["settings"]["arbitrary_null"],
        serde_json::Value::Null
    );

    // ProviderDef wire omission test: absent optional package, settings, and headers are omitted
    let bare_provider = ProviderDef {
        name: "bare".to_owned(),
        package: None,
        settings: None,
        headers: None,
        models: BTreeMap::new(),
    };
    let serialized_bare = serde_json::to_value(&bare_provider).unwrap();
    assert_eq!(serialized_bare["name"], "bare");
    assert!(serialized_bare.get("package").is_none());
    assert!(serialized_bare.get("settings").is_none());
    assert!(serialized_bare.get("headers").is_none());
}

#[test]
fn concurrent_model_creates_serialize_instead_of_losing_updates() {
    use std::sync::{Arc, Barrier as SyncBarrier};

    // The write lock lives in the shared use case, not in the editor layer: driving the use case is
    // what proves serialization. A revision-checked save would reject a lost race with "changed during
    // save", so any such error here means the lock failed to serialize the writers.
    let home = temp_home("config-write-lock-serialize");
    let path = home.paths.opencode_file();
    write_file(
        &path,
        br#"{ "providers": { "acme": { "name": "Acme", "models": {} } } }"#,
    )
    .unwrap();

    let writers = 8;
    let start = Arc::new(SyncBarrier::new(writers));
    let handles: Vec<_> = (0..writers)
        .map(|index| {
            let start = Arc::clone(&start);
            let paths = home.paths.clone();
            std::thread::spawn(move || {
                // Released together: overlap is maximal, every writer aims at the same file.
                start.wait();
                mom_core::use_cases::create_model_fields(
                    &paths,
                    &providers::ModelRef::parse(&format!("acme/model{index}")).unwrap(),
                    providers::editor::ModelFields {
                        name: providers::editor::FieldOp::Replace {
                            value: format!("Model {index}"),
                        },
                        ..Default::default()
                    },
                )
            })
        })
        .collect();

    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    for result in results {
        // No "changed during save": the lock serialized every read-modify-write.
        result.expect("concurrent command must not lose the race on the shared config file");
    }

    let provider = providers::get_provider(&home.paths.opencode_file(), "acme").unwrap();
    let mut ids: Vec<_> = provider.models.keys().cloned().collect();
    ids.sort();
    assert_eq!(
        ids,
        (0..writers)
            .map(|i| format!("model{i}"))
            .collect::<Vec<_>>(),
        "serialized writes must not lose any model"
    );
}

#[test]
fn provider_and_model_deletion_leave_unrelated_jsonc_and_secrets_intact() {
    let home = temp_home("delete-preserves-unrelated");
    let path = home.paths.opencode_file();
    // Comments, key order, an unrelated provider with a secret, and a shared agent reference.
    let original = r#"{
  // Comments and spelling must survive an unrelated deletion.
  "agents": {"reviewer": {"model": "acme/gone"}},
  "providers": {
    "acme": {"name": "Acme", "models": {"gone": {"name": "Gone"}, "keep": {"name": "Keep"}}},
    "other": {"name": "Other", "settings": {"apiKey": "sk-canary-delete"}, "models": {}}
  },
  "theme": "dark"
}"#;
    write_file(&path, original.as_bytes()).unwrap();

    // A referenced model is blocked by references, not silently removed with its agent binding.
    let blocked = providers::delete_model_guarded(&home.paths, "acme/gone").unwrap_err();
    assert_eq!(blocked.code, ErrorCode::ReferencesBlocked);
    assert_eq!(fs::read_to_string(&path).unwrap(), original);

    // An invalid ModelRef is rejected before the source is touched.
    let invalid = providers::delete_model_guarded(&home.paths, "no-separator").unwrap_err();
    assert_eq!(invalid.code, ErrorCode::ValidationFailed);
    assert_eq!(fs::read_to_string(&path).unwrap(), original);

    // Deleting an unrelated provider keeps every other byte-level artifact: comment, secret, agent.
    providers::delete_provider_guarded(&home.paths, "other").unwrap();
    let after = fs::read_to_string(&path).unwrap();
    assert!(after.contains("Comments and spelling must survive"));
    assert!(!after.contains("\"other\""));
    assert!(!after.contains("sk-canary-delete"));
    assert!(after.contains("\"reviewer\""));
    assert!(after.contains("acme/gone"));
}

#[test]
fn delete_agent_waits_for_config_write_lock() {
    use std::sync::mpsc;
    use std::time::Duration;

    // The guarded deletion must wait for the shared `config_write_lock`.
    // While the lock is held the worker must not report completion inside a bounded window. This is an
    // observation, not proof of lock blocking: the OS scheduler may simply not have run the worker yet.
    // Bounded non-completion is unavoidable from outside the critical section; the complementary check
    // is that the same command completes after release, tying the wait to the lock instead of a dead worker.
    fn assert_writer_waits_for_lock(
        label: &str,
        write: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) {
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (done_tx, done_rx) = mpsc::channel::<Result<(), String>>();
        let (release_tx, release_rx) = mpsc::channel::<()>();

        let held = opencode_mom_tauri::models::config_write_lock();
        let worker = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap(); // Start gate; does not imply the worker reached the lock.
            done_tx.send(write()).unwrap();
        });

        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        release_tx.send(()).unwrap();
        assert!(
            done_rx.recv_timeout(Duration::from_millis(500)).is_err(),
            "{label} completed while the shared config write lock was held"
        );

        drop(held);
        done_rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|error| panic!("{label} did not finish after lock release: {error}"))
            .unwrap_or_else(|error| panic!("{label} failed after lock release: {error}"));
        worker.join().unwrap();
    }

    let home = temp_home("shared-config-write-lock");
    write_opencode(&home);

    // Agent family: delete_agent removes the inline reviewer agent.
    let agent_paths = home.paths.clone();
    assert_writer_waits_for_lock("delete_agent", move || {
        mom_core::agents::delete_guarded(&agent_paths, "reviewer", None)
            .map(|_| ())
            .map_err(|error| error.to_string())
    });
}

#[test]
fn group_persistence_omits_absent_and_empty_variants_while_preserving_null_collections() {
    let home = temp_home("group-variants-omission");
    write_opencode(&home);

    let mut native_group = group(GroupType::Native, "variants-test");
    let mut b_none = binding("reviewer", "acme/new");
    b_none.variant = None;
    let mut b_empty = binding("reviewer", "acme/fast");
    b_empty.variant = Some("".to_owned());
    let mut b_nonblank = binding("coder", "acme/fast");
    b_nonblank.variant = Some("precise".to_owned());
    native_group.open_code_agent_overrides = vec![b_none, b_empty, b_nonblank];
    native_group.slim_agent_overrides = None;
    native_group.omo_agent_overrides = None;
    native_group.omo_category_mappings = None;

    let (saved, _) = groups::save_group(&home.paths, native_group).unwrap();

    let raw_config: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(home.paths.config_file()).unwrap()).unwrap();
    let raw_saved_group = raw_config["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["id"] == saved.id.to_string())
        .expect("group in config.json");

    // Both None and empty string variants are omitted on disk in config.json; nonblank is preserved
    assert!(raw_saved_group["openCodeAgentOverrides"][0]
        .get("variant")
        .is_none());
    assert!(raw_saved_group["openCodeAgentOverrides"][1]
        .get("variant")
        .is_none());
    assert_eq!(
        raw_saved_group["openCodeAgentOverrides"][2]["variant"],
        "precise"
    );
    // Required nullable group collections are explicitly preserved as JSON null
    assert_eq!(
        raw_saved_group["slimAgentOverrides"],
        serde_json::Value::Null
    );
    assert_eq!(
        raw_saved_group["omoAgentOverrides"],
        serde_json::Value::Null
    );
    assert_eq!(
        raw_saved_group["omoCategoryMappings"],
        serde_json::Value::Null
    );
}

#[test]
fn agent_inline_and_markdown_lifecycle() {
    let home = temp_home("agents");
    write_opencode(&home);

    // Inline create/update/delete through the OpenCode config file.
    let mut fields = serde_json::Map::new();
    fields.insert(
        "model".to_owned(),
        serde_json::Value::String("acme/fast".to_owned()),
    );
    let created = opencode_mom_tauri::agents::create(
        &home.paths,
        AgentCreate {
            id: "helper".to_owned(),
            storage: AgentStorage::Inline,
            fields: fields.clone(),
            prompt: Some("do things".to_owned()),
        },
    )
    .unwrap();
    assert_eq!(
        created.source,
        opencode_mom_tauri::agents::AgentSource::Inline
    );

    let listed = opencode_mom_tauri::agents::list(&home.paths).unwrap();
    assert!(listed.iter().any(|agent| agent.id == "helper"));

    opencode_mom_tauri::agents::update(
        &home.paths,
        "helper",
        AgentStorage::Inline,
        AgentMutation {
            fields: serde_json::Map::new(),
            prompt: Some("updated prompt".to_owned()),
            clear_fields: vec!["model".to_owned()],
            expected_path: Some(created.inline.as_ref().unwrap().resolved_path.clone()),
            expected_content: Some(created.inline.as_ref().unwrap().raw.to_string()),
        },
    )
    .unwrap();

    // Markdown create writes an agents/*.md file with frontmatter.
    let created_md = opencode_mom_tauri::agents::create(
        &home.paths,
        AgentCreate {
            id: "docs-writer".to_owned(),
            storage: AgentStorage::GlobalMarkdown,
            fields: fields.clone(),
            prompt: Some("write docs".to_owned()),
        },
    )
    .unwrap();
    let markdown_path = home.paths.global_agents_dir().join("docs-writer.md");
    assert!(markdown_path.exists());
    let raw = fs::read_to_string(&markdown_path).unwrap();
    assert!(raw.starts_with("---"));
    assert_eq!(
        created_md.source,
        opencode_mom_tauri::agents::AgentSource::Markdown
    );

    // Built-in deletion protection.
    let references = Default::default();
    let error =
        opencode_mom_tauri::agents::delete(&home.paths, "build", AgentStorage::Inline, &references)
            .unwrap_err();
    assert_eq!(error.code, ErrorCode::ReferencesBlocked);

    // Give the helper a second (markdown) source so deleting the inline one leaves the
    // markdown source as replacement.
    opencode_mom_tauri::agents::create(
        &home.paths,
        AgentCreate {
            id: "helper".to_owned(),
            storage: AgentStorage::GlobalMarkdown,
            fields: serde_json::Map::new(),
            prompt: Some("markdown prompt".to_owned()),
        },
    )
    .unwrap();
    let result = opencode_mom_tauri::agents::delete(
        &home.paths,
        "helper",
        AgentStorage::Inline,
        &references,
    )
    .unwrap();
    assert!(result.another_source_takes_over);
    let replacement = result.replacement.unwrap();
    assert_eq!(replacement.id, "helper");
    assert_eq!(
        replacement.source,
        opencode_mom_tauri::agents::AgentSource::Markdown
    );
}

#[test]
fn group_switch_projects_targets_and_state() {
    let home = temp_home("switch-slim");
    write_opencode(&home);

    let mut slim_group = group(GroupType::Slim, "work");
    slim_group.slim_agent_overrides = Some(vec![binding("reviewer", "acme/slow")]);
    let (saved, _) = groups::save_group(&home.paths, slim_group).unwrap();

    groups::switch_group(&home.paths, saved.id, |_| {}).unwrap();

    let config = load_config(&home);
    assert_eq!(config.state.selected_group_id, Some(saved.id));

    let slim_content = fs::read_to_string(home.paths.slim_file()).unwrap();
    assert!(slim_content.contains("\"preset\": \"work\""));
    assert!(slim_content.contains("acme/slow"));
}

#[test]
fn native_overrides_are_ignored_for_non_native_groups() {
    let home = temp_home("native-gate");
    write_opencode(&home);

    let mut slim_group = group(GroupType::Slim, "slim-with-native");
    slim_group.open_code_agent_overrides = vec![binding("reviewer", "acme/new")];
    slim_group.slim_agent_overrides = Some(vec![binding("reviewer", "acme/slow")]);
    let (saved, _) = groups::save_group(&home.paths, slim_group).unwrap();
    groups::switch_group(&home.paths, saved.id, |_| {}).unwrap();

    let content = fs::read_to_string(home.paths.opencode_file()).unwrap();
    assert!(content.contains("acme/old"));
    assert!(!content.contains("acme/new"));
}

#[test]
fn switching_type_away_from_native_removes_owned_overrides() {
    let home = temp_home("native-remove");
    write_opencode(&home);

    let mut native_group = group(GroupType::Native, "switch-me");
    native_group.open_code_agent_overrides = vec![binding("reviewer", "acme/new")];
    let (saved, _) = groups::save_group(&home.paths, native_group).unwrap();
    groups::switch_group(&home.paths, saved.id, |_| {}).unwrap();
    assert!(fs::read_to_string(home.paths.opencode_file())
        .unwrap()
        .contains("acme/new"));

    let mut changed = saved;
    changed.group_type = GroupType::Slim;
    groups::save_group(&home.paths, changed).unwrap();

    let content = fs::read_to_string(home.paths.opencode_file()).unwrap();
    assert!(!content.contains("acme/new"));
}

#[test]
fn group_delete_keeps_target_file_untouched() {
    let home = temp_home("delete-omo");
    write_opencode(&home);

    let mut omo_group = group(GroupType::Omo, "omo-main");
    omo_group.omo_agent_overrides = Some(vec![binding("planner", "acme/slow")]);
    omo_group.omo_category_mappings = Some(vec![OmoCategoryMapping {
        category_name: "coding".to_owned(),
        model_ref: "acme/fast".to_owned(),
        variant: None,
    }]);
    let (saved, _) = groups::save_group(&home.paths, omo_group).unwrap();
    groups::switch_group(&home.paths, saved.id, |_| {}).unwrap();

    let omo_path = home.paths.omo_file();
    assert!(omo_path.exists());
    let content = fs::read_to_string(&omo_path).unwrap();
    assert!(content.contains("acme/slow"));

    groups::delete_group(&home.paths, saved.id).unwrap();

    let config = load_config(&home);
    assert_eq!(config.state.selected_group_id, None);
    assert!(!config
        .groups
        .iter()
        .any(|candidate| candidate.id == saved.id));
    // Deleting a group only touches opencode-mom's own config; target files are left as-is.
    let content = fs::read_to_string(&omo_path).unwrap();
    assert!(content.contains("acme/slow"));
}

#[test]
fn omo_switch_merges_and_preserves_residual_mappings() {
    let home = temp_home("omo-merge");
    write_opencode(&home);

    let omo_path = home.paths.omo_file();
    write_file(
        &omo_path,
        br#"{"$schema":"x","opencode":{"agents":{"existing":{"model":"acme/old"}},"categories":{"existing-cat":{"model":"acme/old"}}}}"#,
    )
    .unwrap();

    let mut omo_group = group(GroupType::Omo, "omo-main");
    omo_group.omo_agent_overrides = Some(vec![binding("planner", "acme/slow")]);
    omo_group.omo_category_mappings = Some(vec![OmoCategoryMapping {
        category_name: "coding".to_owned(),
        model_ref: "acme/fast".to_owned(),
        variant: None,
    }]);
    let (saved, _) = groups::save_group(&home.paths, omo_group).unwrap();
    groups::switch_group(&home.paths, saved.id, |_| {}).unwrap();

    let content = fs::read_to_string(&omo_path).unwrap();
    let value: serde_json::Value = serde_json::from_str(&content).unwrap();
    let agents = value["opencode"]["agents"].as_object().unwrap();
    assert_eq!(agents["existing"]["model"], "acme/old");
    assert_eq!(agents["planner"]["model"], "acme/slow");
    let categories = value["opencode"]["categories"].as_object().unwrap();
    assert_eq!(categories["existing-cat"]["model"], "acme/old");
    assert_eq!(categories["coding"]["model"], "acme/fast");
}

#[test]
fn slim_switch_merges_and_preserves_residual_entries() {
    let home = temp_home("slim-merge");
    write_opencode(&home);

    let slim_path = home.paths.slim_file();
    write_file(
        &slim_path,
        br#"{"$schema":"x","presets":{"work":{"other":{"model":"acme/old"}}}}"#,
    )
    .unwrap();

    let mut slim_group = group(GroupType::Slim, "work");
    slim_group.slim_agent_overrides = Some(vec![binding("reviewer", "acme/slow")]);
    let (saved, _) = groups::save_group(&home.paths, slim_group).unwrap();
    groups::switch_group(&home.paths, saved.id, |_| {}).unwrap();

    let content = fs::read_to_string(&slim_path).unwrap();
    let value: serde_json::Value = serde_json::from_str(&content).unwrap();
    assert_eq!(value["preset"], "work");
    let preset = value["presets"]["work"].as_object().unwrap();
    assert_eq!(preset["other"]["model"], "acme/old");
    assert_eq!(preset["reviewer"]["model"], "acme/slow");
}

#[test]
fn omo_delete_leaves_target_file_untouched() {
    let home = temp_home("omo-delete-residual");
    write_opencode(&home);

    let omo_path = home.paths.omo_file();
    write_file(
        &omo_path,
        br#"{"$schema":"x","opencode":{"agents":{"existing":{"model":"acme/old"}}}}"#,
    )
    .unwrap();

    let mut omo_group = group(GroupType::Omo, "omo-main");
    omo_group.omo_agent_overrides = Some(vec![binding("planner", "acme/slow")]);
    let (saved, _) = groups::save_group(&home.paths, omo_group).unwrap();
    groups::switch_group(&home.paths, saved.id, |_| {}).unwrap();

    groups::delete_group(&home.paths, saved.id).unwrap();

    let content = fs::read_to_string(&omo_path).unwrap();
    let value: serde_json::Value = serde_json::from_str(&content).unwrap();
    let agents = value["opencode"]["agents"].as_object().unwrap();
    assert_eq!(agents["existing"]["model"], "acme/old");
    assert_eq!(agents["planner"]["model"], "acme/slow");
}

#[test]
fn slim_delete_leaves_preset_untouched() {
    let home = temp_home("slim-delete");
    write_opencode(&home);

    let mut slim_group = group(GroupType::Slim, "work");
    slim_group.slim_agent_overrides = Some(vec![binding("reviewer", "acme/slow")]);
    let (saved, _) = groups::save_group(&home.paths, slim_group).unwrap();
    groups::switch_group(&home.paths, saved.id, |_| {}).unwrap();

    let slim_path = home.paths.slim_file();
    assert!(fs::read_to_string(&slim_path)
        .unwrap()
        .contains("acme/slow"));

    groups::delete_group(&home.paths, saved.id).unwrap();

    let content = fs::read_to_string(&slim_path).unwrap();
    assert!(content.contains("\"preset\": \"work\""));
    assert!(content.contains("acme/slow"));
}

#[test]
fn save_group_validates_model_references_and_names() {
    let home = temp_home("group-validation");
    write_opencode(&home);

    let mut invalid = group(GroupType::Native, "bad-refs");
    invalid.open_code_agent_overrides = vec![binding("ghost", "missing/model")];
    let error = groups::save_group(&home.paths, invalid).unwrap_err();
    assert_eq!(error.code, ErrorCode::ValidationFailed);

    let first = group(GroupType::Native, "dup");
    groups::save_group(&home.paths, first).unwrap();
    let second = group(GroupType::Native, "DUP");
    let error = groups::save_group(&home.paths, second).unwrap_err();
    assert_eq!(error.code, ErrorCode::ValidationFailed);
}

#[test]
fn native_overrides_join_variant_into_selector() {
    let home = temp_home("native-variant");
    write_opencode(&home);

    let mut native = group(GroupType::Native, "variant-group");
    let mut binding = binding("reviewer", "acme/new");
    binding.variant = Some("high".to_owned());
    native.open_code_agent_overrides = vec![binding];
    let (saved, _) = groups::save_group(&home.paths, native).unwrap();
    groups::switch_group(&home.paths, saved.id, |_| {}).unwrap();

    let content = fs::read_to_string(home.paths.opencode_file()).unwrap();
    let value: serde_json::Value = serde_json::from_str(&content).unwrap();
    assert_eq!(value["agents"]["reviewer"]["model"], "acme/new#high");
    assert!(value["agents"]["reviewer"].get("variant").is_none());
}

/// Read-only smoke test: parses the machine's real native V2 config when present.
/// Skipped on machines without `~/.config/opencode/opencode.json`.
#[test]
fn readonly_smoke_against_real_v2_config() {
    let Ok(home) = std::env::var("HOME") else {
        return;
    };
    let paths = ConfigPaths::for_home(std::path::Path::new(&home));
    let opencode = paths.opencode_file();
    if !opencode.exists() {
        return;
    }

    let providers = providers::list_providers(&opencode).expect("real V2 providers parse");
    assert!(!providers.is_empty());
    let agents = opencode_mom_tauri::agents::list(&paths).expect("real V2 agents parse");
    let references =
        mom_core::refs::collect_model_references(&paths).expect("real V2 model references parse");
    let _ = (agents, references);
}

#[test]
fn selection_state_survives_save_of_unselected_group() {
    let home = temp_home("state");
    let selected = group(GroupType::Native, "selected");
    let (selected_saved, _) = groups::save_group(&home.paths, selected).unwrap();
    let mut enabled_config = load_config(&home);
    enabled_config.state.island_enabled = true;
    opencode_mom_tauri::models::save_config(&home.paths.config_file(), &enabled_config).unwrap();
    groups::switch_group(&home.paths, selected_saved.id, |_| {}).unwrap();

    let other = group(GroupType::Slim, "other");
    let (_, config) = groups::save_group(&home.paths, other).unwrap();
    assert_eq!(
        config.state,
        AppSelectionState {
            selected_group_id: Some(selected_saved.id),
            selected_group_name: Some("selected".to_owned()),
            selected_project_id: None,
            island_enabled: true,
            ..Default::default()
        }
    );
    let config = groups::delete_group(&home.paths, selected_saved.id).unwrap();
    assert!(config.state.island_enabled);
    assert!(config.state.selected_group_id.is_none());
}

#[test]
fn project_folder_lifecycle_preserves_files_and_normalizes_stale_selection() {
    use opencode_mom_tauri::models;
    let home = temp_home("projects");
    let root = home.root.join("project");
    fs::create_dir(&root).unwrap();
    let file = root.join("opencode.json");
    fs::write(&file, "{}").unwrap();
    let config_file = home.paths.config_file();
    let added = models::add_project(&config_file, root.to_str().unwrap()).unwrap();
    assert_eq!(
        added.path,
        fs::canonicalize(&root).unwrap().to_str().unwrap()
    );
    assert_eq!(
        models::add_project(&config_file, root.join(".").to_str().unwrap()).unwrap(),
        added
    );
    let config = load_config(&home);
    assert_eq!(config.projects.as_slice(), std::slice::from_ref(&added));
    assert_eq!(config.state.selected_project_id, Some(added.id));
    models::select_project(&config_file, None).unwrap();
    assert_eq!(load_config(&home).state.selected_project_id, None);
    assert_eq!(
        models::add_project(&config_file, root.to_str().unwrap()).unwrap(),
        added
    );
    models::remove_project(&config_file, added.id).unwrap();
    assert!(root.is_dir());
    assert_eq!(fs::read_to_string(&file).unwrap(), "{}");
    assert!(load_config(&home).projects.is_empty());
    assert_eq!(load_config(&home).state.selected_project_id, None);
    let unknown = Uuid::new_v4();
    assert_eq!(
        models::select_project(&config_file, Some(unknown))
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
    assert_eq!(
        models::remove_project(&config_file, unknown)
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
    assert_eq!(
        home.paths.for_project(Some(unknown)).unwrap_err().code,
        ErrorCode::NotFound
    );

    for invalid in [PathBuf::from("relative"), home.root.join("missing"), file] {
        assert!(models::add_project(&config_file, invalid.to_str().unwrap()).is_err());
    }

    let mut config = load_config(&home);
    config.state.selected_project_id = Some(unknown);
    models::save_config(&config_file, &config).unwrap();
    assert_eq!(
        models::load_config(&config_file)
            .unwrap()
            .state
            .selected_project_id,
        None
    );
}

#[cfg(unix)]
#[test]
fn project_folder_symlink_dedup_unreadable_and_non_utf8_validation() {
    use opencode_mom_tauri::models;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::{symlink, PermissionsExt};
    let home = temp_home("project-alias");
    let root = home.root.join("project");
    fs::create_dir(&root).unwrap();
    let alias = home.root.join("alias");
    symlink(&root, &alias).unwrap();
    let added = models::add_project(&home.paths.config_file(), root.to_str().unwrap()).unwrap();
    assert_eq!(
        models::add_project(&home.paths.config_file(), alias.to_str().unwrap()).unwrap(),
        added
    );
    let scoped = home.paths.for_project(Some(added.id)).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o0)).unwrap();
    // SAFETY: geteuid takes no pointers and only reads the effective UID for this fixture's permission check.
    let privileged = unsafe { libc::geteuid() } == 0;
    let unreadable_add = models::add_project(&home.paths.config_file(), root.to_str().unwrap());
    let unreadable_read = opencode_mom_tauri::agents::list(&scoped);
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    if !privileged {
        assert!(unreadable_add.is_err());
        assert!(unreadable_read.is_err());
    }

    let invalid = home.root.join(OsString::from_vec(vec![0xff]));
    if fs::create_dir(&invalid).is_ok() {
        let invalid_alias = home.root.join("invalid-alias");
        symlink(&invalid, &invalid_alias).unwrap();
        assert_eq!(
            models::add_project(&home.paths.config_file(), invalid_alias.to_str().unwrap())
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed
        );
    }
    assert_eq!(load_config(&home).projects, [added]);
}

#[test]
fn group_lifecycle_preserves_selected_project_and_preferences() {
    use opencode_mom_tauri::models;
    let home = temp_home("group-project-selection");
    write_opencode(&home);
    let root = home.root.join("project");
    fs::create_dir(&root).unwrap();
    let project = models::add_project(&home.paths.config_file(), root.to_str().unwrap()).unwrap();
    let mut config = load_config(&home);
    config.state.preferences.locale = models::LocalePreference::Zh;
    models::save_config(&home.paths.config_file(), &config).unwrap();
    let (saved, _) = groups::save_group(&home.paths, group(GroupType::Native, "selected")).unwrap();
    groups::switch_group(&home.paths, saved.id, |_| {}).unwrap();
    groups::copy_group(&home.paths, saved.id, None).unwrap();
    groups::delete_group(&home.paths, saved.id).unwrap();
    let config = load_config(&home);
    assert_eq!(config.projects.as_slice(), std::slice::from_ref(&project));
    assert_eq!(config.state.selected_project_id, Some(project.id));
    assert_eq!(
        config.state.preferences.locale,
        models::LocalePreference::Zh
    );
    assert_eq!(config.state.selected_group_id, None);
}

#[test]
fn global_agent_aliases_retain_paths_and_refuse_ambiguous_mutations() {
    use opencode_mom_tauri::agents;
    let home = temp_home("agent-aliases");
    let singular = home.root.join(".config/opencode/agent/nested/helper.md");
    write_file(&singular, b"---\nmodel: acme/old\n---\nsingular").unwrap();
    write_file(
        &home.root.join(".config/opencode/mode/ignored.md"),
        b"ignored",
    )
    .unwrap();
    write_file(
        &home.root.join(".config/opencode/modes/ignored.md"),
        b"ignored",
    )
    .unwrap();
    assert_eq!(agents::list(&home.paths).unwrap().len(), 1);
    assert_eq!(
        agents::collect_markdown_files_in_roots(&home.paths)
            .unwrap()
            .as_slice(),
        std::slice::from_ref(&singular)
    );
    assert_eq!(agents::model_references(&home.paths).unwrap().len(), 1);
    agents::update(
        &home.paths,
        "nested/helper",
        AgentStorage::GlobalMarkdown,
        AgentMutation {
            prompt: Some("edited".to_owned()),
            expected_path: Some(fs::canonicalize(&singular).unwrap()),
            expected_content: Some(fs::read_to_string(&singular).unwrap()),
            ..Default::default()
        },
    )
    .unwrap();
    let plural = home.paths.global_agents_dir().join("nested/helper.md");
    assert!(!plural.exists());
    assert!(fs::read_to_string(&singular).unwrap().ends_with("edited"));
    write_file(&plural, b"plural").unwrap();
    let agent = agents::get(&home.paths, "nested/helper").unwrap();
    assert_eq!(agent.markdown.len(), 2);
    assert_eq!(agent.effective["system"], "plural");
    let before = fs::read(&singular).unwrap();
    let error = agents::update(
        &home.paths,
        "nested/helper",
        AgentStorage::GlobalMarkdown,
        AgentMutation {
            expected_path: Some(fs::canonicalize(&singular).unwrap()),
            expected_content: Some(fs::read_to_string(&singular).unwrap()),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::ValidationFailed);
    assert!(error.message.contains("multiple Markdown paths"));
    assert!(agents::delete(
        &home.paths,
        "nested/helper",
        AgentStorage::GlobalMarkdown,
        &Default::default()
    )
    .is_err());
    assert!(agents::create(
        &home.paths,
        AgentCreate {
            id: "nested/helper".to_owned(),
            storage: AgentStorage::GlobalMarkdown,
            fields: Default::default(),
            prompt: None
        }
    )
    .is_err());
    assert_eq!(fs::read(&singular).unwrap(), before);
    assert_eq!(fs::read_to_string(&plural).unwrap(), "plural");
    fs::remove_file(&plural).unwrap();
    agents::delete(
        &home.paths,
        "nested/helper",
        AgentStorage::GlobalMarkdown,
        &Default::default(),
    )
    .unwrap();
    assert!(!singular.exists());
    assert!(!plural.exists());
}

#[cfg(unix)]
#[test]
fn agent_alias_symlinks_to_one_file_are_not_ambiguous() {
    use opencode_mom_tauri::agents;
    use std::os::unix::fs::symlink;
    let home = temp_home("agent-symlink-aliases");
    let singular = home.root.join(".config/opencode/agent/helper.md");
    write_file(&singular, b"body").unwrap();
    let plural = home.paths.global_agents_dir().join("helper.md");
    fs::create_dir_all(plural.parent().unwrap()).unwrap();
    symlink(&singular, &plural).unwrap();
    agents::update(
        &home.paths,
        "helper",
        AgentStorage::GlobalMarkdown,
        AgentMutation {
            prompt: Some("edited".to_owned()),
            expected_path: Some(fs::canonicalize(&singular).unwrap()),
            expected_content: Some(fs::read_to_string(&singular).unwrap()),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(fs::read_to_string(&singular).unwrap().ends_with("edited"));
    assert!(fs::symlink_metadata(plural)
        .unwrap()
        .file_type()
        .is_symlink());
}

#[cfg(unix)]
#[test]
fn project_scope_rejects_saved_root_retarget_but_ignores_added_alias_retarget() {
    use opencode_mom_tauri::{agents, mcp, models, skills};
    use std::os::unix::fs::symlink;
    let home = temp_home("project-root-retarget");
    let root = home.root.join("project");
    let target = home.root.join("target");
    for (directory, marker) in [(&root, "original"), (&target, "retargeted")] {
        write_file(
            &directory.join("opencode.json"),
            serde_json::json!({
                "agents": {"helper": {"description": marker}},
                "mcp": {"servers": {"server": {"type": "local", "command": [marker]}}}
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        write_file(
            &directory.join(".opencode/skills/Shared.md"),
            marker.as_bytes(),
        )
        .unwrap();
    }

    let alias = home.root.join("alias");
    symlink(&root, &alias).unwrap();
    let project = models::add_project(&home.paths.config_file(), alias.to_str().unwrap()).unwrap();
    assert_eq!(
        PathBuf::from(&project.path),
        fs::canonicalize(&root).unwrap()
    );
    let scoped = home.paths.for_project(Some(project.id)).unwrap();
    let config_before = fs::read(home.paths.config_file()).unwrap();
    fs::remove_file(&alias).unwrap();
    symlink(&target, &alias).unwrap();

    for paths in [&scoped, &home.paths.for_project(Some(project.id)).unwrap()] {
        assert_eq!(agents::list(paths).unwrap().len(), 1);
        assert_eq!(
            agents::get(paths, "helper").unwrap().effective["description"],
            "original"
        );
        assert_eq!(mcp::list(paths).unwrap().data.len(), 1);
        assert_eq!(mcp::get(paths, "server").unwrap().target, "original");
        assert_eq!(skills::list(paths).unwrap().data.len(), 1);
        assert_eq!(skills::get(paths, "Shared").unwrap().content, "original");
    }
    fs::rename(&root, home.root.join("moved-project")).unwrap();
    symlink(&target, &root).unwrap();
    assert_eq!(
        home.paths.for_project(Some(project.id)).unwrap_err().code,
        ErrorCode::ConfigurationFailed
    );

    for error in [
        agents::list(&scoped).unwrap_err(),
        agents::get(&scoped, "helper").unwrap_err(),
        mcp::list(&scoped).unwrap_err(),
        mcp::get(&scoped, "server").unwrap_err(),
        skills::list(&scoped).unwrap_err(),
        skills::get(&scoped, "Shared").unwrap_err(),
    ] {
        assert_eq!(error.code, ErrorCode::ConfigurationFailed);
    }
    assert_eq!(fs::read(home.paths.config_file()).unwrap(), config_before);
}

#[cfg(unix)]
#[test]
fn agent_delete_refuses_same_target_logical_aliases_in_both_directions() {
    use opencode_mom_tauri::agents;
    use std::os::unix::fs::symlink;

    for singular_is_link in [false, true] {
        let home = temp_home("agent-delete-aliases");
        let singular = home.root.join(".config/opencode/agent/helper.md");
        let plural = home.paths.global_agents_dir().join("helper.md");
        let (real, alias) = if singular_is_link {
            (&plural, &singular)
        } else {
            (&singular, &plural)
        };
        write_file(real, b"---\ndescription: keep\n---\noriginal body").unwrap();
        fs::create_dir_all(alias.parent().unwrap()).unwrap();
        symlink(real, alias).unwrap();
        let original = fs::read(real).unwrap();
        let original_link = fs::read_link(alias).unwrap();
        assert_eq!(
            agents::get(&home.paths, "helper").unwrap().markdown.len(),
            2
        );
        let error = agents::delete(
            &home.paths,
            "helper",
            AgentStorage::GlobalMarkdown,
            &Default::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::ValidationFailed);
        assert!(error.message.contains("multiple Markdown paths"));
        assert_eq!(fs::read(real).unwrap(), original);
        assert_eq!(fs::read(alias).unwrap(), original);
        assert_eq!(fs::read_link(alias).unwrap(), original_link);
        assert!(fs::symlink_metadata(alias)
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(!fs::symlink_metadata(real).unwrap().file_type().is_symlink());
        assert_eq!(
            agents::get(&home.paths, "helper").unwrap().markdown.len(),
            2
        );
    }
}

#[test]
fn agent_update_rejects_stale_inline_and_markdown_drafts_without_writes() {
    use opencode_mom_tauri::agents;
    use serde_json::json;

    for storage in [AgentStorage::Inline, AgentStorage::GlobalMarkdown] {
        let home = temp_home("agent-stale-draft");
        let (path, original, changed, expected_content) = match storage {
            AgentStorage::Inline => (
                home.paths.opencode_file(),
                r#"{"agents":{"helper":{"description":"original"}},"unrelated":"keep"}"#,
                r#"{"agents":{"helper":{"description":"external edit"}},"unrelated":"keep"}"#,
                json!({"description": "original"}).to_string(),
            ),
            AgentStorage::GlobalMarkdown => (
                home.paths.global_agents_dir().join("helper.md"),
                "---\ndescription: original\n---\noriginal body",
                "---\ndescription: external edit\n---\nexternal body",
                "---\ndescription: original\n---\noriginal body".to_owned(),
            ),
        };
        write_file(&path, original.as_bytes()).unwrap();
        let mutation: AgentMutation = serde_json::from_value(json!({
            "fields": {"description": "draft"},
            "expectedPath": fs::canonicalize(&path).unwrap(),
            "expectedContent": expected_content,
        }))
        .unwrap();
        fs::write(&path, changed).unwrap();
        let error = agents::update(&home.paths, "helper", storage, mutation).unwrap_err();
        assert_eq!(error.code, ErrorCode::ConfigurationFailed);
        assert_eq!(fs::read_to_string(&path).unwrap(), changed);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }
}

#[test]
fn agent_update_requires_expected_source_but_creation_stays_compatible() {
    use opencode_mom_tauri::agents;
    use serde_json::json;

    for storage in [AgentStorage::Inline, AgentStorage::GlobalMarkdown] {
        let home = temp_home("agent-required-snapshot");
        agents::create(
            &home.paths,
            AgentCreate {
                id: "helper".to_owned(),
                storage,
                fields: Default::default(),
                prompt: Some("keep".to_owned()),
            },
        )
        .unwrap();
        let path = match storage {
            AgentStorage::Inline => home.paths.opencode_file(),
            AgentStorage::GlobalMarkdown => home.paths.global_agents_dir().join("helper.md"),
        };
        let before = fs::read(&path).unwrap();
        for payload in [
            json!({}),
            json!({"expectedPath": fs::canonicalize(&path).unwrap()}),
            json!({"expectedContent": "keep"}),
            json!({"expectedPath": fs::canonicalize(&path).unwrap(), "expectedRaw": {"system": "keep"}}),
        ] {
            let mutation = serde_json::from_value(payload).unwrap();
            let error = agents::update(&home.paths, "helper", storage, mutation).unwrap_err();
            assert_eq!(error.code, ErrorCode::ValidationFailed);
            assert_eq!(fs::read(&path).unwrap(), before);
        }
        assert_eq!(
            agents::get(&home.paths, "helper").unwrap().effective["system"],
            "keep"
        );
    }
}

#[cfg(unix)]
#[test]
fn agent_update_rejects_identical_content_symlink_retarget_for_both_storages() {
    use opencode_mom_tauri::agents;
    use serde_json::json;
    use std::os::unix::fs::symlink;

    for storage in [AgentStorage::Inline, AgentStorage::GlobalMarkdown] {
        let home = temp_home("agent-draft-retarget");
        let (logical, content, expected_content) = match storage {
            AgentStorage::Inline => (
                home.paths.opencode_file(),
                r#"{"agents":{"helper":{"description":"original"}}}"#,
                json!({"description": "original"}).to_string(),
            ),
            AgentStorage::GlobalMarkdown => (
                home.paths.global_agents_dir().join("helper.md"),
                "---\ndescription: original\n---\nbody",
                "---\ndescription: original\n---\nbody".to_owned(),
            ),
        };
        let original = home.root.join("original");
        let outside = home.root.join("outside");
        fs::write(&original, content).unwrap();
        fs::write(&outside, content).unwrap();
        fs::create_dir_all(logical.parent().unwrap()).unwrap();
        symlink(&original, &logical).unwrap();
        let mutation: AgentMutation = serde_json::from_value(json!({
            "fields": {"description": "draft"},
            "expectedPath": fs::canonicalize(&original).unwrap(),
            "expectedContent": expected_content,
        }))
        .unwrap();
        fs::remove_file(&logical).unwrap();
        symlink(&outside, &logical).unwrap();
        let error = agents::update(&home.paths, "helper", storage, mutation).unwrap_err();
        assert_eq!(error.code, ErrorCode::ConfigurationFailed);
        assert_eq!(fs::read_to_string(&original).unwrap(), content);
        assert_eq!(fs::read_to_string(&outside).unwrap(), content);
        assert_eq!(fs::read_link(&logical).unwrap(), outside);
    }
}

#[cfg(unix)]
#[test]
fn agent_markdown_symlink_update_replaces_target_without_truncating_other_hardlinks() {
    use opencode_mom_tauri::agents;
    use serde_json::json;
    use std::os::unix::fs::{symlink, PermissionsExt};
    let home = temp_home("agent-atomic-symlink");
    let logical = home.paths.global_agents_dir().join("helper.md");
    let target = home.root.join("linked/helper.md");
    let held = home.root.join("held.md");
    let content = "---\ndescription: original\n---\nbody";
    write_file(&target, content.as_bytes()).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    fs::hard_link(&target, &held).unwrap();
    fs::create_dir_all(logical.parent().unwrap()).unwrap();
    symlink(&target, &logical).unwrap();
    let mutation: AgentMutation = serde_json::from_value(json!({
        "fields": {"description": "edited"},
        "expectedPath": fs::canonicalize(&target).unwrap(),
        "expectedContent": content,
    }))
    .unwrap();
    let saved = agents::update(
        &home.paths,
        "helper",
        AgentStorage::GlobalMarkdown,
        mutation,
    )
    .unwrap();
    assert_eq!(saved.effective["description"], "edited");
    assert_eq!(fs::read_to_string(&held).unwrap(), content);
    assert_eq!(fs::read_link(&logical).unwrap(), target);
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert_eq!(fs::read_dir(target.parent().unwrap()).unwrap().count(), 1);
}

#[test]
fn agent_inline_expected_content_allows_unrelated_config_edits_and_preserves_jsonc() {
    use opencode_mom_tauri::agents;
    use serde_json::json;
    let home = temp_home("agent-inline-unrelated");
    let path = home.paths.opencode_file();
    let original = "{\n// keep comment\n\"agents\":{\"helper\":{\"description\":\"original\",\"custom\":true}},\n\"other\":\"original\",\n}\n";
    write_file(&path, original.as_bytes()).unwrap();
    let loaded = agents::get(&home.paths, "helper").unwrap().inline.unwrap();
    fs::write(
        &path,
        original.replace("\"other\":\"original\"", "\"other\":\"external\""),
    )
    .unwrap();
    let mutation: AgentMutation = serde_json::from_value(json!({
        "fields": {"description": "draft"},
        "expectedPath": loaded.resolved_path,
        "expectedContent": loaded.raw.to_string(),
    }))
    .unwrap();
    let saved = agents::update(&home.paths, "helper", AgentStorage::Inline, mutation).unwrap();
    assert_eq!(saved.effective["description"], "draft");
    assert_eq!(saved.effective["custom"], true);
    let content = fs::read_to_string(&path).unwrap();
    assert!(content.contains("// keep comment"));
    assert!(content.contains("\"other\":\"external\""));
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
}

fn save_agent_dto(
    paths: &ConfigPaths,
    draft: mom_core::agents::dto::AgentDefinitionDto,
) -> Result<mom_core::agents::dto::AgentDefinitionDto, mom_core::error::AppError> {
    mom_core::use_cases::update_agent(
        paths,
        None,
        &draft.id,
        draft.storage.unwrap().into(),
        draft.mutation.unwrap(),
    )
    .map(Into::into)
}

#[test]
fn agent_dto_forwards_expected_source_and_rejects_stale_payloads() {
    use mom_core::agents::dto::AgentDefinitionDto;
    use serde_json::json;

    for storage in ["inline", "global_markdown"] {
        let home = temp_home("agent-ipc-snapshot");
        let path = if storage == "inline" {
            home.paths.opencode_file()
        } else {
            home.paths.global_agents_dir().join("helper.md")
        };
        let original = if storage == "inline" {
            r#"{"agents":{"helper":{"description":"original"}}}"#
        } else {
            "---\ndescription: original\n---\nbody"
        };
        write_file(&path, original.as_bytes()).unwrap();
        let loaded =
            AgentDefinitionDto::from(mom_core::agents::get(&home.paths, "helper").unwrap());
        let preview = &loaded.sources[0];
        assert_eq!(preview.path.as_deref(), path.to_str());
        let resolved = fs::canonicalize(&path).unwrap();
        assert_eq!(preview.resolved_path, resolved.to_str().unwrap());
        assert_eq!(
            preview.content,
            if storage == "inline" {
                preview.raw.to_string()
            } else {
                preview.raw.as_str().unwrap().to_owned()
            }
        );
        let draft: AgentDefinitionDto = serde_json::from_value(json!({
            "id": "helper", "source": loaded.source, "storage": storage,
            "mutation": {"fields": {"description": "draft"},
                "expectedPath": preview.resolved_path, "expectedContent": preview.content},
        }))
        .unwrap();
        let saved = save_agent_dto(&home.paths, draft.clone()).unwrap();
        assert_eq!(saved.description.as_deref(), Some("draft"));
        let before = fs::read(&path).unwrap();
        let error = save_agent_dto(&home.paths, draft).unwrap_err();
        assert_eq!(error.code, ErrorCode::ConfigurationFailed);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
}

#[cfg(unix)]
#[test]
fn agent_markdown_delete_removes_only_the_leaf_symlink() {
    use opencode_mom_tauri::agents;
    use std::os::unix::fs::symlink;
    let home = temp_home("agent-delete-leaf-symlink");
    let logical = home.paths.global_agents_dir().join("helper.md");
    let target = home.root.join("outside.md");
    fs::write(&target, "keep external body").unwrap();
    fs::create_dir_all(logical.parent().unwrap()).unwrap();
    symlink(&target, &logical).unwrap();
    agents::delete(
        &home.paths,
        "helper",
        AgentStorage::GlobalMarkdown,
        &Default::default(),
    )
    .unwrap();
    assert!(fs::symlink_metadata(logical).is_err());
    assert_eq!(fs::read_to_string(target).unwrap(), "keep external body");
}

#[test]
fn agent_inline_create_rejects_invalid_config_filename_without_creating_directories() {
    let home = temp_home("agent-invalid-config-name");
    let missing = home.root.join("missing");
    let paths = ConfigPaths::with_parts(home.root.clone(), Some(missing.join("..")), None);
    let error = opencode_mom_tauri::agents::create(
        &paths,
        AgentCreate {
            id: "helper".to_owned(),
            storage: AgentStorage::Inline,
            fields: Default::default(),
            prompt: None,
        },
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::ValidationFailed);
    assert!(!missing.exists());
}

#[test]
fn agent_inline_javascript_roundtrip_preserves_numeric_snapshots_and_disk_fields() {
    use mom_core::agents::dto::AgentDefinitionDto;
    use std::io::Write;
    use std::process::{Command, Stdio};

    let home = temp_home("agent-js-numeric-roundtrip");
    let path = home.paths.opencode_file();
    let original = r#"{
  // Numeric spelling and precision must survive an unrelated description edit.
  "agents": {"helper": {"description":"original","temperature":1.0,
    "nested":{"float":1e0,"large":9007199254740993},"array":[1.0,9007199254740995]}},
  "other":"keep"
}"#;
    write_file(&path, original.as_bytes()).unwrap();
    let draft = |description: &str| {
        let loaded =
            AgentDefinitionDto::from(mom_core::agents::get(&home.paths, "helper").unwrap());
        let mut node = Command::new("node")
            .args([
                "--input-type=module",
                "-e",
                r#"import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
const agent = JSON.parse(readFileSync(0, 'utf8'));
const source = agent.sources[0];
assert.equal(JSON.stringify(source.raw.temperature), '1');
assert.equal(source.raw.nested.large, 9007199254740992);
assert.equal(typeof source.content, 'string');
assert.ok(source.content.includes('"temperature":1.0'));
assert.ok(source.content.includes('"large":9007199254740993'));
process.stdout.write(JSON.stringify({id:agent.id,source:agent.source,storage:'inline',
  mutation:{fields:{description:process.argv[1]},expectedPath:source.resolvedPath,expectedContent:source.content}}));"#,
                description,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("agent numeric roundtrip regression requires Node.js");
        node.stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(&loaded).unwrap())
            .unwrap();
        let output = node.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "JavaScript roundtrip failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<AgentDefinitionDto>(&output.stdout).unwrap()
    };

    let saved = save_agent_dto(&home.paths, draft("draft")).unwrap();
    assert_eq!(saved.description.as_deref(), Some("draft"));
    let saved_content = fs::read_to_string(&path).unwrap();
    assert!(saved_content.contains("\"temperature\":1.0"));
    assert!(saved_content.contains("\"float\":1e0"));
    assert!(saved_content.contains("\"large\":9007199254740993"));
    assert!(saved_content.contains("\"array\":[1.0,9007199254740995]"));

    for external in [
        saved_content.replace("9007199254740993", "9007199254740992"),
        saved_content.replace("\"temperature\":1.0", "\"temperature\":1"),
        saved_content.replace("\"description\":\"draft\"", "\"description\":\"external\""),
    ] {
        fs::write(&path, &saved_content).unwrap();
        let stale = draft("stale draft");
        fs::write(&path, &external).unwrap();
        let error = save_agent_dto(&home.paths, stale).unwrap_err();
        assert_eq!(error.code, ErrorCode::ConfigurationFailed);
        assert_eq!(fs::read_to_string(&path).unwrap(), external);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }

    fs::write(&path, &saved_content).unwrap();
    let unrelated = draft("second draft");
    fs::write(
        &path,
        saved_content.replace("\"other\":\"keep\"", "\"other\":\"external\""),
    )
    .unwrap();
    let saved = save_agent_dto(&home.paths, unrelated).unwrap();
    assert_eq!(saved.description.as_deref(), Some("second draft"));
    let content = fs::read_to_string(&path).unwrap();
    assert!(content.contains("\"other\":\"external\""));
    assert!(content.contains("\"temperature\":1.0"));
    assert!(content.contains("\"float\":1e0"));
    assert!(content.contains("\"large\":9007199254740993"));
    assert!(content.contains("\"array\":[1.0,9007199254740995]"));
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
}

#[test]
fn group_model_and_agent_references_table_driven_regression() {
    use mom_core::refs::{collect_agent_references, collect_model_references};
    use opencode_mom_tauri::models;

    type ApplyBinding = fn(&mut ModelGroup, AgentModelBinding);

    let error_cases: [(&str, ApplyBinding, &str); 4] = [
        (
            "native-agent",
            |group, binding| {
                group.open_code_agent_overrides = vec![binding];
            },
            "invalid model reference in group 'ref-group', field 'openCodeAgentOverrides', agent 'native-agent': invalid model reference: malformed",
        ),
        (
            "slim-agent",
            |group, binding| {
                group.slim_agent_overrides = Some(vec![binding]);
            },
            "invalid model reference in group 'ref-group', field 'slimAgentOverrides', agent 'slim-agent': invalid model reference: malformed",
        ),
        (
            "omo-agent",
            |group, binding| {
                group.omo_agent_overrides = Some(vec![binding]);
            },
            "invalid model reference in group 'ref-group', field 'omoAgentOverrides', agent 'omo-agent': invalid model reference: malformed",
        ),
        (
            "coding",
            |group, binding| {
                group.omo_category_mappings = Some(vec![OmoCategoryMapping {
                    category_name: binding.agent_name,
                    model_ref: binding.model_ref,
                    variant: None,
                }]);
            },
            "invalid model reference in group 'ref-group', category 'coding': invalid model reference: malformed",
        ),
    ];

    for (target_name, apply, expected_message) in error_cases {
        let home = temp_home("group-model-ref-errors");
        let mut test_group = group(GroupType::Omo, "ref-group");
        apply(&mut test_group, binding(target_name, "malformed"));

        let config = AppConfig {
            groups: vec![test_group],
            ..Default::default()
        };
        models::save_config(&home.paths.config_file(), &config).unwrap();

        let error = collect_model_references(&home.paths).unwrap_err();
        assert_eq!(error.code, ErrorCode::ValidationFailed);
        assert_eq!(error.message, expected_message);
    }

    let home = temp_home("group-model-and-agent-refs");
    let mut valid_group = group(GroupType::Omo, "valid-group");
    valid_group.open_code_agent_overrides = vec![binding("native-worker", "acme/fast")];
    valid_group.slim_agent_overrides = Some(vec![binding("slim-worker", "acme/fast")]);
    valid_group.omo_agent_overrides = Some(vec![binding("omo-worker", "acme/fast")]);
    valid_group.omo_category_mappings = Some(vec![OmoCategoryMapping {
        category_name: "coding".to_owned(),
        model_ref: "acme/fast".to_owned(),
        variant: None,
    }]);

    let group_id = valid_group.id;
    let config = AppConfig {
        groups: vec![valid_group],
        ..Default::default()
    };
    models::save_config(&home.paths.config_file(), &config).unwrap();

    let model_refs = collect_model_references(&home.paths).unwrap();
    let model = providers::ModelRef::new("acme", "fast").unwrap();
    let references = model_refs.for_model(&model);

    let expected_locations = [
        format!("group.{group_id}.openCodeAgentOverrides.native-worker.model"),
        format!("group.{group_id}.slimAgentOverrides.slim-worker.model"),
        format!("group.{group_id}.omoAgentOverrides.omo-worker.model"),
        format!("group.{group_id}.omoCategoryMappings.coding.model"),
    ];
    assert_eq!(references.len(), expected_locations.len());

    for expected in &expected_locations {
        assert!(
            references.iter().any(|r| &r.location == expected),
            "missing expected model location: {expected}"
        );
    }

    let agent_refs = collect_agent_references(&home.paths).unwrap();
    assert!(!agent_refs.contains_key("coding"));
    let expected_agent_owners = [
        (
            "native-worker",
            format!("group.{group_id}.openCodeAgentOverrides.native-worker.agentName"),
        ),
        (
            "slim-worker",
            format!("group.{group_id}.slimAgentOverrides.slim-worker.agentName"),
        ),
        (
            "omo-worker",
            format!("group.{group_id}.omoAgentOverrides.omo-worker.agentName"),
        ),
    ];

    for (agent_name, expected_owner) in expected_agent_owners {
        let refs = agent_refs.get(agent_name).expect("agent reference exists");
        assert!(
            refs.iter().any(|r| r.owner == expected_owner),
            "missing expected agent owner: {expected_owner}"
        );
    }
}

#[test]
fn scan_plugin_references_locks_slim_and_omo_model_references() {
    use mom_core::refs::{scan_plugin_references, ModelReference, ReferenceSource};

    let temp = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(temp.path());
    write_file(
        &paths.slim_file(),
        br#"{
  "preset": "work",
  "presets": {
    "work": {
      "reviewer": { "model": "acme/fast#high", "variant": "high" },
      "empty": { "model": "", "variant": "high" },
      "missing": { "variant": "high" },
      "zero": { "model": "zed/model" }
    },
    "idle": {
      "builder": { "model": "acme/old#low", "variant": "low" }
    }
  }
}"#,
    )
    .unwrap();
    write_file(
        &paths.omo_file(),
        br#"{
  "opencode": {
    "agents": {
      "planner": { "model": "acme/fast#high", "variant": "high" },
      "empty": { "model": "", "variant": "high" },
      "missing": { "variant": "high" }
    },
    "categories": {
      "coding": { "model": "zed/category#max", "variant": "max" },
      "empty": { "model": "", "variant": "max" }
    }
  }
}"#,
    )
    .unwrap();

    let references = scan_plugin_references(&paths).unwrap();

    assert_eq!(
        references,
        vec![
            ModelReference {
                source: ReferenceSource::SlimPreset,
                location: "presets.idle.builder.model".to_owned(),
                model_ref: providers::ModelRef::new("acme", "old").unwrap(),
            },
            ModelReference {
                source: ReferenceSource::SlimPreset,
                location: "presets.work.reviewer.model".to_owned(),
                model_ref: providers::ModelRef::new("acme", "fast").unwrap(),
            },
            ModelReference {
                source: ReferenceSource::SlimPreset,
                location: "presets.work.zero.model".to_owned(),
                model_ref: providers::ModelRef::new("zed", "model").unwrap(),
            },
            ModelReference {
                source: ReferenceSource::OmoAgent,
                location: "opencode.agents.planner.model".to_owned(),
                model_ref: providers::ModelRef::new("acme", "fast").unwrap(),
            },
            ModelReference {
                source: ReferenceSource::OmoCategory,
                location: "opencode.categories.coding.model".to_owned(),
                model_ref: providers::ModelRef::new("zed", "category").unwrap(),
            },
        ]
    );
}

#[test]
fn scan_plugin_references_missing_sources_are_empty() {
    use mom_core::refs::scan_plugin_references;

    for (name, write_empty_sources) in [("missing", false), ("without-blocks", true)] {
        let temp = tempfile::tempdir().unwrap();
        let paths = ConfigPaths::for_home(temp.path());
        if write_empty_sources {
            write_file(&paths.slim_file(), br#"{}"#).unwrap();
            write_file(&paths.omo_file(), br#"{}"#).unwrap();
        }

        assert!(
            scan_plugin_references(&paths).unwrap().is_empty(),
            "{name} plugin sources must not produce references"
        );
    }
}

#[test]
fn scan_plugin_references_rejects_malformed_shapes_without_writes() {
    use mom_core::refs::scan_plugin_references;

    fn tree(path: &std::path::Path) -> BTreeMap<PathBuf, Vec<u8>> {
        fn visit(path: &std::path::Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
            if path.is_dir() {
                out.insert(path.to_path_buf(), Vec::new());
                for entry in fs::read_dir(path).unwrap() {
                    visit(&entry.unwrap().path(), out);
                }
            } else {
                out.insert(path.to_path_buf(), fs::read(path).unwrap());
            }
        }

        let mut out = BTreeMap::new();
        visit(path, &mut out);
        out
    }

    let cases: [(&str, &[u8], &[u8], &str); 8] = [
        (
            "slim-presets",
            br#"{"presets": []}"#,
            br#"{}"#,
            "Slim presets must be an object",
        ),
        (
            "slim-preset-entries",
            br#"{"presets":{"work":[]}}"#,
            br#"{}"#,
            "Slim presets.work must be an object",
        ),
        (
            "slim-agent-entry",
            br#"{"presets":{"work":{"reviewer":[]}}}"#,
            br#"{}"#,
            "Slim presets.work.reviewer must be an object",
        ),
        (
            "omo-opencode",
            br#"{}"#,
            br#"{"opencode":[]}"#,
            "OMO opencode must be an object",
        ),
        (
            "omo-agents",
            br#"{}"#,
            br#"{"opencode":{"agents":[]}}"#,
            "OMO opencode.agents must be an object",
        ),
        (
            "omo-categories",
            br#"{}"#,
            br#"{"opencode":{"categories":[]}}"#,
            "OMO opencode.categories must be an object",
        ),
        (
            "omo-agent-entry",
            br#"{}"#,
            br#"{"opencode":{"agents":{"planner":[]}}}"#,
            "OMO opencode.agents.planner must be an object",
        ),
        (
            "omo-category-entry",
            br#"{}"#,
            br#"{"opencode":{"categories":{"coding":[]}}}"#,
            "OMO opencode.categories.coding must be an object",
        ),
    ];

    for (name, slim_content, omo_content, expected_message) in cases {
        let temp = tempfile::tempdir().unwrap();
        let paths = ConfigPaths::for_home(temp.path());
        write_file(&paths.slim_file(), slim_content).unwrap();
        write_file(&paths.omo_file(), omo_content).unwrap();
        let before = tree(temp.path());

        let error = scan_plugin_references(&paths).unwrap_err();

        assert_eq!(error.code, ErrorCode::ValidationFailed, "{name}");
        assert!(
            error.message.contains(expected_message),
            "{name}: {}",
            error.message
        );
        assert_eq!(
            tree(temp.path()),
            before,
            "{name} must not write plugin sources"
        );
    }
}

#[test]
fn agent_model_references_reject_invalid_model_without_writes() {
    let home = temp_home("agent-invalid-model-ref");
    let path = home.paths.opencode_file();
    write_file(&path, br#"{"agents":{"helper":{"model":"invalid-model"}}}"#).unwrap();
    let before = fs::read(&path).unwrap();

    let error = opencode_mom_tauri::agents::model_references(&home.paths).unwrap_err();

    assert_eq!(error.code, ErrorCode::ValidationFailed);
    assert_eq!(
        error.message,
        "agent model must be a complete provider/model reference: invalid-model"
    );
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn delete_model_guarded_referenced_by_inline_agent_is_blocked_without_writes() {
    let home = temp_home("model-agent-reference");
    let path = home.paths.opencode_file();
    write_file(
        &path,
        br#"{"agents":{"reviewer":{"model":"acme/old"}},"providers":{"acme":{"name":"Acme","models":{"old":{},"fast":{}}}}}"#,
    )
    .unwrap();
    let before = fs::read(&path).unwrap();

    let error =
        opencode_mom_tauri::providers::delete_model_guarded(&home.paths, "acme/old").unwrap_err();

    assert_eq!(error.code, ErrorCode::ReferencesBlocked);
    assert_eq!(error.message, "acme/old is referenced by 1 location(s)");
    assert_eq!(
        error.detail.as_deref(),
        Some("opencode-inline-agent at agents.reviewer.model")
    );
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn delete_provider_guarded_referenced_by_slim_plugin_is_blocked_without_writes() {
    let home = temp_home("provider-plugin-reference");
    let opencode_path = home.paths.opencode_file();
    write_file(
        &opencode_path,
        br#"{"providers":{"acme":{"name":"Acme","models":{}}}}"#,
    )
    .unwrap();
    write_file(
        &home.paths.slim_file(),
        br#"{"presets":{"work":{"reviewer":{"model":"acme/fast","variant":"high"}}}}"#,
    )
    .unwrap();
    let before = fs::read(&opencode_path).unwrap();

    let error =
        opencode_mom_tauri::providers::delete_provider_guarded(&home.paths, "acme").unwrap_err();

    assert_eq!(error.code, ErrorCode::ReferencesBlocked);
    assert_eq!(error.message, "acme is referenced by 1 location(s)");
    assert_eq!(
        error.detail.as_deref(),
        Some("slim-preset at presets.work.reviewer.model")
    );
    assert_eq!(fs::read(&opencode_path).unwrap(), before);
}

#[test]
fn delete_unreferenced_model_then_provider_succeeds() {
    let home = temp_home("unreferenced-model-provider");
    let path = home.paths.opencode_file();
    write_file(
        &path,
        br#"{"providers":{"acme":{"name":"Acme","models":{"keep":{}}}}}"#,
    )
    .unwrap();

    opencode_mom_tauri::providers::delete_model_guarded(&home.paths, "acme/keep").unwrap();
    opencode_mom_tauri::providers::delete_provider_guarded(&home.paths, "acme").unwrap();

    let after = fs::read_to_string(&path).unwrap();
    assert!(!after.contains("\"acme\""));
    assert!(after.contains("{}") || after.trim() == "{}" || after.contains("providers"));
}

#[test]
fn delete_invalid_or_malformed_guarded_refuses_without_writes() {
    let home = temp_home("invalid-malformed-delete");
    let path = home.paths.opencode_file();
    write_file(
        &path,
        br#"{"agents":{"helper":{"model":"invalid"}},"providers":{"acme":{"name":"Acme","models":{}}}}"#,
    )
    .unwrap();
    let before = fs::read(&path).unwrap();

    let error =
        opencode_mom_tauri::providers::delete_model_guarded(&home.paths, "invalid").unwrap_err();

    assert_eq!(error.code, ErrorCode::ValidationFailed);
    assert_eq!(error.message, "invalid model reference: invalid");
    assert_eq!(fs::read(&path).unwrap(), before);

    let error =
        opencode_mom_tauri::providers::delete_provider_guarded(&home.paths, "not/a/provider")
            .unwrap_err();
    assert_eq!(error.code, ErrorCode::ValidationFailed);
    assert_eq!(
        error.message,
        "agent model must be a complete provider/model reference: invalid"
    );
    assert_eq!(fs::read(&path).unwrap(), before);

    write_file(&path, b"{broken").unwrap();
    let malformed_before = fs::read(&path).unwrap();

    let error =
        opencode_mom_tauri::providers::delete_model_guarded(&home.paths, "acme/keep").unwrap_err();
    assert_eq!(error.code, ErrorCode::ValidationFailed);
    assert!(error.message.contains("malformed JSONC document"));

    let error =
        opencode_mom_tauri::providers::delete_provider_guarded(&home.paths, "acme").unwrap_err();
    assert_eq!(error.code, ErrorCode::ValidationFailed);
    assert!(error.message.contains("malformed JSONC document"));

    assert_eq!(fs::read(&path).unwrap(), malformed_before);
}
