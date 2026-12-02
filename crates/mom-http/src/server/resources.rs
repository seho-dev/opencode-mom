use super::*;
use axum::extract::{Path, Query};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Scope {
    project_id: Option<String>,
}

fn scoped(
    paths: mom_core::paths::ConfigPaths,
    scope: Scope,
) -> Result<mom_core::paths::ConfigPaths, mom_core::error::AppError> {
    let project = scope
        .project_id
        .map(|id| {
            id.parse()
                .map_err(|_| mom_core::error::AppError::validation("Invalid project identity"))
        })
        .transpose()?;
    paths.for_project(project)
}

pub(super) fn router() -> Router<Arc<Management>> {
    Router::new()
        .route("/api/v1/mcp", get(mcps))
        .route("/api/v1/mcp/{id}", get(mcp))
        .route("/api/v1/skills", get(skills))
        .route("/api/v1/skills/{id}", get(skill))
        .route("/api/v1/commands", get(commands))
        .route("/api/v1/commands/{id}", get(command))
        .route("/api/v1/behavior", get(behavior).put(save_behavior))
        .route("/api/v1/state", get(state))
        .route(
            "/api/v1/preferences",
            get(read_preferences).put(save_preferences),
        )
        .route("/api/v1/mcp/create", post(create_mcp))
        .route("/api/v1/mcp/update", post(update_mcp))
        .route("/api/v1/mcp/disabled", post(disable_mcp))
        .route("/api/v1/mcp/delete", post(delete_mcp))
        .route("/api/v1/skills/create", post(create_skill))
        .route("/api/v1/skills/update", post(update_skill))
        .route("/api/v1/commands/create", post(create_command))
        .route("/api/v1/commands/update", post(update_command))
        .route("/api/v1/commands/delete", post(delete_command))
        .layer(DefaultBodyLimit::max(1024 * 1024))
}

async fn read_preferences(State(owner): State<Arc<Management>>) -> Response {
    let transition = owner.preferences_transition.clone();
    let _guard = transition.lock().await;
    providers::execute(owner, false, |paths| {
        let _write = mom_core::models::config_write_lock();
        let config = mom_core::models::load_config(&paths.config_file())?;
        config.validate()?;
        Ok(config.state.preferences)
    })
    .await
}

