use super::*;

fn fixture() -> (tempfile::TempDir, crate::paths::ConfigPaths) {
    let home = tempfile::tempdir().expect("temporary home");
    let paths = crate::paths::ConfigPaths::for_home(home.path());
    (home, paths)
}

fn write_inline(paths: &crate::paths::ConfigPaths, content: &str) -> PathBuf {
    let path = paths.opencode_file();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, content).unwrap();
    path
}

fn write_markdown(paths: &crate::paths::ConfigPaths, id: &str, content: &str) -> PathBuf {
    let path = paths.global_agents_dir().join(id).with_extension("md");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, content).unwrap();
    path
}

#[test]
fn delete_guarded_blocks_referenced_agent_and_keeps_sources_unchanged() {
    let (_home, paths) = fixture();
    let original = r#"{"agents":{"helper":{"description":"original"}},"default_agent":"helper"}"#;
    let opencode = write_inline(&paths, original);

    let error = delete_guarded(&paths, "helper", Some(AgentStorage::Inline))
        .expect_err("a referenced agent must not be deleted");

    assert_eq!(error.code, ErrorCode::ReferencesBlocked);
    assert!(
        error
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("default_agent")),
        "detail should name the blocking reference: {:?}",
        error.detail
    );
    assert_eq!(fs::read_to_string(&opencode).unwrap(), original);
}

#[test]
fn delete_guarded_removes_unreferenced_inline_agent() {
    let (_home, paths) = fixture();
    let opencode = write_inline(
        &paths,
        r#"{"agents":{"helper":{"description":"original"}},"keep":true}"#,
    );

    let result = delete_guarded(&paths, "helper", Some(AgentStorage::Inline))
        .expect("an unreferenced inline agent is deleted");

    assert_eq!(result.id, "helper");
    assert_eq!(result.deleted_storage, AgentStorage::Inline);
    assert!(result.replacement.is_none());
    assert!(!result.another_source_takes_over);

    let remaining: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&opencode).unwrap()).unwrap();
    assert!(remaining
        .get("agents")
        .and_then(|agents| agents.get("helper"))
        .is_none());
    assert_eq!(remaining.get("keep"), Some(&serde_json::json!(true)));
    assert_eq!(get(&paths, "helper").unwrap_err().code, ErrorCode::NotFound);
}

#[test]
fn delete_guarded_rejects_ambiguous_inline_and_markdown_storage_without_target() {
    let (_home, paths) = fixture();
    let inline = r#"{"agents":{"helper":{"description":"inline"}}}"#;
    let opencode = write_inline(&paths, inline);
    let markdown_content = "---\ndescription: markdown\n---\nbody";
    let markdown = write_markdown(&paths, "helper", markdown_content);

    let error = delete_guarded(&paths, "helper", None)
        .expect_err("an ambiguous agent must require an explicit storage target");

    assert_eq!(error.code, ErrorCode::ValidationFailed);
    assert_eq!(fs::read_to_string(&opencode).unwrap(), inline);
    assert_eq!(fs::read_to_string(&markdown).unwrap(), markdown_content);
}

#[test]
fn delete_guarded_protects_builtin_agents() {
    let (_home, paths) = fixture();
    assert!(
        built_in_agent_ids().contains("build"),
        "catalog contains the built-in fixture"
    );

    let error = delete_guarded(&paths, "build", Some(AgentStorage::GlobalMarkdown))
        .expect_err("a built-in agent must be protected");

    assert_eq!(error.code, ErrorCode::ReferencesBlocked);
    assert!(error.message.contains("built-in"));
    assert!(!paths.global_agents_dir().join("build.md").exists());
}
