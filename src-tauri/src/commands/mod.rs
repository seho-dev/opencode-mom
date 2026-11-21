pub mod app;
pub mod autostart;
pub mod logging;
pub(crate) mod notifications;
pub mod opencode;
pub mod power;
pub mod updates;

#[cfg(test)]
#[path = "mcp_proxy/tests.rs"]
mod proxy_tests;

use crate::error::{AppError, MutationDisposition};
use crate::logging::{operation, LogType};

#[cfg(test)]
use crate::error::MutationOutcome;
pub use crate::tray::*;
pub use app::*;
pub use autostart::*;
pub(crate) use logging::*;
#[cfg(test)]
use mom_core::use_cases::editor_mutation_result;
pub(crate) use notifications::*;
pub use power::*;
pub use updates::*;

/// Logging policy for a blocking-task label.
enum LabelPolicy {
    /// Log on every outcome (success and failure).
    Always,
    /// Log only on failure. Success is uninteresting.
    OnFailure,
    /// Domain owns the full operation log; only worker panics are recorded here.
    /// Switch group logs its own operation in the HTTP layer; this entry surfaces
    /// the unrecoverable-panic record alongside other worker failures.
    PanicOnly,
}

struct LabelInfo {
    log_type: LogType,
    event: &'static str,
    policy: LabelPolicy,
    is_mutation: bool,
}

impl LabelInfo {
    const fn log(log_type: LogType, event: &'static str, policy: LabelPolicy) -> Self {
        Self {
            log_type,
            event,
            policy,
            is_mutation: false,
        }
    }

    const fn mutation(log_type: LogType, event: &'static str, policy: LabelPolicy) -> Self {
        Self {
            log_type,
            event,
            policy,
            is_mutation: true,
        }
    }

    /// Mutation with no log entry (disposition tracked, never logged).
    const fn mutation_silent() -> Self {
        Self {
            log_type: LogType::App,
            event: "",
            policy: LabelPolicy::PanicOnly,
            is_mutation: true,
        }
    }
}

