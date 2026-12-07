use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use opencode_mom_tauri::document::{write_file, JsoncDoc};
use opencode_mom_tauri::error::ErrorCode;
use opencode_mom_tauri::paths::ConfigPaths;
use opencode_mom_tauri::{agents, mcp, models, skills};
use serde_json::json;

struct Home(PathBuf);

/// Build an expectation path from a `/`-separated literal so it uses the same
/// separator as the resolved paths that production returns.
fn native(base: &std::path::Path, relative: &str) -> PathBuf {
    relative
        .split('/')
        .fold(base.to_owned(), |path, part| path.join(part))
}

impl Home {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("opencode-mom-resources-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn paths(&self) -> ConfigPaths {
        ConfigPaths::with_resource_parts(
            self.0.clone(),
            None,
            None,
            self.0.join(".config"),
            self.0.join("cwd"),
        )
    }

    fn write(&self, relative: &str, content: &str) -> PathBuf {
        let path = native(&self.0, relative);
        write_file(&path, content.as_bytes()).unwrap();
        path
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Minimal HTTP fixture server: one canned response per (path, status, body, length).
fn serve(
    responses: Vec<(&str, u16, String, Option<usize>)>,
) -> (String, thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let prefix = format!("/catalog/{}", uuid::Uuid::new_v4());
    let url = format!("http://{}{prefix}/", listener.local_addr().unwrap());
    let responses = responses
        .into_iter()
        .map(|(path, status, body, length)| (path.to_owned(), (status, body, length)))
        .collect::<BTreeMap<_, _>>();
    let expected = responses.len();
    let handle = thread::spawn(move || {
        let mut requests = Vec::new();
        for _ in 0..expected {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            loop {
                let mut buffer = [0; 1024];
                let count = stream.read(&mut buffer).unwrap();
                assert_ne!(count, 0);
                request.extend_from_slice(&buffer[..count]);
                if request.windows(4).any(|part| part == b"\r\n\r\n") {
                    break;
                }
            }

            let request = String::from_utf8(request).unwrap();
            let path = format!(
                "/catalog{}",
                request
                    .split_whitespace()
                    .nth(1)
                    .unwrap()
                    .strip_prefix(&prefix)
                    .unwrap()
            );
            let (status, body, length) = responses.get(&path).unwrap();
            write!(
                stream,
                "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                length.unwrap_or(body.len())
            )
            .unwrap();
            requests.push(path);
        }
        requests
    });
    (url, handle)
}

fn assert_catalog_requests(mut actual: Vec<String>, expected: &[&str]) {
    assert_eq!(
        actual.first().map(String::as_str),
        Some("/catalog/index.json")
    );
    actual.sort();
    let mut expected = expected
        .iter()
        .map(|path| path.to_string())
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(actual, expected);
}

fn skill_update(entry: &skills::SkillEntry, content: &str) -> skills::SkillUpdate {
    skills::SkillUpdate {
        id: entry.id.clone(),
        content: content.to_owned(),
        expected_content: entry.content.clone(),
        expected_path: entry.path.clone(),
    }
}

#[test]
fn global_paths_include_aliases_in_override_order_and_skip_relative_skills() {
    let home = Home::new();
    let paths = ConfigPaths::with_resource_parts(
        home.0.clone(),
        Some(PathBuf::from("override.jsonc")),
        Some(PathBuf::from("extra")),
        home.0.join("xdg"),
        home.0.join("cwd"),
    );
    assert_eq!(
        paths.global_config_files(),
        &[
            native(&home.0, "xdg/opencode/opencode.json"),
            native(&home.0, "xdg/opencode/opencode.jsonc"),
            native(&home.0, "cwd/extra/opencode.json"),
            native(&home.0, "cwd/extra/opencode.jsonc"),
            native(&home.0, "cwd/override.jsonc"),
        ]
    );
    assert_eq!(paths.opencode_file(), native(&home.0, "cwd/override.jsonc"));
    assert_eq!(
        paths.resolve_skill_path("~/custom"),
        Some(home.0.join("custom"))
    );
    assert_eq!(paths.resolve_skill_path("relative"), None);
    assert_eq!(
        paths.resolve_skill_path(&home.0.display().to_string()),
        Some(home.0.clone())
    );
    assert_eq!(
        paths.global_skill_dirs(),
        &[
            native(&home.0, ".claude/skills"),
            native(&home.0, ".agents/skills"),
            native(&home.0, "xdg/opencode/skill"),
            native(&home.0, "xdg/opencode/skills"),
            native(&home.0, "cwd/extra/skill"),
            native(&home.0, "cwd/extra/skills"),
        ]
    );
}

#[test]
fn project_scope_reads_only_exact_root_sources_and_preserves_global_paths() {
    let home = Home::new();
    let paths = home.paths();
    let original_paths = paths.clone();
    let cwd = std::env::current_dir().unwrap();
    let root = native(&home.0, "workspace/project");
    let mut source_files = Vec::new();
    for (index, relative) in [
        "opencode.json",
        "opencode.jsonc",
        ".opencode/opencode.json",
        ".opencode/opencode.jsonc",
    ]
    .into_iter()
    .enumerate()
    {
        source_files.push(home.write(&format!("workspace/project/{relative}"), &json!({
            "agents": {"shared": {"description": format!("source-{index}"), "steps": index}},
            "mcp": {"servers": {"shared": {"type":"local", "command":[format!("source-{index}")]}}},
            "skills": ["./team-skills", home.0.join("custom"), "~/custom", "http://127.0.0.1:1/ignored"]
        }).to_string()));
    }

    for outside in [
        ".config/opencode",
        "workspace",
        "workspace/sibling",
        "workspace/project/child",
    ] {
        home.write(&format!("{outside}/opencode.json"), r#"{"agents":{"outside":{}},"mcp":{"servers":{"outside":{"type":"local","command":["outside"]}}}}"#);
        home.write(&format!("{outside}/.opencode/agents/outside.md"), "outside");
        home.write(&format!("{outside}/.opencode/skills/Outside.md"), "outside");
    }
    home.write(".config/opencode/agents/global.md", "global");
    home.write(".config/opencode/skills/Global.md", "global");

    for ignored in [
        "workspace/project/team-skills",
        "workspace/project/.claude/skills",
        "workspace/project/.agents/skills",
        "custom",
    ] {
        home.write(&format!("{ignored}/Ignored.md"), "ignored custom skill");
    }
    home.write("workspace/project/.opencode/mode/ignored.md", "ignored");
    home.write("workspace/project/.opencode/modes/ignored.md", "ignored");
    home.write(
        "workspace/project/.opencode/agent/nested/reviewer.md",
        "singular",
    );
    let markdown = home.write(
        "workspace/project/.opencode/agents/nested/reviewer.md",
        "plural",
    );
    home.write("workspace/project/.opencode/skill/Shared.md", "singular");
    let skill_file = home.write("workspace/project/.opencode/skills/Shared.md", "plural");
    let project = models::add_project(&paths.config_file(), root.to_str().unwrap()).unwrap();
    let scoped = paths.for_project(Some(project.id)).unwrap();
    let canonical = fs::canonicalize(&root).unwrap();
    assert_eq!(
        scoped.global_config_files(),
        [
            canonical.join("opencode.json"),
            canonical.join("opencode.jsonc"),
            native(&canonical, ".opencode/opencode.json"),
            native(&canonical, ".opencode/opencode.jsonc")
        ]
    );
    assert_eq!(scoped.opencode_file(), paths.opencode_file());
    assert_eq!(scoped.config_file(), paths.config_file());
    let app_config_before = fs::read(paths.config_file()).unwrap();
    let global_before = fs::read(paths.opencode_file()).unwrap();
    let inline = agents::get(&scoped, "shared").unwrap();
    assert_eq!(inline.inline_sources.len(), 4);
    assert_eq!(inline.effective["description"], "source-3");
    let dto: mom_core::agents::dto::AgentDefinitionDto = inline.into();
    assert_eq!(
        dto.sources
            .iter()
            .map(|source| source.path.clone().unwrap())
            .collect::<Vec<_>>(),
        scoped
            .global_config_files()
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
    );
    let reviewer = agents::get(&scoped, "nested/reviewer").unwrap();
    assert_eq!(reviewer.markdown.len(), 2);
    assert_eq!(reviewer.effective["system"], "plural");
    assert_eq!(
        reviewer.markdown.last().unwrap().path,
        native(&canonical, ".opencode/agents/nested/reviewer.md")
    );
    assert_eq!(agents::list(&scoped).unwrap().len(), 2);
    let server = mcp::get(&scoped, "shared").unwrap();
    assert_eq!(server.target, "source-3");
    assert_eq!(server.source_paths.len(), 4);
    assert_eq!(
        server.source_path,
        native(&canonical, ".opencode/opencode.jsonc")
            .display()
            .to_string()
    );
    assert_eq!(mcp::list(&scoped).unwrap().data.len(), 1);
    let skill = skills::get(&scoped, "Shared").unwrap();
    assert_eq!(skill.content, "plural");
    assert_eq!(
        skill.path,
        native(&canonical, ".opencode/skills/Shared.md")
            .display()
            .to_string()
    );
    let listed = skills::list(&scoped).unwrap();
    assert_eq!(listed.data.len(), 1);
    assert!(listed.diagnostics.is_empty());
    assert!(agents::get(&scoped, "outside").is_err());
    assert!(agents::get(&scoped, "../shared").is_err());
    assert!(skills::get(&scoped, "Ignored").is_err());
    assert_eq!(paths.for_project(None).unwrap(), original_paths);
    assert_eq!(paths, original_paths);
    assert_eq!(std::env::current_dir().unwrap(), cwd);
    assert_eq!(fs::read(paths.config_file()).unwrap(), app_config_before);
    assert_eq!(fs::read(paths.opencode_file()).unwrap(), global_before);
    assert_eq!(fs::read_to_string(markdown).unwrap(), "plural");
    assert_eq!(fs::read_to_string(skill_file).unwrap(), "plural");
    assert!(skills::get(&paths, "Global").is_ok());
    assert!(agents::get(&paths, "global").is_ok());
    assert!(agents::get(&paths, "shared").is_err());
    assert!(mcp::get(&paths, "shared").is_err());
    fs::remove_dir_all(&root).unwrap();
    assert_eq!(
        paths.for_project(Some(project.id)).unwrap_err().code,
        ErrorCode::NotFound
    );

    for error in [
        agents::list(&scoped).unwrap_err(),
        mcp::list(&scoped).unwrap_err(),
        skills::list(&scoped).unwrap_err(),
    ] {
        assert_eq!(error.code, ErrorCode::NotFound);
    }
    assert_eq!(
        models::load_config(&paths.config_file()).unwrap().projects,
        [project]
    );
    assert!(source_files.iter().all(|path| !path.exists()));
}

#[test]
fn global_aliases_and_absolute_home_remote_skill_sources_skip_relative_paths() {
    let home = Home::new();
    let paths = ConfigPaths::with_resource_parts(
        home.0.clone(),
        None,
        Some(home.0.join("override")),
        home.0.join(".config"),
        home.0.join("cwd"),
    );
    home.write(".claude/skills/Claude.md", "claude");
    home.write(".agents/skills/Agents.md", "agents");
    home.write(".config/opencode/skill/Shared.md", "native singular");
    home.write(".config/opencode/skills/Shared.md", "native plural");
    home.write("override/skill/Shared.md", "override singular");
    let shared_path = home.write("override/skills/Shared.md", "override plural");
    home.write(".config/opencode/agent/native.md", "native singular");
    home.write(".config/opencode/agents/native-plural.md", "native plural");
    home.write("override/agent/override.md", "override singular");
    home.write("override/agents/override-plural.md", "override plural");
    home.write("override/mode/ignored.md", "ignored");
    home.write("override/modes/ignored.md", "ignored");
    home.write("absolute/Absolute.md", "absolute");
    home.write("home-source/Home.md", "home");
    home.write("cwd/team-skills/Relative.md", "relative ignored");
    home.write("cwd/not-a-directory", "would diagnose if read");
    let (url, server) = serve(vec![
        (
            "/catalog/index.json",
            200,
            json!({"skills":[{"name":"Remote","files":["Remote.md"]}]}).to_string(),
            None,
        ),
        ("/catalog/Remote/Remote.md", 200, "remote".to_owned(), None),
    ]);
    home.write("override/opencode.json", &json!({"skills": ["./team-skills", "not-a-directory", home.0.join("absolute"), "~/home-source", url]}).to_string());
    let listed = skills::list(&paths).unwrap();
    assert!(listed.diagnostics.is_empty(), "{:?}", listed.diagnostics);
    assert_eq!(
        listed
            .data
            .iter()
            .map(|skill| skill.id.as_str())
            .collect::<Vec<_>>(),
        ["Absolute", "Agents", "Claude", "Home", "Remote", "Shared"]
    );
    assert_eq!(
        listed
            .data
            .iter()
            .find(|skill| skill.id == "Remote")
            .unwrap()
            .kind,
        skills::SkillKind::Remote
    );
    let shared = listed
        .data
        .iter()
        .find(|skill| skill.id == "Shared")
        .unwrap();
    assert_eq!(shared.content, "override plural");
    assert_eq!(shared.path, shared_path.display().to_string());
    assert_catalog_requests(
        server.join().unwrap(),
        &["/catalog/index.json", "/catalog/Remote/Remote.md"],
    );
    assert_eq!(
        agents::list(&paths)
            .unwrap()
            .iter()
            .map(|agent| agent.id.as_str())
            .collect::<Vec<_>>(),
        ["native", "native-plural", "override", "override-plural"]
    );
}

#[test]
fn project_scope_rejects_managed_global_roots_but_not_ancestors_or_unrelated_projects() {
    let home = Home::new();
    let paths = ConfigPaths::with_resource_parts(
        home.0.clone(),
        Some(native(&home.0, "selected/custom.jsonc")),
        Some(home.0.join("override")),
        home.0.join(".config"),
        home.0.join("cwd"),
    );

    for relative in [
        ".config/opencode",
        ".config/opencode/agents",
        ".config/opencode/skill",
        ".claude/skills",
        ".agents/skills",
        "override",
        "override/agents",
    ] {
        let root = home.0.join(relative);
        fs::create_dir_all(&root).unwrap();
        assert_eq!(
            paths.validate_project_directory(&root).unwrap_err().code,
            ErrorCode::ValidationFailed,
            "{relative}",
        );
        let project = models::add_project(&paths.config_file(), root.to_str().unwrap()).unwrap();
        assert_eq!(
            paths.for_project(Some(project.id)).unwrap_err().code,
            ErrorCode::ValidationFailed,
            "{relative}",
        );
    }

    for relative in [
        "",
        ".config",
        "project",
        "override-sibling",
        "selected",
        "override/unrelated-project",
        ".config/opencode/unrelated-project",
    ] {
        let root = home.0.join(relative);
        fs::create_dir_all(&root).unwrap();
        assert!(
            paths.validate_project_directory(&root).is_ok(),
            "{relative}"
        );
        let project = models::add_project(&paths.config_file(), root.to_str().unwrap()).unwrap();
        assert!(paths.for_project(Some(project.id)).is_ok(), "{relative}");
    }
}

#[cfg(unix)]
#[test]
fn project_scope_rejects_global_directory_aliases_and_fixed_source_aliases() {
    use std::os::unix::fs::symlink;

    for global_is_alias in [false, true] {
        let home = Home::new();
        let global = native(&home.0, ".config/opencode");
        fs::create_dir_all(global.parent().unwrap()).unwrap();
        let root = home.0.join("project");
        let path = if global_is_alias {
            fs::create_dir(&root).unwrap();
            symlink(&root, &global).unwrap();
            root
        } else {
            fs::create_dir(&global).unwrap();
            symlink(&global, &root).unwrap();
            root
        };
        let paths = home.paths();
        assert_eq!(
            paths.validate_project_directory(&path).unwrap_err().code,
            ErrorCode::ValidationFailed
        );
        let project = models::add_project(&paths.config_file(), path.to_str().unwrap()).unwrap();
        assert_eq!(
            paths.for_project(Some(project.id)).unwrap_err().code,
            ErrorCode::ValidationFailed
        );
    }

    let home = Home::new();
    let paths = home.paths();
    let global_file = home.write(".config/opencode/opencode.json", "{}");
    let root = home.0.join("project");
    fs::create_dir(&root).unwrap();
    let project = models::add_project(&paths.config_file(), root.to_str().unwrap()).unwrap();
    let scoped = paths.for_project(Some(project.id)).unwrap();
    let config_before = fs::read(paths.config_file()).unwrap();
    symlink(&global_file, root.join("opencode.json")).unwrap();
    assert_eq!(
        paths.for_project(Some(project.id)).unwrap_err().code,
        ErrorCode::ValidationFailed
    );

    for error in [
        agents::list(&scoped).unwrap_err(),
        mcp::list(&scoped).unwrap_err(),
        skills::list(&scoped).unwrap_err(),
    ] {
        assert_eq!(error.code, ErrorCode::ValidationFailed);
    }
    assert_eq!(fs::read(paths.config_file()).unwrap(), config_before);
    assert_eq!(fs::read_to_string(&global_file).unwrap(), "{}");
    fs::remove_file(root.join("opencode.json")).unwrap();
    symlink(global_file.parent().unwrap(), root.join(".opencode")).unwrap();
    assert_eq!(
        paths.for_project(Some(project.id)).unwrap_err().code,
        ErrorCode::ValidationFailed
    );
}

#[test]
fn project_scope_rejects_pinned_fixed_config_but_not_an_unrelated_explicit_filename() {
    for (filename, overlaps) in [("opencode.jsonc", true), ("custom.jsonc", false)] {
        let home = Home::new();
        let root = home.0.join("project");
        fs::create_dir(&root).unwrap();
        let explicit = root.join(filename);
        let paths = ConfigPaths::with_resource_parts(
            home.0.clone(),
            Some(explicit),
            None,
            home.0.join(".config"),
            home.0.join("cwd"),
        );
        let project = models::add_project(&paths.config_file(), root.to_str().unwrap()).unwrap();
        let result = paths.for_project(Some(project.id));
        if overlaps {
            assert_eq!(result.unwrap_err().code, ErrorCode::ValidationFailed);
        } else {
            assert!(result.is_ok());
        }
    }
}

#[cfg(unix)]
#[test]
fn unrelated_unreadable_global_resources_do_not_block_project_browsing() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: geteuid takes no pointers and only reads the effective UID to skip root's permission bypass.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }

    let home = Home::new();
    let global = native(&home.0, ".config/opencode");
    let root = home.0.join("project");
    fs::create_dir_all(&global).unwrap();
    fs::create_dir(&root).unwrap();
    let paths = home.paths();
    let project = models::add_project(&paths.config_file(), root.to_str().unwrap()).unwrap();
    fs::set_permissions(&global, fs::Permissions::from_mode(0o0)).unwrap();
    let scoped = paths.for_project(Some(project.id));
    fs::set_permissions(&global, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(scoped.is_ok());
}

#[test]
fn malformed_global_path_does_not_block_an_unrelated_project() {
    let home = Home::new();
    home.write(".config/opencode", "not a directory");
    let root = home.0.join("project");
    fs::create_dir(&root).unwrap();
    let paths = home.paths();
    let project = models::add_project(&paths.config_file(), root.to_str().unwrap()).unwrap();
    assert!(paths.for_project(Some(project.id)).is_ok());
}

#[test]
fn global_skill_alias_update_keeps_existing_singular_path() {
    let home = Home::new();
    let path = home.write(".config/opencode/skill/Existing.md", "original");
    let current = skills::get(&home.paths(), "Existing").unwrap();
    skills::update(&home.paths(), skill_update(&current, "edited")).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "edited");
    assert!(!native(&home.0, ".config/opencode/skills/Existing.md").exists());
    assert!(!native(&home.0, ".config/opencode/skills/Existing").exists());
}

#[test]
fn explicit_selected_config_is_managed_but_unselected_projects_are_not_discovered() {
    let home = Home::new();
    let managed = native(&home.0, ".config/opencode/opencode.json");
    let paths = ConfigPaths::with_resource_parts(
        home.0.clone(),
        Some(managed.clone()),
        None,
        home.0.join(".config"),
        home.0.join("cwd"),
    );
    assert_eq!(
        paths.global_config_files(),
        &[native(&home.0, ".config/opencode/opencode.jsonc"), managed]
    );
    home.write(
        ".config/opencode/opencode.json",
        r#"{"mcp":{"servers":{"shared":{"type":"local","command":["global"]}}},"skills":["~/cwd/relative"]}"#,
    );
    home.write("cwd/relative/Global.md", "global configured skill");
    let project = home.write(
        "cwd/opencode.jsonc",
        r#"{"mcp":{"servers":{"shared":{"type":"local","command":["project"]},"project-only":{"type":"local","command":["project"]}}},"skills":["~/cwd/project-skills"]}"#,
    );
    home.write("cwd/project-skills/Project.md", "project configured skill");
    let before = fs::read_to_string(&project).unwrap();
    let paths = ConfigPaths::with_resource_parts(
        home.0.clone(),
        None,
        None,
        home.0.join(".config"),
        home.0.join("cwd"),
    );
    let servers = mcp::list(&paths).unwrap();
    assert_eq!(servers.data.len(), 1);
    assert_eq!(servers.data[0].target, "global");
    let listed_skills = skills::list(&paths).unwrap();
    assert_eq!(listed_skills.data.len(), 1);
    assert_eq!(listed_skills.data[0].id, "Global");
    mcp::delete(&paths, "shared").unwrap();
    assert_eq!(fs::read_to_string(&project).unwrap(), before);
    assert_eq!(
        mcp::delete(&paths, "project-only").unwrap_err().code,
        ErrorCode::NotFound
    );
    assert_eq!(fs::read_to_string(&project).unwrap(), before);
    home.write(".config/opencode/opencode.json", r#"{"mcp":{"servers":{"shared":{"type":"local","command":["global"]}}},"skills":["~/cwd/relative"]}"#);
    let selected = ConfigPaths::with_resource_parts(
        home.0.clone(),
        Some(PathBuf::from("opencode.jsonc")),
        None,
        home.0.join(".config"),
        home.0.join("cwd"),
    );
    assert_eq!(selected.opencode_file(), project);
    let shared = mcp::get(&selected, "shared").unwrap();
    assert_eq!(shared.target, "project");
    assert_eq!(shared.source_path, project.display().to_string());
    let listed = skills::list(&selected).unwrap();
    assert_eq!(
        listed
            .data
            .iter()
            .map(|entry| entry.id.as_str())
            .collect::<Vec<_>>(),
        ["Global", "Project"]
    );
    let current = skills::get(&selected, "Project").unwrap();
    skills::update(&selected, skill_update(&current, "selected source edit")).unwrap();
    assert_eq!(
        fs::read_to_string(native(&home.0, "cwd/project-skills/Project.md")).unwrap(),
        "selected source edit"
    );
    mcp::delete(&selected, "shared").unwrap();
    assert!(mcp::get(&selected, "shared").is_err());
    assert_ne!(fs::read_to_string(&project).unwrap(), before);
}

#[test]
fn mcp_overlay_reports_provenance_and_delete_removes_every_shadow_without_touching_projects() {
    let home = Home::new();
    let json = home.write(".config/opencode/opencode.json", r#"{
  // unrelated comment
  "model": "keep/me",
  "mcp": {"servers": {
    "shared": {"type":"local", "command":["node","old.js"], "environment":{"KEEP":"yes","OVERRIDE":"old"}},
    "remote": {"type":"remote", "url":"https://example.test/mcp", "disabled":true, "oauth":false}
  }}
}"#);
    let jsonc = home.write(
        ".config/opencode/opencode.jsonc",
        r#"{
  /* preserved */
  "mcp": {"servers": {"shared": {"type":"local", "command":["node","new.js"], "environment":{"OVERRIDE":"new"}}}},
  "other": {"raw": 1,},
}"#,
    );
    let project = home.write(
        "cwd/opencode.jsonc",
        r#"{"mcp":{"servers":{"shared":{"type":"remote","url":"https://project.test"}}}}"#,
    );
    let project_before = fs::read_to_string(&project).unwrap();
    let listed = mcp::list(&home.paths()).unwrap();
    assert!(listed.diagnostics.is_empty());
    assert_eq!(listed.data.len(), 2);
    let shared = mcp::get(&home.paths(), "shared").unwrap();
    assert_eq!(shared.r#type, "local");
    assert_eq!(shared.target, "node new.js");
    assert!(!shared.disabled);
    assert_eq!(shared.source_path, jsonc.display().to_string());
    assert_eq!(
        shared.source_paths,
        vec![json.display().to_string(), jsonc.display().to_string()]
    );
    assert_eq!(shared.config["environment"], json!({"OVERRIDE":"new"}));
    assert_eq!(shared.config["command"], json!(["node", "new.js"]));
    let remote = mcp::get(&home.paths(), "remote").unwrap();
    assert!(remote.disabled);
    assert_eq!(remote.config["oauth"], false);
    // A fresh read retains changes made after the listing.
    let fresh = fs::read_to_string(&jsonc)
        .unwrap()
        .replace("\"raw\": 1", "\"raw\": 2");
    fs::write(&jsonc, &fresh).unwrap();
    mcp::delete(&home.paths(), "shared").unwrap();
    assert_eq!(
        mcp::get(&home.paths(), "shared").unwrap_err().code,
        ErrorCode::NotFound
    );
    let after_json = fs::read_to_string(&json).unwrap();
    let after_jsonc = fs::read_to_string(&jsonc).unwrap();
    assert!(after_json.contains("// unrelated comment"));
    assert!(after_jsonc.contains("/* preserved */"));
    assert_eq!(
        JsoncDoc::parse(&after_jsonc).unwrap().raw()["other"]["raw"],
        2
    );
    assert_eq!(mcp::list(&home.paths()).unwrap().data.len(), 1);
    assert_eq!(fs::read_to_string(project).unwrap(), project_before);
    let backups = fs::read_dir(json.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "bak"))
        .collect::<Vec<_>>();
    assert!(backups.is_empty());
    assert!(!fs::read_dir(json.parent().unwrap())
        .unwrap()
        .any(|entry| entry
            .unwrap()
            .path()
            .extension()
            .is_some_and(|extension| extension == "tmp")));
}

#[test]
fn mcp_replacements_do_not_inherit_local_fields_or_validate_using_shadow_defaults() {
    let home = Home::new();
    let lower = home.write(
        ".config/opencode/opencode.json",
        r#"{"mcp":{"servers":{"shared":{"type":"local","command":["old"],"environment":{"OLD":"yes"},"disabled":true}}}}"#,
    );
    let higher = home.write(
        ".config/opencode/opencode.jsonc",
        r#"{"mcp":{"servers":{"shared":{"type":"remote","url":"https://replacement.test/mcp"}}}}"#,
    );
    let server = mcp::get(&home.paths(), "shared").unwrap();
    assert_eq!(server.r#type, "remote");
    assert!(!server.disabled);
    assert_eq!(
        server.config,
        json!({"type":"remote","url":"https://replacement.test/mcp"})
            .as_object()
            .unwrap()
            .clone()
    );
    assert_eq!(
        server.source_paths,
        vec![lower.display().to_string(), higher.display().to_string()]
    );

    for replacement in [
        json!({"url":"https://invalid.test"}),
        json!({"type":"local"}),
        json!(false),
    ] {
        fs::write(
            &higher,
            json!({"mcp":{"servers":{"shared":replacement}}}).to_string(),
        )
        .unwrap();
        let listed = mcp::list(&home.paths()).unwrap();
        assert!(listed.data.is_empty());
        assert_eq!(listed.diagnostics.len(), 1);
        assert!(listed.diagnostics[0].contains("shared"));
    }
    mcp::delete(&home.paths(), "shared").unwrap();
    assert!(mcp::list(&home.paths()).unwrap().data.is_empty());
}

#[test]
fn malformed_or_unreadable_global_document_blocks_delete_before_any_write() {
    let home = Home::new();
    let json = home.write(
        ".config/opencode/opencode.json",
        r#"{"mcp":{"servers":{"ok":{"type":"local","command":["ok"]}}}}"#,
    );
    let original = fs::read_to_string(&json).unwrap();
    let malformed = home.write(".config/opencode/opencode.jsonc", "{broken");
    let list = mcp::list(&home.paths()).unwrap();
    assert_eq!(list.data.len(), 1);
    assert_eq!(list.diagnostics.len(), 1);
    assert!(mcp::delete(&home.paths(), "ok").is_err());
    assert_eq!(fs::read_to_string(&json).unwrap(), original);
    fs::remove_file(&malformed).unwrap();
    fs::create_dir(&malformed).unwrap();
    assert!(mcp::delete(&home.paths(), "ok").is_err());
    assert_eq!(fs::read_to_string(&json).unwrap(), original);
    assert_eq!(fs::read_dir(json.parent().unwrap()).unwrap().count(), 2);
}

#[test]
fn skill_discovery_has_case_sensitive_file_ids_precedence_frontmatter_and_diagnostics() {
    let home = Home::new();
    home.write(".claude/skills/Shared.md", "claude");
    home.write(".claude/skills/OnlyClaude.md", "claude only");
    home.write(".agents/skills/Shared.md", "agents");
    home.write(".config/opencode/skills/Shared.md", "opencode");
    home.write("lowercase-source/shared.md", "lowercase");
    home.write(".config/opencode/skills/SKILL.md", "root skill");
    home.write(".config/opencode/skills/nested/Directory/SKILL.md", "---\nname: Display Name\ndescription: A description\nmetadata:\n  opencode/autoinvoke: false\n---\n# Directory body\n");
    home.write(
        ".config/opencode/skills/nested/ignored.md",
        "not a skill entry",
    );
    home.write(
        ".config/opencode/skills/bad.md",
        "---\nname: [\n---\ncorrupt YAML",
    );
    home.write(".config/opencode/skills/unclosed.md", "---\nname: Broken\n");
    home.write("first/Shared.md", "first configured");
    home.write("cwd/second/Shared.md", "---\nname: Final Display\nmetadata:\n  opencode/autoinvoke: 'false'\n---\nsecond configured");
    home.write(
        ".config/opencode/opencode.json",
        r#"{"skills":["~/first"]}"#,
    );
    home.write(
        ".config/opencode/opencode.jsonc",
        r#"{"skills":["~/cwd/second","~/lowercase-source","missing"]}"#,
    );
    home.write("cwd/.opencode/skills/Project.md", "project must not appear");
    let paths = home.paths();
    let list = skills::list(&paths).unwrap();
    assert_eq!(
        list.data
            .iter()
            .map(|entry| entry.id.as_str())
            .collect::<Vec<_>>(),
        vec!["Directory", "OnlyClaude", "SKILL", "Shared", "shared"]
    );
    assert_eq!(list.diagnostics.len(), 2);
    let shared = skills::get(&paths, "Shared").unwrap();
    assert_eq!(shared.kind, skills::SkillKind::Local);
    assert_eq!(shared.name, "Final Display");
    assert!(!shared.autoinvoke);
    assert_eq!(
        shared.source,
        native(&home.0, "cwd/second").display().to_string()
    );
    assert!(shared.content.contains("metadata:"));
    assert_eq!(skills::get(&paths, "shared").unwrap().content, "lowercase");
    let directory = skills::get(&paths, "Directory").unwrap();
    assert_eq!(directory.description.as_deref(), Some("A description"));
    assert!(!directory.autoinvoke);
    assert!(skills::get(&paths, "SKILL").unwrap().autoinvoke);
    assert_eq!(
        skills::get(&paths, "Display Name").unwrap_err().code,
        ErrorCode::NotFound
    );
    assert_eq!(
        skills::get(&paths, "../../first/Shared.md")
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
    home.write("cwd/second/Shared.md", "fresh body");
    assert_eq!(skills::get(&paths, "Shared").unwrap().content, "fresh body");
}

#[test]
fn get_skill_reports_invalid_requested_winners_without_hiding_unrelated_valid_details() {
    let home = Home::new();
    home.write(".claude/skills/Shared.md", "lower-priority body");
    home.write(".claude/skills/Visible.md", "visible");
    let winner = home.write(".config/opencode/skills/Shared.md", "---\nname: Broken\n");
    let only_invalid = home.write(
        ".config/opencode/skills/Broken.md",
        "---\nname: [\n---\ninvalid YAML",
    );
    let error = skills::get(&home.paths(), "Shared").unwrap_err();
    assert_eq!(error.code, ErrorCode::ValidationFailed);
    assert!(error.message.contains(&winner.display().to_string()));
    assert!(error.message.contains("unclosed skill frontmatter"));
    let error = skills::get(&home.paths(), "Broken").unwrap_err();
    assert_eq!(error.code, ErrorCode::ValidationFailed);
    assert!(error.message.contains(&only_invalid.display().to_string()));
    fs::write(&winner, [0xff]).unwrap();
    let error = skills::get(&home.paths(), "Shared").unwrap_err();
    assert_eq!(error.code, ErrorCode::ConfigurationFailed);
    assert!(error.message.contains(&winner.display().to_string()));
    assert_eq!(
        skills::get(&home.paths(), "Visible").unwrap().content,
        "visible"
    );
    home.write("last/Shared.md", "valid final winner");
    home.write(
        ".config/opencode/opencode.jsonc",
        r#"{"skills":["~/last"]}"#,
    );
    assert_eq!(
        skills::get(&home.paths(), "Shared").unwrap().content,
        "valid final winner"
    );
}

#[cfg(unix)]
#[test]
fn get_skill_reports_broken_requested_symlink_instead_of_returning_shadow() {
    use std::os::unix::fs::symlink;
    let home = Home::new();
    home.write(".claude/skills/Shared.md", "lower-priority body");
    let path = native(&home.0, ".config/opencode/skills/Shared.md");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    symlink(home.0.join("missing.md"), &path).unwrap();
    let error = skills::get(&home.paths(), "Shared").unwrap_err();
    assert_eq!(error.code, ErrorCode::ConfigurationFailed);
    assert!(error.message.contains(&path.display().to_string()));
}

#[cfg(unix)]
#[test]
fn skill_symlinks_are_followed_without_recursion_loops_and_use_link_directory_ids() {
    use std::os::unix::fs::symlink;
    let home = Home::new();
    home.write("installed/SKILL.md", "symlink body");
    home.write(".config/opencode/skills/ordinary.md", "ordinary");
    let root = native(&home.0, ".config/opencode/skills");
    symlink(home.0.join("installed"), root.join("Linked")).unwrap();
    symlink(&root, native(&home.0, "installed/loop")).unwrap();
    let list = skills::list(&home.paths()).unwrap();
    assert_eq!(
        list.data
            .iter()
            .map(|entry| entry.id.as_str())
            .collect::<Vec<_>>(),
        vec!["Linked", "ordinary"]
    );
    assert_eq!(
        list.data[0].path,
        native(&root, "Linked/SKILL.md").display().to_string()
    );
    assert_eq!(list.diagnostics.len(), 1);
    assert!(list.diagnostics[0].contains("recursion loop"));
}
