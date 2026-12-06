use std::sync::Arc;

use tauri::{AppHandle, Manager, State};

use crate::error::AppError;
use crate::logging::LoggingService;
use crate::power::{LidState, PowerService};

pub(crate) mod app;
pub(crate) mod opencode;
pub(crate) mod task;

#[cfg(test)]
#[path = "mcp_proxy/tests.rs"]
mod proxy_tests;

pub(crate) use task::spawn_blocking_task;
#[cfg(feature = "publication-test")]
pub(crate) use task::publication_test;

type CommandResult<T> = Result<T, AppError>;

#[tauri::command]
pub(crate) async fn get_autostart(app: tauri::AppHandle) -> CommandResult<bool> {
    spawn_blocking_task("Read autostart", move || {
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        {
            use tauri_plugin_autostart::ManagerExt;
            app.autolaunch()
                .is_enabled()
                .map_err(|error| AppError::configuration(format!("read autostart: {error}")))
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        {
            let _ = app;
            Err(AppError::configuration(
                "autostart is unsupported on this platform",
            ))
        }
    })
    .await
}

#[tauri::command]
pub(crate) async fn set_autostart(
    app: tauri::AppHandle,
    enabled: bool,
) -> CommandResult<bool> {
    spawn_blocking_task("Set autostart", move || {
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        {
            use tauri_plugin_autostart::ManagerExt;
            let manager = app.autolaunch();
            if enabled {
                manager.enable()
            } else {
                manager.disable()
            }
            .map_err(|error| AppError::configuration(format!("set autostart: {error}")))?;
            manager
                .is_enabled()
                .map_err(|error| AppError::configuration(format!("read autostart: {error}")))
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        {
            let _ = (app, enabled);
            Err(AppError::configuration(
                "autostart is unsupported on this platform",
            ))
        }
    })
    .await
}

#[tauri::command]
pub(crate) async fn open_notification_settings() -> CommandResult<()> {
    spawn_blocking_task(
        "Open notification settings",
        crate::notifications::permission::open_settings,
    )
    .await
}

#[tauri::command]
pub(crate) async fn open_logs_directory(
    service: State<'_, Arc<LoggingService>>,
) -> CommandResult<()> {
    let service = service.inner().clone();
    spawn_blocking_task("Open logs", move || service.open_directory()).await
}

#[tauri::command]
pub(crate) async fn open_project_page(page: String) -> CommandResult<()> {
    spawn_blocking_task("Open project page", move || {
        mom_core::updates::open_project_page(&page)
    })
    .await
}

#[tauri::command]
pub(crate) async fn get_lid_protection(app: AppHandle) -> CommandResult<LidState> {
    spawn_blocking_task("Read lid protection", move || {
        app.state::<PowerService>().get()
    })
    .await
}

#[tauri::command]
pub(crate) async fn set_lid_protection(
    enabled: bool,
    app: AppHandle,
) -> CommandResult<LidState> {
    spawn_blocking_task("Set lid protection", move || {
        app.state::<PowerService>().set(enabled)
    })
    .await
}

#[cfg(test)]
mod tests {
    use crate::error::{AppError, MutationDisposition, MutationOutcome};
    use mom_core::use_cases::editor_mutation_result;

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
}
