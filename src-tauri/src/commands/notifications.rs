use crate::error::AppError;

#[tauri::command]
pub(crate) async fn open_notification_settings() -> Result<(), AppError> {
    super::spawn_blocking_task(
        "Open notification settings",
        crate::notifications::permission::open_settings,
    )
    .await
}