/// Single match over all known labels. Returns `None` for unlabelled/poll-only operations.
fn label_operation(label: &str) -> Option<LabelInfo> {
    Some(match label {
        // Mutations — log always.
        "Save group" => LabelInfo::mutation(LogType::Group, "group_save", LabelPolicy::Always),
        "Copy group" => LabelInfo::mutation(LogType::Group, "group_copy", LabelPolicy::Always),
        "Delete group" => LabelInfo::mutation(LogType::Group, "group_delete", LabelPolicy::Always),
        "Create provider" => {
            LabelInfo::mutation(LogType::Resource, "provider_create", LabelPolicy::Always)
        }
        "Update provider" => {
            LabelInfo::mutation(LogType::Resource, "provider_update", LabelPolicy::Always)
        }
        "Delete provider" => {
            LabelInfo::mutation(LogType::Resource, "provider_delete", LabelPolicy::Always)
        }
        "Create model" => {
            LabelInfo::mutation(LogType::Resource, "model_create", LabelPolicy::Always)
        }
        "Update model" => {
            LabelInfo::mutation(LogType::Resource, "model_update", LabelPolicy::Always)
        }
        "Delete model" => {
            LabelInfo::mutation(LogType::Resource, "model_delete", LabelPolicy::Always)
        }
        "Create agent" => {
            LabelInfo::mutation(LogType::Resource, "agent_create", LabelPolicy::Always)
        }
        "Update agent" => {
            LabelInfo::mutation(LogType::Resource, "agent_update", LabelPolicy::Always)
        }
        "Delete agent" => {
            LabelInfo::mutation(LogType::Resource, "agent_delete", LabelPolicy::Always)
        }
        "Create MCP" => LabelInfo::mutation(LogType::Resource, "mcp_create", LabelPolicy::Always),
        "Update MCP" => LabelInfo::mutation(LogType::Resource, "mcp_update", LabelPolicy::Always),
        "Delete MCP" => LabelInfo::mutation(LogType::Resource, "mcp_delete", LabelPolicy::Always),
        "Create skill" => {
            LabelInfo::mutation(LogType::Resource, "skill_create", LabelPolicy::Always)
        }
        "Update skill" => {
            LabelInfo::mutation(LogType::Resource, "skill_update", LabelPolicy::Always)
        }
        "Create slash command" => LabelInfo::mutation(
            LogType::Resource,
            "slash_command_create",
            LabelPolicy::Always,
        ),
        "Update slash command" => LabelInfo::mutation(
            LogType::Resource,
            "slash_command_update",
            LabelPolicy::Always,
        ),
        "Delete slash command" => LabelInfo::mutation(
            LogType::Resource,
            "slash_command_delete",
            LabelPolicy::Always,
        ),
        "Save Global instructions" => LabelInfo::mutation(
            LogType::Config,
            "global_instructions_save",
            LabelPolicy::Always,
        ),
        "Add project" => LabelInfo::mutation(LogType::Config, "project_add", LabelPolicy::Always),
        "Remove project" => {
            LabelInfo::mutation(LogType::Config, "project_remove", LabelPolicy::Always)
        }
        "Select project" => {
            LabelInfo::mutation(LogType::Config, "project_select", LabelPolicy::Always)
        }
        "Save preferences" => {
            LabelInfo::mutation(LogType::Config, "preferences_save", LabelPolicy::Always)
        }
        "Update plugin package" => LabelInfo::mutation(
            LogType::Resource,
            "plugin_package_update",
            LabelPolicy::Always,
        ),
        "Plugin declaration removal" => LabelInfo::mutation(
            LogType::Resource,
            "plugin_declaration_remove",
            LabelPolicy::Always,
        ),
        "OpenCode service target" => LabelInfo::mutation(
            LogType::Opencode,
            "opencode_target_set",
            LabelPolicy::Always,
        ),
        "OpenCode update check" => LabelInfo::mutation(
            LogType::Opencode,
            "opencode_update_check",
            LabelPolicy::Always,
        ),
        "OpenCode upgrade" => {
            LabelInfo::mutation(LogType::Opencode, "opencode_upgrade", LabelPolicy::Always)
        }
        "OpenCode reload" => {
            LabelInfo::mutation(LogType::Opencode, "opencode_reload", LabelPolicy::Always)
        }
        "Check for updates" => {
            LabelInfo::mutation(LogType::App, "app_update_check", LabelPolicy::Always)
        }
        "Set autostart" => LabelInfo::mutation(LogType::App, "autostart_set", LabelPolicy::Always),
        "Set lid protection" => {
            LabelInfo::mutation(LogType::Power, "lid_protection_set", LabelPolicy::Always)
        }
        "Set Mini Island enabled" => {
            LabelInfo::mutation(LogType::Island, "island_enabled_set", LabelPolicy::Always)
        }
        "MCP proxy import" => LabelInfo::mutation(
            LogType::McpProxy,
            "mcp_proxy_import_prepare",
            LabelPolicy::Always,
        ),
        // Mutations with no log entry — disposition tracked, nothing logged.
        "Set notification settings" | "Logging settings" | "Clear logs" => {
            LabelInfo::mutation_silent()
        }
        // Reads — log only on failure.
        "Load app state" => {
            LabelInfo::log(LogType::Config, "app_state_load", LabelPolicy::OnFailure)
        }
        "Provider discovery" => {
            LabelInfo::log(LogType::Resource, "provider_list", LabelPolicy::OnFailure)
        }
        "Model discovery" => {
            LabelInfo::log(LogType::Resource, "model_list", LabelPolicy::OnFailure)
        }
        "Agent discovery" => {
            LabelInfo::log(LogType::Resource, "agent_list", LabelPolicy::OnFailure)
        }
        "Read agent" => LabelInfo::log(LogType::Resource, "agent_read", LabelPolicy::OnFailure),
        "MCP discovery" => LabelInfo::log(LogType::Resource, "mcp_list", LabelPolicy::OnFailure),
        "Read MCP" => LabelInfo::log(LogType::Resource, "mcp_read", LabelPolicy::OnFailure),
        "Skill discovery" => {
            LabelInfo::log(LogType::Resource, "skill_list", LabelPolicy::OnFailure)
        }
        "Read skill" => LabelInfo::log(LogType::Resource, "skill_read", LabelPolicy::OnFailure),
        "Slash-command discovery" => LabelInfo::log(
            LogType::Resource,
            "slash_command_list",
            LabelPolicy::OnFailure,
        ),
        "Read slash command" => LabelInfo::log(
            LogType::Resource,
            "slash_command_read",
            LabelPolicy::OnFailure,
        ),
        "Read Global instructions" => LabelInfo::log(
            LogType::Config,
            "global_instructions_read",
            LabelPolicy::OnFailure,
        ),
        "Plugin runtime" => LabelInfo::log(
            LogType::Resource,
            "plugin_runtime_list",
            LabelPolicy::OnFailure,
        ),
        "Plugin removal preview" => LabelInfo::log(
            LogType::Resource,
            "plugin_removal_preview",
            LabelPolicy::OnFailure,
        ),
        "OpenCode model catalog" => LabelInfo::log(
            LogType::Opencode,
            "opencode_model_catalog",
            LabelPolicy::OnFailure,
        ),
        "OpenCode installation" => LabelInfo::log(
            LogType::Opencode,
            "opencode_installation_read",
            LabelPolicy::OnFailure,
        ),
        "Open project page" => {
            LabelInfo::log(LogType::App, "project_page_open", LabelPolicy::OnFailure)
        }
        // Domain-owned log; only the worker-panic record is emitted here.
        "Switch group" => LabelInfo::mutation(
            LogType::Group,
            "group_switch_worker_failed",
            LabelPolicy::PanicOnly,
        ),
        _ => return None,
    })
}

