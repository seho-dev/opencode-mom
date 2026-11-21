use std::sync::Arc;

use tauri::State;

use crate::error::AppError;
use crate::logging::LoggingService;

#[tauri::command]
pub(crate) async fn open_logs_directory(
    service: State<'_, Arc<LoggingService>>,
) -> Result<(), AppError> {
    let service = service.inner().clone();
    super::spawn_blocking_task("Open logs", move || service.open_directory()).await
}
