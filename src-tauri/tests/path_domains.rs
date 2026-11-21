use std::fs;
use std::path::PathBuf;

use opencode_mom_tauri::error::ErrorCode;
use opencode_mom_tauri::paths::ConfigPaths;
use opencode_mom_tauri::{agents, behavior, custom_commands};

fn home() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

/// Command and behavior writes follow resolved override paths for both existing and
/// absent files, with absolute and parent-relative override inputs.
#[test]
fn parent_relative_overrides_route_command_and_behavior_writes() {
    for existing in [false, true] {
        for absolute in [false, true] {
            let home = home();
            let cwd = home.path().join("cwd");
            let directory = home.path().join("override");
            let explicit = directory.join("custom.jsonc");
            if existing {
                fs::create_dir_all(&cwd).unwrap();
                fs::create_dir_all(directory.join("nested")).unwrap();
                fs::write(&explicit, "{}").unwrap();
            }

            let config = PathBuf::from("../override/nested/../custom.jsonc");
            let override_dir = PathBuf::from("../override/./nested/..");
            let paths = ConfigPaths::with_resource_parts(
                home.path().into(),
                Some(if absolute { cwd.join(&config) } else { config }),
                Some(if absolute {
                    cwd.join(&override_dir)
                } else {
                    override_dir
                }),
                home.path().join("xdg"),
                cwd.clone(),
            );
            assert_eq!(paths.commands_write_dir(), directory.join("commands"));
            assert_eq!(
                paths.global_instructions_file(),
                directory.join("AGENTS.md")
            );

            let command = custom_commands::create(
                &paths,
                custom_commands::SlashCommandDraft {
                    name: "team/review".into(),
                    content: "Review the changes".into(),
                },
            )
            .unwrap();
            assert_eq!(
                command.source_path,
                directory.join("commands/team/review.md")
            );
            assert_eq!(custom_commands::list(&paths).unwrap().data, vec![command]);

            let read = behavior::get(&paths).unwrap();
            let saved = behavior::save(
                &paths,
                behavior::BehaviorUpdate {
                    content: "Use the relative override".into(),
                    expected_path: read.resolved_path,
                    expected_content: read.exists.then_some(read.content),
                },
            )
            .unwrap();
            assert_eq!(saved.path, directory.join("AGENTS.md"));
            assert_eq!(saved.content, "Use the relative override");
            assert!(!home.path().join("xdg/opencode/AGENTS.md").exists());

            // Rewrites keep landing on the same resolved files for repeat saves.
            let reread = behavior::get(&paths).unwrap();
            let resaved = behavior::save(
                &paths,
                behavior::BehaviorUpdate {
                    content: "Review again".into(),
                    expected_path: reread.resolved_path,
                    expected_content: Some(reread.content),
                },
            )
            .unwrap();
            assert_eq!(resaved.path, directory.join("AGENTS.md"));
            assert_eq!(resaved.content, "Review again");
        }
    }
}

/// A config file name that normalizes to its own parent directory must be rejected by
/// domain writes instead of being created as a directory.
#[test]
fn invalid_config_filename_blocks_agent_writes() {
    for existing in [false, true] {
        let home = home();
        let missing = home.path().join("missing");
        let explicit = missing.join("..");
        if existing {
            fs::create_dir_all(&missing).unwrap();
        } else {
            assert!(!missing.exists());
        }
        let paths = ConfigPaths::with_parts(home.path().into(), Some(explicit.clone()), None);
        assert_eq!(paths.opencode_file(), explicit);

        let agent = agents::create(
            &paths,
            agents::AgentCreate {
                id: "helper".into(),
                storage: agents::AgentStorage::Inline,
                fields: Default::default(),
                prompt: None,
            },
        )
        .unwrap_err();
        assert_eq!(agent.code, ErrorCode::ValidationFailed);
        // The rejected source stays exactly as seeded: no directory is created for a new home.
        assert_eq!(missing.exists(), existing);
    }
}
