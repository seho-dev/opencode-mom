use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use opencode_mom_tauri::document::write_file;
use opencode_mom_tauri::error::ErrorCode;
use opencode_mom_tauri::models::{
    AgentModelBinding, AppConfig, GroupType, ModelGroup, OmoCategoryMapping,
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
