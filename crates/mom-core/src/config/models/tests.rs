use super::*;
use serde_json::json;

#[test]
fn legacy_config_without_preferences_yields_defaults() {
    let config: AppConfig = serde_json::from_value(json!({
        "groups": [],
        "state": { "selectedGroupID": null, "selectedGroupName": null }
    }))
    .expect("legacy config should deserialize");
    assert_eq!(config.state.preferences, AppPreferences::default());
    assert_eq!(config.state.preferences.theme, ThemePreference::Dark);
    assert_eq!(config.state.preferences.locale, LocalePreference::En);
    assert_eq!(
        config.state.preferences.default_plugin,
        DefaultPlugin::Native
    );
    assert!(!config.state.island_enabled);
    assert!(!config.state.logging_enabled);
    assert_eq!(config.state.notifications, NotificationSettings::default());
    assert!(config.projects.is_empty());
    assert_eq!(config.state.selected_project_id, None);
}

#[test]
fn explicit_preferences_round_trip_unchanged() {
    let config: AppConfig = serde_json::from_value(json!({
        "groups": [],
        "state": {
            "selectedGroupID": null,
            "selectedGroupName": null,
            "preferences": { "theme": "light", "locale": "zh" }
        }
    }))
    .expect("config with preferences should deserialize");
    let encoded = serde_json::to_string(&config).expect("serialize config");
    let decoded: AppConfig = serde_json::from_str(&encoded).expect("deserialize config");
    assert_eq!(decoded, config);
    assert_eq!(decoded.state.preferences.theme, ThemePreference::Light);
    assert_eq!(decoded.state.preferences.locale, LocalePreference::Zh);
    assert_eq!(
        decoded.state.preferences.default_plugin,
        DefaultPlugin::Native
    );
}

#[test]
fn default_config_serializes_preferences() {
    let value = serde_json::to_value(AppConfig::default()).expect("serialize default config");
    assert_eq!(
        value["state"]["preferences"],
        json!({ "theme": "dark", "locale": "en", "defaultPlugin": "native" })
    );
    assert_eq!(value["projects"], json!([]));
    assert_eq!(value["state"]["selectedProjectId"], Value::Null);
    assert_eq!(value["state"]["islandEnabled"], false);
    assert_eq!(value["state"]["loggingEnabled"], false);
}

#[test]
fn default_plugin_preferences_round_trip_canonical_values() {
    for (plugin, name) in [
        (DefaultPlugin::Native, "native"),
        (DefaultPlugin::Slim, "slim"),
        (DefaultPlugin::Omo, "omo"),
    ] {
        let preferences = AppPreferences {
            default_plugin: plugin,
            ..Default::default()
        };
        let value = serde_json::to_value(preferences).unwrap();
        assert_eq!(value["defaultPlugin"], name);
        assert_eq!(
            serde_json::from_value::<AppPreferences>(value).unwrap(),
            preferences
        );
    }
}

#[test]
fn default_plugin_preferences_reject_legacy_and_unknown_values() {
    for name in ["opencode", "oh-my-openagent", "unknown", "Native", ""] {
        assert!(serde_json::from_value::<AppPreferences>(json!({
            "theme": "dark", "locale": "en", "defaultPlugin": name
        }))
        .is_err());
    }
}

#[test]
fn native_spellcheck_absent_deserializes_as_none() {
    // Configs written before this field existed must deserialize with None, not false.
    let prefs: AppPreferences = serde_json::from_value(
        json!({ "theme": "dark", "locale": "en", "defaultPlugin": "native" }),
    )
    .expect("deserialize without nativeSpellcheck");
    assert_eq!(prefs.native_spellcheck, None);
}

#[test]
fn native_spellcheck_explicit_false_round_trips_as_some_false() {
    // Stored false must survive a round-trip as Some(false), distinguishable from None.
    let prefs: AppPreferences = serde_json::from_value(
        json!({ "theme": "dark", "locale": "en", "nativeSpellcheck": false }),
    )
    .expect("deserialize with nativeSpellcheck: false");
    assert_eq!(prefs.native_spellcheck, Some(false));
    let value = serde_json::to_value(prefs).expect("serialize");
    assert_eq!(value["nativeSpellcheck"], json!(false));
    // Round-trip is stable.
    let decoded: AppPreferences = serde_json::from_value(value).expect("re-deserialize");
    assert_eq!(decoded.native_spellcheck, Some(false));
}

