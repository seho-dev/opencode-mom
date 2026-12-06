use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::DialogExt;

use crate::error::AppError;
use crate::logging::{record, LogStatus, LogType};
use crate::models;
use crate::paths::ConfigPaths;

type CommandResult<T> = Result<T, AppError>;

#[tauri::command]
pub(crate) async fn pick_project_folder(app: AppHandle) -> CommandResult<Option<String>> {
    tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .blocking_pick_folder()
            .map(|folder| {
                let path = folder.into_path().map_err(|error| {
                    AppError::configuration(format!("pick project folder: {error}"))
                })?;
                path.into_os_string()
                    .into_string()
                    .map_err(|_| AppError::validation("project path must be valid UTF-8"))
            })
            .transpose()
    })
    .await
    .map_err(|error| AppError::configuration(format!("pick project folder: {error}")))?
}

pub(crate) fn save_preferences_owned(
    app: &AppHandle,
    paths: &ConfigPaths,
    preferences: crate::models::AppPreferences,
) -> CommandResult<()> {
    {
        let _write = models::config_write_lock();
        let mut config = models::load_config(&paths.config_file())?;
        config.state.preferences = preferences;
        models::save_config(&paths.config_file(), &config)?;
        if let Some(service) = app.try_state::<crate::island::IslandService>() {
            service.update_preferences(preferences);
        }
        if let Some(service) = app.try_state::<crate::notifications::NotificationService>() {
            service.update_locale(preferences.locale);
        }
    }
    if app.emit_to("tray", "app:preferences-changed", ()).is_err() {
        record(
            LogType::Config,
            LogStatus::Error,
            "preferences_committed_tray_notify_failed",
        );
    }
    if app
        .emit_to("island", "app:preferences-changed", ())
        .is_err()
    {
        record(
            LogType::Config,
            LogStatus::Error,
            "preferences_committed_island_notify_failed",
        );
    }
    Ok(())
}
