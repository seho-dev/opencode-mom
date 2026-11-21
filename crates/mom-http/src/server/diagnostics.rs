use super::*;

pub(super) fn router() -> Router<Arc<Management>> {
    Router::new()
        .route("/api/v1/config/check", get(check))
        .route("/api/v1/config/inspect", get(inspect))
        .route("/api/v1/status", get(status))
        .route("/api/v1/doctor", get(doctor))
}

async fn inspect(State(owner): State<Arc<Management>>) -> Response {
    providers::execute(owner, false, |paths| {
        let config = mom_core::models::load_config(&paths.config_file())?;
        config.validate()?;
        let groups = config.groups.iter().map(|group| json!({"id":group.id,"name":group.name,"selected":Some(group.id)==config.state.selected_group_id})).collect::<Vec<_>>();
        Ok(json!({"paths":{"applicationConfig":paths.config_file(),"opencodeConfig":paths.opencode_file()},"groups":groups,"projects":config.projects,"selectedProjectId":config.state.selected_project_id,
            "sources":{"scope":"global","globalConfigFiles":paths.global_config_files(),"agentDirectories":paths.agent_dirs(),"commandDirectories":paths.command_dirs(),"skillDirectories":paths.global_skill_dirs(),"pluginConfigDirectories":paths.plugin_config_dirs().collect::<Vec<_>>(),"slimConfig":paths.slim_file(),"omoConfig":paths.omo_file()}}))
    }).await
}

async fn check(State(owner): State<Arc<Management>>) -> Response {
    providers::execute(owner, false, |paths| {
        let config = mom_core::models::load_config(&paths.config_file())?;
        config.validate()?;
        let providers = mom_core::providers::list_providers(&paths.opencode_file())?;
        let references = mom_core::refs::collect_model_references(&paths)?;
        let agent_references = mom_core::refs::collect_agent_references(&paths)?;
        let agents = mom_core::agents::list(&paths)?;
        let _mcps = mom_core::mcp::list(&paths)?;
        let _skills = mom_core::skills::list(&paths)?;
        let _commands = mom_core::custom_commands::list(&paths)?;
        let mut unresolved_external = 0usize;
        for reference in references.references() {
            let model = &reference.model_ref;
            if let Some(provider) = providers.iter().find(|provider| provider.name == model.provider_id) {
                if !provider.models.contains_key(&model.model_id) {
                    return Err(mom_core::error::AppError::validation("Reference points to a missing custom model"));
                }
            } else {
                unresolved_external += 1;
            }
        }
        let unresolved_agents = agent_references.keys().filter(|id| !agents.iter().any(|agent| &agent.id == *id)).count();
        let targets = [paths.opencode_file(), paths.slim_file(), paths.omo_file()];
        let mut missing = Vec::new();
        for (name, path) in ["opencode", "slim", "omo"].into_iter().zip(targets) {
            match mom_core::document::read_text(&path)? {
                Some(text) => { mom_core::document::JsoncDoc::parse(&text)?; },
                None => missing.push(name),
            }
        }
        // check: reads persisted selection from disk only; no network probe.
        let target = mom_core::opencode::target::TargetRuntime::new(
            paths.app_config_dir().join("opencode-service.json"),
            mom_core::opencode::target::registration_path(
                &paths,
                std::env::var_os("XDG_STATE_HOME").map(std::path::PathBuf::from),
            ),
            paths.home_dir().to_path_buf(),
        );
        target.snapshot()?;
        Ok(json!({"valid":true,"groups":config.groups.len(),"projects":config.projects.len(),"missingOptionalSources":missing,"unverifiedExternalModels":unresolved_external,"unverifiedAgentTargets":unresolved_agents}))
    })
    .await
}

async fn doctor(State(owner): State<Arc<Management>>) -> Response {
    providers::execute(owner, false, |paths| {
        let config = mom_core::models::load_config(&paths.config_file())?;
        config.validate()?;
        // doctor: reads persisted selection from disk, then probes the live OpenCode connection.
        let target = mom_core::opencode::target::TargetRuntime::new(
            paths.app_config_dir().join("opencode-service.json"),
            mom_core::opencode::target::registration_path(
                &paths,
                std::env::var_os("XDG_STATE_HOME").map(std::path::PathBuf::from),
            ),
            std::env::current_dir().map_err(|_| mom_core::error::AppError::configuration("Working directory unavailable"))?,
        );
        let opencode = mom_core::opencode::transport::service_status(target.snapshot()?, std::time::Instant::now() + std::time::Duration::from_secs(5))?;
        let installation = mom_core::opencode::installation::binary_path();
        Ok(json!({
            "configurationValid":true,
            "paths":{"applicationConfig":paths.config_file(),"opencodeConfig":paths.opencode_file()},
            "permissions":{"applicationConfig":permissions(&paths.config_file()),"serviceTarget":permissions(&paths.app_config_dir().join("opencode-service.json")),"appDirectory":permissions(&paths.app_config_dir())},
            "opencode":opencode,"installation":{"binaryPath":installation,"inspection":"not_run"},
            "proxy":{"state":"not_started_in_this_invocation"},"managementPortAvailability":"unknown",
            "warnings":["A compromised same-user process, browser extension, or operating system can exceed local management protections."]
        }))
    }).await
}

fn permissions(path: &std::path::Path) -> serde_json::Value {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                json!({"status":"present","readOnly":metadata.permissions().readonly(),"mode":metadata.permissions().mode() & 0o7777})
            }
            #[cfg(not(unix))]
            {
                json!({"status":"present","readOnly":metadata.permissions().readonly()})
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => json!({"status":"missing"}),
        Err(_) => json!({"status":"unavailable"}),
    }
}

async fn status(State(owner): State<Arc<Management>>) -> Response {
    providers::execute(owner, false, |paths| {
        let config = mom_core::models::load_config(&paths.config_file())?;
        config.validate()?;
        // status: reads persisted selection from disk, then probes the live OpenCode connection.
        let target = mom_core::opencode::target::TargetRuntime::new(
            paths.app_config_dir().join("opencode-service.json"),
            mom_core::opencode::target::registration_path(
                &paths,
                std::env::var_os("XDG_STATE_HOME").map(std::path::PathBuf::from),
            ),
            std::env::current_dir().map_err(|_| mom_core::error::AppError::configuration("Working directory unavailable"))?,
        );
        let opencode = mom_core::opencode::transport::service_status(target.snapshot()?, std::time::Instant::now() + std::time::Duration::from_secs(5))?;
        Ok(json!({"configurationValid":true,"selectedGroupId":config.state.selected_group_id,"groups":config.groups.len(),"projects":config.projects.len(),"opencode":opencode,"proxy":{"state":"not_started_in_this_invocation"}}))
    }).await
}