#[test]
fn native_spellcheck_explicit_true_round_trips_as_some_true() {
    let prefs: AppPreferences = serde_json::from_value(
        json!({ "theme": "dark", "locale": "en", "nativeSpellcheck": true }),
    )
    .expect("deserialize with nativeSpellcheck: true");
    assert_eq!(prefs.native_spellcheck, Some(true));
    let value = serde_json::to_value(prefs).expect("serialize");
    assert_eq!(value["nativeSpellcheck"], json!(true));
    let decoded: AppPreferences = serde_json::from_value(value).expect("re-deserialize");
    assert_eq!(decoded.native_spellcheck, Some(true));
}

#[test]
fn native_spellcheck_none_does_not_appear_in_serialized_output() {
    // None must be omitted — same contract as absent-on-the-wire.
    let prefs = AppPreferences {
        native_spellcheck: None,
        ..Default::default()
    };
    let value = serde_json::to_value(prefs).expect("serialize");
    assert!(value.get("nativeSpellcheck").is_none());
}

#[test]
fn group_types_keep_frozen_wire_values() {
    for (group_type, name) in [
        (GroupType::Native, "opencode"),
        (GroupType::Slim, "slim"),
        (GroupType::Omo, "oh-my-openagent"),
    ] {
        assert_eq!(serde_json::to_value(group_type).unwrap(), name);
        assert_eq!(
            serde_json::from_value::<GroupType>(json!(name)).unwrap(),
            group_type
        );
    }
}

#[test]
fn group_model_references_preserves_all_fields_order_and_empty_values() {
    let mut group: ModelGroup = serde_json::from_value(json!({
        "id": Uuid::nil(),
        "name": "References",
        "description": "",
        "type": "opencode",
        "openCodeAgentOverrides": [
            {"agentName": "second", "modelRef": "provider/shared"},
            {"agentName": "first", "modelRef": "provider/shared"}
        ],
        "slimAgentOverrides": [{"agentName": "slim", "modelRef": "provider/slim"}],
        "omoAgentOverrides": [{"agentName": "omo", "modelRef": "provider/omo"}],
        "omoCategoryMappings": [{"categoryName": "", "modelRef": ""}],
        "isEnabled": false,
        "updatedAt": "1970-01-01T00:00:00Z"
    }))
    .unwrap();
    let expected = vec![
        ("openCodeAgentOverrides", "second", "provider/shared"),
        ("openCodeAgentOverrides", "first", "provider/shared"),
        ("slimAgentOverrides", "slim", "provider/slim"),
        ("omoAgentOverrides", "omo", "provider/omo"),
        ("omoCategoryMappings", "", ""),
    ];
    for group_type in [GroupType::Native, GroupType::Slim, GroupType::Omo] {
        group.group_type = group_type;
        assert_eq!(group_model_references(&group).collect::<Vec<_>>(), expected);
    }

    group.open_code_agent_overrides.clear();
    group.slim_agent_overrides = None;
    group.omo_agent_overrides = None;
    group.omo_category_mappings = None;
    assert_eq!(group_model_references(&group).count(), 0);
    group.slim_agent_overrides = Some(vec![]);
    group.omo_agent_overrides = Some(vec![]);
    group.omo_category_mappings = Some(vec![]);
    assert_eq!(group_model_references(&group).count(), 0);
}