async fn save_preferences(
    State(owner): State<Arc<Management>>,
    body: Result<Json<mom_core::models::AppPreferences>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let preferences = match body {
        Ok(Json(preferences)) => preferences,
        Err(error) => return providers::invalid_json(error),
    };
    let Some(save) = owner.hooks.preferences_saver.clone() else {
        return unsupported_mutation("Preference changes unavailable");
    };
    let transition = owner.preferences_transition.clone();
    let work = owner.work.clone();
    match work
        .run_mutation(async move {
            let _guard = transition.lock().await;
            tokio::task::spawn_blocking(move || save(preferences))
                .await
                .map_err(|_| {
                    mom_core::error::AppError::configuration("Preference worker unavailable")
                        .with_outcome(mom_core::error::MutationDisposition::Unknown)
                })?
                .map_err(|error| {
                    if error.outcome.is_some() {
                        error
                    } else {
                        error.with_outcome(mom_core::error::MutationDisposition::Unknown)
                    }
                })
        })
        .await
    {
        Ok(()) => {
            Json(json!({"ok":true,"data":null,"outcome":{"disposition":"applied"}})).into_response()
        }
        Err(error) => core_failure(error),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct McpDelete {
    name: String,
    project_id: Option<String>,
    expected_source_path: Option<String>,
    expected_source_snapshot: Option<String>,
}

async fn delete_mcp(
    State(owner): State<Arc<Management>>,
    body: Result<Json<McpDelete>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    providers::execute(owner, true, move |paths| {
        let project = body
            .project_id
            .map(|id| {
                id.parse()
                    .map_err(|_| mom_core::error::AppError::validation("Invalid project identity"))
            })
            .transpose()?;
        let operation =
            mom_core::logging::operation(mom_core::logging::LogType::Resource, "mcp_delete");
        let result = mom_core::use_cases::delete_mcp(
            &paths,
            project,
            &body.name,
            body.expected_source_path.as_deref(),
            body.expected_source_snapshot.as_deref(),
        )
        .map_err(|error| {
            if error.outcome.is_some() {
                error
            } else {
                error.with_outcome(mom_core::error::MutationDisposition::Unknown)
            }
        });
        operation.finish(&result);
        result
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Draft<T> {
    project_id: Option<String>,
    draft: T,
}

macro_rules! resource_mutation {
    ($handler:ident, $draft:ty, $action:path, $global:expr, $event:expr) => {
        async fn $handler(
            State(owner): State<Arc<Management>>,
            body: Result<Json<Draft<$draft>>, axum::extract::rejection::JsonRejection>,
        ) -> Response {
            let body = match body {
                Ok(Json(body)) => body,
                Err(error) => return providers::invalid_json(error),
            };
            providers::execute(owner, true, move |paths| {
                let _write = mom_core::models::config_write_lock();
                if $global && body.project_id.is_some() {
                    return Err(mom_core::error::AppError::validation(
                        "Project scope is read-only",
                    )
                    .with_outcome(mom_core::error::MutationDisposition::NotDispatched));
                }
                let paths = scoped(
                    paths,
                    Scope {
                        project_id: body.project_id,
                    },
                )
                .map_err(|error| {
                    error.with_outcome(mom_core::error::MutationDisposition::NotDispatched)
                })?;
                let operation =
                    mom_core::logging::operation(mom_core::logging::LogType::Resource, $event);
                let result = $action(&paths, body.draft).map_err(|error| {
                    if error.outcome.is_some() {
                        error
                    } else {
                        error.with_outcome(mom_core::error::MutationDisposition::Unknown)
                    }
                });
                operation.finish(&result);
                result
            })
            .await
        }
    };
}

resource_mutation!(
    create_mcp,
    mom_core::mcp::McpDraft,
    mom_core::mcp::create,
    true,
    "mcp_create"
);
resource_mutation!(
    update_mcp,
    mom_core::mcp::McpUpdate,
    mom_core::mcp::update,
    false,
    "mcp_update"
);
resource_mutation!(
    disable_mcp,
    mom_core::mcp::McpDisabledUpdate,
    mom_core::mcp::set_disabled,
    false,
    "mcp_update"
);
resource_mutation!(
    create_skill,
    mom_core::skills::SkillDraft,
    mom_core::skills::create,
    true,
    "skill_create"
);
resource_mutation!(
    update_skill,
    mom_core::skills::SkillUpdate,
    mom_core::skills::update,
    true,
    "skill_update"
);
resource_mutation!(
    create_command,
    mom_core::custom_commands::SlashCommandDraft,
    mom_core::custom_commands::create,
    false,
    "slash_command_create"
);
resource_mutation!(
    update_command,
    mom_core::custom_commands::SlashCommandUpdate,
    mom_core::custom_commands::update,
    false,
    "slash_command_update"
);
resource_mutation!(
    delete_command,
    mom_core::custom_commands::SlashCommandDelete,
    mom_core::custom_commands::delete,
    false,
    "slash_command_delete"
);

async fn state(State(owner): State<Arc<Management>>) -> Response {
    providers::execute(owner, false, |paths| {
        let config = mom_core::models::load_config(&paths.config_file())?;
        config.validate()?;
        let providers = mom_core::providers::editor::list_provider_summaries(&paths.opencode_file())?;
        let agents = mom_core::agents::list(&paths)?
            .into_iter()
            .map(mom_core::agents::dto::summary)
                .collect::<Vec<_>>();

        // Hydrate slimAgentConfig from the live Slim file for each Slim group.
        let slim_doc = mom_core::document::JsoncDoc::read(
            &paths.slim_file(),
            mom_core::document::SLIM_SCHEMA,
        )
        .ok();
        let groups: Vec<serde_json::Value> = config.groups.iter().map(|group| {
            let mut val = serde_json::to_value(group).expect("ModelGroup is serializable");
            if let Some(doc) = &slim_doc {
                if let Some(live) = mom_core::projection::read_slim_agent_config(group, doc) {
                    val["slimAgentConfig"] = serde_json::Value::Object(live);
                }
            }
            val
        }).collect();

        Ok(json!({"providers":providers,"agents":agents,"groups":groups,"selectedGroupId":config.state.selected_group_id,"selectedProjectId":config.state.selected_project_id,"projects":config.projects,"preferences":config.state.preferences}))
    }).await
}

async fn mcps(State(owner): State<Arc<Management>>, Query(scope): Query<Scope>) -> Response {
    providers::execute(owner, false, move |paths| {
        mom_core::mcp::list(&scoped(paths, scope)?)
    })
    .await
}

async fn mcp(
    State(owner): State<Arc<Management>>,
    Path(id): Path<String>,
    Query(scope): Query<Scope>,
) -> Response {
    providers::execute(owner, false, move |paths| {
        mom_core::mcp::get(&scoped(paths, scope)?, &id)
    })
    .await
}

async fn skills(State(owner): State<Arc<Management>>, Query(scope): Query<Scope>) -> Response {
    providers::execute(owner, false, move |paths| {
        mom_core::skills::list(&scoped(paths, scope)?)
    })
    .await
}

async fn skill(
    State(owner): State<Arc<Management>>,
    Path(id): Path<String>,
    Query(scope): Query<Scope>,
) -> Response {
    providers::execute(owner, false, move |paths| {
        mom_core::skills::get(&scoped(paths, scope)?, &id)
    })
    .await
}

async fn commands(State(owner): State<Arc<Management>>, Query(scope): Query<Scope>) -> Response {
    providers::execute(owner, false, move |paths| {
        mom_core::custom_commands::list(&scoped(paths, scope)?)
    })
    .await
}

async fn command(
    State(owner): State<Arc<Management>>,
    Path(id): Path<String>,
    Query(scope): Query<Scope>,
) -> Response {
    providers::execute(owner, false, move |paths| {
        mom_core::custom_commands::get(&scoped(paths, scope)?, &id)
    })
    .await
}

async fn behavior(State(owner): State<Arc<Management>>) -> Response {
    providers::execute(owner, false, |paths| mom_core::behavior::get(&paths)).await
}

async fn save_behavior(
    State(owner): State<Arc<Management>>,
    body: Result<Json<mom_core::behavior::BehaviorUpdate>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let draft = match body {
        Ok(Json(draft)) => draft,
        Err(error) => return providers::invalid_json(error),
    };
    providers::execute(owner, true, move |paths| {
        let _write = mom_core::models::config_write_lock();
        let operation = mom_core::logging::operation(
            mom_core::logging::LogType::Config,
            "global_instructions_save",
        );
        let result = mom_core::behavior::save(&paths, draft).map_err(|error| {
            if error.outcome.is_some() {
                error
            } else {
                error.with_outcome(mom_core::error::MutationDisposition::Unknown)
            }
        });
        operation.finish(&result);
        result
    })
    .await
}