pub(crate) async fn spawn_blocking_task<T, F>(label: &'static str, task: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, AppError> + Send + 'static,
{
    spawn_blocking_task_with(crate::accepted_work::global(), label, task).await
}

#[cfg(feature = "publication-test")]
pub(crate) async fn publication_test(paths: crate::paths::ConfigPaths) {
    let result = spawn_blocking_task("Save preferences", move || {
        let _guard = crate::models::config_write_lock();
        let mut config = crate::models::load_config(&paths.config_file())?;
        config.state.preferences.locale = crate::models::LocalePreference::Zh;
        crate::models::save_config(&paths.config_file(), &config)
    })
    .await;
    eprintln!(
        "MOM_PUBLICATION_TEST_RESULT={}",
        if result.is_ok() { "applied" } else { "error" }
    );
}

async fn spawn_blocking_task_with<T, F>(
    work: &std::sync::Arc<crate::accepted_work::AcceptedWork>,
    label: &'static str,
    task: F,
) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, AppError> + Send + 'static,
{
    let permit = std::sync::Arc::new(work.accept()?);
    let label_op = label_operation(label);
    let tracked = label_op.as_ref().and_then(|info| {
        if info.event.is_empty() {
            None
        } else {
            Some(std::sync::Arc::new(operation(info.log_type, info.event)))
        }
    });
    // Extract before closures capture; LabelInfo is not Clone.
    let log_policy_always = matches!(
        label_op.as_ref().map(|i| &i.policy),
        Some(LabelPolicy::Always)
    );
    let log_policy_on_failure = matches!(
        label_op.as_ref().map(|i| &i.policy),
        Some(LabelPolicy::OnFailure)
    );
    let is_mutation = label_op.as_ref().is_some_and(|i| i.is_mutation);
    let worker_operation = tracked.clone();
    let worker_permit = permit.clone();
    let worker_work = work.clone();
    let worker = tauri::async_runtime::spawn_blocking(move || {
        let _worker_permit = worker_permit;
        let result = task();
        if let Some(ref op) = worker_operation {
            let should_log = if log_policy_always {
                true
            } else if log_policy_on_failure {
                result.is_err()
            } else {
                // PanicOnly: worker never logs; coordinator logs on JoinError (panic).
                false
            };
            if should_log {
                op.finish(&result);
            }
        }
        if is_mutation {
            worker_work.record_disposition(match &result {
                Ok(_) => MutationDisposition::Applied,
                Err(error) => error
                    .outcome
                    .map_or(MutationDisposition::Unknown, |outcome| outcome.disposition),
            });
        }
        result
    });
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let coordinator_work = work.clone();
    tauri::async_runtime::spawn(async move {
        let result = worker.await.map_err(|_| {
            if is_mutation {
                coordinator_work.record_disposition(MutationDisposition::Unknown);
            }
            let error = AppError::configuration(format!("{label} worker unavailable"));
            let error = if is_mutation {
                error.with_outcome(MutationDisposition::Unknown)
            } else {
                error
            };
            if let Some(operation) = tracked {
                operation.finish::<()>(&Err(error.clone()));
            }
            error
        });
        if let Err(undelivered) = sender.send(result) {
            if undelivered.is_err() || undelivered.is_ok_and(|result| result.is_err()) {
                eprintln!("warning: accepted {label} worker failed after its caller disconnected");
            }
        }
        drop(permit);
    });
    receiver.await.map_err(|_| {
        let error = AppError::configuration(format!("{label} worker unavailable"));
        if is_mutation {
            error.with_outcome(MutationDisposition::Unknown)
        } else {
            error
        }
    })??
}

#[cfg(test)]
async fn spawn_blocking_upstream_mutation<F>(label: &'static str, task: F) -> Result<(), AppError>
where
    F: FnOnce() -> Result<MutationOutcome, AppError> + Send + 'static,
{
    spawn_blocking_task(label, task)
        .await
        .map(|_| ())
        .map_err(|error| {
            if error.outcome.is_some() {
                error
            } else {
                // Worker failure loses dispatch/acknowledgment evidence; never authorize replay.
                error.with_outcome(MutationDisposition::Unknown)
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logging_allowlist_excludes_reads_polls_and_domain_owned_switch() {
        let save_group = label_operation("Save group").unwrap();
        assert!(matches!(save_group.policy, LabelPolicy::Always));
        assert!(save_group.is_mutation);

        let switch_group = label_operation("Switch group").unwrap();
        assert!(matches!(switch_group.policy, LabelPolicy::PanicOnly));
        assert!(switch_group.is_mutation);

        let load_state = label_operation("Load app state").unwrap();
        assert!(matches!(load_state.policy, LabelPolicy::OnFailure));
        assert!(!load_state.is_mutation);

        // Mutation-only labels (no log entry): tracked as mutation, event empty.
        for label in [
            "Set notification settings",
            "Logging settings",
            "Clear logs",
        ] {
            let info = label_operation(label).unwrap();
            assert!(info.is_mutation, "{label} should be a mutation");
            assert!(info.event.is_empty(), "{label} should have no log event");
        }

        for label in [
            "OpenCode service status",
            "OpenCode active sessions",
            "OpenCode token usage",
            "Read lid protection",
            "Read Mini Island state",
            "Read autostart",
            "Set Mini Island view",
            "unknown-user-supplied-label",
        ] {
            assert!(
                label_operation(label).is_none(),
                "{label} should not be tracked"
            );
        }

        for label in ["Logging preference", "Query logs", "Open logs"] {
            assert!(
                label_operation(label).is_none(),
                "{label} should not be tracked"
            );
        }
    }

    #[test]
    fn blocking_task_runs_off_the_caller_thread_and_preserves_results() {
        let caller = std::thread::current().id();
        tauri::async_runtime::block_on(async {
            let worker = spawn_blocking_task("Thread check", || Ok(std::thread::current().id()))
                .await
                .unwrap();
            assert_ne!(worker, caller);

            let expected = AppError::validation("invalid input");
            let error = expected.clone();
            assert_eq!(
                spawn_blocking_task::<(), _>("Save group", move || Err(error)).await,
                Err(expected)
            );
        });
    }

    #[test]
    fn blocking_task_maps_worker_panics_to_configuration_errors() {
        let result =
            tauri::async_runtime::block_on(spawn_blocking_task::<(), _>("Save group", || {
                panic!("worker failed")
            }));
        assert_eq!(
            result,
            Err(AppError::configuration("Save group worker unavailable")
                .with_outcome(MutationDisposition::Unknown))
        );
    }

    #[test]
    fn upstream_mutation_worker_preserves_outcomes_and_does_not_retry_on_lost_result() {
        tauri::async_runtime::block_on(async {
            assert_eq!(
                spawn_blocking_upstream_mutation("OpenCode reload", || {
                    Ok(MutationOutcome::new(MutationDisposition::Applied))
                })
                .await,
                Ok(())
            );
            for disposition in [
                MutationDisposition::NotDispatched,
                MutationDisposition::Unknown,
                MutationDisposition::Applied,
            ] {
                let mut expected = AppError::configuration("message").with_outcome(disposition);
                expected.detail = Some("detail".into());
                let error = expected.clone();
                assert_eq!(
                    spawn_blocking_upstream_mutation("Update plugin package", move || Err(error))
                        .await,
                    Err(expected)
                );
            }
            let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let count = calls.clone();
            let error = spawn_blocking_upstream_mutation("OpenCode reload", move || {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                panic!("result lost after possible dispatch")
            })
            .await
            .unwrap_err();
            assert_eq!(
                error,
                AppError::configuration("OpenCode reload worker unavailable")
                    .with_outcome(MutationDisposition::Unknown)
            );
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        });
    }

    #[test]
    fn editor_mutation_result_defaults_to_not_dispatched_and_keeps_known_outcomes() {
        // A plain pre-commit validation failure carries no outcome, so nothing was written.
        let plain = editor_mutation_result::<()>(Err(AppError::validation("name is required")));
        let error = plain.unwrap_err();
        assert_eq!(error.code, crate::error::ErrorCode::ValidationFailed);
        assert_eq!(error.message, "name is required");
        assert_eq!(
            error.outcome,
            Some(MutationOutcome::new(MutationDisposition::NotDispatched))
        );

        // Outcomes decided further down the stack survive untouched, including their details.
        for disposition in [
            MutationDisposition::Applied,
            MutationDisposition::Unknown,
            MutationDisposition::NotDispatched,
            MutationDisposition::NotApplied,
            MutationDisposition::Partial,
        ] {
            let mut expected = AppError::configuration("message").with_outcome(disposition);
            expected.detail = Some("detail".into());
            let error = editor_mutation_result::<()>(Err(expected.clone())).unwrap_err();
            assert_eq!(error, expected);
            assert_eq!(error.outcome, Some(MutationOutcome::new(disposition)));
        }

        // The wrapper is transparent for successful results.
        assert_eq!(editor_mutation_result(Ok::<_, AppError>(7)).unwrap(), 7);
    }

    #[test]
    fn cancelling_a_waiter_does_not_cancel_its_blocking_mutation() {
        let (entered, started) = std::sync::mpsc::channel();
        let (release, proceed) = std::sync::mpsc::channel();
        let (completed, result) = std::sync::mpsc::channel();
        tauri::async_runtime::block_on(async {
            let work = std::sync::Arc::new(crate::accepted_work::AcceptedWork::default());
            let worker_registry = work.clone();
            let waiter = tokio::spawn(async move {
                spawn_blocking_task_with(&worker_registry, "Save group", move || {
                    entered.send(()).unwrap();
                    proceed.recv().unwrap();
                    completed.send(()).unwrap();
                    Ok(())
                })
                .await
            });
            started
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap();
            waiter.abort();
            assert!(waiter.await.unwrap_err().is_cancelled());
            work.close();
            assert!(
                tokio::time::timeout(std::time::Duration::from_millis(30), work.join())
                    .await
                    .is_err()
            );
            release.send(()).unwrap();
            result
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap();
            tokio::time::timeout(std::time::Duration::from_secs(2), work.join())
                .await
                .unwrap();
            assert_eq!(work.dispositions(), [0, 0, 1, 0, 0]);
        });
    }
}