#[test]
fn project_selection_roundtrip_preserves_frozen_group_schema() {
    let id = Uuid::new_v4();
    let config: AppConfig = serde_json::from_value(json!({
        "projects": [{"id": id, "path": "/project"}],
        "state": {"selectedGroupID": id, "selectedProjectId": id}
    }))
    .unwrap();
    let encoded = serde_json::to_value(&config).unwrap();
    assert_eq!(encoded["state"]["selectedGroupID"], json!(id));
    assert_eq!(encoded["state"]["selectedProjectId"], json!(id));
    assert!(encoded["projects"][0].get("name").is_none());
    assert_eq!(
        serde_json::from_value::<AppConfig>(encoded).unwrap(),
        config
    );
    assert!(serde_json::from_value::<AppConfig>(
        json!({"projects": [{"id":"invalid", "path":"/project"}]})
    )
    .is_err());
}

#[test]
fn empty_object_deserializes_to_defaults() {
    let config: AppConfig = serde_json::from_value(json!({})).expect("empty object");
    assert_eq!(config, AppConfig::default());
}

#[test]
fn island_flag_is_independent_of_preferences() {
    let mut config: AppConfig = serde_json::from_value(json!({
        "state": { "islandEnabled": true }
    }))
    .unwrap();
    config.state.preferences = AppPreferences {
        theme: ThemePreference::Light,
        locale: LocalePreference::Zh,
        ..Default::default()
    };
    let encoded = serde_json::to_value(&config).unwrap();
    assert_eq!(encoded["state"]["islandEnabled"], true);
    assert!(encoded["state"]["preferences"]
        .get("islandEnabled")
        .is_none());
    assert!(
        serde_json::from_value::<AppConfig>(encoded)
            .unwrap()
            .state
            .island_enabled
    );
}

struct ConfigDirectory(tempfile::TempDir);

#[test]
fn logging_flag_is_independent_of_preferences() {
    let mut config: AppConfig = serde_json::from_value(json!({
        "state": { "loggingEnabled": true, "islandEnabled": true }
    }))
    .unwrap();
    config.state.preferences = AppPreferences {
        theme: ThemePreference::Light,
        locale: LocalePreference::Zh,
        ..Default::default()
    };
    let encoded = serde_json::to_value(&config).unwrap();
    assert_eq!(encoded["state"]["loggingEnabled"], true);
    assert!(encoded["state"]["preferences"]
        .get("loggingEnabled")
        .is_none());
    assert_eq!(
        serde_json::from_value::<AppConfig>(encoded).unwrap(),
        config
    );
}

impl ConfigDirectory {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn path(&self) -> &Path {
        self.0.path()
    }
}

#[test]
fn save_config_creates_and_replaces_without_backups() {
    let directory = ConfigDirectory::new();
    let path = directory.path().join("nested/config.json");
    let mut config = AppConfig::default();
    save_config(&path, &config).unwrap();
    assert_eq!(load_config(&path).unwrap(), config);
    config.state.island_enabled = true;
    config.state.preferences.locale = LocalePreference::Zh;
    save_config(&path, &config).unwrap();
    assert_eq!(load_config(&path).unwrap(), config);
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn save_config_publishes_new_bytes_without_truncating_the_previous_file() {
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;
    let directory = ConfigDirectory::new();
    let path = directory.path().join("config.json");
    let original = serde_json::to_vec_pretty(&AppConfig::default()).unwrap();
    fs::write(&path, &original).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    let mut previous = fs::File::open(&path).unwrap();
    let mut changed = AppConfig::default();
    changed.state.island_enabled = true;
    save_config(&path, &changed).unwrap();
    let mut previous_bytes = Vec::new();
    previous.read_to_end(&mut previous_bytes).unwrap();
    assert_eq!(previous_bytes, original);
    assert_eq!(load_config(&path).unwrap(), changed);
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn save_config_staging_failure_keeps_the_previous_bytes() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: geteuid takes no pointers and only reads the effective UID to skip root's permission bypass.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }

    let directory = ConfigDirectory::new();
    let path = directory.path().join("config.json");
    let original = serde_json::to_vec_pretty(&AppConfig::default()).unwrap();
    fs::write(&path, &original).unwrap();
    fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o500)).unwrap();
    let mut changed = AppConfig::default();
    changed.state.island_enabled = true;
    let result = save_config(&path, &changed);
    fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        result.unwrap_err().code,
        crate::error::ErrorCode::ConfigurationFailed
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
}

