use crate::error::AppError;
use mom_core::updates;

#[tauri::command]
pub async fn open_project_page(page: String) -> Result<(), AppError> {
    super::spawn_blocking_task("Open project page", move || {
        updates::open_project_page(&page)
    })
    .await
}