#[test]
fn save_config_rejects_non_regular_destination_without_artifacts() {
    let directory = ConfigDirectory::new();
    let path = directory.path().join("config.json");
    fs::create_dir(&path).unwrap();
    fs::write(path.join("keep"), "retained").unwrap();
    assert_eq!(
        save_config(&path, &AppConfig::default()).unwrap_err().code,
        crate::error::ErrorCode::ConfigurationFailed
    );
    assert_eq!(fs::read_to_string(path.join("keep")).unwrap(), "retained");
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn save_config_keeps_existing_symlink_and_target_permissions() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let directory = ConfigDirectory::new();
    let target = directory.path().join("target/config.json");
    fs::create_dir(target.parent().unwrap()).unwrap();
    fs::write(&target, "{}").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
    let alias = directory.path().join("config.json");
    symlink(&target, &alias).unwrap();
    let mut config = AppConfig::default();
    config.state.island_enabled = true;
    save_config(&alias, &config).unwrap();
    assert!(fs::symlink_metadata(&alias)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(load_config(&target).unwrap(), config);
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);
    assert_eq!(fs::read_dir(target.parent().unwrap()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn save_config_partial_write_failure_preserves_original_bytes() {
    const CHILD_DIRECTORY: &str = "MOM_CONFIG_WRITE_FAULT_DIRECTORY";
    let Some(directory) = std::env::var_os(CHILD_DIRECTORY) else {
        let directory = ConfigDirectory::new();
        fs::write(directory.path().join("config.json"), "{}").unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "models::tests::save_config_partial_write_failure_preserves_original_bytes",
                "--nocapture",
            ])
            .env(CHILD_DIRECTORY, directory.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "child {}: {}{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );

        return;
    };
    let directory = std::path::PathBuf::from(directory);
    let path = directory.join("config.json");
    let original = fs::read(&path).unwrap();
    let limit = libc::rlimit {
        rlim_cur: 64,
        rlim_max: 64,
    };
    assert_ne!(
        // SAFETY: SIG_IGN is a valid disposition for SIGXFSZ; this isolated child installs no Rust handler.
        unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) },
        libc::SIG_ERR
    );
    // SAFETY: limit is a live, initialized rlimit; only this disposable child gets the file-size limit.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &limit) }, 0);
    let error = save_config(&path, &AppConfig::default()).unwrap_err();
    assert_eq!(error.code, crate::error::ErrorCode::ConfigurationFailed);
    assert!(error.message.starts_with("write "));
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(fs::read_dir(directory).unwrap().count(), 1);
    // Control: a raw in-place write loses the original under the same fault.
    assert!(fs::write(
        &path,
        serde_json::to_vec_pretty(&AppConfig::default()).unwrap()
    )
    .is_err());
    assert_ne!(fs::read(&path).unwrap(), original);
}

#[test]
fn notification_settings_roundtrip_and_missing_fields_use_safe_defaults() {
    assert_eq!(
        serde_json::to_value(NotificationSettings::default()).unwrap(),
        json!({ "enabled": false, "agentCompleted": true, "approvalRequired": true, "agentError": true })
    );
    assert_eq!(
        serde_json::from_str::<NotificationSettings>("{}").unwrap(),
        NotificationSettings::default()
    );
    let mut config = AppConfig::default();
    config.state.notifications = NotificationSettings {
        enabled: true,
        agent_completed: false,
        approval_required: true,
        agent_error: false,
    };
    let json = serde_json::to_string(&config).unwrap();
    assert!(json.contains("\"notifications\""));
    let back: AppConfig = serde_json::from_str(&json).unwrap();
    assert_eq!(back, config);
}

#[test]
fn notification_settings_rejects_unknown_fields_and_bad_types() {
    use crate::models::NotificationSettings;
    assert!(serde_json::from_str::<NotificationSettings>(
        r#"{"enabled":true,"agentCompleted":true,"unknown":"x"}"#
    )
    .is_err());
    assert!(serde_json::from_str::<NotificationSettings>(r#"{"enabled":"yes"}"#).is_err());
}
